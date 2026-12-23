// C19/T10 · 层变换 O 投影与修边工具帧守卫的确定性测试。
import test from "node:test";
import assert from "node:assert/strict";
import {
  oPointToCenter,
  centerToOPoint,
  scaleFromAnchor,
  createLayerGesture,
  acceptsEdgeStroke,
  isCompositeFrame,
  strokeFrameFromPaint,
} from "../../src/develop/layer_transform.js";

test("O point to center permille and back", () => {
  const c = oPointToCenter({ x: 250, y: 750 }, 1000, 1000);
  assert.deepEqual(c, { center_x_permille: 250, center_y_permille: 750 });
  const o = centerToOPoint(c, 1000, 1000);
  assert.deepEqual(o, { x: 250, y: 750 });
  assert.equal(oPointToCenter({ x: 1, y: 1 }, 0, 0), null);
});

test("scale from anchor clamps and is uniform", () => {
  const center = { x: 500, y: 500 };
  const anchor = { x: 600, y: 500 };
  assert.equal(scaleFromAnchor(anchor, { x: 700, y: 500 }, center, 100), 200);
  assert.equal(scaleFromAnchor(anchor, { x: 500, y: 500 }, center, 100), 1, "缩到中心钳到下限");
  assert.equal(scaleFromAnchor(anchor, { x: 5100, y: 500 }, center, 100), 800, "放大钳到上限");
  assert.equal(scaleFromAnchor(center, { x: 700, y: 500 }, center, 80), 80, "锚点在中心不缩放");
});

test("gesture keeps base and commits one candidate", () => {
  const g = createLayerGesture({
    width: 1000,
    height: 500,
    base: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100 },
  });
  const moved = g.move({ x: 300, y: 250 });
  assert.deepEqual(moved, { center_x_permille: 300, center_y_permille: 500, scale_percent: 100 });
  const scaled = g.scale({ x: 600, y: 250 }, { x: 550, y: 250 });
  assert.equal(scaled.center_x_permille, 500, "缩放不改起点中心");
  assert.equal(scaled.scale_percent, 200, "锚点 50→指针 100，等比放大一倍");
});

test("edge stroke only accepted on drawn same-revision C18 tool frame", () => {
  const id = { activation: 7, revision: 12 };
  const tool = { kind: "c18-tool", activation: 7, revision: 12, drawn: true, hasLayerTransform: false };
  assert.equal(acceptsEdgeStroke(tool, id), true);
  assert.equal(acceptsEdgeStroke({ ...tool, drawn: false }, id), false, "未绘制不接笔迹");
  assert.equal(acceptsEdgeStroke({ ...tool, revision: 11 }, id), false, "旧修订不接");
  assert.equal(acceptsEdgeStroke({ ...tool, activation: 8 }, id), false, "旧代次不接");
  assert.equal(acceptsEdgeStroke({ ...tool, hasLayerTransform: true }, id), false, "叠了层变换不接");
  const composite = { kind: "composite", activation: 7, revision: 12, drawn: true };
  assert.equal(acceptsEdgeStroke(composite, id), false, "合成帧不接源落点");
  assert.equal(isCompositeFrame(composite), true);
  assert.equal(isCompositeFrame(tool), false);
});

test("FIX08/R03 paintedEdit frame identity is enforced at stroke time", () => {
  const identity = { activation: 7, revision: 12 };
  const toolPaint = {
    frameKind: "c18-tool", frameActivation: 7, frameRevision: 12,
    drawn: true, hasLayerTransform: false,
  };
  assert.equal(acceptsEdgeStroke(strokeFrameFromPaint(toolPaint), identity), true,
    "同修订未叠变换的工具帧可接笔");
  const compositePaint = { ...toolPaint, frameKind: "composite", hasLayerTransform: true };
  assert.equal(acceptsEdgeStroke(strokeFrameFromPaint(compositePaint), identity), false,
    "合成帧即使同修订也不接源落点");
  assert.equal(acceptsEdgeStroke(strokeFrameFromPaint({ ...toolPaint, frameRevision: 11 }), identity), false,
    "旧修订工具帧不接");
  assert.equal(acceptsEdgeStroke(strokeFrameFromPaint({ ...toolPaint, drawn: false }), identity), false,
    "未绘制帧不接");
  assert.equal(strokeFrameFromPaint(null), null);
});
