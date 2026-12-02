// node --test apps/desktop/src/region.test.js
// 回归：320×192 普通图在 2560×1280 画布下切 100% 不得越界（C03 V21 手测缺陷）。
import test from "node:test";
import assert from "node:assert/strict";
import { clampRegion } from "./region.js";

test("小图 100% 整图 1:1，不拿画布尺寸当裁片区域", () => {
  const r = clampRegion({ width: 2560, height: 1280 }, { width: 320, height: 192 }, 0, 0, "full100");
  assert.deepEqual(r, { x: 0, y: 0, width: 320, height: 192 });
  // 服务侧 validate_region 要求右／下边界严格落在图内。
  assert.ok(r.x + r.width <= 320 && r.y + r.height <= 192);
});

test("RAW 大图 100% 按 pan 裁出画布大小的一块", () => {
  const r = clampRegion({ width: 2560, height: 1280 }, { width: 5568, height: 3712 }, 100, 200, "full100");
  assert.deepEqual(r, { x: 100, y: 200, width: 2560, height: 1280 });
});

test("pan 超过可平移范围时钳到右下边界，区域不越出源图", () => {
  const r = clampRegion({ width: 2560, height: 1280 }, { width: 5568, height: 3712 }, 999999, 999999, "full100");
  assert.deepEqual(r, { x: 3008, y: 2432, width: 2560, height: 1280 });
  assert.equal(r.x + r.width, 5568);
  assert.equal(r.y + r.height, 3712);
});

test("负 pan 与小图 double clamp 不得产生零宽或负坐标", () => {
  const small = clampRegion({ width: 2560, height: 1280 }, { width: 320, height: 192 }, -50, -50, "full100");
  assert.deepEqual(small, { x: 0, y: 0, width: 320, height: 192 });
  const edge = clampRegion({ width: 100, height: 100 }, { width: 40, height: 40 }, 39, 39, "full100");
  assert.deepEqual(edge, { x: 0, y: 0, width: 40, height: 40 });
});

test("适窗模式忽略 pan 并交付画布尺寸框", () => {
  const r = clampRegion({ width: 2560, height: 1280 }, { width: 320, height: 192 }, 80, 90, "fit");
  assert.deepEqual(r, { x: 0, y: 0, width: 2560, height: 1280 });
});
