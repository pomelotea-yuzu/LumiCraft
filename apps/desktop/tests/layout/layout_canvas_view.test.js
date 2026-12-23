import test from "node:test";
import assert from "node:assert/strict";
import { collectFrames } from "../../src/layout/layout_canvas_view.js";

function frame(id, children = []) {
  return { node_id: id, kind: { Frame: { binding: null } }, children };
}

test("collectFrames 收集嵌套画框且不重复", () => {
  const doc = {
    root: {
      node_id: 1,
      kind: "Root",
      children: [
        frame(2),
        { node_id: 3, kind: { Group: {} }, children: [frame(4), frame(5)] },
      ],
    },
  };
  const ids = collectFrames(doc).map((n) => n.node_id);
  assert.deepEqual(ids, [2, 4, 5]);
});

test("collectFrames 兼容 camelCase ID 与空文档", () => {
  const doc = { root: { nodeId: 1, children: [{ nodeId: 9, kind: { Frame: {} } }] } };
  assert.deepEqual(collectFrames(doc).map((n) => n.nodeId), [9]);
  assert.deepEqual(collectFrames(null), []);
});
