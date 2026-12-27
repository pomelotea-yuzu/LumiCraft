// V4-17/11 · 自由液化控制器：完整笔迹与留白断点、冻结/解冻、局部恢复、无效笔不入历史与两组独立停用。
import test from "node:test";
import assert from "node:assert/strict";
import { createRefineController } from "../../src/develop/refine_controller.js";
import { emptySegment } from "../../src/develop/refine_tools.js";

function makeNode(tag = "div") {
  return {
    tagName: tag,
    children: [],
    dataset: {},
    attrs: {},
    hidden: false,
    disabled: false,
    checked: true,
    value: "0",
    textContent: "",
    title: "",
    className: "",
    _events: {},
    append(...kids) { this.children.push(...kids); },
    appendChild(child) { this.children.push(child); return child; },
    replaceChildren(...kids) { this.children = kids; },
    addEventListener(name, fn) { (this._events[name] ??= []).push(fn); },
    removeEventListener() {},
    setAttribute(name, value) { this.attrs[name] = String(value); },
    fire(name, event = {}) { for (const fn of this._events[name] ?? []) fn(event); },
    querySelectorAll() { return []; },
  };
}

function makeRefineDoc() {
  const nodes = new Map();
  const brushes = ["push", "inflate", "deflate", "freeze", "restore"].map((brush) => {
    const node = makeNode("button");
    node.dataset.refineBrush = brush;
    return node;
  });
  const compares = ["liquify", "shaping"].map((group) => {
    const node = makeNode("button");
    node.dataset.refineCompare = group;
    return node;
  });
  const doc = {
    activeElement: null,
    createElement(tag) { return makeNode(tag); },
    getElementById(id) {
      if (!nodes.has(id)) nodes.set(id, makeNode("div"));
      return nodes.get(id);
    },
    querySelectorAll(selector) {
      if (selector === "[data-refine-brush]") return brushes;
      if (selector === "[data-refine-compare]") return compares;
      return [];
    },
  };
  return { doc, nodes, brushes };
}

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

