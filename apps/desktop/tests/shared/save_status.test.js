import assert from "node:assert/strict";
import test from "node:test";

import { createLeaveRequests, createSaveStatus } from "../../src/shared/save_status.js";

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
      return calls.retryResult ?? { accepted: true };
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
  const accepted = h.published.find((entry) => entry.reason === "retry-accepted");
  assert.deepEqual(accepted.save, { state: "saving", revision: 7 });
  assert.equal(accepted.retry, null);
  h.calls.statusResult = { save: { state: "saved", revision: 7 } };
  await h.status.refresh();
  assert.equal(await h.status.retry(), false);
  assert.equal(h.calls.filter((c) => c.name === "prod_save_retry_local").length, 1);
});

test("late status from an older target does not overwrite the newer terminal state", async () => {
  const h = harness();
  const old = deferred();
  h.calls.statusResult = old.promise;
  const first = h.status.refresh();
  h.status.invalidate("activation");
  h.calls.statusResult = { save: { state: "saved", revision: 8 }, saveRetry: null };
  await h.status.refresh();
  old.resolve({ save: { state: "failed", revision: 7 }, saveRetry: { available: true } });
  assert.equal(await first, null);
  assert.deepEqual(h.published.at(-1).save, { state: "saved", revision: 8 });
  assert.equal(h.published.at(-1).retry, null);
});

for (const crossActivation of [false, true]) {
  test(`a deferred retry does not replace a newer terminal state (cross activation: ${crossActivation})`, async () => {
    const h = harness();
    h.calls.statusResult = {
      save: { state: "failed", revision: 7 },
      saveRetry: { available: true, token: 91, revision: 7, activationId: 12 },
    };
    await h.status.refresh();
    const ack = deferred();
    h.calls.retryResult = ack.promise;
    const retry = h.status.retry();
    assert.equal(h.status.isRetryPending(), true);
    assert.equal(await h.status.retry(), false);
    if (crossActivation) h.status.invalidate("activation");
    h.calls.statusResult = { save: { state: "saved", revision: crossActivation ? 8 : 7 } };
    await h.status.refresh();
    ack.resolve({ accepted: true });
    assert.equal(await retry, !crossActivation);
    assert.equal(h.status.isRetryPending(), false);
    assert.deepEqual(h.published.at(-1).save, h.calls.statusResult.save);
    assert.equal(h.calls.filter((call) => call.name === "prod_save_retry_local").length, 1);
  });
}

test("a failed retry send drops the credential instead of keeping a stale button", async () => {
  const published = [];
  let send = false;
  const status = createSaveStatus({
    invoke: async (name) => {
      if (name === "prod_edit_status") {
        if (send) return { save: { state: "saved", revision: 7 } };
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

test("leave hand-off withholds a second write while the local command is still unacknowledged", async () => {
  const h = harness();
  h.calls.statusResult = {
    save: { state: "failed", revision: 7 },
    saveRetry: { available: true, token: 91, revision: 7, activationId: 12 },
  };
  await h.status.refresh();
  const reply = deferred();
  h.calls.retryResult = reply.promise;
  const retry = h.status.retry();
  h.status.invalidate("leave");
  assert.equal(h.status.isRetryPending(), true);
  assert.equal(await h.status.retry(), false);
  assert.equal(h.published.at(-1).reason, "leave");
  reply.resolve({ accepted: true });
  assert.equal(await retry, false);
  assert.equal(h.status.isRetryPending(), false);
});

for (const command of ["prod_leave_poll", "prod_save_retry"]) {
  test(`leaving Stay invalidates an already sent ${command} result`, async () => {
    const old = deferred();
    const seen = [];
    const leave = createLeaveRequests(() => old.promise);
    const sent = leave.request(leave.ticket(), command, (reply) => seen.push(reply));
    leave.invalidate();
    old.resolve({ status: "free", freeze: { leave: true } });
    assert.equal(await sent, false);
    assert.deepEqual(seen, [], "a stale reply must not apply save, freeze, or resume navigation");
    assert.equal(await leave.request(leave.ticket(), command, () => seen.push("current")), true);
    assert.deepEqual(seen, ["current"]);
  });
}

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
