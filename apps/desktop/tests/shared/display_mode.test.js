// V3-03/3.4：送显模式判定与代次推进，纯逻辑逐项可命中。
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  SRGB, DISPLAY_P3, chooseDisplayTarget, createDisplayMode, probeDisplayP3,
} from "../../src/shared/display_mode.js";

test("无可靠 P3 依据时一律回退 sRGB", () => {
  assert.equal(chooseDisplayTarget(null), SRGB);
  assert.equal(chooseDisplayTarget({ p3ContextUsable: false, p3RoundTripOk: true }), SRGB);
  assert.equal(chooseDisplayTarget({ p3ContextUsable: true, p3RoundTripOk: false }), SRGB);
  assert.equal(chooseDisplayTarget({ p3ContextUsable: true, p3RoundTripOk: true }), DISPLAY_P3);
});

test("显示环境变化推进代次：仅目标变化才自增，force 可强制刷新", () => {
  const mode = createDisplayMode(SRGB);
  assert.deepEqual(mode.snapshot(), { target: SRGB, generation: 0 });
  // 同目标同屏：不推进
  assert.equal(mode.onEnvironmentChange(SRGB), false);
  assert.equal(mode.generation, 0);
  // 换成 P3：目标变、代次 +1
  assert.equal(mode.onEnvironmentChange(DISPLAY_P3), true);
  assert.deepEqual(mode.snapshot(), { target: DISPLAY_P3, generation: 1 });
  // 配置变化但目标不变：force 推进代次（design「即使尺寸没变也推进代次」）
  assert.equal(mode.onEnvironmentChange(DISPLAY_P3, true), true);
  assert.equal(mode.generation, 2);
  // 回退 sRGB 再 +1
  mode.onEnvironmentChange(SRGB);
  assert.deepEqual(mode.snapshot(), { target: SRGB, generation: 3 });
});

test("探测 P3：上下文或读回任一不可靠就判不可用", () => {
  const ctx = (colorSpace, back) => ({
    getContextAttributes: () => ({ colorSpace }),
    putImageData() {},
    getImageData: () => ({ data: new Uint8ClampedArray(back) }),
  });
  const canvas = (c) => ({ getContext: () => c });
  assert.deepEqual(
    probeDisplayP3(() => canvas(ctx(DISPLAY_P3, [240, 0, 0, 255]))),
    { p3ContextUsable: true, p3RoundTripOk: true },
  );
  // 请求 P3 却给了 sRGB 上下文：不算可用
  assert.equal(probeDisplayP3(() => canvas(ctx(SRGB, [240, 0, 0, 255]))).p3ContextUsable, false);
  // 色块被改写（P3 红被钳成 255）：读回不可靠
  assert.equal(probeDisplayP3(() => canvas(ctx(DISPLAY_P3, [255, 0, 0, 255]))).p3RoundTripOk, false);
  // 没有 canvas / getContext 抛错：安全不可用
  assert.deepEqual(probeDisplayP3(() => null), { p3ContextUsable: false, p3RoundTripOk: false });
  assert.deepEqual(probeDisplayP3(() => { throw new Error("no canvas"); }), {
    p3ContextUsable: false, p3RoundTripOk: false,
  });
});
