// C06 T09：曲线模型的纯运算回归（增删点、钳制、文档回读、单位线判定）。
import test from "node:test";
import assert from "node:assert/strict";
import {
  TICKS,
  addPoint,
  identityCurve,
  isIdentity,
  movePoint,
  nearestIndex,
  pointsOf,
  removePoint,
  sampleY,
} from "../../src/develop/curve_editor.js";

test("缺省与空文档回单位线；读得出存档里的点", () => {
  assert.deepEqual(pointsOf({}, "rgb"), identityCurve());
  assert.deepEqual(pointsOf({ curves: { rgb: null } }, "rgb"), identityCurve());
  const stored = pointsOf(
    { curves: { rgb: { points: [{ x: 0, y: 0 }, { x: 2048, y: 2600 }, { x: TICKS, y: TICKS }] } } },
    "rgb",
  );
  assert.equal(stored.length, 3);
  assert.equal(stored[1].y, 2600);
  assert.ok(isIdentity(identityCurve()));
});

test("加点插在段内、y 取当前曲线值，画面不跳", () => {
  const lifted = [
    { x: 0, y: 0 },
    { x: TICKS, y: 2000 },
  ];
  const next = addPoint(lifted, 2048);
  assert.equal(next.length, 3);
  assert.equal(next[1].x, 2048);
  assert.equal(next[1].y, sampleY(lifted, 2048));
  // 同 x 不重复插；端点之外才允许
  assert.equal(addPoint(next, 2048), next);
  assert.equal(addPoint(next, 0), next, "端点位置不放点");
});

test("最多 16 点，到顶后不再加", () => {
  let points = identityCurve();
  for (let x = 200; x < 3900 && points.length < 16; x += 200) points = addPoint(points, x);
  assert.equal(points.length, 16);
  assert.equal(addPoint(points, 4000), points);
});

test("端点 x 不可动；内部点被前后邻点夹住", () => {
  let points = [
    { x: 0, y: 0 },
    { x: 1000, y: 1000 },
    { x: 3000, y: 3000 },
    { x: TICKS, y: TICKS },
  ];
  points = movePoint(points, 0, 500, 100);
  assert.equal(points[0].x, 0, "起点固定在 0");
  assert.equal(points[0].y, 100);
  points = movePoint(points, 3, 100, 4000);
  assert.equal(points[3].x, TICKS, "终点固定在 4096");
  assert.equal(points[3].y, 4000);
  // 中间点向左冲过前邻点 → 夹在 prev+1
  points = movePoint(points, 1, -50, 1200);
  assert.equal(points[1].x, 1);
  // 向右冲过后邻点 → 夹在 next−1
  points = movePoint(points, 1, 9999, 1200);
  assert.equal(points[1].x, 2999);
  // y 夹在 0…4096
  points = movePoint(points, 1, 1200, -20);
  assert.equal(points[1].y, 0);
});

test("删点：端点与两点线不删，中间点删掉后仍有序", () => {
  const points = [
    { x: 0, y: 0 },
    { x: 1000, y: 900 },
    { x: 3000, y: 2800 },
    { x: TICKS, y: TICKS },
  ];
  assert.equal(removePoint(points, 0), points);
  assert.equal(removePoint(points, 3), points);
  const next = removePoint(points, 1);
  assert.equal(next.length, 3);
  assert.deepEqual(next.map((p) => p.x), [0, 3000, TICKS]);
  assert.deepEqual(removePoint(identityCurve(), 1), identityCurve(), "两点线不删");
});

test("最近的指数与刻度换算自洽", () => {
  const points = [
    { x: 0, y: 0 },
    { x: 2048, y: 2048 },
    { x: TICKS, y: TICKS },
  ];
  assert.equal(nearestIndex(points, 100), 0);
  assert.equal(nearestIndex(points, 1900), 1);
  assert.equal(nearestIndex(points, 4000), 2);
});

test("V4-08 插值模式：旧折线保持折线，新建默认平滑，明度曲线读光色段", async () => {
  const {
    buildLut, effectiveInterpolation, interpolationOf, pointsOf, smoothValueAt,
  } = await import("../../src/develop/curve_editor.js");
  const legacy = {
    curves: { rgb: { points: [{ x: 0, y: 0 }, { x: 2048, y: 2600 }, { x: TICKS, y: TICKS }] } },
  };
  assert.equal(interpolationOf(legacy, "rgb"), "linear");
  assert.equal(effectiveInterpolation(legacy, "rgb"), "linear", "旧折线不自动改变模式");
  assert.equal(interpolationOf({}, "rgb"), "linear");
  assert.equal(effectiveInterpolation({}, "rgb"), "smooth", "首次新建默认平滑");
  const smoothDoc = { curves: { rgb: { interpolation: "smooth", points: legacy.curves.rgb.points } } };
  assert.equal(interpolationOf(smoothDoc, "rgb"), "smooth");
  assert.equal(effectiveInterpolation(smoothDoc, "rgb"), "smooth");

  const lumaDoc = { light_color: { luma_curve: { interpolation: "smooth", points: [{ x: 0, y: 0 }, { x: 2048, y: 3000 }, { x: TICKS, y: TICKS }] } } };
  assert.equal(pointsOf(lumaDoc, "luma").length, 3);
  assert.equal(interpolationOf(lumaDoc, "luma"), "smooth");
  assert.equal(pointsOf(legacy, "luma").length, 2);

  const points = [{ x: 0, y: 0 }, { x: 500, y: 1200 }, { x: 1400, y: 1200 }, { x: 2600, y: 2400 }, { x: TICKS, y: TICKS }];
  const lut = buildLut(points, "smooth");
  assert.equal(lut.length, TICKS + 1);
  for (const point of points) {
    assert.ok(Math.abs(lut[point.x] - Math.fround(point.y / TICKS)) < 1e-6, `过点 ${point.x}`);
  }
  // 平段水平、段内不越过相邻点值
  assert.ok(Math.abs(lut[900] * TICKS - 1200) < 0.01);
  for (let i = 0; i < points.length - 1; i += 1) {
    const low = Math.min(points[i].y, points[i + 1].y);
    const high = Math.max(points[i].y, points[i + 1].y);
    for (let x = points[i].x; x <= points[i + 1].x; x += 37) {
      const y = lut[x] * TICKS;
      assert.ok(y >= low - 0.01 && y <= high + 0.01, `越界 ${x}`);
    }
  }
  // 平滑与折线在弧段采样不同
  const linear = buildLut(points, "linear");
  assert.ok(Math.abs(smoothValueAt(points, 2000) - linear[2000] * TICKS) > 1);
});
