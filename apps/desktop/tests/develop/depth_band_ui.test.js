import test from "node:test";
import assert from "node:assert/strict";
import {
  DEPTH_MIN_SPREAD,
  depthBandUsable,
  depthBandFromPick,
  depthHints,
  depthRangeRequest,
} from "../../src/develop/depth_band_ui.js";

test("V3-14/2.4 depthBandUsable 与 core 同口径：端点/跨度/软过渡", () => {
  assert.equal(depthBandUsable({ low: 0.2, high: 0.8, soft_low: 0.05, soft_high: 0.05 }), true);
  assert.equal(depthBandUsable({ low: 0.8, high: 0.2, soft_low: 0.05, soft_high: 0.05 }), true, "方向无关");
  assert.equal(depthBandUsable({ low: 0, high: 0, soft_low: 0, soft_high: 0 }), false, "跨度不足");
  assert.equal(depthBandUsable({ low: 0.5, high: 0.5 + DEPTH_MIN_SPREAD / 2, soft_low: 0, soft_high: 0 }), false);
  assert.equal(depthBandUsable({ low: -0.1, high: 0.5, soft_low: 0, soft_high: 0 }), false, "越界");
  assert.equal(depthBandUsable({ low: 0.2, high: 0.8, soft_low: -1, soft_high: 0 }), false, "负软过渡");
  assert.equal(depthBandUsable({ low: NaN, high: 0.8, soft_low: 0, soft_high: 0 }), false, "非有限");
  assert.equal(depthBandUsable(null), false);
});

test("V3-14/2.4 远近取点方向与顺序无关，构造区间规则", () => {
  const a = depthBandFromPick(0.9, 0.3, 0.05);
  assert.equal(a.low, 0.3);
  assert.equal(a.high, 0.9);
  assert.equal(a.orientation, "near-to-far");
  const b = depthBandFromPick(0.3, 0.9, 0.05);
  assert.equal(b.low, 0.3);
  assert.equal(b.high, 0.9);
  assert.equal(b.orientation, "far-to-near");
  assert.equal(depthBandUsable(b), true);
});

test("V3-14/2.4 取点非法返回 null，软过渡非有限按 0", () => {
  assert.equal(depthBandFromPick(NaN, 0.5), null);
  assert.equal(depthBandFromPick(0.5, undefined), null);
  const r = depthBandFromPick(0.8, 0.2, NaN);
  assert.equal(r.soft_low, 0);
  assert.equal(r.soft_high, 0);
});

test("V3-14/2.4 深度提示只在可区分时给出", () => {
  assert.deepEqual(depthHints({ p02: 0.2, p98: 0.9 }), { near: 0.9, far: 0.2, distinguishable: true });
  assert.deepEqual(depthHints({ p02: 0.5, p98: 0.5 }), null);
  assert.deepEqual(depthHints({}), null);
});

test("V3-14/2.4 请求体用 camelCase 软过渡字段并带所见 key", () => {
  const rule = depthBandFromPick(0.9, 0.3, 0.04);
  assert.deepEqual(depthRangeRequest(rule, "key-xyz"), {
    low: 0.3, high: 0.9, softLow: 0.04, softHigh: 0.04, seen: "key-xyz",
  });
});
