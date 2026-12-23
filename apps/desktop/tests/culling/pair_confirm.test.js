import test from "node:test";
import assert from "node:assert/strict";
import { projectCurationEntries } from "../../src/culling/curation_projection.js";
import { confirmOptions, confirmPairItem, resolvePairConfirm } from "../../src/culling/pair_confirm.js";

const pairView = {
  byAnchor: new Map([["w1-p1", { anchorId: "w1-p1", rawId: "w1-p1", jpegId: "w1-p2" }]]),
  anchorOf: new Map([["w1-p1", "w1-p1"], ["w1-p2", "w1-p1"]]),
};

function project(overrides = {}) {
  return projectCurationEntries({
    workspace: {
      workspaceId: "w1",
      currentPhotoId: null,
      entries: [
        { photoId: "w1-p1", name: "shot.NEF" },
        { photoId: "w1-p2", name: "shot.JPG" },
      ],
    },
    flags: {},
    revisions: {},
    confirmedPairs: [],
    meta: null,
    pairView,
    expandedPairs: new Set(),
    ...overrides,
  });
}

test("确认选项：两侧同值时确认该值并可清除；不同时各列一侧旧值", () => {
  assert.deepEqual(
    confirmOptions(1, 1).map((o) => [o.key, o.flag]),
    [["raw", 1], ["clear", 0]],
  );
  assert.deepEqual(
    confirmOptions(1, 3).map((o) => [o.key, o.flag]),
    [["raw", 1], ["jpeg", 3], ["clear", 0]],
  );
  assert.deepEqual(
    confirmOptions(2, 0).map((o) => [o.key, o.flag]),
    [["raw", 2], ["jpeg", 0]],
    "旧值含未标记时按该侧即清除，不另列重复项",
  );
  assert.deepEqual(
    confirmOptions(0, 0).map((o) => [o.key, o.flag]),
    [["raw", 0]],
  );
});

test("两侧旧标记不同：核对面板列出两侧旧值，确认条目携带各自当前修订", () => {
  const entries = project({
    flags: { "w1-p1": 1, "w1-p2": 2 },
    revisions: { "w1-p1": 2, "w1-p2": 5 },
  });
  const resolved = resolvePairConfirm(entries, "w1-p1", "w1-p2", { rawId: "w1-p1", jpegId: "w1-p2" });
  assert.equal(resolved.ok, true);
  assert.equal(resolved.target.rawName, "shot.NEF");
  assert.equal(resolved.target.jpegName, "shot.JPG");
  assert.equal(resolved.target.rawFlag, 1);
  assert.equal(resolved.target.jpegFlag, 2);
  const item = confirmPairItem(resolved.target, entries, 2);
  assert.deepEqual(item, {
    kind: "confirmPair",
    rawId: "w1-p1",
    jpegId: "w1-p2",
    expectedRawRevision: 2,
    expectedJpegRevision: 5,
    flag: 2,
  });
});

test("只命中 JPEG 时仍可在完整投影里确认两侧配对", () => {
  const entries = project({ flags: { "w1-p2": 1 } });
  assert.equal(entries.length, 2, "投影保留两侧条目");
  const resolved = resolvePairConfirm(entries, "w1-p1", "w1-p2", { rawId: "w1-p1", jpegId: "w1-p2" });
  assert.equal(resolved.ok, true);
  assert.equal(resolved.target.rawFlag, 0);
  assert.equal(resolved.target.jpegFlag, 1);
});

test("候选变更、已配对与缺侧分别返回明确原因", () => {
  const current = project();
  // 候选关系已变化：投影不再提示这一对。
  assert.deepEqual(
    resolvePairConfirm(current, "w1-p1", "w1-p2", null),
    { ok: false, reason: "candidate-changed" },
  );
  // 打开对话框时的候选与当前投影不一致。
  assert.deepEqual(
    resolvePairConfirm(current, "w1-p1", "w1-p2", { rawId: "w1-p9", jpegId: "w1-p2" }),
    { ok: false, reason: "candidate-changed" },
  );
  const gone = project({ pairView: null });
  assert.deepEqual(
    resolvePairConfirm(gone, "w1-p1", "w1-p2", { rawId: "w1-p1", jpegId: "w1-p2" }),
    { ok: false, reason: "candidate-changed" },
  );
  // 已确认配对：不再走候选确认。
  const paired = project({
    confirmedPairs: [{ pairId: "pair-1", rawId: "w1-p1", jpegId: "w1-p2", sharedFlag: 1, revision: 1 }],
  });
  assert.deepEqual(
    resolvePairConfirm(paired, "w1-p1", "w1-p2", { rawId: "w1-p1", jpegId: "w1-p2" }),
    { ok: false, reason: "already-paired" },
  );
  assert.equal(confirmPairItem({ rawId: "w1-p1", jpegId: "w1-p2" }, paired, 1), null);
  // 缺一侧。
  assert.deepEqual(
    resolvePairConfirm(current, "w1-p1", "w1-p404", { rawId: "w1-p1", jpegId: "w1-p404" }),
    { ok: false, reason: "missing" },
  );
});
