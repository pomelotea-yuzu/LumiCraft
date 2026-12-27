// V3-17 · 液化与形变的纯数据工具回归：笔迹构造、冻结恢复、删除引用、部位启停与复位。
import test from "node:test";
import assert from "node:assert/strict";
import {
  adoptCandidate,
  adoptReliable,
  addShapingEntry,
  applyFreeze,
  applyLiquifyRestore,
  buildFreezeStroke,
  buildPushStroke,
  buildRadialStroke,
  cloneSegment,
  draftStroke,
  geometryFromRect,
  emptySegment,
  makePart,
  nextCompare,
  nextId,
  removeStroke,
  resetPart,
  setPartAmount,
  setPartEnabled,
  setPartRestore,
} from "../../src/develop/refine_tools.js";

test("push stroke carries anchors and per-segment push vectors", () => {
  const s = buildPushStroke({
    id: "s1",
    points: [{ x: 10, y: 10 }, { x: 14, y: 10 }, { x: 18, y: 12 }],
    size: 20,
  });
  assert.deepEqual(s.deltas, [[4, 0], [4, 2]]);
  assert.equal(s.anchors.length, 3);
  assert.equal(s.brushes.length, 3);
  assert.equal(s.kind, "push");
});

test("empty or zero push is not recorded", () => {
  assert.equal(buildPushStroke({ id: "s", points: [{ x: 1, y: 1 }] }), null);
  assert.equal(buildPushStroke({ id: "s", points: [{ x: 1, y: 1 }, { x: 1, y: 1 }] }), null);
  assert.equal(buildPushStroke({ id: "s", points: [{ x: 1, y: 1 }, { x: 2, y: 1 }], strength: 0 }), null);
});

test("radial stroke distinguishes inflate from deflate by signed delta", () => {
  const up = buildRadialStroke({ id: "i", point: { x: 5, y: 5 }, kind: "inflate", size: 10 });
  const down = buildRadialStroke({ id: "d", point: { x: 5, y: 5 }, kind: "deflate", size: 10 });
  assert.ok(up.deltas[0][0] > 0);
  assert.ok(down.deltas[0][0] < 0);
  assert.equal(buildRadialStroke({ id: "x", point: { x: 1, y: 1 }, kind: "push" }), null);
});

test("draft stroke replaces only the current stroke at fixed index", () => {
  const seg = emptySegment();
  const s1 = buildPushStroke({ id: "s1", points: [{ x: 0, y: 0 }, { x: 2, y: 0 }] });
  const s2 = buildPushStroke({ id: "s2", points: [{ x: 4, y: 0 }, { x: 6, y: 0 }] });
  seg.liquify.strokes.push(s1, s2);
  const draft = buildPushStroke({ id: "draft", points: [{ x: 8, y: 0 }, { x: 10, y: 0 }] });
  const out = draftStroke(seg, 1, draft);
  assert.equal(out.liquify.strokes.length, 2);
  assert.equal(out.liquify.strokes[0].id, "s1");
  assert.equal(out.liquify.strokes[1].id, "draft");
  assert.equal(seg.liquify.strokes[1].id, "s2", "原段不被改写");
});

test("freeze bumps version; clearing keeps committed references", () => {
  let seg = emptySegment();
  const f = buildFreezeStroke({ id: "f1", points: [{ x: 1, y: 1 }, { x: 1, y: 5 }], size: 8 });
  seg = applyFreeze(seg, f);
  assert.equal(seg.liquify.freeze_version, 1);
  const withStroke = cloneSegment(seg);
  withStroke.liquify.strokes.push(buildPushStroke({ id: "s1", points: [{ x: 2, y: 2 }, { x: 3, y: 2 }] }));
  withStroke.liquify.strokes[0].freeze_ref = 1;
  const cleared = applyFreeze(withStroke, null);
  assert.equal(cleared.liquify.freeze.length, 0);
  assert.equal(cleared.liquify.strokes[0].freeze_ref, 1, "已落笔的冻结引用保留");
});

