// V3-20 · 渐变色标编辑器纯函数回归。
import assert from "node:assert/strict";
import test from "node:test";
import {
  addStop,
  duotoneEnds,
  moveStop,
  normalizeStops,
  removeStop,
  setStopColor,
} from "../../src/shared/gradient_stops.js";

const base = [
  { position: 0, color: [0, 0, 0] },
  { position: 500, color: [128, 64, 32] },
  { position: 1000, color: [255, 255, 255] },
];

test("端点固定、内部严格递增且容量受限", () => {
  const out = normalizeStops(base);
  assert.equal(out[0].position, 0);
  assert.equal(out.at(-1).position, 1000);
  const moved = moveStop(base, 1, 9999);
  assert.equal(moved[1].position, 999, "不能越过末端");
  assert.equal(moveStop(base, 0, 300)[0].position, 0, "首端不可动");
});

test("增删色标保留中点和端点", () => {
  const added = addStop(base, 0);
  assert.equal(added.length, 4);
  assert.equal(added[1].position, 250);
  assert.deepEqual(added[1].color, [64, 32, 16]);
  assert.equal(removeStop(added, 1).length, 3);
  assert.equal(removeStop(base, 0).length, 3, "端点不可删");
  const full = Array.from({ length: 16 }, (_, i) => ({
    position: i * 66,
    color: [0, 0, 0],
  }));
  assert.equal(addStop(full, 0).length, 16, "满容量不再增加");
});

test("赋色与双色调端点夹紧到 0..255", () => {
  const colored = setStopColor(base, 1, [999, -5, 128]);
  assert.deepEqual(colored[1].color, [255, 0, 128]);
  const duo = duotoneEnds([10, 20, 30], [999, 200, 150], 400, 600);
  assert.deepEqual(duo.shadow, [10, 20, 30]);
  assert.deepEqual(duo.highlight, [255, 200, 150]);
  assert.equal(duo.balance, 400);
  assert.equal(duo.transition, 600);
});
