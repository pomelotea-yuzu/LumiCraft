import test from "node:test";
import assert from "node:assert/strict";
import {
  compareOptions, maskIndexById, compareRequest, createCompareGuard, canCompare,
} from "../../src/develop/mask_compare_view.js";

test("V3-14/3.3 对照选项只取有稳定 ID 的蒙版", () => {
  const options = compareOptions([
    { id: 1, name: "A" }, { id: 0, name: "B" }, { id: null, name: "C" }, { name: "D" },
  ]);
  assert.deepEqual(options.map((m) => m.id), [1, 0]);
  assert.equal(options[0].name, "A");
});

test("V3-14/3.3 maskIndex 按段内序号，找不到返回 null", () => {
  const masks = [{ id: 5 }, { id: 9 }, { id: 12 }];
  assert.equal(maskIndexById(masks, 9), 1);
  assert.equal(maskIndexById(masks, 12), 2);
  assert.equal(maskIndexById(masks, 99), null);
});

test("V3-14/3.3 覆盖请求：隐藏/缺蒙版不发，灰度映射为 gray", () => {
  assert.deepEqual(compareRequest("color", 0), { mode: "color", maskIndex: 0 });
  assert.deepEqual(compareRequest("grayscale", 1), { mode: "gray", maskIndex: 1 });
  assert.equal(compareRequest("hidden", 0), null);
  assert.equal(compareRequest("color", null), null);
});

test("V3-14/3.3 序号守卫：迟到与换目标回包被丢弃，两路不串", () => {
  const g = createCompareGuard();
  const s0 = g.begin(0, 5);
  const s1 = g.begin(1, 9);
  assert.equal(g.accepts(0, s0, 5), true);
  assert.equal(g.accepts(1, s1, 9), true);
  assert.equal(g.accepts(0, s0, 9), false, "目标串到另一路被拒");
  assert.equal(g.accepts(0, s0 - 1, 5), false, "迟到回包被拒");
  g.begin(0, 12); // 换目标
  assert.equal(g.accepts(0, s0, 5), false, "换目标后旧回包被拒");
  g.clear();
  assert.equal(g.accepts(1, s1, 9), false, "清除后全部失效");
});

test("V3-14/3.3 只有两个不同蒙版才做对照", () => {
  assert.equal(canCompare(1, 2), true);
  assert.equal(canCompare(1, 1), false);
  assert.equal(canCompare(null, 2), false);
});