test("remove stroke drops restore references to it", () => {
  let seg = emptySegment();
  seg.liquify.strokes.push(buildPushStroke({ id: "s1", points: [{ x: 0, y: 0 }, { x: 2, y: 0 }] }));
  seg.liquify.strokes.push(buildPushStroke({ id: "s2", points: [{ x: 4, y: 0 }, { x: 6, y: 0 }] }));
  seg = applyLiquifyRestore(seg, {
    id: "r1",
    targets: ["s1", "s2"],
    weights: [0.5, 0.7],
    center: { x: 3, y: 0 },
  });
  const out = removeStroke(seg, "s1");
  assert.deepEqual(out.liquify.restores[0].targets, ["s2"]);
  assert.deepEqual(out.liquify.restores[0].weights, [0.7]);
  const only = removeStroke(out, "s2");
  assert.equal(only.liquify.restores.length, 0);
});

test("part restore/reset preserve geometry and protection", () => {
  let seg = emptySegment();
  const part = makePart({
    partId: "p1",
    kind: "jaw",
    geometry: { start: { x: 1, y: 1 }, end: { x: 3, y: 1 }, center: { x: 2, y: 1 }, boundary: 2 },
    params: { amount: 0.5, axis: [0, 1], inner: 1, outer: 2 },
    rangeObjectId: "range-1",
  });
  part.protect_object_id = "protect-1";
  seg = addShapingEntry(seg, { entryId: "e1", personObjectId: "person-1", parts: [part] }).segment;
  seg = setPartRestore(seg, "e1", "p1", 0.6);
  assert.equal(seg.shaping.entries[0].parts[0].restore, 0.6);
  seg = resetPart(seg, "e1", "p1");
  const reset = seg.shaping.entries[0].parts[0];
  assert.equal(reset.params.amount, 0);
  assert.equal(reset.restore, 0);
  assert.deepEqual(reset.geometry, part.geometry);
  assert.equal(reset.protect_object_id, "protect-1");
});

test("setPartAmount only changes amount, clamped, preserving geometry", () => {
  let seg = addShapingEntry(emptySegment(), { entryId: "e1", personObjectId: "p1" }).segment;
  const part = makePart({
    partId: "jaw",
    kind: "jaw",
    geometry: { start: { x: 1, y: 1 }, end: { x: 3, y: 1 }, center: { x: 2, y: 1 }, boundary: 2 },
    params: { amount: 0.2, axis: [0, 1], inner: 1, outer: 2 },
    rangeObjectId: "r1",
  });
  part.protect_object_id = "protect-1";
  seg.shaping.entries[0].parts.push(part);
  const out = setPartAmount(seg, "e1", "jaw", 5);
  assert.equal(out.shaping.entries[0].parts[0].params.amount, 1, "clamped to 1");
  assert.equal(out.shaping.entries[0].parts[0].params.axis[1], 1, "axis preserved");
  assert.deepEqual(out.shaping.entries[0].parts[0].geometry, part.geometry);
  assert.equal(out.shaping.entries[0].parts[0].protect_object_id, "protect-1");
  assert.equal(seg.shaping.entries[0].parts[0].params.amount, 0.2, "原段不变");
});

test("set part enabled does not create missing entries", () => {
  const seg = emptySegment();
  const out = setPartEnabled(seg, "missing", "p1", false);
  assert.equal(out.shaping.entries.length, 0);
});

test("ids are stable and unique within segment", () => {
  const seg = emptySegment();
  seg.liquify.strokes.push(buildPushStroke({ id: "s1", points: [{ x: 0, y: 0 }, { x: 1, y: 0 }] }));
  assert.equal(nextId("s", seg), "s2");
  assert.equal(nextId("f", seg), "f1");
});

