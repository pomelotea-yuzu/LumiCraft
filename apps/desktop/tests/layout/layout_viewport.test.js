import test from "node:test";
import assert from "node:assert/strict";
import {
  clampCenter,
  createViewport,
  designToViewport,
  fitViewport,
  framingCenterDelta,
  panBy,
  viewportToDesign,
  zoomAt,
  zoomPercent,
  ZOOM_MAX,
  ZOOM_MIN,
} from "../../src/layout/layout_viewport.js";

test("适窗：按中央可见区计算倍率并居中", () => {
  const vp = fitViewport(createViewport(), 1600, 1200, 800, 600);
  // 可见区 800×600 留 16px 边距：倍率 = min(768/1600, 568/1200) = 568/1200。
  assert.equal(vp.zoom, 568 / 1200);
  assert.ok(Math.abs(vp.panX - (800 - 1600 * vp.zoom) / 2) < 1e-9, "水平居中");
  assert.ok(Math.abs(vp.panY - (600 - 1200 * vp.zoom) / 2) < 1e-9, "垂直居中");
  // 画布大于视口：倍率不超过上限；画布小于视口：不放大超过 8×。
  const small = fitViewport(createViewport(), 100, 80, 800, 600);
  assert.ok(small.zoom <= ZOOM_MAX);
});

test("连续缩放：锚点下的设计像素不动，倍率钳制", () => {
  let vp = { zoom: 1, panX: 0, panY: 0 };
  // 锚点 (400,300) 放大 2×：该点的画布坐标保持原位。
  const before = viewportToDesign(vp, 400, 300);
  vp = zoomAt(vp, 2, 400, 300);
  const after = viewportToDesign(vp, 400, 300);
  assert.ok(Math.abs(before.x - after.x) < 1e-9, "锚点 X 设计坐标不变");
  assert.ok(Math.abs(before.y - after.y) < 1e-9, "锚点 Y 设计坐标不变");
  assert.equal(vp.zoom, 2);
  // 超上限钳制。
  vp = zoomAt(vp, 100, 400, 300);
  assert.equal(vp.zoom, ZOOM_MAX);
  vp = zoomAt(vp, 1e-9, 400, 300);
  assert.equal(vp.zoom, ZOOM_MIN);
});

test("平移改变观察位置但不改倍率；显示倍率取整", () => {
  const vp = panBy({ zoom: 1.5, panX: 10, panY: 20 }, 30, -5);
  assert.equal(vp.zoom, 1.5);
  assert.equal(vp.panX, 40);
  assert.equal(vp.panY, 15);
  assert.equal(zoomPercent({ zoom: 1.2345, panX: 0, panY: 0 }), 123);
});

test("设计像素与视口坐标互逆；旋转/放大视口下命中一致", () => {
  const vp = { zoom: 0.6, panX: 120, panY: -40 };
  const view = designToViewport(vp, 500, 700);
  assert.equal(view.x, 500 * 0.6 + 120);
  assert.equal(view.y, 700 * 0.6 - 40);
  const design = viewportToDesign(vp, view.x, view.y);
  assert.equal(design.x, 500);
  assert.equal(design.y, 700);
  // 放大视口：命中同一视图点对应更小的设计矩形（边界随倍率缩放）。
  const zoomedIn = { ...vp, zoom: 2.4 };
  const d1 = viewportToDesign(vp, 300, 300);
  const d2 = viewportToDesign(zoomedIn, 300, 300);
  assert.ok(d1.x > d2.x, "放大后同一视口点映射更小的设计坐标");
});

test("框内取景：视口位移换算为归一化中心增量并钳制到零至一千", () => {
  // 向右拖 50 设计像素、内宽 500 → 中心左移 100‰。
  assert.deepEqual(framingCenterDelta(50, 0, 500, 400), { dxPermille: -100, dyPermille: 0 });
  assert.deepEqual(framingCenterDelta(0, -40, 500, 400), { dxPermille: 0, dyPermille: 100 });
  // 内区为零不产生增量。
  assert.deepEqual(framingCenterDelta(10, 10, 0, 0), { dxPermille: 0, dyPermille: 0 });
  // 中心零值合法：负方向钳制到 0，正向钳制到 1000。
  assert.equal(clampCenter(-20), 0);
  assert.equal(clampCenter(1020), 1000);
  assert.equal(clampCenter(0), 0);
});
