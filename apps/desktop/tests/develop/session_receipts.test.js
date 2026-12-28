// FIX10 · 任务 3：修图会话版本身份回执接纳（激活、版本、修订单调与请求顺序）。
import test from "node:test";
import assert from "node:assert/strict";
import { createSessionAdmission, mergeVariantHead } from "../../src/develop/session/receipts.js";
import { confirmContextFrom } from "../../src/shared/confirm_context.js";
import { captureSyncSource } from "../../src/shared/sync_confirm.js";
import { openExportContext } from "../../src/export/export_ui.js";

const baseSeed = {
  activationId: 7,
  workspaceId: "w1",
  photoId: "p1",
  sourceId: "sha256:aaa#png",
  sourceSha256: "a".repeat(64),
  revision: 1,
  variant: { variantId: "v1", revisionToken: "t1" },
};

function receipt(overrides = {}) {
  return {
    activationId: 7,
    workspaceId: "w1",
    photoId: "p1",
    sourceId: "sha256:aaa#png",
    sourceSha256: "a".repeat(64),
    variantId: "v1",
    revision: 1,
    revisionToken: "t1",
    ...overrides,
  };
}

test("高修订先到后，迟到的低修订与旧令牌不得回退确认头", () => {
  const admission = createSessionAdmission();
  admission.reset(baseSeed);
  const generation = admission.generation();
  const late = admission.nextRequest();
  const fresh = admission.nextRequest();
  const high = admission.admit(receipt({ revision: 3, revisionToken: "t3" }), { seq: fresh, generation });
  assert.equal(high.ok, true);
  assert.equal(high.head.revision, 3);
  assert.equal(high.head.revisionToken, "t3");

  const low = admission.admit(receipt({ revision: 2, revisionToken: "t2" }), { seq: late, generation });
  assert.deepEqual(low, { ok: false, reason: "revision" });
  assert.equal(admission.snapshot().revision, 3);
  assert.equal(admission.snapshot().revisionToken, "t3");
});

test("请求较晚但修订较旧不得覆盖已接纳新头；较早请求带回更高修订可推进", () => {
  const admission = createSessionAdmission();
  admission.reset(baseSeed);
  const generation = admission.generation();
  const slowOlderRequest = admission.nextRequest();
  const fastNewerRequest = admission.nextRequest();
  const r2 = admission.admit(receipt({ revision: 2, revisionToken: "t2" }), { seq: fastNewerRequest, generation });
  assert.equal(r2.ok, true);
  assert.equal(admission.snapshot().revision, 2);

  // 较早发出、较晚返回的请求带回了服务端更高修订：可证实单调推进。
  const r4 = admission.admit(receipt({ revision: 4, revisionToken: "t4" }), { seq: slowOlderRequest, generation });
  assert.equal(r4.ok, true);
  assert.equal(r4.head.revision, 4);
  assert.equal(r4.head.revisionToken, "t4");

  // 再来一个很新的请求却带回旧修订：按单调规则拒绝。
  const newest = admission.nextRequest();
  const regressed = admission.admit(receipt({ revision: 3, revisionToken: "t3" }), { seq: newest, generation });
  assert.deepEqual(regressed, { ok: false, reason: "revision" });
  assert.equal(admission.snapshot().revision, 4);
});

test("同修订下的迟到旧请求按请求顺序丢弃，新请求可更新不透明令牌", () => {
  const admission = createSessionAdmission();
  admission.reset(baseSeed);
  const generation = admission.generation();
  admission.observeHead(7, 3);
  const older = admission.nextRequest();
  const newer = admission.nextRequest();
  const accepted = admission.admit(receipt({ revision: 3, revisionToken: "t3-saved" }), { seq: newer, generation });
  assert.equal(accepted.ok, true);
  assert.equal(accepted.head.revisionToken, "t3-saved");

  const stale = admission.admit(receipt({ revision: 3, revisionToken: "t3-other" }), { seq: older, generation });
  assert.deepEqual(stale, { ok: false, reason: "order" });
  assert.equal(admission.snapshot().revisionToken, "t3-saved");

  const next = admission.nextRequest();
  const tokenUpdate = admission.admit(receipt({ revision: 3, revisionToken: "t3-final" }), { seq: next, generation });
  assert.equal(tokenUpdate.ok, true);
  assert.equal(tokenUpdate.head.revisionToken, "t3-final");
});

test("同激活首存回填版本 ID 与令牌，不覆盖已观察到的更高修订", () => {
  const admission = createSessionAdmission();
  admission.reset({
    activationId: 7,
    workspaceId: "w1",
    photoId: "p1",
    sourceId: "sha256:aaa#png",
    sourceSha256: "a".repeat(64),
    revision: 0,
    variant: null,
  });
  const generation = admission.generation();
  admission.observeHead(7, 1);
  const seq = admission.nextRequest();
  const first = admission.admit(receipt({ revision: 1, revisionToken: "r-first" }), { seq, generation });
  assert.equal(first.ok, true);
  assert.equal(first.backfilled, true);
  assert.equal(first.head.variantId, "v1");
  assert.equal(first.head.revision, 1);
  assert.equal(first.head.revisionToken, "r-first");

  // 已回填后，同激活再来空版本或更低的旧回执都拒绝。
  const empty = admission.admit(receipt({ variantId: "", revision: 1, revisionToken: "" }), {
    seq: admission.nextRequest(),
    generation,
  });
  assert.deepEqual(empty, { ok: false, reason: "empty" });
  const older = admission.admit(receipt({ revision: 1, revisionToken: "r-old" }), {
    seq: admission.nextRequest(),
    generation,
  });
  assert.equal(older.ok, true, "同修订较新请求可接受服务权威令牌");
  const lower = admission.admit(receipt({ revision: 0, revisionToken: "r0" }), {
    seq: admission.nextRequest(),
    generation,
  });
  assert.deepEqual(lower, { ok: false, reason: "revision" });
});

