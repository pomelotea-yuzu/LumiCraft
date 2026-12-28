import test from "node:test";
import assert from "node:assert/strict";
import { collectFrames, renderCanvas } from "../../src/layout/layout_canvas_view.js";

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

function fakeElement() {
  const listeners = new Map();
  const el = {
    style: {},
    dataset: {},
    attributes: {},
    children: [],
    className: "",
    textContent: "",
    hidden: false,
    tabIndex: 0,
    setAttribute(name, value) { this.attributes[name] = String(value); },
    appendChild(child) { this.children.push(child); return child; },
    replaceChildren() { this.children = []; },
    addEventListener(type, fn) { listeners.set(type, [...(listeners.get(type) || []), fn]); },
    dispatch(type, event = {}) {
      for (const fn of listeners.get(type) || []) fn(event);
    },
    setPointerCapture() {},
  };
  return el;
}

function pointerEvent(x, y) {
  return { clientX: x, clientY: y, pointerId: 1, preventDefault() {} };
}

function canvasDoc() {
  return {
    canvasWidth: 200,
    canvasHeight: 200,
    root: {
      node_id: 1,
      kind: "Root",
      children: [{ node_id: 2, name: "框", kind: { Frame: { binding: null } }, transform: { x: 10, y: 20, width: 50, height: 40, angle_millideg: 0, flip_h: false, flip_v: false }, children: [] }],
    },
  };
}

test("原地点击不提交；拖动确认只发一次；失败与取消恢复原位", async () => {
  const original = globalThis.document;
  globalThis.document = { createElement: () => fakeElement() };
  try {
    const container = fakeElement();
    const commits = [];
    const doc = canvasDoc();
    renderCanvas(container, doc, {
      onCommit: (id, transform) => { commits.push({ id, transform }); return Promise.resolve(true); },
    });
    const frameEl = container.children[0].children[0];
    frameEl.dispatch("pointerdown", pointerEvent(10, 20));
    frameEl.dispatch("pointerup", pointerEvent(10, 20));
    assert.equal(commits.length, 0, "原地按下松开不写历史");
    assert.equal(frameEl.style.left, "10px");
    assert.deepEqual(doc.root.children[0].transform.x, 10, "正式输入文档未被手势改写");

    frameEl.dispatch("pointerdown", pointerEvent(10, 20));
    frameEl.dispatch("pointermove", pointerEvent(25, 35));
    assert.equal(frameEl.style.left, "25px");
    frameEl.dispatch("pointerup", pointerEvent(25, 35));
    assert.equal(commits.length, 1);
    assert.equal(commits[0].transform.x, 25);
    assert.equal(commits[0].transform.y, 35);

    // 回执失败：恢复手势前位置与文档。
    const failing = fakeElement();
    const failDoc = canvasDoc();
    let failCalls = 0;
    renderCanvas(failing, failDoc, {
      onCommit: () => { failCalls += 1; return Promise.resolve(false); },
    });
    const failFrame = failing.children[0].children[0];
    failFrame.dispatch("pointerdown", pointerEvent(10, 20));
    failFrame.dispatch("pointermove", pointerEvent(40, 50));
    failFrame.dispatch("pointerup", pointerEvent(40, 50));
    await Promise.resolve();
    assert.equal(failCalls, 1);
    assert.equal(failFrame.style.left, "10px", "失败后位置回到权威画面");
    assert.equal(failFrame.style.top, "20px");
    assert.equal(failDoc.root.children[0].transform.x, 10);

    // 取消手势：不提交并恢复原位置。
    const cancelled = fakeElement();
    let cancelCommits = 0;
    renderCanvas(cancelled, canvasDoc(), { onCommit: () => { cancelCommits += 1; return true; } });
    const cancelFrame = cancelled.children[0].children[0];
    cancelFrame.dispatch("pointerdown", pointerEvent(10, 20));
    cancelFrame.dispatch("pointermove", pointerEvent(70, 80));
    cancelFrame.dispatch("pointercancel", pointerEvent(70, 80));
    assert.equal(cancelCommits, 0);
    assert.equal(cancelFrame.style.left, "10px");
    assert.equal(cancelFrame.style.top, "20px");
  } finally {
    globalThis.document = original;
  }
});
