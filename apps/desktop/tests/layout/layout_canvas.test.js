import test from "node:test";
import assert from "node:assert/strict";
import {
  alignFrames,
  applySnap,
  designToViewport,
  distributeFrames,
  frameRect,
  hitTestFrame,
  innerPhotoRect,
  rectCenterX,
  rectRight,
  snapGuides,
  viewportToDesign,
} from "../../src/layout/layout_canvas.js";

function node(id, x, y, width = 100, height = 80) {
  return {
    nodeId: id,
    kind: { frame: { border: { outerPadPermille: 0, innerPadPermille: 0 } } },
    transform: { x, y, width, height, angleMillideg: 0, flipH: false, flipV: false },
  };
}

test("frameRect 读取变换", () => {
  const r = frameRect(node(1, 10, 20, 100, 50));
  assert.deepEqual(r, { x: 10, y: 20, width: 100, height: 50 });
  assert.equal(rectRight(r), 110);
  assert.equal(rectCenterX(r), 60);
});

test("snapGuides 给出画布中线与附近其它框边", () => {
  const current = node(1, 496, 396, 100, 80);
  const others = [node(2, 600, 396, 100, 80)];
  const guides = snapGuides(current, others, { width: 1000, height: 800 });
  assert.ok(guides.vertical.includes(500), "画布中线 500 命中当前框中线附近");
  assert.ok(guides.vertical.includes(600), "其它框左边 600 命中当前框右边附近");
  assert.ok(guides.horizontal.includes(400), "画布水平中线 400 命中当前框顶边附近");
});

test("snapGuides 远处框不污染提示", () => {
  const current = node(1, 100, 100, 50, 50);
  const guides = snapGuides(current, [node(2, 900, 700, 50, 50)], { width: 1000, height: 800 });
  assert.equal(guides.vertical.length, 0);
  assert.equal(guides.horizontal.length, 0);
});

test("applySnap 吸附到最近线", () => {
  const rect = { x: 496, y: 100, width: 100, height: 80 };
  const guides = { vertical: [500], horizontal: [400] };
  const snapped = applySnap(rect, guides, true);
  assert.equal(snapped.rect.x, 500);
  assert.equal(snapped.rect.width, 100, "只移动不改尺寸");
  assert.equal(snapped.guide.vertical, 500);
});

test("applySnap 关闭吸附原样返回", () => {
  const rect = { x: 496, y: 100, width: 100, height: 80 };
  const snapped = applySnap(rect, { vertical: [500], horizontal: [] }, false);
  assert.equal(snapped.rect.x, 496);
  assert.equal(snapped.guide, null);
});

test("alignFrames 六种模式", () => {
  const nodes = [node(1, 50, 50, 100, 80), node(2, 200, 200, 60, 40)];
  assert.deepEqual(alignFrames(nodes, "left")[2], { x: 50, y: 200 });
  assert.deepEqual(alignFrames(nodes, "right")[2], { x: 90, y: 200 });
  assert.deepEqual(alignFrames(nodes, "centerX")[2], { x: 70, y: 200 });
  assert.deepEqual(alignFrames(nodes, "top")[2], { x: 200, y: 50 });
  assert.deepEqual(alignFrames(nodes, "bottom")[2], { x: 200, y: 90 });
  assert.deepEqual(alignFrames(nodes, "centerY")[2], { x: 200, y: 70 });
});

test("distributeFrames 水平等间距", () => {
  const nodes = [node(1, 0, 0, 20, 20), node(2, 100, 0, 20, 20), node(3, 200, 0, 20, 20)];
  const patches = distributeFrames(nodes, "horizontal");
  assert.equal(patches[2].x, 100, "中间框保持等距");
  assert.equal(patches[1].x, 0);
  assert.equal(patches[3].x, 200);
});

test("distributeFrames 少数框无操作", () => {
  assert.deepEqual(distributeFrames([node(1, 0, 0), node(2, 10, 10)], "horizontal"), {});
});

test("hitTestFrame 返回顶层框", () => {
  const nodes = [node(1, 0, 0, 100, 100), node(2, 50, 50, 100, 100)];
  assert.equal(hitTestFrame(nodes, { x: 60, y: 60 }).nodeId, 2, "后者在上");
  assert.equal(hitTestFrame(nodes, { x: 10, y: 10 }).nodeId, 1);
  assert.equal(hitTestFrame(nodes, { x: 500, y: 500 }), null);
});

test("innerPhotoRect 内留白缩进", () => {
  const n = node(1, 0, 0, 100, 100);
  n.kind.frame.border.outerPadPermille = 100;
  n.kind.frame.border.innerPadPermille = 50;
  const r = innerPhotoRect(n);
  assert.equal(r.x, 15);
  assert.equal(r.width, 70);
});

test("设计坐标与视口坐标互逆", () => {
  const pan = { x: 30, y: -20 };
  const v = designToViewport({ x: 100, y: 200 }, 2, pan);
  assert.deepEqual(v, { x: 230, y: 380 });
  assert.deepEqual(viewportToDesign(v, 2, pan), { x: 100, y: 200 });
});
