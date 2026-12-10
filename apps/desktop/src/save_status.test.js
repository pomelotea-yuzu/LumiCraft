import assert from "node:assert/strict";
import test from "node:test";

import { createSaveStatus } from "./save_status.js";

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function harness() {
  const calls = [];
  const published = [];
  const failures = [];
  const status = createSaveStatus({
    invoke: async (name, args) => {
      calls.push({ name, args });
      if (name === "prod_edit_status") return calls.statusResult;
      return { accepted: true };
    },
    onProjection: (value) => published.push(value),
    fail: (message) => failures.push(message),
  });
  return { status, calls, published, failures };
}

test("available projection drives retry with the exact opaque token and blocks duplicate sends", async () => {
  const h = harness();
  h.calls.statusResult = {
    save: { state: "failed", revision: 7, code: "service.archive.write_failed" },
    saveRetry: {
      available: true,
      token: 91,
      revision: 7,
      code: "service.archive.write_failed",
      activationId: 12,
      pending: false,
      inFlight: false,
    },
  };
  await h.status.refresh();
  assert.deepEqual(h.published.at(-1).retry, h.calls.statusResult.saveRetry);
  assert.equal(await h.status.retry(), true);
  assert.deepEqual(h.calls.find((c) => c.name === "prod_save_retry_local").args, {
    req: { token: 91, activation: 12 },
  });
  assert.equal(h.published.at(-1).save.state, "saving");
  assert.equal(h.published.at(-1).retry, null);
  assert.equal(await h.status.retry(), false);
  assert.equal(h.calls.filter((c) => c.name === "prod_save_retry_local").length, 1);
});

test("late status query from an older target does not overwrite the newer terminal state", async () => {
  const h = harness();
  const old = deferred();
  const first = h.status.refresh(old.promise);
  h.status.invalidate("activation");
  h.calls.statusResult = {
    save: { state: "saved", revision: 8 },
    saveRetry: null,
  };
  await h.status.refresh();
  old.resolve({
    save: { state: "failed", revision: 7 },
    saveRetry: { available: true, token: 91, revision: 7, activationId: 12 },
  });
  assert.equal(await first, null);
  assert.deepEqual(h.published.at(-1).save, { state: "saved", revision: 8 });
  assert.equal(h.published.at(-1).retry, null);
});

test("retry acknowledgement arriving after a cross-activation change is ignored", async () => {
  const h = harness();
  const ack = deferred();
  h.calls.statusResult = {
    save: { state: "failed", revision: 7 },
    saveRetry: { available: true, token: 91, revision: 7, activationId: 12 },
  };
  await h.status.refresh();
  const retryPromise = h.status.retry();
  // 把第二次 invoke 的 ack 扣住：命令已发出但归属已换。
  const original = h.calls.find((c) => c.name === "prod_save_retry_local");
  assert.ok(original);
  h.status.invalidate("activation");
  ack.resolve({ accepted: true });
  assert.equal(await retryPromise, false);
  assert.equal(h.published.at(-1).retry, null);
  assert.equal(h.published.length, 2);
});

test("a failed retry send drops the credential instead of keeping a stale button", async () => {
  const published = [];
  let send = false;
  const status = createSaveStatus({
    invoke: async (name) => {
      if (name === "prod_edit_status") {
        return {
          save: { state: "failed", revision: 7 },
          saveRetry: { available: true, token: 91, revision: 7, activationId: 12 },
        };
      }
      send = true;
      throw new Error("service.stale.retry_target");
    },
    onProjection: (value) => published.push(value),
  });
  await status.refresh();
  assert.equal(await status.retry(), false);
  assert.equal(send, true);
  assert.equal(published.at(-1).retry, null);
  assert.equal(await status.retry(), false);
});

test("leave hand-off invalidates the local credential and pending retry", async () => {
  const h = harness();
  h.calls.statusResult = {
    save: { state: "failed", revision: 7 },
    saveRetry: { available: true, token: 91, revision: 7, activationId: 12 },
  };
  await h.status.refresh();
  assert.equal(h.status.isRetryPending(), false);
  h.status.invalidate("leave");
  assert.equal(h.status.isRetryPending(), false);
  assert.equal(await h.status.retry(), false);
  assert.equal(h.published.at(-1).reason, "leave");
});

test("statuses without a retry projection close the in-place action", async () => {
  const h = harness();
  for (const save of [
    { state: "detached" },
    { state: "saved", revision: 3 },
    { state: "unsaved", revision: 4 },
    { state: "saving", revision: 4 },
    { state: "failed", revision: 4, code: "service.archive.read_only" },
  ]) {
    h.calls.statusResult = { save, saveRetry: null };
    await h.status.refresh();
    assert.equal(h.published.at(-1).retry, null);
    assert.equal(await h.status.retry(), false);
  }
});
