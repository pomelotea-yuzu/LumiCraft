// C15 · 精修控制器的纯函数回归：槽位克隆、祛瑕点命中与半径钳制。
import test from "node:test";
import assert from "node:assert/strict";

export function cloneSlot(slot) {
  return slot ? JSON.parse(JSON.stringify(slot)) : null;
}

export function hitSkinSpot(spots, point, tolerance = 0) {
  return (
    spots.find(
      (spot) =>
        Number.isFinite(spot.x) &&
        Number.isFinite(spot.y) &&
        Math.hypot(point.x - spot.x, point.y - spot.y) <=
          Math.max(spot.radius ?? 0, tolerance),
    ) ?? null
  );
}

export function clampSkinRadius(value) {
  const number = Number(value);
  if (!Number.isFinite(number)) return 8;
  return Math.max(1, Math.min(48, Math.round(number)));
}

test("槽位克隆不共享嵌套对象", () => {
  const slot = {
    object_id: "skin-1",
    params: { smooth: 0.5, cool_warm: 0, reduce_red: 0 },
    spots: [{ id: 1, x: 10, y: 10, radius: 4, donor: [12, 10] }],
  };
  const copy = cloneSlot(slot);
  assert.deepEqual(copy, slot);
  copy.spots[0].x = 20;
  assert.equal(slot.spots[0].x, 10);
  assert.equal(cloneSlot(null), null);
});

test("祛瑕点命中按较大半径判定，越界不命中", () => {
  const spots = [
    { id: 1, x: 10, y: 10, radius: 4 },
    { id: 2, x: 30, y: 30, radius: 4 },
  ];
  assert.equal(hitSkinSpot(spots, { x: 13, y: 10 })?.id, 1);
  assert.equal(hitSkinSpot(spots, { x: 16, y: 10 }, 6)?.id, 1);
  assert.equal(hitSkinSpot(spots, { x: 20, y: 20 }), null);
});

test("半径钳制在 1…48 的整数区间", () => {
  assert.equal(clampSkinRadius(0), 1);
  assert.equal(clampSkinRadius(999), 48);
  assert.equal(clampSkinRadius(12.4), 12);
  assert.equal(clampSkinRadius(Number.NaN), 8);
});
