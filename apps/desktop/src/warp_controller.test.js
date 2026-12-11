// C16 · 形变控制器的纯逻辑回归：控制值钳制、笔迹追加、槽位克隆与停用。
import test from "node:test";
import assert from "node:assert/strict";
import { createWarpController } from "./warp_controller.js";

function mockUi() {
  const elements = new Map();
  function make() {
    const events = new Map();
    return {
      value: "0", textContent: "", hidden: false, disabled: false, dataset: {},
      children: [],
      replaceChildren() { this.children = []; },
      append(node) { this.children.push(node); },
      addEventListener(name, fn) { events.set(name, fn); },
      fire(name) { events.get(name)?.(); },
    };
  }
  const document = {
    getElementById(id) {
      if (!elements.has(id)) elements.set(id, make());
      return elements.get(id);
    },
    createElement: make,
  };
  return document;
}

function baseSlot(controls = [0, 0, 0, 0, 0]) {
  return {
    object_id: "warp-obj-1",
    interpretation: 1,
    person_object_id: "person-1",
    enabled: true,
    controls,
    strokes: [],
  };
}

function context(doc) {
  return { activationId: 42, doc };
}

test("确认形变把五控制值钳制到 -100..100 并回读权威文档", async () => {
  const ui = mockUi();
  for (const [i, name] of ["eyeSize", "noseWidth", "mouthWidth", "jawWidth", "waistWidth"].entries()) {
    ui.getElementById(`warp-${name}`).value = String(i === 4 ? 500 : -500);
  }
  let revision = 5;
  let confirmed;
  const ctrl = createWarpController({
    document: ui,
    invoke: async (name, { req } = {}) => {
      if (name === "prod_warp_detect") {
        return { candidates: [{ handle: "h", anchors: [] }], reason: "", provider: "", key: "" };
      }
      assert.equal(name, "prod_warp_confirm");
      assert.equal(req.activation, 42);
      confirmed = req;
      return { document: { warp: baseSlot(req.controls) }, revision: ++revision, renderGeneration: 9 };
    },
    readContext: () => context({}),
    status() {}, clearError() {}, fail(msg) { throw new Error(msg); },
    applyRevision: () => true, requestPreview() {}, refreshStatus() {},
  });
  await ctrl.detect();
  for (const [i, name] of ["eyeSize", "noseWidth", "mouthWidth", "jawWidth", "waistWidth"].entries()) {
    ui.getElementById(`warp-${name}`).value = String(i === 4 ? 500 : -500);
    ui.getElementById(`warp-${name}`).fire("input");
  }
  await ctrl.apply();
  assert.deepEqual(confirmed.controls, [-100, -100, -100, -100, 100]);
});

test("手推笔迹追加走编辑事务且不共享数组", async () => {
  const ui = mockUi();
  let revision = 2;
  const edits = [];
  const ctrl = createWarpController({
    document: ui,
    invoke: async (name, { req }) => {
      assert.equal(name, "prod_warp_edit");
      edits.push(req.slot);
      return { document: { warp: req.slot }, revision: ++revision, renderGeneration: 3 };
    },
    readContext: () => context({ warp: baseSlot() }),
    status() {}, clearError() {}, fail() {}, applyRevision: () => true,
    requestPreview() {}, refreshStatus() {},
  });
  ctrl.syncFromDocument();
  const original = ctrl.slot();
  ctrl.addStroke([{ x: 1, y: 2 }, { x: 3, y: 4 }], 999, -1);
  await new Promise((r) => setImmediate(r));
  assert.equal(edits.length, 1);
  assert.equal(edits[0].strokes.length, 1);
  assert.equal(edits[0].strokes[0].radius, 256, "半径钳制到 256");
  assert.equal(edits[0].strokes[0].strength, 0, "强度钳制到 0");
  assert.equal(original.strokes.length, 0, "克隆不共享嵌套数组");
});

test("停用具名命令并清空本地槽", async () => {
  const ui = mockUi();
  let called = null;
  const ctrl = createWarpController({
    document: ui,
    invoke: async (name) => {
      called = name;
      return { document: { warp: null }, revision: 9, renderGeneration: 10 };
    },
    readContext: () => context({ warp: baseSlot() }),
    status() {}, clearError() {}, fail() {}, applyRevision: () => true,
    requestPreview() {}, refreshStatus() {},
  });
  ctrl.syncFromDocument();
  await ctrl.disable();
  assert.equal(called, "prod_warp_disable");
  assert.equal(ctrl.slot(), null);
});
