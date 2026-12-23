// V3-20 · 光效画布手柄纯函数回归。
import assert from "node:assert/strict";
import test from "node:test";
import { defaultShape, dragCenter, dragRadius, normalizeShape, toCanvas, toNormalized } from "../../src/shared/effect_handles.js";

const rect = { left: 0, top: 0, width: 200, height: 100 };

test("归一坐标与画布坐标互转，夹在画幅内", () => {
  assert.deepEqual(toNormalized({ clientX: 100, clientY: 50 }, rect), { center_x: 500, center_y: 500 });
  assert.deepEqual(toNormalized({ clientX: 300, clientY: 50 }, rect), { center_x: 1000, center_y: 500 });
  assert.equal(toNormalized({ clientX: 0, clientY: 0 }, null), null);
  const canvas = toCanvas(defaultShape(), rect);
  assert.equal(canvas.x, 100);
  assert.equal(canvas.y, 50);
  assert.equal(canvas.radiusX, 80);
});

test("拖动中心夹在画幅内，半径最小 10", () => {
  const moved = dragCenter(defaultShape(), 300, 300);
  assert.equal(moved.center_x, 800);
  assert.equal(moved.center_y, 800);
  assert.equal(dragCenter(defaultShape(), -9999, -9999).center_x, 0);
  const r = dragRadius(defaultShape(), { clientX: 100, clientY: 50 }, rect);
  assert.equal(r.radius_x, 10, "指针在中心时半径取最小");
  const r2 = dragRadius(defaultShape(), { clientX: 180, clientY: 90 }, rect);
  assert.ok(r2.radius_x > 10 && r2.radius_y > 10);
});

test("坏形状归一为默认且不越界", () => {
  const s = normalizeShape({ center_x: 5000, center_y: -100, rotation: 999 });
  assert.equal(s.center_x, 1000);
  assert.equal(s.center_y, 0);
  assert.equal(s.rotation, 360);
  assert.deepEqual(normalizeShape(null), defaultShape());
});
