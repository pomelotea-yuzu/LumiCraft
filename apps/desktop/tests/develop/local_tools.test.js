// node --test apps/desktop/src/local_tools.test.js
import test from "node:test";
import assert from "node:assert/strict";
import {
  allocateRegionId,
  clampSourcePoint,
  insideSource,
  radialFromDrag,
  radialHandles,
  regionLabel,
  regionParam,
  regionPointCount,
  withRegionParam,
} from "../../src/develop/local_tools.js";

const SOURCE = { width: 400, height: 300 };

test("选区 ID 只增不减：取当前值与已有最大值 +1 的较大者", () => {
  assert.equal(allocateRegionId([], 0), 1);
  assert.equal(allocateRegionId([{ id: 3 }, { id: 7 }], 2), 8);
  assert.equal(allocateRegionId([{ id: 2 }], 5), 5);
});

test("径向拖拽至少 1 源像素，且不超过源宽高", () => {
  const g = radialFromDrag({ x: 10, y: 20 }, { x: 10, y: 20 }, SOURCE, 0.5);
  assert.equal(g.radius_x, 1);
  assert.equal(g.radius_y, 1);
  const wide = radialFromDrag({ x: 0, y: 0 }, { x: 9999, y: 9999 }, SOURCE, 2);
  assert.equal(wide.radius_x, SOURCE.width);
  assert.equal(wide.radius_y, SOURCE.height);
  assert.equal(wide.feather, 1, "羽化钳到 0…1");
  assert.equal(wide.kind, "radial");
});

test("径向手柄给出中心与四个轴端点", () => {
  const handles = radialHandles({
    geometry: { kind: "radial", center: { x: 100, y: 80 }, radius_x: 30, radius_y: 20, feather: 0.3 },
  });
  assert.deepEqual(
    handles.map((h) => h.which),
    ["x+", "x-", "y+", "y-", "center"],
  );
  assert.deepEqual(handles[0], { which: "x+", x: 130, y: 80 });
  assert.deepEqual(handles[3], { which: "y-", x: 100, y: 60 });
});

test("列表读数与参数读写按 typed JSON 口径", () => {
  assert.equal(regionLabel({ id: 3, enabled: true, geometry: { kind: "linear" } }, 0), "#3 线性 · 开");
  assert.equal(regionLabel({ id: 4, enabled: false, geometry: { kind: "brush" } }, 1), "#4 画笔 · 停用");
  assert.equal(regionParam({ params: { "exposure.ev": { f32: -1.25 } } }, "exposure.ev"), -1.25);
  assert.equal(regionParam({ params: {} }, "tone.highlights"), 0);
  const params = withRegionParam({ params: { "exposure.ev": { f32: 1 } } }, "tone.shadows", 0.5);
  assert.deepEqual(params, { "exposure.ev": { f32: 1 }, "tone.shadows": { f32: 0.5 } });
});

test("点数统计覆盖全部笔画与子路径", () => {
  const region = {
    geometry: {
      kind: "brush",
      strokes: [
        { paths: [[{ x: 0, y: 0 }, { x: 1, y: 1 }], [{ x: 2, y: 2 }]] },
        { paths: [[{ x: 3, y: 3 }]] },
      ],
    },
  };
  assert.equal(regionPointCount(region), 4);
});

test("源内判定含边界：出图点不得入档", () => {
  assert.equal(insideSource({ x: 0, y: 0 }, SOURCE), true);
  assert.equal(insideSource({ x: 400, y: 300 }, SOURCE), true);
  assert.equal(insideSource({ x: -0.1, y: 10 }, SOURCE), false);
  assert.equal(insideSource({ x: 10, y: 300.5 }, SOURCE), false);
  assert.deepEqual(clampSourcePoint({ x: -5, y: 999 }, SOURCE), { x: 0, y: 300 });
});
