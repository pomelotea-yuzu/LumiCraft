// C06 T07：构图回执的纯函数回归。所有数字都由 Rust `FrameGeometry` 的同一套公式推出：
// S→B 是整数置换，B↔G 是绕中心旋转，G↔O 是裁框平移。
import test from "node:test";
import assert from "node:assert/strict";
import {
  baseToGrid,
  composePatches,
  cropDragCandidate,
  cropDragShouldCommit,
  cropWithAspect,
  clampOutputRegion,
  cropHitTest,
  cropInQuad,
  gridToBase,
  gridToSource,
  moveCropRect,
  pointInQuad,
  resizeCropRect,
  outputSize,
  sourceToBase,
  sourceToGrid,
  sourceToVisible,
  visibleGrid,
  visibleToSource,
} from "../../src/shared/geometry.js";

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

// FIX07-03 · 已确认裁框的直接移动与四角缩放。
test("命中测试区分框内移动、四角缩放与框外新建", () => {
  const crop = { x: 50, y: 40, width: 200, height: 120 };
  assert.deepEqual(cropHitTest(crop, { x: 120, y: 90 }, 6), { mode: "move" });
  assert.deepEqual(cropHitTest(crop, { x: 50, y: 40 }, 6), { mode: "resize", corner: "nw" });
  assert.deepEqual(cropHitTest(crop, { x: 250, y: 160 }, 6), { mode: "resize", corner: "se" });
  assert.deepEqual(cropHitTest(crop, { x: 250, y: 40 }, 6), { mode: "resize", corner: "ne" });
  assert.deepEqual(cropHitTest(crop, { x: 50, y: 160 }, 6), { mode: "resize", corner: "sw" });
  assert.equal(cropHitTest(crop, { x: 10, y: 10 }, 6), null);
  assert.equal(cropHitTest(null, { x: 10, y: 10 }, 6), null);
});

test("移动只改位置：越界钳制并保持原尺寸，细转时不越出有效源四边形", () => {
  const grid = { width: 400, height: 300 };
  const crop = { x: 50, y: 40, width: 160, height: 100 };
  assert.deepEqual(moveCropRect(crop, { x: 12, y: -7 }, grid, null), {
    x: 62, y: 33, width: 160, height: 100,
  });
  assert.deepEqual(moveCropRect(crop, { x: 9999, y: 9999 }, grid, null), {
    x: 240, y: 200, width: 160, height: 100,
  });
  const rotated = {
    ...fine,
    crop: { x: 2, y: 2, width: 2, height: 2 },
  };
  const quad = [[0, 0], [4, 0], [4, 4], [0, 4]]
    .map(([x, y]) => baseToGrid(rotated, { x, y }))
    .map((p) => [p.x, p.y]);
  assert.equal(cropInQuad(rotated.crop, quad), true);
  const moved = moveCropRect(rotated.crop, { x: 99, y: 99 }, rotated.grid, quad);
  assert.ok(moved, "钳制到外接矩形外后仍应收回到有效框");
  assert.equal(moved.width, 2);
  assert.equal(moved.height, 2);
  assert.equal(cropInQuad(moved, quad), true);
  assert.ok(moved.x >= rotated.crop.x && moved.y >= rotated.crop.y);
});

test("四角缩放对角锚定、锁比按最终整数框成立，退化末态返回 null", () => {
  const grid = { width: 400, height: 300 };
  const crop = { x: 100, y: 80, width: 160, height: 100 };
  assert.deepEqual(resizeCropRect(crop, "se", { x: 260, y: 180 }, grid, null, null, 8), {
    x: 100, y: 80, width: 160, height: 100,
  });
  const grown = resizeCropRect(crop, "se", { x: 300, y: 230 }, grid, null, null, 8);
  assert.deepEqual(grown, { x: 100, y: 80, width: 200, height: 150 });
  // 非方形锁比：nw 角拖动，对角 se 不动，最终整数框守住 3:2。
  const locked = resizeCropRect(crop, "nw", { x: 40, y: 40 }, grid, null, 3 / 2, 8);
  assert.deepEqual(locked, { x: 50, y: 40, width: 210, height: 140 });
  assert.equal(locked.x + locked.width, crop.x + crop.width);
  assert.equal(locked.y + locked.height, crop.y + crop.height);
  assert.ok(Math.abs(locked.width / locked.height - 3 / 2) <= 0.01);
  assert.equal(resizeCropRect(crop, "nw", { x: 259, y: 179 }, grid, null, null, 8), null);
  assert.equal(resizeCropRect(crop, "se", { x: 100, y: 200 }, grid, null, null, 8), null);
});

