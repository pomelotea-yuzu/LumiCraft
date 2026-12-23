import test from "node:test";
import assert from "node:assert/strict";
import {
  compareReady,
  compareStatusText,
  createPhotoCompareState,
  pickForCompare,
  sideOf,
} from "../../src/culling/photo_compare.js";

test("C22-04 双图选取按序填左右，两张不同才就绪", () => {
  let s = createPhotoCompareState();
  assert.equal(compareReady(s), false);
  s = pickForCompare({ ...s, active: true }, "A");
  assert.equal(s.left, "A");
  assert.equal(compareReady(s), false);
  s = pickForCompare(s, "A");
  assert.deepEqual([s.left, s.right], [null, null], "再点已选取消");
  s = pickForCompare(s, "A");
  s = pickForCompare(s, "B");
  assert.equal(compareReady(s), true);
  assert.equal(sideOf(s, "A"), "L");
  assert.equal(sideOf(s, "B"), "R");
});

test("C22-04 满选后改选替换右、可取消单层退出", () => {
  let s = { active: true, left: "A", right: "B" };
  s = pickForCompare(s, "C");
  assert.deepEqual([s.left, s.right], ["A", "C"], "点第三张替换右");
  s = pickForCompare(s, "C");
  assert.equal(s.right, null);
  assert.equal(compareReady(s), false);
});

test("C22-04 文案不借用星标/勾选，反映真实左右", () => {
  const s = { active: true, left: "p1", right: "p2" };
  assert.equal(compareStatusText(s, (id) => `名-${id}`), "左：名-p1 · 右：名-p2");
});
