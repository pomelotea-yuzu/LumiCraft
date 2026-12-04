// C06 T07：构图回执的纯函数回归。所有数字都由 Rust `FrameGeometry` 的同一套公式推出：
// S→B 是整数置换，B↔G 是绕中心旋转，G↔O 是裁框平移。
import test from "node:test";
import assert from "node:assert/strict";
import {
  baseToGrid,
  composePatches,
  cropWithAspect,
  clampOutputRegion,
  gridToBase,
  gridToSource,
  outputSize,
  sourceToBase,
  sourceToGrid,
  sourceToVisible,
  visibleGrid,
  visibleToSource,
} from "./geometry.js";

const near = (value, expected, eps = 1e-9) => {
  assert.ok(Math.abs(value - expected) <= eps, `${value} 应约等于 ${expected}`);
};

/** 3×2 源、转 90°、无细转、整幅裁框（G = B = 2×3）。 */
const quarter = {
  editGeneration: 1,
  observation: "after",
  compositionId: "c1",
  source: { width: 3, height: 2 },
  base: { width: 2, height: 3 },
  grid: { width: 2, height: 3 },
  output: { width: 2, height: 3 },
  crop: null,
  framing: { quarterTurns: 1, angleTenths: 0 },
  quad: [
    [2, 0],
    [2, 3],
    [0, 3],
    [0, 0],
  ],
  cos: 1,
  sin: 0,
};

/** 4×4 源、细转 20°、6×6 的 G、裁框 (1,1,3,3)。 */
const fine = {
  ...quarter,
  compositionId: "c2",
  source: { width: 4, height: 4 },
  base: { width: 4, height: 4 },
  grid: { width: 6, height: 6 },
  output: { width: 3, height: 3 },
  crop: { x: 1, y: 1, width: 3, height: 3 },
  framing: { quarterTurns: 0, angleTenths: 200 },
  cos: Math.cos((20 * Math.PI) / 180),
  sin: Math.sin((20 * Math.PI) / 180),
};

test("转 90° 是整数置换：源左上角落到 G 左下角", () => {
  assert.deepEqual(sourceToBase(quarter, { x: 0, y: 0 }), { x: 2, y: 0 });
  assert.deepEqual(sourceToBase(quarter, { x: 0.5, y: 0.5 }), { x: 1.5, y: 0.5 });
  assert.deepEqual(gridToSource(quarter, { x: 1.5, y: 0.5 }), { x: 0.5, y: 0.5 });
});

test("细转的 G↔B 互逆，源↔G 也互逆", () => {
  for (const point of [
    { x: 0, y: 0 },
    { x: 3.5, y: 0.5 },
    { x: 2, y: 3 },
  ]) {
    const back = gridToBase(fine, baseToGrid(fine, point));
    near(back.x, point.x);
    near(back.y, point.y);
    const round = gridToSource(fine, sourceToGrid(fine, point));
    near(round.x, point.x);
    near(round.y, point.y);
  }
});

test("工具视图看 G，其余看成片 O；100% 裁片钳在 O 内", () => {
  assert.deepEqual(visibleGrid(fine, "cropview"), { width: 6, height: 6 });
  assert.deepEqual(visibleGrid(fine, "fit"), { width: 3, height: 3 });
  assert.deepEqual(outputSize(fine), { width: 3, height: 3 });
  const region = clampOutputRegion(fine, { width: 4, height: 4 }, 999, -5);
  assert.deepEqual(region, { x: 0, y: 0, width: 3, height: 3 });
  const big = { ...fine, output: { width: 10, height: 8 }, crop: { x: 0, y: 0, width: 10, height: 8 } };
  assert.deepEqual(clampOutputRegion(big, { width: 4, height: 4 }, 100, 5), {
    x: 6,
    y: 4,
    width: 4,
    height: 4,
  });
});

test("覆盖层与指针：可见网格坐标与源坐标一一对应，且两种视图差一个裁框原点", () => {
  // 成片视图：先加裁框原点再反旋转
  const outputPoint = { x: 1, y: 1 };
  const inSource = visibleToSource(fine, outputPoint, "fit");
  const viaGrid = gridToSource(fine, { x: outputPoint.x + fine.crop.x, y: outputPoint.y + fine.crop.y });
  near(inSource.x, viaGrid.x);
  near(inSource.y, viaGrid.y);
  // 工具视图：可见网格就是 G，不再加原点
  const inCropView = visibleToSource(fine, { x: 2, y: 2 }, "cropview");
  const expected = gridToSource(fine, { x: 2, y: 2 });
  near(inCropView.x, expected.x);
  near(inCropView.y, expected.y);
  // 反向：把源点画回画布，必须落回原来的可见坐标
  const drawnFit = sourceToVisible(fine, inSource, "fit");
  near(drawnFit.x, outputPoint.x);
  near(drawnFit.y, outputPoint.y);
  const drawnCrop = sourceToVisible(fine, inCropView, "cropview");
  near(drawnCrop.x, 2);
  near(drawnCrop.y, 2);
});

test("比例锁只缩不放、保中心、落回网格内", () => {
  const grid = { width: 400, height: 300 };
  // 16:9 的自由拖框：高度压到宽度的 9/16
  const wide = cropWithAspect({ x: 0, y: 0 }, { x: 400, y: 300 }, grid, 16 / 9, 8);
  assert.equal(wide.width, 400, "宽先顶满，高度按比例压");
  assert.equal(wide.height, Math.round(400 / (16 / 9)));
  near(wide.width / wide.height, 16 / 9, 0.01);
  assert.ok(wide.x >= 0 && wide.y >= 0);
  assert.ok(wide.x + wide.width <= grid.width && wide.y + wide.height <= grid.height);
  // 1:1：取短边
  const square = cropWithAspect({ x: 10, y: 10 }, { x: 210, y: 110 }, grid, 1, 8);
  assert.equal(square.width, square.height);
  assert.equal(square.width, 100);
  // 自由框原样
  const free = cropWithAspect({ x: 10, y: 10 }, { x: 210, y: 110 }, grid, null, 8);
  assert.deepEqual(free, { x: 10, y: 10, width: 200, height: 100 });
  // 误点（太小）被拒
  assert.equal(cropWithAspect({ x: 10, y: 10 }, { x: 11, y: 11 }, grid, 1, 8), null);
  // 越界拖框被夹回网格
  const clamped = cropWithAspect({ x: 350, y: 250 }, { x: 999, y: 999 }, grid, 1, 8);
  assert.ok(clamped.x + clamped.width <= grid.width);
  assert.ok(clamped.y + clamped.height <= grid.height);
});

test("构图结果落成同一批补丁：角度在前、裁框在后，清框写作 clear", () => {
  const rotated = composePatches({
    framing: { quarterTurns: 1, angleTenths: 0 },
    crop: { x: 1, y: 2, width: 30, height: 40 },
  });
  assert.equal(rotated.length, 2, "一次操作只提交一批，不分两次");
  assert.deepEqual(rotated[0], { kind: "framing", quarterTurns: 1, angleTenths: 0 });
  assert.deepEqual(rotated[1], { kind: "crop", x: 1, y: 2, width: 30, height: 40 });

  const reset = composePatches({
    framing: { quarterTurns: 0, angleTenths: 0 },
    crop: null,
  });
  assert.deepEqual(reset[0], { kind: "framing", quarterTurns: 0, angleTenths: 0 });
  assert.deepEqual(reset[1], { kind: "crop", clear: true });
});
