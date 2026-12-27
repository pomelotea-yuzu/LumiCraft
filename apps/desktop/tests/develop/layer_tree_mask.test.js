// V3-22 · 图层蒙版引用操作测试。
import test from "node:test";
import assert from "node:assert/strict";
import {
  emptyMask, maskFromObject, maskWhite, maskBlack, duplicateMask, setEdge,
  setMaskLinked, maskIsEffective,
} from "../../src/develop/layer_tree_mask.js";

test("空蒙版与固定对象蒙版", () => {
  assert.equal(maskIsEffective(emptyMask()), false);
  assert.equal(maskIsEffective(maskWhite()), true);
  assert.equal(maskIsEffective(maskBlack()), true);
  const m = maskFromObject("o1", "c1");
  assert.equal(m.object_id, "o1");
  assert.equal(m.detached_transform, null);
});

test("复制蒙版保留范围与对象引用，独立副本", () => {
  const m = { ...maskFromObject("o1", "c1"), inset: 3, feather: 2, defringe: true };
  const copy = duplicateMask(m);
  assert.deepEqual(copy, m);
  copy.inset = 9;
  assert.equal(m.inset, 3, "副本独立");
});

test("边缘值域夹紧", () => {
  const m = setEdge(emptyMask(), { inset: 9999, smooth: -5, feather: 100 });
  assert.equal(m.inset, 512);
  assert.equal(m.smooth, 0);
  assert.equal(m.feather, 100);
});

test("解链记录独立基准，重新链接不跳位", () => {
  const node = {
    transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100, mask_linked: true },
    mask: maskFromObject("o1", "c1"),
  };
  const unlinked = setMaskLinked(node, false);
  assert.equal(unlinked.transform.mask_linked, false);
  assert.equal(unlinked.mask.detached_transform.center_x_permille, 500);
  const relinked = setMaskLinked(unlinked, true);
  assert.equal(relinked.transform.mask_linked, true);
  assert.equal(relinked.mask.detached_transform, null, "重新链接清独立变换，画面不跳");
  assert.equal(relinked.transform.center_x_permille, 500, "内容变换不动");
});

test("V4-18/8 独立移动后重链接保存相对残差，不跳位且此后随内容移动", () => {
  const content = { center_x_permille: 500, center_y_permille: 500, scale_percent: 100, angle_millideg: 0, flip_h: false, flip_v: false, mask_linked: true };
  const base = { transform: content, mask: maskFromObject("o1", "c1") };
  const unlinked = setMaskLinked(base, false);
  const moved = {
    ...unlinked,
    mask: { ...unlinked.mask, detached_transform: { ...unlinked.mask.detached_transform, center_x_permille: 620, scale_percent: 120 } },
  };
  const relinked = setMaskLinked(moved, true);
  assert.equal(relinked.transform.center_x_permille, 500, "内容未移动");
  assert.equal(relinked.mask.detached_transform, null);
  assert.equal(relinked.mask.relative_transform.center_x_permille, 620, "相对位置保留");
  assert.equal(relinked.mask.relative_transform.scale_percent, 120, "相对缩放保留");
  const copy = duplicateMask(relinked.mask);
  assert.deepEqual(copy.relative_transform, relinked.mask.relative_transform, "复制蒙版保留相对残差");
});
