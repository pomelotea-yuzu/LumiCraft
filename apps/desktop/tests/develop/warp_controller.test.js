// C16 · 形变控制器的纯逻辑回归：中性确认、工具隔离、槽位克隆与停用。
import test from "node:test";
import assert from "node:assert/strict";
import { createWarpController } from "../../src/develop/warp_controller.js";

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

test("确认形变从五项中性值开始并回读权威文档", async () => {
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
  assert.deepEqual(confirmed.controls, [0, 0, 0, 0, 0]);
});

test("自动几何和手动液化分栏，清笔不改自动控制值", async () => {
  const ui = mockUi();
  const initial = baseSlot([0, 3, 0, 0, 6]);
  initial.strokes.push({ radius: 8, strength: 0.1, points: [{x: 20, y: 20}, {x: 24, y: 20}] });
  let edited;
  const ctrl = createWarpController({
    document: ui,
    invoke: async (name, { req }) => {
      assert.equal(name, "prod_warp_edit");
      edited = req.slot;
      return { document: { warp: edited }, revision: 3, renderGeneration: 4 };
    },
    readContext: () => context({ warp: initial }),
    status() {}, clearError() {}, fail(msg) { throw new Error(msg); },
    applyRevision: () => true, requestPreview() {}, refreshStatus() {},
  });
  ctrl.setMode("warp");
  assert.equal(ui.getElementById("warp-automatic").hidden, false);
  assert.equal(ui.getElementById("warp-manual").hidden, true);
  ctrl.setMode("liquify");
  assert.equal(ui.getElementById("warp-automatic").hidden, true);
  assert.equal(ui.getElementById("warp-manual").hidden, false);
  ui.getElementById("warp-clear-strokes").fire("click");
  await new Promise((r) => setImmediate(r));
  assert.deepEqual(edited.strokes, []);
  assert.deepEqual(edited.controls, initial.controls);
  assert.equal(initial.strokes.length, 1);
});

test("停用具名命令按服务回读，保留自动资料", async () => {
  const ui = mockUi();
  let called = null;
  const ctrl = createWarpController({
    document: ui,
    invoke: async (name) => {
      called = name;
      return { document: { warp: { ...baseSlot(), enabled: false } }, revision: 9, renderGeneration: 10 };
    },
    readContext: () => context({ warp: baseSlot() }),
    status() {}, clearError() {}, fail() {}, applyRevision: () => true,
    requestPreview() {}, refreshStatus() {},
  });
  ctrl.syncFromDocument();
  await ctrl.disable();
  assert.equal(called, "prod_warp_disable");
  assert.equal(ctrl.slot().enabled, false);
  assert.equal(ctrl.slot().object_id, "warp-obj-1");
});

test("冷开只启用确切对象支持的控制，迟到部位回执不串激活", async () => {
  const ui = mockUi();
  let resolveOld;
  let ctx = { activationId: 12, revision: 4, doc: { warp: baseSlot() } };
  const ctrl = createWarpController({
    document: ui,
    invoke: (name, req) => {
      assert.equal(name, "prod_warp_parts");
      if (req.activation === 12) return new Promise((resolve) => { resolveOld = resolve; });
      assert.equal(req.revision, 8);
      return Promise.resolve({ parts: ["noseWidth"] });
    },
    readContext: () => ctx,
  });
  ctrl.setMode("warp");
  assert.equal(ui.getElementById("warp-waistWidth").disabled,true);
  ctx = { activationId: 13, revision: 8, doc: { warp: baseSlot() } };
  ctrl.setMode("warp");
  await new Promise((resolve) => setImmediate(resolve));
  resolveOld({ parts: ["waistWidth"] });
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(ui.getElementById("warp-noseWidth").disabled,false);
  assert.equal(ui.getElementById("warp-waistWidth").disabled,true);
  assert.match(ui.getElementById("warp-status").textContent,/腰身/);
});
