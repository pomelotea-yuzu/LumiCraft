import test from "node:test";
import assert from "node:assert/strict";
import {
  CURVE_TICKS,
  srgbEncode,
  luma,
  curveTick,
  hueOf,
  isSampleable,
  createSampleGuard,
  splitCandidate,
  hueDistance,
  splitWeight,
} from "../../src/shared/sampling.js";

test("sRGB 编码锚点与负值", () => {
  assert.equal(srgbEncode(0), 0);
  assert.ok(Math.abs(srgbEncode(0.18) - 0.4614) < 5e-4);
  assert.equal(srgbEncode(-0.5), -srgbEncode(0.5));
});

test("曲线横坐标：明度/各通道", () => {
  const mid = [0.5, 0.5, 0.5];
  assert.equal(curveTick(mid, "luma"), Math.round(0.5 * CURVE_TICKS));
  assert.equal(curveTick([1, 0, 0], "red"), CURVE_TICKS);
  assert.equal(curveTick([1, 0, 0], "green"), 0);
  assert.equal(curveTick([-1, 2, 0], "red"), 0, "越界码值钳到轴端");
});

test("色相：三原色与灰色不可定", () => {
  assert.ok(Math.abs(hueOf([1, 0, 0]) - 0) < 1e-6);
  assert.ok(Math.abs(hueOf([0, 1, 0]) - 120) < 1e-6);
  assert.ok(Math.abs(hueOf([0, 0, 1]) - 240) < 1e-6);
  assert.equal(hueOf([0.5, 0.5, 0.5]), null);
  assert.equal(hueOf([0.2, 0.2001, 0.2]), null, "低色度当灰");
});

test("透明不可取样", () => {
  assert.equal(isSampleable(0), false);
  assert.equal(isSampleable(-0.1), false);
  assert.equal(isSampleable(NaN), false);
  assert.equal(isSampleable(1), true);
});

test("请求序号守卫防同帧乱序", () => {
  const guard = createSampleGuard();
  const first = guard.request();
  const second = guard.request();
  assert.equal(guard.isCurrent(first), false, "早先请求被覆盖");
  assert.equal(guard.isCurrent(second), true);
  // 切图作废。
  const gen = guard.reset();
  assert.equal(guard.isCurrent(second, gen - 1), false);
  const after = guard.request();
  assert.equal(guard.isCurrent(after), true);
});

test("分色候选与色相环距离", () => {
  assert.deepEqual(splitCandidate(359, { width: 30, softness: 20 }), {
    center_hue_deg: 359,
    width_deg: 30,
    softness_deg: 20,
  });
  assert.ok(Math.abs(hueDistance(350, 10) - 20) < 1e-6);
  assert.ok(Math.abs(hueDistance(0, 180) - 180) < 1e-6);
});

test("分色范围权重：内圈满效、过渡平滑、圈外零", () => {
  const c = splitCandidate(240, { width: 20, softness: 20 });
  assert.equal(splitWeight(240, c), 1);
  assert.equal(splitWeight(255, c), 1);
  const mid = splitWeight(265, c);
  assert.ok(mid > 0 && mid < 1);
  assert.equal(splitWeight(281, c), 0);
});