test("细转下落在 G 外接矩形内但源四边形外的缩放不确认", () => {
  const rotated = {
    ...fine,
    crop: { x: 2, y: 2, width: 2, height: 2 },
  };
  const quad = [[0, 0], [4, 0], [4, 4], [0, 4]]
    .map(([x, y]) => baseToGrid(rotated, { x, y }))
    .map((p) => [p.x, p.y]);
  const outside = resizeCropRect(rotated.crop, "nw", { x: 0, y: 0 }, rotated.grid, quad, null, 1);
  if (outside) assert.equal(cropInQuad(outside, quad), true, "若确认就必须落在有效采样区内");
  assert.equal(pointInQuad({ x: 0, y: 0 }, quad), false);
  assert.equal(cropInQuad({ x: 0, y: 0, width: 2, height: 2 }, quad), false);
});

test("裁框手势接缝：合法中间草稿→退化末态→松手不确认；上下文先失效同样整手作废", () => {
  const base = {
    kind: "crop",
    mode: "new",
    start: { x: 20, y: 20 },
    grid: { width: 400, height: 300 },
    quad: null,
    ratio: null,
    context: 7,
    lastRect: null,
  };
  const drag = { ...base };
  drag.lastRect = cropDragCandidate(drag, { x: 200, y: 160 });
  assert.ok(drag.lastRect, "中途合法草稿存在");
  assert.equal(cropDragShouldCommit(drag, 7), true);
  // 缩回起点：末态退化，候选为 null；松手不得用之前那版合法草稿确认。
  drag.lastRect = cropDragCandidate(drag, { x: 21, y: 21 });
  assert.equal(drag.lastRect, null);
  assert.equal(cropDragShouldCommit(drag, 7), false);
  // 末态仍合法，但手势中上下文已推进：旧回包不得确认。
  drag.lastRect = cropDragCandidate(drag, { x: 200, y: 160 });
  assert.equal(cropDragShouldCommit(drag, 8), false);
  assert.equal(cropDragShouldCommit(drag, 7), true);
  // 移动／缩放手势同样按末态裁决。
  const move = {
    ...base,
    mode: "move",
    startCrop: { x: 50, y: 40, width: 160, height: 100 },
    start: { x: 120, y: 90 },
  };
  assert.ok(cropDragCandidate(move, { x: 200, y: 120 }));
  const resize = {
    ...base,
    mode: "resize",
    corner: "se",
    startCrop: { x: 50, y: 40, width: 160, height: 100 },
    start: { x: 210, y: 140 },
  };
  assert.ok(cropDragCandidate(resize, { x: 260, y: 180 }));
  assert.equal(cropDragCandidate(resize, { x: 50, y: 180 }), null);
});

// ---- V3-07 构图扩展段：前端映射与后端同一套公式 ----

test("v37 extras neutral keeps legacy mapping", () => {
  const extras = {
    flipH: false, flipV: false, perspectivePMilli: 0, perspectiveQMilli: 0,
    aspectMilli: 1000, zoomMilli: 1000, offsetXMilli: 0, offsetYMilli: 0, blank: "crop",
  };
  const withExtras = { ...quarter, frameExtras: extras };
  for (const point of [{ x: 1, y: 1 }, { x: 0.5, y: 2.5 }]) {
    const a = sourceToGrid(quarter, point);
    const b = sourceToGrid(withExtras, point);
    near(a.x, b.x);
    near(a.y, b.y);
  }
});

test("v37 extras source→grid→source round trips", () => {
  const composed = {
    ...fine,
    frameExtras: {
      flipH: true, flipV: false, perspectivePMilli: 120, perspectiveQMilli: -80,
      aspectMilli: 1300, zoomMilli: 1200, offsetXMilli: 150, offsetYMilli: -90, blank: "keep",
    },
  };
  for (const point of [{ x: 1.5, y: 1.5 }, { x: 3, y: 4 }, { x: 5.5, y: 2.5 }]) {
    const back = gridToSource(composed, sourceToGrid(composed, point));
    near(back.x, point.x, 1e-6);
    near(back.y, point.y, 1e-6);
  }
});
