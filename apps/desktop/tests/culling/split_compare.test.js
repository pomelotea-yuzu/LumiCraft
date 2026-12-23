import test from "node:test";
import assert from "node:assert/strict";
import {
  MIN_FRACTION,
  createSplitCompareState,
  clampFraction,
  fractionFromPointer,
  setTemporary,
  splitRegions,
  canUseBefore,
} from "../../src/culling/split_compare.js";

test("split compare: 初始状态居中、原图基准、非临时", () => {
  const s = createSplitCompareState();
  assert.equal(s.base, "original");
  assert.equal(s.fraction, 0.5);
  assert.equal(s.temporary, false);
});

test("split compare: 分界线夹取到两侧最小可见", () => {
  assert.equal(clampFraction(-1), MIN_FRACTION);
  assert.equal(clampFraction(2), 1 - MIN_FRACTION);
  assert.equal(clampFraction(NaN, 0.3), 0.3);
  assert.equal(clampFraction(undefined, 0.7), 0.7);
  assert.equal(clampFraction(0.42), 0.42);
});

test("split compare: 指针换算比例并夹取，非法宽度保持不变", () => {
  const s = createSplitCompareState();
  assert.equal(fractionFromPointer(s, 75, 50, 100), 0.25);
  assert.equal(fractionFromPointer(s, 25, 50, 100), MIN_FRACTION);
  assert.equal(fractionFromPointer(s, 999, 50, 0), s.fraction);
});

test("split compare: 临时查看只改显示，松开恢复分界线", () => {
  let s = { ...createSplitCompareState(), active: true, fraction: 0.3 };
  s = setTemporary(s, "base");
  assert.equal(s.temporary, true);
  assert.deepEqual(splitRegions(s), { base: [0, 1], current: [1, 1] });
  s = setTemporary(s, "current");
  assert.deepEqual(splitRegions(s), { base: [0, 0], current: [0, 1] });
  s = setTemporary(s, null);
  assert.equal(s.temporary, false);
  assert.deepEqual(splitRegions(s), { base: [0, 0.3], current: [0.3, 1] });
  assert.equal(s.fraction, 0.3); // 临时查看没有改动分界位置
});

test("split compare: 未激活时临时查看无效", () => {
  const s = createSplitCompareState();
  assert.equal(setTemporary(s, "base").temporary, false);
});

test("split compare: 无上一步时不可用修改前基准", () => {
  assert.equal(canUseBefore({ undo: [] }), false);
  assert.equal(canUseBefore(null), false);
  assert.equal(canUseBefore({ undo: [{ stepId: "s1" }] }), true);
});
