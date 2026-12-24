// V4-08/2.1：布局变化保留画布中心下的成片点；单轴放得下时居中；临时夹紧保留原锚。
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  anchorFromPan,
  clampPan,
  panFromAnchor,
  panRange,
  viewZoom,
} from "../../src/shared/viewport_anchor.js";

const output = { width: 4000, height: 3000 };

test("锚点与 pan 互逆：固定倍率下布局变化保持观察中心", () => {
  const wide = { width: 1200, height: 800 };
  const pan = { x: 1000, y: 700 };
  const anchor = anchorFromPan(pan, wide, 1, output);
  assert.deepEqual(anchor, { x: 1600, y: 1100 });
  const narrow = { width: 800, height: 600 };
  const next = panFromAnchor(anchor, output, narrow, 1);
  // 窄画布中心仍落在 anchor 上
  assert.deepEqual(anchorFromPan(next, narrow, 1, output), anchor);
  // 放宽后回到原位
  assert.deepEqual(panFromAnchor(anchor, output, wide, 1), pan);
});

test("逐轴夹紧：放得下的轴 pan 为 0，空间重新允许时回到原锚", () => {
  // 100% 下高度 3000 > 600 可平移，宽度较窄的竖直裁片只容纳一轴
  const narrowOutput = { width: 600, height: 3000 };
  const canvas = { width: 800, height: 600 };
  const anchor = { x: 300, y: 1500 };
  const pan = panFromAnchor(anchor, narrowOutput, canvas, 1);
  assert.equal(pan.x, 0, "宽度放得下 => 居中");
  // 放得下的轴锚点取网格中心（绘制居中），可移动轴按 pan 保留观察点
  assert.deepEqual(anchorFromPan(pan, canvas, 1, narrowOutput), { x: 300, y: 1500 });
  assert.deepEqual(anchor, { x: 300, y: 1500 });
});

test("自定倍率按物理像素计：200% 时半幅画布对应输出 1/2", () => {
  const canvas = { width: 1000, height: 800 };
  const pan = panFromAnchor({ x: 2000, y: 1500 }, output, canvas, 2);
  assert.deepEqual(pan, { x: 1750, y: 1300 });
  assert.equal(viewZoom("full100", 3), 1);
  assert.equal(viewZoom("custom", 2), 2);
});

test("可平移范围逐轴判断", () => {
  assert.deepEqual(panRange(output, { width: 1200, height: 800 }, 1), { x: true, y: true, canPan: true });
  const fit = panRange(output, { width: 5000, height: 4000 }, 1);
  assert.equal(fit.canPan, false);
  const single = panRange({ width: 600, height: 3000 }, { width: 1000, height: 800 }, 1);
  assert.deepEqual(single, { x: false, y: true, canPan: true });
  assert.deepEqual(clampPan(output, { width: 1200, height: 800 }, { x: -50, y: 99999 }, 1), { x: 0, y: 2200 });
});
