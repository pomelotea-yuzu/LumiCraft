import test from "node:test";
import assert from "node:assert/strict";
import {
  defaultCompareSides,
  resolveCompareSides,
  swapCompareSides,
} from "../../src/shared/compare_sides.js";

const variants = [
  { variantId: "cur" },
  { variantId: "warm" },
  { variantId: "bw" },
];

test("默认左侧为当前，唯一候选时预选右侧", () => {
  assert.deepEqual(defaultCompareSides([variants[0], variants[1]], "cur"), {
    left: "cur",
    right: "warm",
  });
});

test("默认左侧为当前，多个候选时取第一个", () => {
  assert.deepEqual(defaultCompareSides(variants, "cur"), {
    left: "cur",
    right: "warm",
  });
});

test("只有一个方案时右侧为 null", () => {
  assert.deepEqual(defaultCompareSides([variants[0]], "cur"), {
    left: "cur",
    right: null,
  });
});

test("两侧相同或缺一侧拒绝", () => {
  assert.equal(resolveCompareSides("cur", "cur"), null);
  assert.equal(resolveCompareSides("cur", ""), null);
  assert.equal(resolveCompareSides("", "warm"), null);
});

test("选出两个不同方案", () => {
  assert.deepEqual(resolveCompareSides("warm", "bw"), { left: "warm", right: "bw" });
});

test("换侧交换左右，非法组合原样返回", () => {
  assert.deepEqual(swapCompareSides({ left: "warm", right: "bw" }), {
    left: "bw",
    right: "warm",
  });
  const invalid = { left: "warm", right: "warm" };
  assert.deepEqual(swapCompareSides(invalid), invalid);
});
