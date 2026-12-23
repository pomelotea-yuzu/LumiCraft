// C08 修补工具的纯函数回归：ID 分配、像素中心口径、半径钳制、命中与补丁形状。
import test from "node:test";
import assert from "node:assert/strict";

import {
  DEFAULT_REPAIR_RADIUS,
  MAX_REPAIR_RADIUS,
  MAX_REPAIR_SPOTS,
  MIN_REPAIR_RADIUS,
  allocateSpotId,
  clampRadius,
  hitSpot,
  insideFootprint,
  insideSourcePixel,
  repairSpots,
  spotCenter,
  spotLabel,
  spotPatch,
  spotRadius,
  spotRemovePatch,
} from "../../src/develop/repair_tool.js";

test("修补点 ID 只增不减：撤销后不复用", () => {
  assert.equal(allocateSpotId([], 1), 1);
  assert.equal(allocateSpotId([{ id: 3 }, { id: 7 }], 2), 8);
  // 计数落后于表里的最大 ID 时以表为准
  assert.equal(allocateSpotId([{ id: 9 }], 1), 10);
});

test("连续源坐标落到像素中心口径", () => {
  assert.deepEqual(spotCenter({ x: 10.2, y: 20.9 }), { x: 10.5, y: 20.5 });
  assert.deepEqual(spotCenter({ x: 0, y: 0 }), { x: 0.5, y: 0.5 });
  // 负坐标不越界到上一张图
  assert.deepEqual(spotCenter({ x: -0.2, y: -0.2 }), { x: -0.5, y: -0.5 });
});

test("半径钳在 3…64 的整数区间", () => {
  assert.equal(clampRadius(1), MIN_REPAIR_RADIUS);
  assert.equal(clampRadius(999), MAX_REPAIR_RADIUS);
  assert.equal(clampRadius(12.4), 12);
  assert.equal(clampRadius(Number.NaN), DEFAULT_REPAIR_RADIUS);
  assert.equal(spotRadius({ radius: 200 }), MAX_REPAIR_RADIUS);
});

test("落点必须落在源图内的像素上", () => {
  const source = { width: 64, height: 48 };
  assert.ok(insideSourcePixel({ x: 0, y: 0 }, source));
  assert.ok(insideSourcePixel({ x: 63.9, y: 47.9 }, source));
  assert.ok(!insideSourcePixel({ x: 64, y: 10 }, source));
  assert.ok(!insideSourcePixel({ x: 10, y: 48 }, source));
  assert.ok(!insideSourcePixel({ x: -0.5, y: 10 }, source));
});

test("命中检测：足迹内优先，容差外不命中", () => {
  const spots = [
    { id: 1, center: { x: 10.5, y: 10.5 }, radius: 4 },
    { id: 2, center: { x: 30.5, y: 30.5 }, radius: 4 },
  ];
  assert.equal(hitSpot(spots, { x: 11, y: 11 })?.id, 1);
  assert.equal(hitSpot(spots, { x: 30, y: 30 })?.id, 2);
  assert.equal(hitSpot(spots, { x: 20, y: 20 }), null);
  // 容差内（屏幕点击余量折算成源像素）也算命中
  assert.equal(hitSpot(spots, { x: 15, y: 10.5 }, 6)?.id, 1);
  assert.ok(insideFootprint(spots[0], { x: 13, y: 13 }));
  assert.ok(!insideFootprint(spots[0], { x: 16, y: 16 }));
});

test("文档里的修补点表两种字段名都认", () => {
  assert.deepEqual(repairSpots({ repair_spots: [{ id: 1 }] }), [{ id: 1 }]);
  assert.deepEqual(repairSpots({ repairSpots: [{ id: 2 }] }), [{ id: 2 }]);
  assert.deepEqual(repairSpots({}), []);
  assert.deepEqual(repairSpots(null), []);
});

test("列表读数与补丁形状", () => {
  assert.equal(spotLabel({ id: 3, radius: 12 }, 0), "#3 修补 · 半径 12");
  assert.deepEqual(
    spotPatch({ id: 5, center: { x: 1.5, y: 2.5 }, radius: 8 }),
    { kind: "repairSpot", id: 5, center: { x: 1.5, y: 2.5 }, radius: 8 },
  );
  assert.deepEqual(spotRemovePatch(5), { kind: "repairRemove", id: 5 });
  assert.equal(MAX_REPAIR_SPOTS, 32);
});
