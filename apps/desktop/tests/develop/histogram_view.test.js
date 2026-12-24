import test from "node:test";
import assert from "node:assert/strict";
import { drawHistogram, normalizedBins, hasSamples, endpointText } from "../../src/develop/histogram_view.js";

function stats(overrides = {}) {
  return {
    sample_weight: 3,
    luma: { bins: [1, 2, 3], below: 0, above: 0 },
    red: { bins: [3, 2, 1], below: 0, above: 0 },
    clipped_white: 0.6,
    clipped_black: 1.4,
    ...overrides,
  };
}

test("无样本判定与文本", () => {
  assert.equal(hasSamples(null), false);
  assert.equal(hasSamples({ sample_weight: 0 }), false);
  assert.equal(hasSamples(stats()), true);
  assert.match(endpointText({ sample_weight: 0 }), /无有效样本/);
});

test("归一化按峰值缩放", () => {
  const norm = normalizedBins(stats(), "luma");
  assert.deepEqual(norm, [1 / 3, 2 / 3, 1]);
  assert.deepEqual(normalizedBins(stats(), "red"), [1, 2 / 3, 1 / 3]);
});

test("空箱与缺通道安全", () => {
  assert.deepEqual(normalizedBins({ sample_weight: 1 }, "luma"), []);
  assert.deepEqual(normalizedBins(stats(), "missing"), []);
});

test("端点文本带口径与计数", () => {
  const text = endpointText(stats(), "当前视口");
  assert.match(text, /当前视口/);
  assert.match(text, /工作图 sRGB SDR 参考/);
  assert.match(text, /超白 1/);
  assert.match(text, /纯黑 1/);
});

test("平方根刻度保留小箱，端外提示不会覆盖分布", () => {
  const rectangles = [];
  const canvas = {
    width: 200,
    height: 100,
    getContext: () => ({ clearRect() {}, fillRect: (...rect) => rectangles.push(rect) }),
  };
  drawHistogram(canvas, stats({
    luma: { bins: [1, 100], below: 3, above: 3 },
    red: { bins: [0, 0] },
  }));
  assert.deepEqual(rectangles[3], [0, 90, 100, 10]);
  assert.deepEqual(rectangles.slice(-2), [[0, 0, 2, 100], [198, 0, 2, 100]]);
});

test("V4-08 曲线参考分布：明度/单通道/总通道合并，无样本或对照返回 null", async () => {
  const { curveReferenceBins } = await import("../../src/develop/histogram_view.js");
  const full = stats({
    luma: { bins: [1, 4, 2], below: 0, above: 0 },
    red: { bins: [3, 2, 1], below: 0, above: 0 },
    green: { bins: [1, 1, 1], below: 0, above: 0 },
    blue: { bins: [0, 2, 2], below: 0, above: 0 },
  });
  assert.deepEqual(curveReferenceBins(full, "luma"), [1, 4, 2]);
  assert.deepEqual(curveReferenceBins(full, "red"), [3, 2, 1]);
  assert.deepEqual(curveReferenceBins(full, "green"), [1, 1, 1]);
  assert.deepEqual(curveReferenceBins(full, "blue"), [0, 2, 2]);
  assert.deepEqual(curveReferenceBins(full, "rgb"), [4, 5, 4], "总通道逐箱合并 RGB");
  assert.equal(curveReferenceBins({ ...full, sample_weight: 0 }, "luma"), null);
  assert.equal(curveReferenceBins({ ...full, green: undefined }, "rgb"), null);
  assert.equal(curveReferenceBins(null, "rgb"), null);
});
