import test from "node:test";
import assert from "node:assert/strict";
import {
  beginGesture,
  previewGesture,
  commitGesture,
  cancelGesture,
  reorderFrames,
} from "../../src/layout/layout_canvas_gesture.js";

function state() {
  return {
    revision: 1,
    dirty: false,
    gesture: null,
    document: {
      root: {
        node_id: 1,
        children: [
          { node_id: 2, locked: false, transform: { x: 10, y: 20, width: 100, height: 80, angle_millideg: 0, flip_h: false, flip_v: false } },
          { node_id: 3, locked: false, transform: { x: 200, y: 20, width: 100, height: 80, angle_millideg: 0, flip_h: false, flip_v: false } },
          { node_id: 4, locked: true, transform: { x: 400, y: 20, width: 100, height: 80, angle_millideg: 0, flip_h: false, flip_v: false } },
        ],
      },
    },
  };
}

test("beginGesture 拒绝锁定或缺失节点", () => {
  const s = state();
  assert.equal(beginGesture(s, { nodeId: 4, mode: "move", point: { x: 0, y: 0 } }), null);
  assert.equal(beginGesture(s, { nodeId: 99, mode: "move", point: { x: 0, y: 0 } }), null);
  assert.equal(beginGesture(s, { nodeId: 2, mode: "bogus", point: { x: 0, y: 0 } }), null);
});

test("move 手势预览与提交只改外框位置", () => {
  const s = state();
  beginGesture(s, { nodeId: 2, mode: "move", point: { x: 0, y: 0 } });
  const preview = previewGesture(s, { x: 15, y: -5 });
  assert.equal(preview.x, 25);
  assert.equal(preview.y, 15);
  assert.equal(preview.width, 100, "缩放不变");
  const before = JSON.stringify(s.document.root.children[0].transform);
  assert.equal(commitGesture(s, preview), true);
  assert.equal(s.document.root.children[0].transform.x, 25);
  assert.equal(s.document.root.children[0].transform.y, 15);
  assert.notEqual(JSON.stringify(s.document.root.children[0].transform), before);
  assert.equal(s.gesture, null, "提交后清理手势");
  assert.equal(s.dirty, true);
});

test("resize 各锚点只改对应边", () => {
  const s = state();
  beginGesture(s, { nodeId: 2, mode: "resize", handle: "se", point: { x: 0, y: 0 } });
  const se = previewGesture(s, { x: 20, y: 10 });
  assert.equal(se.width, 120);
  assert.equal(se.height, 90);
  assert.equal(se.x, 10, "se 锚点不动左上角");
  cancelGesture(s);

  beginGesture(s, { nodeId: 2, mode: "resize", handle: "nw", point: { x: 0, y: 0 } });
  const nw = previewGesture(s, { x: 20, y: 10 });
  assert.equal(nw.x, 30, "nw 锚点移动左上角");
  assert.equal(nw.y, 30);
  assert.equal(nw.width, 80, "nw 缩小宽度");
  assert.equal(nw.height, 70);
});

test("resize 受最小边约束", () => {
  const s = state();
  beginGesture(s, { nodeId: 2, mode: "resize", handle: "se", point: { x: 0, y: 0 } });
  const small = previewGesture(s, { x: -500, y: -500 }, { minSide: 5 });
  assert.equal(small.width, 5);
  assert.equal(small.height, 5);
});

test("rotate 按指针角度累加且不越界", () => {
  const s = state();
  beginGesture(s, { nodeId: 2, mode: "rotate", point: { x: 110, y: 60 } });
  // 起点在框右侧中心；移动到框下方 → 顺时针约 90°。
  const r = previewGesture(s, { x: 60, y: 110 });
  assert.ok(r.angle_millideg > 0 && r.angle_millideg <= 90000);
});

test("cancelGesture 不写入任何变换", () => {
  const s = state();
  const before = JSON.stringify(s.document.root.children[0].transform);
  beginGesture(s, { nodeId: 2, mode: "move", point: { x: 0, y: 0 } });
  previewGesture(s, { x: 50, y: 50 });
  assert.equal(cancelGesture(s), true);
  assert.equal(JSON.stringify(s.document.root.children[0].transform), before);
  assert.equal(s.dirty, false);
});

test("reorderFrames 调层序且不碰锁定框", () => {
  const s = state();
  const before = JSON.stringify(s.document.root.children.map((n) => n.node_id));
  const order = reorderFrames(s.document, 2, 3, "after");
  assert.deepEqual(order, [3, 2, 4]);
  assert.equal(JSON.stringify(s.document.root.children.map((n) => n.node_id)), before, "重排只返回新层序，不提前改文档");
  assert.equal(reorderFrames(s.document, 4, 2, "before"), null, "锁定框不能移动");
});

test("原地点击或未移动不提交，也不标脏", () => {
  const s = state();
  const before = JSON.stringify(s.document.root.children[0].transform);
  beginGesture(s, { nodeId: 2, mode: "move", point: { x: 10, y: 20 } });
  const unchanged = previewGesture(s, { x: 10, y: 20 });
  assert.equal(commitGesture(s, unchanged), false, "无变化不产生历史步骤");
  assert.equal(JSON.stringify(s.document.root.children[0].transform), before);
  assert.equal(s.dirty, false);
  assert.equal(s.gesture, null);
});
