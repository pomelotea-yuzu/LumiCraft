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
