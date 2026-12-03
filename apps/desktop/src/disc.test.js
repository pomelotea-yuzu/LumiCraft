// C05 圆盘映射：三盘共用死区／相对位移／量化／限幅／标记投影。
import assert from "node:assert/strict";
import { test } from "node:test";
import { DEAD_ZONE_PX, axisTarget, discGesture, markerPosition, normalized, quantize } from "./disc.js";

const EV = { min: -5, max: 5, step: 0.05 };
const OFFSET = { min: -1, max: 1, step: 0.01 };
const R = 44;

const discs = [
  { id: "tone", x: OFFSET, y: EV },
  { id: "contrast", x: OFFSET, y: OFFSET },
  { id: "saturation", x: OFFSET, y: OFFSET },
];

function gesture(disc, startValues, dx, dy) {
  return discGesture({
    startValues,
    start: { x: 0, y: 0 },
    // dy 按"向上为正"传入，屏幕坐标取反
    current: { x: dx, y: -dy },
    radius: R,
    xSpec: disc.x,
    ySpec: disc.y,
  });
}

test("逐盘端点：大幅拖动只夹限，不溢出", () => {
  for (const disc of discs) {
    const right = gesture(disc, { x: 0, y: 0 }, R * 4, R * 4);
    assert.equal(right.x, disc.x.max);
    assert.equal(right.y, disc.y.max);
    const left = gesture(disc, { x: 0, y: 0 }, -R * 4, -R * 4);
    assert.equal(left.x, disc.x.min);
    assert.equal(left.y, disc.y.min);
  }
});

test("纯轴拖动：另一轴保持精确起值（含非格点起值）", () => {
  const start = { x: 0.1234, y: -0.5678 };
  for (const disc of discs) {
    const horizontal = gesture(disc, start, 20, 0);
    assert.notEqual(horizontal.x, start.x);
    assert.equal(horizontal.y, start.y, "横拖不得改纵轴");
    const vertical = gesture(disc, start, 0, 20);
    assert.notEqual(vertical.y, start.y);
    assert.equal(vertical.x, start.x, "纵拖不得改横轴");
  }
});

test("四个斜向：两轴同向变化且符号正确", () => {
  for (const disc of discs) {
    for (const [signX, signY] of [[1, 1], [1, -1], [-1, 1], [-1, -1]]) {
      const out = gesture(disc, { x: 0, y: 0 }, 20 * signX, 20 * signY);
      assert.equal(Math.sign(out.x), signX, `${disc.id} x`);
      assert.equal(Math.sign(out.y), signY, `${disc.id} y`);
    }
  }
});

test("饱和：对角线超出半径时两轴各自夹到端点，不互相转移", () => {
  for (const disc of discs) {
    const out = gesture(disc, { x: 0, y: 0 }, R * 3, R * 3);
    assert.equal(out.x, disc.x.max);
    assert.equal(out.y, disc.y.max);
    const marker = markerPosition(disc.x.max, disc.x, disc.y.max, disc.y);
    assert.ok(Math.hypot(marker.x, marker.y) <= 1 + 1e-9, "标记必须压在圆内");
  }
});

test("死区：未跨过死区沿用起值；动过再回死区写回精确起值", () => {
  const start = { x: 0.007, y: -0.013 };
  for (const disc of discs) {
    const inside = gesture(disc, start, DEAD_ZONE_PX, -DEAD_ZONE_PX);
    assert.deepEqual(inside, start, "死区内不得改值，也不得吸到格点");
    const moved = gesture(disc, start, 20, 0);
    assert.notEqual(moved.x, start.x);
    const back = gesture(disc, start, DEAD_ZONE_PX, 0);
    assert.equal(back.x, start.x, "回死区必须写回精确起值");
    assert.equal(back.y, start.y);
  }
});

test("两轴回起点恢复原两值；量化按步长、平局远离零", () => {
  const start = { x: 0.3333, y: -0.7777 };
  for (const disc of discs) {
    assert.deepEqual(gesture(disc, start, 0, 0), start, "回到起点必须复原");
    const out = gesture(disc, start, 20, 20);
    assert.equal(quantize(out.x, disc.x.step), out.x, "x 必须落在步长格点");
    assert.equal(quantize(out.y, disc.y.step), out.y, "y 必须落在步长格点");
  }
  assert.equal(quantize(0.005, 0.01), 0.01, "平局远离零");
  assert.equal(quantize(-0.005, 0.01), -0.01);
  assert.equal(quantize(0.05, 0.05), 0.05);
});

test("标记投影与归一化按各自规格，滑块不改伴随项", () => {
  assert.equal(normalized(5, EV), 1);
  assert.equal(normalized(-5, EV), -1);
  assert.equal(normalized(0.5, OFFSET), 0.5);
  const marker = markerPosition(5, EV, 1, OFFSET);
  assert.ok(Math.abs(Math.hypot(marker.x, marker.y) - 1) < 1e-9);
  // 圆盘只返回两轴目标，不夹带其它参数
  const out = gesture(discs[0], { x: 0, y: 0 }, 12, 8);
  assert.deepEqual(Object.keys(out).sort(), ["x", "y"]);
  const target = axisTarget(0, 12, R, EV);
  assert.equal(quantize(target, EV.step), target);
});
