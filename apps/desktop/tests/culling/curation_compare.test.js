import test from "node:test";
import assert from "node:assert/strict";
import {
  activeSlotId,
  applyFraming,
  canInspectOriginal,
  closeCompare,
  createCompareState,
  requestTargets,
  rotateCandidate,
  setActiveSlot,
  setLinked,
  stepCandidate,
  toggleReference,
} from "../../src/culling/curation_compare.js";

test("opens with first candidates, dedups, needs at least two", () => {
  assert.equal(createCompareState(["a"]).open, false);
  const s = createCompareState(["a", "b", "a", "c"], 4);
  assert.equal(s.open, true);
  assert.deepEqual(s.candidates, ["a", "b", "c"]);
  assert.deepEqual(s.slots, ["a", "b", "c", null]);
});

test("fixed reference rejects candidate rotation; others rotate without duplicate", () => {
  let s = createCompareState(["a", "b", "c", "d"], 2);
  s = toggleReference(s, 0);
  assert.equal(s.reference, 0);
  assert.equal(rotateCandidate(s, 0, "c"), s, "参考格不接受换图");
  s = rotateCandidate(s, 1, "c");
  assert.deepEqual(s.slots, ["a", "c"]);
  s = rotateCandidate(s, 1, "a");
  assert.deepEqual(s.slots, ["a", "c"], "同一候选不重复占格");
});

test("stepCandidate skips occupied candidates", () => {
  let s = createCompareState(["a", "b", "c", "d"], 2);
  s = setActiveSlot(s, 1);
  s = { ...s, cursor: 1 }; // next is c
  s = stepCandidate(s, 1);
  assert.deepEqual(s.slots, ["a", "c"]);
});

test("linked framing propagates normalized center/scale with per-slot clamp", () => {
  let s = createCompareState(["a", "b"], 2);
  s = setLinked(s, true);
  s = setActiveSlot(s, 0);
  s = applyFraming(s, { cx: 0.8, cy: 0.3, scale: 3 }, { a: { maxScale: 4 }, b: { maxScale: 2 } });
  assert.deepEqual(s.framings.a, { cx: 0.8, cy: 0.3, scale: 3, mode: "zoom" });
  assert.equal(s.framings.b.cx, 0.8);
  assert.equal(s.framings.b.cy, 0.3);
  assert.equal(s.framings.b.scale, 2, "候选格按自身倍率上限裁切");

  // 关闭联动后只改当前操作格
  s = setLinked(s, false);
  s = setActiveSlot(s, 1);
  s = applyFraming(s, { cx: 0.2, scale: 1.5 }, { b: { maxScale: 4 } });
  assert.equal(s.framings.b.cx, 0.2);
  assert.equal(s.framings.a.cx, 0.8, "独立模式不动别的格");
});

test("100% only when actual source supports original", () => {
  let s = createCompareState(["raw", "embedded"], 2);
  assert.equal(canInspectOriginal(s, 0, { raw: { originalAvailable: true } }), true);
  assert.equal(canInspectOriginal(s, 1, { embedded: { originalAvailable: false } }), false);
  assert.equal(canInspectOriginal(s, 1, {}), false);
});

test("requestTargets mark reference/active and framing mode", () => {
  let s = createCompareState(["a", "b"], 2);
  s = toggleReference(s, 0);
  s = applyFraming(s, { scale: 2 }, { b: { maxScale: 8 } });
  const targets = requestTargets(s);
  assert.equal(targets[0].reference, true);
  assert.equal(targets[0].active, true);
  // 独立模式只缩放激活格（下标 0）；参考格取景不受影响。
  assert.equal(targets[0].mode, "zoom");
  assert.equal(targets[1].mode, "fit");
});

test("active slot drives in-compare marking; close keeps filter feedback", () => {
  let s = createCompareState(["a", "b"], 2);
  assert.equal(activeSlotId(s), "a");
  s = { ...s, filterFeedback: { mark: 2 } };
  const closed = closeCompare(s);
  assert.equal(closed.open, false);
  assert.deepEqual(closed.filterFeedback, { mark: 2 });
});
