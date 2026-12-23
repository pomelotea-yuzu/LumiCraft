// V3-22 · 图层树放置数学测试：值域、投影往返、缩放旋转、命中、
// 多选对齐分布、普通修图落点守卫。

import test from "node:test";
import assert from "node:assert/strict";
import {
  defaultTransform, clampTransform, centerToO, oToCenter, scaleFromAnchor,
  angleFromPointer, placedBounds, hitBounds, align, distribute, acceptsEditStroke,
} from "./layer_tree_transform.js";

test("值域夹紧", () => {
  const t = clampTransform({ center_x_permille: 9999, center_y_permille: -9999, scale_percent: 0, angle_millideg: 999999 });
  assert.equal(t.center_x_permille, 3000);
  assert.equal(t.center_y_permille, -2000);
  assert.equal(t.scale_percent, 1);
  assert.equal(t.angle_millideg, 360000);
  assert.equal(t.mask_linked, true);
});

test("中心投影往返", () => {
  const t = { center_x_permille: 250, center_y_permille: 750 };
  const o = centerToO(t, 800, 600);
  assert.deepEqual(o, { x: 200, y: 450 });
  assert.deepEqual(oToCenter(o, 800, 600), { center_x_permille: 250, center_y_permille: 750 });
});

test("缩放按锚点距离比", () => {
  const center = { x: 400, y: 300 };
  const anchor = { x: 500, y: 300 };
  const pointer = { x: 600, y: 300 };
  assert.equal(scaleFromAnchor(anchor, pointer, center, 100), 200);
});

test("旋转从指针角度取毫度", () => {
  const center = { x: 0, y: 0 };
  assert.equal(angleFromPointer({ x: 1, y: 0 }, center, 0), 0);
  assert.equal(angleFromPointer({ x: 0, y: 1 }, center, 0), 90000);
});

test("外接框与命中", () => {
  const t = defaultTransform();
  const bounds = placedBounds(t, 100, 100);
  assert.equal(bounds.x, 0);
  assert.equal(bounds.y, 0);
  assert.equal(hitBounds({ x: 50, y: 50 }, bounds), true);
  assert.equal(hitBounds({ x: 150, y: 50 }, bounds), false);
  // 旋转 90° 方形外接框不变。
  const rot = placedBounds({ ...t, angle_millideg: 90000 }, 100, 100);
  assert.ok(Math.abs(rot.width - 100) < 1e-6);
});

test("多选对齐：顶部齐平", () => {
  const items = [
    { id: 2, transform: { ...defaultTransform(), center_x_permille: 200, center_y_permille: 300 } },
    { id: 3, transform: { ...defaultTransform(), center_x_permille: 600, center_y_permille: 700 } },
  ];
  const out = align(items, "top", 1000, 1000);
  assert.equal(out.length, 2);
  assert.equal(out[0].center_y_permille, out[1].center_y_permille, "顶部齐平");
});

test("分布：首尾固定、中间等距", () => {
  const items = [200, 400, 900].map((x, i) => ({
    id: i + 2,
    transform: { ...defaultTransform(), center_x_permille: x },
  }));
  const out = distribute(items, "h", 1000, 1000);
  assert.equal(out[0].skip, true);
  assert.equal(out[2].skip, true);
  assert.equal(out[1].center_x_permille, 550, "中间中心等距");
});

test("普通修图落点守卫：同帧才接笔", () => {
  const identity = { activation: 7, revision: 3 };
  assert.equal(acceptsEditStroke({ kind: "primary-tool", drawn: true, activation: 7, revision: 3 }, identity), true);
  assert.equal(acceptsEditStroke({ kind: "composite", drawn: true, activation: 7, revision: 3 }, identity), false);
  assert.equal(acceptsEditStroke({ kind: "primary-tool", drawn: true, activation: 7, revision: 2 }, identity), false);
});
