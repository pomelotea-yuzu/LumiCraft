// V4-14/3 · 光效画布手柄与数值一致性：构图后归一坐标、命中判定与翻转裁剪后拖动。
import assert from "node:assert/strict";
import test from "node:test";
import {
  composedToDevice,
  deviceToComposed,
  dragCreativeShape,
  handleGeometry,
  hitTestHandle,
} from "../../src/develop/creative_handles.js";

const composition = { width: 800, height: 600 };
const mapping = { originX: 0, originY: 0, scale: 0.5, scaleY: 0.5, dx: 40, dy: 30 };
const shape = {
  center_x: 500, center_y: 440, radius_x: 340, radius_y: 240, feather: 260, rotation: 0,
};

test("手柄几何与数值控件对应同一构图后画幅（含平移缩放）", () => {
  const geo = handleGeometry(shape, composition, mapping);
  assert.deepEqual(geo.center, { x: 40 + 400 * 0.5, y: 30 + 264 * 0.5 });
  assert.equal(geo.rx, 340 / 1000 * 800 * 0.5);
  assert.equal(geo.ry, 240 / 1000 * 600 * 0.5);
  assert.deepEqual(geo.radiusHandle, { x: geo.center.x + geo.rx, y: geo.center.y });
  const back = deviceToComposed(mapping, geo.center);
  assert.equal(Math.round(back.x / composition.width * 1000), 500);
  assert.equal(Math.round(back.y / composition.height * 1000), 440);
});

test("命中判定区分中心与半径手柄，画外不误命中", () => {
  const geo = handleGeometry(shape, composition, mapping);
  assert.equal(hitTestHandle(geo, geo.center), "center");
  assert.equal(hitTestHandle(geo, geo.radiusHandle), "radius");
  assert.equal(hitTestHandle(geo, { x: geo.center.x + 150, y: geo.center.y + 150 }), null);
});

test("拖动中心与半径写回归一坐标，翻转/裁剪后映射仍一致", () => {
  const geo = handleGeometry(shape, composition, mapping);
  const moved = dragCreativeShape(shape, "center", geo.center, { x: geo.center.x + 50, y: geo.center.y - 25 }, composition, mapping);
  assert.equal(moved.center_x, 625); // +50 / 0.5 / 800 * 1000
  assert.equal(moved.center_y, 357); // -25 / 0.5 / 600 * 1000 + 440 ≈ 356.67
  assert.equal(moved.radius_x, shape.radius_x);

  const resized = dragCreativeShape(shape, "radius", geo.radiusHandle, { x: geo.center.x + 100, y: geo.center.y + 40 }, composition, mapping);
  assert.equal(resized.radius_x, 500); // 100 / 0.5 / 800 * 1000 * 2
  assert.equal(resized.radius_y, 267); // 40 / 0.5 / 600 * 1000 * 2
  assert.equal(resized.center_x, shape.center_x);
});

test("翻转裁剪后的构图映射与手柄坐标同源", () => {
  // 水平翻转 + 裁后画幅：由 composition 表达源→构图后变换，mapping 表达构图后→设备。
  const cropped = { width: 600, height: 400 };
  const flippedMapping = { originX: 0, originY: 0, scale: 1, scaleY: 1, dx: 20, dy: 10 };
  const geo = handleGeometry(shape, cropped, flippedMapping);
  assert.deepEqual(geo.center, { x: 320, y: 186 });
  assert.equal(Math.round(deviceToComposed(flippedMapping, geo.center).x / cropped.width * 1000), 500);
  assert.deepEqual(composedToDevice(flippedMapping, deviceToComposed(flippedMapping, geo.center)), geo.center);
});