test("控制器：推移留白断点、径向笔、冻结解冻沿用与无效笔不入历史", async () => {
  const { doc, nodes } = makeRefineDoc();
  const calls = [];
  let revision = 3;
  let confirmed = emptySegment();
  const invoke = async (name, args) => {
    calls.push([name, args]);
    if (name === "prod_refine_diagnostics") return [];
    if (name === "prod_refine_apply") {
      revision += 1;
      confirmed = args.req.segment;
      return { revision, changed: true, document: { refine: confirmed } };
    }
    if (name === "prod_refine_set_liquify" || name === "prod_refine_set_shaping") {
      revision += 1;
      return { revision, changed: true, document: {} };
    }
    if (name === "prod_refine_set_part") {
      revision += 1;
      return { revision, changed: true, document: {} };
    }
    return {};
  };
  const controller = createRefineController({
    document: doc,
    invoke,
    status: () => {},
    fail: () => {},
    applyRevision: () => true,
    applyDraft: async () => {},
    finishDraft: async () => {},
    cancelDraft: async () => {},
    onCompare: () => {},
    requestPreview: () => {},
    requestOverlay: () => {},
    requestMarking: () => {},
    readActivation: () => 1,
    readRevision: () => revision,
    readSegment: () => confirmed,
    selectedCandidate: () => null,
  });
  controller.setVisible(true);
  controller.setTab("liquify");
  controller.setBrush("push");

  // 推移：留白断点段推力为 0，前后两段保留完整锚点与笔刷。
  controller.beginStroke();
  const broken = controller.previewStroke(
    [{ x: 12, y: 24 }, { x: 16, y: 24 }, { x: 32, y: 24 }, { x: 36, y: 24 }],
    emptySegment(),
    { size: 4, strength: 0.5, softness: 0, breaks: [2] },
    "push",
  );
  assert.deepEqual(broken.liquify.strokes[0].deltas, [[4, 0], [0, 0], [4, 0]]);
  assert.equal(broken.liquify.strokes[0].anchors.length, 4);
  assert.equal(broken.liquify.strokes[0].brushes.length, 4);

  // 无效笔（无位移/无目标恢复）草稿与原段相同，不产生新笔。
  const noMove = controller.previewStroke(
    [{ x: 12, y: 24 }],
    emptySegment(),
    { size: 4, strength: 0.5, softness: 0 },
    "push",
  );
  assert.equal(JSON.stringify(noMove), JSON.stringify(emptySegment()));
  const noRestore = controller.restoreDraft([], { x: 24, y: 24 }, emptySegment(), 4, 0.5);
  assert.equal(JSON.stringify(noRestore), JSON.stringify(emptySegment()));

  // 膨胀/收缩方向相反。
  const inflate = controller.previewStroke(
    [{ x: 20, y: 24 }],
    emptySegment(),
    { size: 8, strength: 0.8, softness: 0.5 },
    "inflate",
  );
  const deflate = controller.previewStroke(
    [{ x: 20, y: 24 }],
    emptySegment(),
    { size: 8, strength: 0.8, softness: 0.5 },
    "deflate",
  );
  assert.equal(inflate.liquify.strokes[0].kind, "inflate");
  assert.equal(deflate.liquify.strokes[0].kind, "deflate");
  assert.ok(inflate.liquify.strokes[0].deltas[0][0] > 0);
  assert.ok(deflate.liquify.strokes[0].deltas[0][0] < 0);

  // 冻结：当前版本递增，后续笔引用当前冻结版本。
  const frozen = controller.freezeDraft([{ x: 24, y: 12 }, { x: 24, y: 36 }], emptySegment(), 5);
  assert.equal(frozen.liquify.freeze_version, 1);
  assert.equal(frozen.liquify.freeze.length, 1);
  controller.beginStroke();
  const frozenStroke = controller.previewStroke(
    [{ x: 20, y: 24 }, { x: 28, y: 24 }],
    frozen,
    { size: 4, strength: 0.5, softness: 0 },
    "push",
  );
  assert.equal(frozenStroke.liquify.strokes[0].freeze_ref, 1);
  const restored = controller.restoreDraft(["s1"], { x: 24, y: 24 }, frozenStroke, 4, 0.5);
  assert.deepEqual(restored.liquify.restores[0].targets, ["s1"]);
  assert.deepEqual(restored.liquify.restores[0].weights, [0.5]);

  // 解冻（清除冻结区）：旧笔引用保留且冻结版本归档；新笔不再引用冻结。
  controller.beginStroke();
  controller.previewStroke(
    [{ x: 20, y: 24 }, { x: 28, y: 24 }],
    frozen,
    { size: 4, strength: 0.5, softness: 0 },
    "push",
  );
  nodes.get("refine-freeze-clear").fire("click");
  await tick();
  const cleared = calls.filter(([name]) => name === "prod_refine_apply").at(-1)[1].req.segment;
  assert.equal(cleared.liquify.freeze.length, 0);
  assert.equal(cleared.liquify.freeze_version, 2);
  assert.equal(cleared.liquify.frozen_versions[1].length, 1);
  assert.equal(cleared.liquify.strokes[0].freeze_ref, 1);
  const afterThaw = controller.previewStroke(
    [{ x: 20, y: 24 }, { x: 28, y: 24 }],
    cleared,
    { size: 4, strength: 0.5, softness: 0 },
    "push",
  );
  assert.equal(afterThaw.liquify.strokes[1].freeze_ref, 0, "解冻后新笔不引用旧冻结");

  // 两组独立停用：分别调用对应开关，互不影响另一组。
  const liquifyToggle = nodes.get("refine-liquify-enabled");
  liquifyToggle.checked = false;
  liquifyToggle.fire("change");
  await tick();
  assert.ok(calls.some(([name, args]) => name === "prod_refine_set_liquify" && args.req.enabled === false));
  const shapingToggle = nodes.get("refine-shaping-enabled");
  shapingToggle.checked = false;
  shapingToggle.fire("change");
  await tick();
  assert.ok(calls.some(([name, args]) => name === "prod_refine_set_shaping" && args.req.enabled === false));
});