test("geometry from candidate rect and reliable adoption", () => {
  assert.equal(geometryFromRect([2, 2, 2, 8]), null);
  const g = geometryFromRect([10, 20, 30, 40]);
  assert.equal(g.center.x, 20);
  assert.equal(g.boundary, 10);

  let seg = addShapingEntry(emptySegment(), { entryId: "e1", personObjectId: "p1" }).segment;
  const wire = {
    entry_id: "e1",
    candidates: [
      { label: "jaw", kind: "jaw", side: "center", x0: 10, y0: 20, x1: 30, y1: 40, reliability: 0.9, reason: "" },
      { label: "eye_left", kind: "eye", side: "left", x0: 0, y0: 0, x1: 0, y1: 0, reliability: 0, reason: "归属不明" },
    ],
  };
  const out = adoptReliable(seg, "e1", wire);
  assert.equal(out.shaping.entries[0].parts.length, 1);
  assert.equal(out.shaping.entries[0].parts[0].part_id, "jaw");
  // 候选绑定条目不符时不采用任何部位。
  assert.equal(adoptReliable(seg, "other", wire).shaping.entries[0].parts.length, 0);
});

test("compare toggles off when same group pressed again", () => {
  assert.equal(nextCompare("", "liquify"), "liquify");
  assert.equal(nextCompare("liquify", "liquify"), "");
  assert.equal(nextCompare("shaping", "liquify"), "liquify");
});

test("push stroke break leaves zero delta between blank gap", () => {
  const stroke = buildPushStroke({
    id: "s1",
    points: [{ x: 12, y: 24 }, { x: 16, y: 24 }, { x: 32, y: 24 }, { x: 36, y: 24 }],
    size: 4,
    strength: 0.5,
    breaks: [2],
  });
  assert.equal(stroke.anchors.length, 4);
  assert.equal(stroke.brushes.length, 4);
  assert.deepEqual(stroke.deltas, [[4, 0], [0, 0], [4, 0]]);
  assert.equal(
    buildPushStroke({
      id: "zero",
      points: [{ x: 12, y: 24 }, { x: 16, y: 24 }],
      breaks: [1],
    }),
    null,
    "全部断点或零位移的笔迹不产生记录",
  );
});

test("freeze archive keeps old stroke reference and accumulates current freeze", () => {
  let seg = emptySegment();
  const f1 = buildFreezeStroke({ id: "f1", points: [{ x: 24, y: 12 }, { x: 24, y: 36 }], size: 5 });
  seg = applyFreeze(seg, f1);
  seg.liquify.strokes.push(buildPushStroke({ id: "s1", points: [{ x: 20, y: 24 }, { x: 28, y: 24 }] }));
  seg.liquify.strokes[0].freeze_ref = 1;
  // 再加一片冻结：旧版本归档给已落笔，当前冻结区累加。
  const f2 = buildFreezeStroke({ id: "f2", points: [{ x: 40, y: 12 }, { x: 40, y: 36 }], size: 5 });
  seg = applyFreeze(seg, f2);
  assert.equal(seg.liquify.freeze_version, 2);
  assert.equal(seg.liquify.freeze.length, 2);
  assert.equal(seg.liquify.frozen_versions[1].length, 1);
  assert.equal(seg.liquify.strokes[0].freeze_ref, 1);
  seg.liquify.strokes.push(buildPushStroke({ id: "s2", points: [{ x: 40, y: 24 }, { x: 44, y: 24 }] }));
  seg.liquify.strokes[1].freeze_ref = 2;
  // 解冻（清空当前冻结区）：当前版本归档，旧笔仍引用旧冻结，新笔不再引用。
  seg = applyFreeze(seg, null);
  assert.equal(seg.liquify.freeze.length, 0);
  assert.equal(seg.liquify.freeze_version, 3);
  assert.equal(seg.liquify.frozen_versions[1][0].id, "f1");
  assert.equal(seg.liquify.frozen_versions[2].length, 2);
  assert.equal(seg.liquify.strokes[0].freeze_ref, 1);
  assert.equal(seg.liquify.strokes[1].freeze_ref, 2);
});

test("empty restore draft equals baseline and does not enter as a new edit", () => {
  const baseline = emptySegment();
  const restored = applyLiquifyRestore(baseline, {
    id: "r1",
    targets: [],
    weights: [],
    center: { x: 10, y: 10 },
  });
  assert.deepEqual(restored.liquify.restores, []);
  assert.equal(JSON.stringify(restored), JSON.stringify(baseline));
});
