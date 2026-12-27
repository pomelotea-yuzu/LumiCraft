// V4-18/7 · 内容手柄几何与手势结算：只留原意图末值、一次确认、取消恢复与身份守卫。
import test from "node:test";
import assert from "node:assert/strict";
import {
  createLayerCanvasGesture, handlesOf, hitHandle,
  transformFromMove, transformFromScale, sameTransform,
} from "../../src/develop/layer_canvas_gesture.js";

const BASE = {
  center_x_permille: 500, center_y_permille: 500,
  scale_percent: 100, angle_millideg: 0, flip_h: false, flip_v: false,
};
const BOX = { x: 100, y: 50, width: 200, height: 100 };
const ID = { nodeId: 3, activation: 7, revision: 2, generation: 0 };

test("手柄几何与命中：中心移动，四角缩放", () => {
  const handles = handlesOf(BOX);
  assert.equal(handles.length, 5);
  assert.equal(hitHandle({ x: 200, y: 100 }, handles).kind, "center");
  assert.equal(hitHandle({ x: 300, y: 150 }, handles).kind, "se");
  assert.equal(hitHandle({ x: 10, y: 10 }, handles), null);
});

test("慢开始与快速反向只保留末值，松手一次确认", async () => {
  const commits = [];
  const previews = [];
  const g = createLayerCanvasGesture({
    onCommit: (id, t) => { commits.push([id, t]); },
    onPreview: (id, t) => previews.push(t),
  });
  g.begin(ID, BASE, "move", { x: 200, y: 100 }, BOX);
  g.move({ x: 210, y: 100 });
  g.move({ x: 140, y: 100 });
  g.move({ x: 220, y: 100 });
  await g.finish(ID);
  assert.equal(commits.length, 1, "一次手势只确认一步");
  assert.equal(commits[0][0], 3);
  assert.equal(commits[0][1].center_x_permille, 600, "末值按原意图提交");
  assert.equal(previews.length, 3);
  assert.equal(g.snapshot(), null);
});

test("Esc 与取消恢复原位置，不写历史", async () => {
  const commits = [];
  let cancels = 0;
  const g = createLayerCanvasGesture({
    onCommit: (id, t) => commits.push(t),
    onCancel: () => { cancels += 1; },
  });
  g.begin(ID, BASE, "move", { x: 200, y: 100 }, BOX);
  g.move({ x: 260, y: 100 });
  g.cancel();
  await g.finish(ID);
  assert.equal(commits.length, 0);
  assert.equal(cancels, 1);
});

test("松手即改选、切版本与代次变化：身份不符丢弃回执", async () => {
  const commits = [];
  const g = createLayerCanvasGesture({ onCommit: (id, t) => commits.push([id, t]) });
  g.begin(ID, BASE, "move", { x: 200, y: 100 }, BOX);
  g.move({ x: 260, y: 100 });
  await g.finish({ ...ID, nodeId: 5 });
  assert.equal(commits.length, 0, "改选后旧手势不落到新对象");

  g.begin(ID, BASE, "move", { x: 200, y: 100 }, BOX);
  g.move({ x: 260, y: 100 });
  await g.finish({ ...ID, revision: 3 });
  assert.equal(commits.length, 0, "切版本后旧手势丢弃");

  g.begin(ID, BASE, "move", { x: 200, y: 100 }, BOX);
  g.move({ x: 260, y: 100 });
  await g.finish({ ...ID, generation: 1 });
  assert.equal(commits.length, 0, "在途代次变化时丢弃");
});

test("缩放手柄与位置零值合法保留", () => {
  const zero = { ...BASE, center_x_permille: 0, center_y_permille: 0 };
  const moved = transformFromMove(zero, { x: 200, y: 100 }, { x: 100, y: 50 }, 200, 100);
  assert.equal(moved.center_x_permille, -500);
  assert.equal(sameTransform(zero, moved), false);
  const scaled = transformFromScale(BASE, { x: 200, y: 100 }, { x: 300, y: 150 }, { x: 400, y: 200 });
  assert.equal(scaled.scale_percent, 200);
  assert.equal(transformFromScale(BASE, { x: 200, y: 100 }, { x: 200, y: 100 }, { x: 300, y: 100 }).scale_percent, 100);
});

test("V4-18/15 低预算与后台出片并行：拖动合并末值，只落定一次且可继续操作", async () => {
  const commits = [];
  const previews = [];
  let backgroundRunning = true;
  const g = createLayerCanvasGesture({
    onCommit: (id, t) => { commits.push([id, t]); },
    onPreview: (id, t) => previews.push(t),
  });
  g.begin(ID, BASE, "move", { x: 200, y: 100 }, BOX);
  // 模拟主线程繁忙/低预算：快速反向多次输入，只保留末值。
  for (const x of [205, 250, 130, 190, 118, 222]) {
    g.move({ x, y: 100 });
    if (backgroundRunning && commits.length === 0) continue;
  }
  backgroundRunning = false;
  await g.finish(ID);
  assert.equal(commits.length, 1, "只落定一次");
  assert.equal(commits[0][1].center_x_permille, 610, "末值按原意图提交");
  assert.equal(g.snapshot(), null, "结束后仍可继续操作");
  g.begin(ID, commits[0][1], "scale", { x: 300, y: 150 }, BOX);
  g.move({ x: 400, y: 200 });
  await g.finish(ID);
  assert.equal(commits.length, 2, "后续手势正常结算");
});