test("同激活不得切换到另一版本 ID；换版或重开必须显式切代重置", () => {
  const admission = createSessionAdmission();
  admission.reset(baseSeed);
  const generation = admission.generation();
  const mismatch = admission.admit(receipt({ variantId: "v2", revision: 1, revisionToken: "t9" }), {
    seq: admission.nextRequest(),
    generation,
  });
  assert.deepEqual(mismatch, { ok: false, reason: "variant" });

  const oldRequest = admission.nextRequest();
  admission.reset({
    ...baseSeed,
    activationId: 8,
    revision: 1,
    variant: { variantId: "v2", revisionToken: "t9" },
  });
  const nextGeneration = admission.generation();
  assert.notEqual(nextGeneration, generation);

  const stale = admission.admit(receipt({ activationId: 7, variantId: "v1", revision: 9, revisionToken: "t9" }), {
    seq: oldRequest,
    generation,
  });
  assert.deepEqual(stale, { ok: false, reason: "generation" });

  const fresh = admission.admit(
    receipt({ activationId: 8, variantId: "v2", revision: 1, revisionToken: "t9" }),
    { seq: admission.nextRequest(), generation: nextGeneration },
  );
  assert.equal(fresh.ok, true);
  assert.equal(fresh.head.variantId, "v2");
  assert.equal(fresh.head.revision, 1);
});

test("激活、工作区、照片与原片身份不符的回执一律拒绝", () => {
  const admission = createSessionAdmission();
  admission.reset(baseSeed);
  const generation = admission.generation();
  for (const [patch, reason] of [
    [{ activationId: 8 }, "activation"],
    [{ activationId: null }, "activation"],
    [{ workspaceId: "w2" }, "workspace"],
    [{ photoId: "p2" }, "photo"],
    [{ sourceId: "sha256:bbb#png" }, "source"],
    [{ sourceSha256: "b".repeat(64) }, "source"],
  ]) {
    const result = admission.admit(receipt(patch), { seq: admission.nextRequest(), generation });
    assert.deepEqual(result, { ok: false, reason }, JSON.stringify(patch));
  }
  assert.equal(admission.snapshot().revision, 1);
});

test("合并后的权威版本头被确认、同步与出片捕获共用", () => {
  const admission = createSessionAdmission();
  admission.reset(baseSeed);
  const generation = admission.generation();
  admission.observeHead(7, 3);
  const decision = admission.admit(receipt({ revision: 3, revisionToken: "t3-saved" }), {
    seq: admission.nextRequest(),
    generation,
  });
  assert.equal(decision.ok, true);
  const state = {
    activationId: 7,
    workspaceExportId: "w1",
    workspaceState: { workspaceId: "w1", entries: [], selected: [], stars: [] },
    currentPhotoId: "p1",
    sourceId: "sha256:aaa#png",
    sourceSha256: "a".repeat(64),
    revision: 3,
    editContext: 4,
    variant: { variantId: "v1", name: "默认方案", revisionToken: "t1", extra: "kept" },
  };
  state.variant = mergeVariantHead(state.variant, receipt({ revision: 3, revisionToken: "t3-saved" }), decision.head);
  assert.equal(state.variant.revisionToken, "t3-saved");
  assert.equal(state.variant.revision, 3);
  assert.equal(state.variant.extra, "kept");

  const confirm = confirmContextFrom(state);
  assert.equal(confirm.revisionToken, "t3-saved");
  assert.equal(confirm.variantId, "v1");
  assert.equal(confirm.revision, 3);

  const sync = captureSyncSource(state);
  assert.equal(sync.noRecord, false);
  assert.equal(sync.revisionToken, "t3-saved");
  assert.equal(sync.revision, 3);
  assert.equal(sync.variantId, "v1");

  const exportCtx = openExportContext(state);
  assert.equal(exportCtx.variant.revisionToken, "t3-saved");
  assert.equal(exportCtx.baseRevision, 3);
});

test("observeHead 只接受当前激活的正向修订，不能倒退", () => {
  const admission = createSessionAdmission();
  admission.reset(baseSeed);
  assert.equal(admission.observeHead(7, 4), true);
  assert.equal(admission.snapshot().revision, 4);
  assert.equal(admission.observeHead(7, 3), false);
  assert.equal(admission.observeHead(8, 9), false);
  assert.equal(admission.snapshot().revision, 4);
  assert.equal(admission.snapshot().variantId, "v1");
});
