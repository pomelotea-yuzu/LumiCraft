// V4-17/2 · 人像选择状态、检测错序找回与画布命中的纯逻辑。
import test from "node:test";
import assert from "node:assert/strict";
import {
  sameBox,
  resolveCandidateIndex,
  hitPortraitAt,
  createSelectionState,
  selectSingle,
  enterMulti,
  exitMulti,
  toggleSelected,
  pruneSelection,
  selectionCount,
  scopeChanged,
} from "../../src/develop/portrait_selection.js";

test("检测错序：按原候选框找回选择，找不到返回 -1", () => {
  const boxA = { x0: 0, y0: 0, x1: 10, y1: 10 };
  const boxB = { x0: 20, y0: 0, x1: 30, y1: 10 };
  assert.equal(resolveCandidateIndex([boxA, boxB], boxB), 1);
  // 顺序翻转后仍指向原人物。
  assert.equal(resolveCandidateIndex([boxB, boxA], boxB), 0);
  // 原候选消失：不按旧序号误选。
  assert.equal(resolveCandidateIndex([boxA], boxB), -1);
  assert.equal(resolveCandidateIndex([boxA], null), -1);
  assert.ok(sameBox(boxA, { ...boxA }));
  assert.ok(!sameBox(boxA, boxB));
});

test("画布命中：唯一命中才选中，重叠返回 ambiguous，未命中返回 none", () => {
  const candidates = [
    { x0: 0, y0: 0, x1: 50, y1: 50, handle: "person-1" },
    { x0: 40, y0: 0, x1: 90, y1: 50, handle: "person-2" },
  ];
  const unique = hitPortraitAt({ source: { x: 10, y: 10 }, candidates });
  assert.deepEqual(unique, { kind: "candidate", index: 0 });
  const overlap = hitPortraitAt({ source: { x: 45, y: 10 }, candidates });
  assert.equal(overlap.kind, "ambiguous");
  assert.equal(overlap.overlap, 2);
  assert.equal(hitPortraitAt({ source: { x: 200, y: 200 }, candidates }).kind, "none");
  assert.equal(hitPortraitAt({ source: null, candidates }).kind, "none");
});

test("多选：主动进入、点按增减、至少保留一人、退出回到单人", () => {
  let state = createSelectionState();
  state = selectSingle(state, "a");
  assert.equal(selectionCount(state), 1);
  state = enterMulti(state);
  assert.equal(state.multi, true);
  state = toggleSelected(state, "b");
  assert.deepEqual(state.selected, ["a", "b"]);
  assert.equal(selectionCount(state), 2);
  assert.equal(state.primary, "b", "主选择跟随最后点选");
  state = toggleSelected(state, "b");
  assert.deepEqual(state.selected, ["a"]);
  assert.equal(state.primary, "a");
  // 最后一人不可移出。
  const kept = toggleSelected(state, "a");
  assert.deepEqual(kept.selected, ["a"]);
  const single = exitMulti(state);
  assert.equal(single.multi, false);
  assert.deepEqual(single.selected, ["a"]);
});

test("文档或版本变化后裁剪选择；独立版本变化使检测与候选作废", () => {
  let state = selectSingle(createSelectionState(), "a");
  state = enterMulti(state);
  state = toggleSelected(state, "b");
  const pruned = pruneSelection(state, ["b", "c"]);
  assert.deepEqual(pruned.selected, ["b"]);
  assert.equal(pruned.primary, "b");
  const fallback = pruneSelection(selectSingle(createSelectionState(), "gone"), ["c"]);
  assert.equal(fallback.primary, "c");
  assert.equal(scopeChanged(null, { activation: 1, variantId: "v1" }), false);
  assert.equal(scopeChanged({ activation: 1, variantId: "v1" }, { activation: 1, variantId: "v1" }), false);
  assert.equal(scopeChanged({ activation: 1, variantId: "v1" }, { activation: 2, variantId: "v1" }), true);
  assert.equal(scopeChanged({ activation: 1, variantId: "v1" }, { activation: 1, variantId: "v2" }), true);
});
