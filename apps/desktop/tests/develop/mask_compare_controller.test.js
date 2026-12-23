import test from "node:test";
import assert from "node:assert/strict";
import { createMaskCompareController } from "../../src/develop/mask_compare_controller.js";

function harness(masks) {
  const calls = [];
  const overlaid = [];
  const statuses = [];
  const invoke = async (name, args) => {
    calls.push({ name, args });
    return { rgba: new Array(4).fill(0), width: 2, height: 2 };
  };
  const c = createMaskCompareController({
    invoke,
    document: {},
    getMasks: () => masks,
    onOverlay: (slot, out) => overlaid.push({ slot, out }),
    onStatus: (s) => statuses.push(s),
  });
  return { c, calls, overlaid, statuses };
}

const masks = [{ id: 1, name: "A" }, { id: 3, name: "B" }, { id: 7, name: "C" }];

test("V3-14/3.3 打开时默认选前两个不同蒙版并取两路覆盖", async () => {
  const { c, calls, overlaid } = harness(masks);
  c.open();
  await new Promise((r) => setTimeout(r, 0)); // 等 Promise.all 回包
  assert.equal(c.state.left, 1);
  assert.equal(c.state.right, 3);
  const reqs = calls.filter((x) => x.name === "prod_mask_overlay");
  assert.equal(reqs.length, 2);
  assert.deepEqual(reqs[0].args, { mode: "color", maskIndex: 0 });
  assert.deepEqual(reqs[1].args, { mode: "color", maskIndex: 1 });
  assert.equal(overlaid.length, 2);
});

test("V3-14/3.3 切换一侧只重取该路，不串到另一路", async () => {
  const { c, calls, overlaid } = harness(masks);
  c.open();
  await new Promise((r) => setTimeout(r, 0));
  const before = calls.filter((x) => x.name === "prod_mask_overlay").length;
  c.setSlot(1, 7); // 右侧改选 C（段内序号 2）
  await new Promise((r) => setTimeout(r, 0));
  const after = calls.filter((x) => x.name === "prod_mask_overlay");
  assert.equal(after.length, before + 1, "只重取右侧一路");
  assert.deepEqual(after[after.length - 1].args, { mode: "color", maskIndex: 2 });
});

test("V3-14/3.3 选相同蒙版不取覆盖并提示", async () => {
  const { c, calls, statuses } = harness(masks);
  c.open();
  await new Promise((r) => setTimeout(r, 0));
  const before = calls.filter((x) => x.name === "prod_mask_overlay").length;
  c.setSlot(1, 1); // 与左侧相同
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(calls.filter((x) => x.name === "prod_mask_overlay").length, before);
  assert.ok(statuses.some((s) => /两个不同/.test(s)));
});

test("V3-14/3.3 蒙版不足两个时打开不取覆盖", async () => {
  const { c, calls, statuses } = harness([{ id: 1, name: "A" }]);
  c.open();
  await new Promise((r) => setTimeout(r, 0));
  assert.ok(!calls.some((x) => x.name === "prod_mask_overlay"));
  assert.ok(statuses.some((s) => /至少两个/.test(s)));
});

test("V3-14/3.3 关闭后迟到回包不绘制", async () => {
  const { c, overlaid } = harness(masks);
  c.open();
  c.close(); // 立即关，序号已失效
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(overlaid.length, 0, "关闭后的迟到回包被丢弃");
});
