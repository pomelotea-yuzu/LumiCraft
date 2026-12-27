import test from "node:test";
import assert from "node:assert/strict";
import { createDepthBandController } from "../../src/develop/depth_band_controller.js";

function harness() {
  const calls = [];
  const invoke = async (name, args) => {
    calls.push({ name, args });
    if (name === "prod_depth_band_estimate") return { key: "depth-key-1", p02: 0.2, p98: 0.9 };
    if (name === "prod_depth_sample_point") return { depth: args.req.x >= 0.6 ? 0.9 : 0.2 };
    if (name === "prod_auto_depth_range") return { object_id: "auto-depth-1", develop_prefix: "dev" };
    if (name === "prod_depth_band_cancel") return null;
    return null;
  };
  const c = createDepthBandController({ invoke, activation: () => 5, status: () => {} });
  return { c, calls };
}

test("V3-14/2.4 估计→取两点→确认，只发规则与所见 key", async () => {
  const { c, calls } = harness();
  await c.estimate();
  await c.pick(0.9, 0.5); // 近（x>=0.6 → 深度 0.9）
  await c.pick(0.2, 0.5); // 远（x<0.6 → 深度 0.2）
  const confirmed = await c.confirm();
  assert.equal(confirmed.object_id, "auto-depth-1");
  const range = calls.find((x) => x.name === "prod_auto_depth_range");
  assert.ok(range, "应发出深度区间确认");
  assert.equal(range.args.req.seen, "depth-key-1", "带所见候选 key");
  assert.equal(range.args.req.low, 0.2);
  assert.equal(range.args.req.high, 0.9);
  assert.ok(range.args.req.softLow >= 0 && range.args.req.softHigh >= 0);
});

test("V3-14/2.4 取点不足或候选失效时不确认", async () => {
  const { c, calls } = harness();
  assert.equal(await c.confirm(), null, "未估计不确认");
  await c.estimate();
  assert.equal(await c.confirm(), null, "未取点不确认");
  await c.pick(0.9, 0.5);
  assert.equal(await c.confirm(), null, "只取一点不确认");
  assert.ok(!calls.some((x) => x.name === "prod_auto_depth_range"));
});

test("深度端点和两端过渡可独立修改，确认保留四个值", async () => {
  const { c, calls } = harness();
  await c.estimate();
  await c.pick(0.9, 0.5);
  await c.pick(0.2, 0.5);
  c.setRuleValue("low", 0.25);
  c.setRuleValue("high", 0.8);
  c.setRuleValue("soft_low", 0.02);
  c.setRuleValue("soft_high", 0.15);
  c.setRuleValue("high", 0.2);
  await c.confirm();
  assert.deepEqual(calls.find((call) => call.name === "prod_auto_depth_range").args.req, {
    low: 0.25, high: 0.8, softLow: 0.02, softHigh: 0.15, seen: "depth-key-1",
  });
});

test("V3-14/2.4 第三次取点从近端重来，取消清空候选", async () => {
  const { c, calls } = harness();
  await c.estimate();
  await c.pick(0.9, 0.5);
  await c.pick(0.2, 0.5);
  await c.pick(0.7, 0.5); // 重取近端
  assert.equal(c.state.near, 0.9, "x>=0.6 采样为近 0.9");
  assert.equal(c.state.far, null, "远端被清掉，须重新取");
  await c.cancel();
  assert.equal(c.state.candidate, null);
  assert.ok(calls.some((x) => x.name === "prod_depth_band_cancel"));
});

test("V3-14/2.4 估计失败原因展示且不进入取点", async () => {
  const invoke = async (name) => name === "prod_depth_band_estimate" ? { reason: "depth.model_missing" } : null;
  const c = createDepthBandController({ invoke, activation: () => 5, status: () => {} });
  await c.estimate();
  assert.equal(c.state.candidate, null);
  assert.match(c.hint(), /depth\.model_missing/);
  assert.equal(await c.pick(0.5, 0.5), false, "无候选不接取点");
});

test("V3-14/2.4 采样失败原因展示且不记录取点", async () => {
  const invoke = async (name) => {
    if (name === "prod_depth_band_estimate") return { key: "k", p02: 0.2, p98: 0.9 };
    if (name === "prod_depth_sample_point") throw new Error("depth.focus_invalid");
    return null;
  };
  const c = createDepthBandController({ invoke, activation: () => 5, status: () => {} });
  await c.estimate();
  assert.equal(await c.pick(0.5, 0.5), false, "采样失败不接取点");
  assert.equal(c.state.near, null);
  assert.match(c.hint(), /depth\.focus_invalid/);
});

test("取消时在途的深度估计回包不会恢复候选", async () => {
  let resolveEstimate;
  const controller = createDepthBandController({
    activation: () => 7,
    invoke: (command) => command === "prod_depth_band_estimate"
      ? new Promise((resolve) => { resolveEstimate = resolve; })
      : Promise.resolve(),
  });
  const estimate = controller.estimate();
  await controller.cancel();
  resolveEstimate({ key: "late", p02: 0.1, p98: 0.9 });
  assert.equal(await estimate, null);
  assert.equal(controller.state.candidate, null);
  assert.equal(controller.state.busy, false);
});
