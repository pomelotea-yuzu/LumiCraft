// V3-03/2.1：中间倍率取景纯逻辑逐项可命中。
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  fitZoom, regionForZoom, panAfterZoom, pointerAnchor, clampZoom, viewRequest, scaledTargetSize,
} from "../../src/shared/zoom_view.js";

const output = { width: 4000, height: 3000 };
const canvas = { width: 1000, height: 800 };

test("适窗倍率等比且不放大", () => {
  assert.equal(fitZoom(output, canvas), 0.25); // min(1000/4000, 800/3000)
  // 小图不大放：返回 1
  assert.equal(fitZoom({ width: 200, height: 100 }, canvas), 1);
});

test("可见成片矩形随倍率变化并钳在成片内", () => {
  // 100%：可见矩形就是画布物理尺寸
  assert.deepEqual(regionForZoom(output, canvas, { x: 0, y: 0 }, 1), {
    x: 0, y: 0, width: 1000, height: 800,
  });
  // 50%：可见成片 2000×1600，pan 钳到 [0,2000]×[0,1400]
  assert.deepEqual(regionForZoom(output, canvas, { x: 9999, y: 9999 }, 0.5), {
    x: 2000, y: 1400, width: 2000, height: 1600,
  });
  // 200%：可见成片 500×400，放大取样
  assert.deepEqual(regionForZoom(output, canvas, { x: 0, y: 0 }, 2), {
    x: 0, y: 0, width: 500, height: 400,
  });
});

test("小图居中：可见矩形覆盖整幅时 pan 归零", () => {
  const small = { width: 300, height: 200 };
  assert.deepEqual(regionForZoom(small, canvas, { x: 50, y: 50 }, 0.25), {
    x: 0, y: 0, width: 300, height: 200,
  });
});

test("以指针为锚点缩放：指针下的成片点不动", () => {
  const anchor = { x: 500, y: 400 }; // 画布中心
  const before = { x: 1000, y: 800 };
  const after = panAfterZoom(before, 1, 2, canvas, anchor);
  // 锚点成片坐标 before+anchor/1 = (1500,1200)；新 pan = 锚点 - anchor/2
  assert.deepEqual(after, { x: 1250, y: 1000 });
  assert.equal(after.x + anchor.x / 2, before.x + anchor.x / 1);
});

test("指针锚点由客户端坐标与 DPR 换算并钳在画布内", () => {
  const rect = { left: 10, top: 20 };
  assert.deepEqual(pointerAnchor(canvas, rect, 510, 420, 2), { x: 1000, y: 800 });
  assert.deepEqual(pointerAnchor(canvas, rect, -100, -100, 1), { x: 0, y: 0 });
});

test("倍率钳：不低于适窗、不高于 800%", () => {
  assert.equal(clampZoom(0.1, 0.25), 0.25);
  assert.equal(clampZoom(12, 0.25), 8);
  assert.equal(clampZoom(1, 0.25), 1);
});

test("取帧请求按档位分派 fit / full100 / scaled", () => {
  assert.deepEqual(viewRequest("fit", 0.25, 0.25, output, canvas, { x: 0, y: 0 }), { mode: "fit" });
  assert.deepEqual(viewRequest("full100", 1, 0.25, output, canvas, { x: 10, y: 20 }), {
    mode: "full100", x: 10, y: 20, width: 1000, height: 800,
  });
  assert.deepEqual(viewRequest("custom", 2, 0.25, output, canvas, { x: 0, y: 0 }), {
    mode: "scaled", x: 0, y: 0, regionWidth: 500, regionHeight: 400,
    width: 1000, height: 800,
  });
});

test("自定倍率目标输出尺寸钳在画布物理尺寸内", () => {
  const vp = { width: 1820, height: 1216 };
  assert.deepEqual(scaledTargetSize({ width: 1213, height: 811 }, vp, 1.5), {
    width: 1820, height: 1216,
  });
  assert.deepEqual(scaledTargetSize({ width: 500, height: 400 }, vp, 2), {
    width: 1000, height: 800,
  });
  assert.deepEqual(scaledTargetSize({ width: 30, height: 20 }, vp, 1), {
    width: 30, height: 20,
  });
});
