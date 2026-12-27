// V4-17/14 · 统一手势结算与后台预算：肤质滑杆、部位参数与形变笔迹的末值、一次确认与有效基线。
import test from "node:test";
import assert from "node:assert/strict";
import { createGestureController } from "../../src/develop/gesture_controller.js";
import { createPortraitWorkspace, PORTRAIT_CATEGORIES } from "../../src/develop/portrait_workspace.js";
import { createRefineController } from "../../src/develop/refine_controller.js";
import { emptySegment } from "../../src/develop/refine_tools.js";

const wait = (ms = 0) => new Promise((resolve) => setTimeout(resolve, ms));

function makeNode(tag = "div") {
  return {
    tagName: tag,
    children: [],
    dataset: {},
    attrs: {},
    style: {},
    hidden: false,
    disabled: false,
    textContent: "",
    title: "",
    className: "",
    value: "0",
    _events: {},
    appendChild(child) { this.children.push(child); return child; },
    append(...kids) { this.children.push(...kids); },
    replaceChildren(...kids) { this.children = kids; },
    addEventListener(name, fn) { (this._events[name] ??= []).push(fn); },
    removeEventListener() {},
    setAttribute(name, value) { this.attrs[name] = String(value); },
    fire(name, event = {}) { for (const fn of this._events[name] ?? []) fn(event); },
    querySelectorAll(selector) {
      if (selector === "[data-portrait-category]") {
        return this.children.filter((child) => child.dataset?.portraitCategory);
      }
      return [];
    },
    closest() { return null; },
  };
}

function makeDoc() {
  const nodes = new Map();
  const doc = {
    activeElement: null,
    createElement(tag) { return makeNode(tag); },
    getElementById(id) {
      if (!nodes.has(id)) nodes.set(id, makeNode("div"));
      return nodes.get(id);
    },
  };
  const categories = doc.getElementById("pw-categories");
  for (const item of PORTRAIT_CATEGORIES) {
    const button = makeNode("button");
    button.dataset.portraitCategory = item.key;
    button.textContent = item.label;
    categories.appendChild(button);
  }
  return { doc, nodes };
}

function findById(root, id) {
  if (!root) return null;
  if (root.id === id) return root;
  for (const child of root.children ?? []) {
    const hit = findById(child, id);
    if (hit) return hit;
  }
  return null;
}

function findDeep(root, predicate) {
  const stack = [...(root?.children ?? [])];
  while (stack.length) {
    const node = stack.shift();
    if (predicate(node)) return node;
    stack.push(...(node.children ?? []));
  }
  return null;
}

function entry(overrides = {}) {
  return {
    entry_id: "e1",
    person_object_id: "p1",
    enabled: true,
    texture_enabled: true,
    tone_enabled: true,
    light_enabled: true,
    texture: { smooth: 0.3 },
    tone: { even: 0, reduce_red: 0, cool_warm: 0, neck: 0 },
    light: { under_eye: 0, shine: 0, fine_light: 0 },
    restore_strokes: [],
    skin_object_id: "skin-1",
    protection_object_id: null,
    features: null,
    ...overrides,
  };
}

function twoPersonDoc() {
  return {
    portrait: {
      version: 1,
      entries: [
        entry({ entry_id: "e1", person_object_id: "p1", skin_object_id: "s1" }),
        entry({ entry_id: "e2", person_object_id: "p2", skin_object_id: "s2", texture: { smooth: 0.2 } }),
      ],
    },
    refine: null,
  };
}

function shapeDoc() {
  return {
    portrait: {
      version: 1,
      entries: [
        entry({ entry_id: "e1", person_object_id: "p1", skin_object_id: "s1" }),
        entry({ entry_id: "e2", person_object_id: "p2", skin_object_id: "s2" }),
      ],
    },
    refine: {
      version: 2,
      liquify: { enabled: true, strokes: [], restores: [], freeze: [], freeze_version: 0 },
      shaping: {
        enabled: true,
        entries: [
          {
            entry_id: "se1", person_object_id: "p1", enabled: true,
            parts: [{
              part_id: "jaw", kind: "jaw", side: "center", enabled: true,
              geometry: {
                start: { x: 12, y: 24 }, end: { x: 28, y: 24 },
                center: { x: 20, y: 24 }, boundary: 8,
              },
              params: { amount: 0, axis: [1, 0], inner: 4, outer: 8 },
              range_object_id: "support-1", protect_object_id: null, exclude_object_id: null,
              restore: 0,
            }],
          },
          {
            entry_id: "se2", person_object_id: "p2", enabled: true,
            parts: [{
              part_id: "jaw", kind: "jaw", side: "center", enabled: true,
              geometry: {
                start: { x: 36, y: 24 }, end: { x: 52, y: 24 },
                center: { x: 44, y: 24 }, boundary: 8,
              },
              params: { amount: 0, axis: [1, 0], inner: 4, outer: 8 },
              range_object_id: "support-2", protect_object_id: null, exclude_object_id: null,
              restore: 0,
            }],
          },
        ],
      },
    },
  };
}

function createHarness(options = {}) {
  const { doc, nodes } = makeDoc();
  const calls = [];
  const state = {
    activation: 1,
    editContext: 1,
    revision: 2,
    doc: options.doc ?? twoPersonDoc(),
    draft: null,
    pending: null,
    settled: new Map(),
    commits: [],
    begins: 0,
    previews: 0,
    previewFailures: 0,
    beginDelay: 0,
    applyDelay: 0,
    commitDelay: 0,
    previewDelay: 0,
    commitReceiptLost: false,
    applyFailures: 0,
    previewInvokeFailures: 0,
    lastFail: "",
    ...options.state,
  };
  const delay = (ms, value) => new Promise((resolve) => setTimeout(() => resolve(value), ms));
  const invoke = async (name, args = {}) => {
    calls.push([name, args]);
    if (name === "prod_gesture_begin_intent") {
      if (state.beginDelay) await delay(state.beginDelay);
      state.begins += 1;
      state.token = { session: 1, gesture: args.req.intent };
      state.pending = { intent: args.req.intent, seq: 0, doc: null };
      return state.token;
    }
    if (name === "prod_gesture_apply_intent") {
      if (state.applyDelay) await delay(state.applyDelay);
      if (state.applyFailures > 0) {
        state.applyFailures -= 1;
        state.pending = null;
        state.draft = null;
        throw new Error("service.budget.work");
      }
      const req = args.req;
      let base = state.pending?.doc ?? state.draft ?? state.doc;
      for (const patch of req.patches) {
        if (patch.kind === "portrait") base = { ...base, portrait: JSON.parse(patch.segmentJson) };
        else if (patch.kind === "refine") base = { ...base, refine: JSON.parse(patch.segmentJson) };
      }
      state.pending = { intent: req.intent, seq: req.seq, doc: base };
      state.draft = base;
      state.editGeneration = (state.editGeneration ?? 0) + 1;
      return { draft: base, renderGeneration: state.editGeneration };
    }
    if (name === "prod_gesture_commit_intent") {
      if (state.commitDelay) await delay(state.commitDelay);
      const intent = args.req.intent;
      const pending = state.pending;
      let settlement;
      if (!pending || pending.intent !== intent || !pending.doc) {
        settlement = {
          status: "unchanged", activation: state.activation, intent,
          revision: state.revision, document: state.doc, renderGeneration: state.editGeneration ?? 0,
        };
      } else {
        state.revision += 1;
        state.doc = pending.doc;
        state.draft = null;
        state.pending = null;
        state.commits.push(state.doc);
        settlement = {
          status: "confirmed", activation: state.activation, intent,
          revision: state.revision, document: state.doc, renderGeneration: state.editGeneration ?? 0,
        };
      }
      state.settled.set(intent, settlement);
      if (state.commitReceiptLost) {
        state.commitReceiptLost = false;
        throw new Error("ipc.receipt_lost");
      }
      return settlement;
    }
    if (name === "prod_gesture_settle_status") {
      const settlement = state.settled.get(args.req.intent);
      return settlement ?? { status: "unknown", activation: state.activation, intent: args.req.intent };
    }
    if (name === "prod_gesture_cancel_intent") {
      if (state.pending && state.pending.intent === args.req.intent) {
        state.pending = null;
        state.draft = null;
      }
      state.settled.set(args.req.intent, {
        status: "cancelled", activation: state.activation, intent: args.req.intent,
      });
      return {};
    }
    if (name === "prod_shaping_adjust_preview") {
      if (state.previewDelay) await delay(state.previewDelay);
      if (state.previewInvokeFailures > 0) {
        state.previewInvokeFailures -= 1;
        throw new Error("service.budget.external");
      }
      const req = args.req;
      const base = state.draft ?? state.doc;
      const refine = JSON.parse(JSON.stringify(base.refine ?? {
        version: 2,
        liquify: { enabled: true, strokes: [], restores: [], freeze: [], freeze_version: 0 },
        shaping: { enabled: true, entries: [] },
      }));
      const part = refine.shaping.entries
        .find((item) => item.entry_id === req.entryId)
        ?.parts.find((item) => item.part_id === req.partId);
      if (!part) return { action: { ok: false, reason: "part_missing", hint: "部位不存在" }, segment: null };
      const nextAmount = req.amount ?? part.params.amount;
      if (Math.abs(Number(nextAmount)) > 0.6) {
        return {
          action: {
            ok: false, reason: "fold_risk",
            hint: "该力度可能折叠或拉伸过度；当前边界与过渡下位移量约不超过 0.25，已保留原值",
            limit: 0.25, revision: state.revision, changed: false,
          },
          segment: null,
        };
      }
      if (req.amount != null) part.params.amount = req.amount;
      if (req.restore != null) part.restore = req.restore;
      if (req.boundary != null) part.geometry.boundary = req.boundary;
      return {
        action: { ok: true, hint: "已核对部位参数", revision: state.revision, changed: false, part },
        segment: refine,
      };
    }
    return {};
  };
  const controller = createGestureController({
    invoke,
    readActivation: () => state.activation,
    readSourceId: () => "photo-1",
    readEditContext: () => state.editContext,
    requestPreview: () => {
      state.previews += 1;
      if (state.previewFailures > 0) {
        state.previewFailures -= 1;
        return Promise.reject(new Error("service.budget.preview_frame"));
      }
      return Promise.resolve();
    },
    requestClearFrame: () => {},
    onDraft: (receipt) => {
      if (receipt.draft != null) state.draft = receipt.draft;
    },
    onConfirmed: (result) => {
      if (result.activation !== state.activation) return;
      if (result.revision != null) state.revision = result.revision;
      if (result.document != null) state.doc = result.document;
      state.draft = null;
    },
    onSettled: (result) => {
      if (result.status === "cancelled" || result.status === "rejected") state.draft = null;
    },
    onError: () => {},
  });
  const requestPreview = () => {
    state.previews += 1;
    if (state.previewFailures > 0) {
      state.previewFailures -= 1;
      return Promise.reject(new Error("service.budget.preview_frame")).catch(() => undefined);
    }
    return Promise.resolve();
  };
  const workspace = createPortraitWorkspace({
    document: doc,
    invoke,
    readContext: () => ({
      portraitSegment: state.draft?.portrait ?? state.doc?.portrait ?? null,
      refineSegment: state.draft?.refine ?? state.doc?.refine ?? null,
      doc: state.draft ?? state.doc,
      activationId: state.activation,
      revision: state.revision,
      sourceHex: "aa",
      compare: false,
    }),
    status: () => {},
    clearError: () => {},
    fail: (message) => { state.lastFail = message; },
    applyRevision: (out, act) => {
      if (act !== state.activation || out.revision < state.revision) return false;
      if (out.revision != null) state.revision = out.revision;
      if (out.document) state.doc = out.document;
      if (!controller.activeGesture) state.draft = null;
      return true;
    },
    requestPreview,
    refreshStatus: () => {},
    drawOverlay: () => {},
    applyPatches: (patches, opts) => controller.apply(patches, opts),
    ensureGesture: () => controller.ensure(),
    finishGesture: () => controller.finish(),
    cancelGesture: () => controller.cancel(),
    awaitSettleDecision: () => controller.awaitSettleDecision(),
    readSampledItems: () => [],
    setObserve: () => {},
    readObserve: () => "",
  });
  return { doc, nodes, calls, state, controller, workspace };
}

function paramInput(nodes, key) {
  const row = findDeep(nodes.get("pw-params"), (node) => node.dataset?.param === key);
  assert.ok(row, `应找到参数行 ${key}`);
  return row.children[1].children[0];
}

test("V4-17/14 肤质滑杆：慢开始与连续反向只开始一次、只确认一次末值", async () => {
  const h = createHarness({ state: { beginDelay: 25 } });
  h.workspace.setVisible(true);
  const input = paramInput(h.nodes, "portrait.texture.smooth");
  input.fire("pointerdown");
  for (const value of ["0.8", "0.5", "0.2", "0.7"]) {
    input.value = value;
    input.fire("input");
  }
  input.fire("pointerup");
  await wait(140);
  assert.equal(h.state.begins, 1, "慢开始期间只登记一次");
  assert.equal(h.state.commits.length, 1, "松手只确认一次");
  assert.equal(h.state.doc.portrait.entries[0].texture.smooth, 0.7, "末值生效");
  assert.equal(h.state.revision, 3);
});

test("V4-17/14 肤质滑杆：回执丢失按原身份查回结算，不重复写历史", async () => {
  const h = createHarness({ state: { commitReceiptLost: true } });
  h.workspace.setVisible(true);
  const input = paramInput(h.nodes, "portrait.texture.smooth");
  input.fire("pointerdown");
  input.value = "0.65";
  input.fire("input");
  await wait(10);
  input.fire("pointerup");
  await wait(80);
  assert.ok(h.calls.some(([name]) => name === "prod_gesture_settle_status"), "回执丢失后查询结算");
  assert.equal(h.calls.filter(([name]) => name === "prod_gesture_commit_intent").length, 1);
  assert.equal(h.state.commits.length, 1, "只产生一步历史");
  assert.equal(h.state.doc.portrait.entries[0].texture.smooth, 0.65);
  assert.equal(await h.controller.retryUncertain(), null, "查回后不再未明");
});

test("V4-17/14 肤质滑杆：松手立刻换人后按原目标结算，下一笔取有效基线", async () => {
  const h = createHarness({ state: { commitDelay: 35 } });
  h.workspace.setVisible(true);
  const first = paramInput(h.nodes, "portrait.texture.smooth");
  first.fire("pointerdown");
  first.value = "0.7";
  first.fire("input");
  await wait(5);
  first.fire("pointerup");
  // 松手后立即切到第二人并开始下一笔（前一确认仍在途）。
  h.nodes.get("pw-people").children[1].fire("click");
  const second = paramInput(h.nodes, "portrait.texture.smooth");
  second.fire("pointerdown");
  second.value = "0.4";
  second.fire("input");
  second.fire("pointerup");
  await wait(260);
  assert.equal(h.state.commits.length, 2, "两次手势各确认一次");
  const entries = h.state.doc.portrait.entries;
  assert.equal(entries.find((item) => item.entry_id === "e1").texture.smooth, 0.7, "原目标按原意图结算");
  assert.equal(entries.find((item) => item.entry_id === "e2").texture.smooth, 0.4, "下一笔基于已确认修订");
  assert.equal(h.state.revision, 4);
});

test("V4-17/14 肤质滑杆：取消、应用失败与预览预算失败后仍可继续操作", async () => {
  const h = createHarness();
  h.workspace.setVisible(true);
  // 指针取消：清草稿不确认。
  const input = paramInput(h.nodes, "portrait.texture.smooth");
  input.fire("pointerdown");
  input.value = "0.9";
  input.fire("input");
  await wait(15);
  input.fire("pointercancel");
  await wait(30);
  assert.equal(h.state.commits.length, 0, "取消不写历史");
  assert.equal(h.state.doc.portrait.entries[0].texture.smooth, 0.3);

  // 首批应用失败（预算挤占）：保留旧值，可继续下一次操作。
  h.state.applyFailures = 1;
  input.value = "0.8";
  input.fire("input");
  await wait(25);
  assert.match(h.state.lastFail, /budget|service/);
  assert.equal(h.state.commits.length, 0);
  assert.equal(h.state.doc.portrait.entries[0].texture.smooth, 0.3);

  // 预览帧预算失败不丢末值；预算释放后下一次操作与预览恢复。
  h.state.lastFail = "";
  h.state.previewFailures = 2;
  input.fire("pointerdown");
  input.value = "0.6";
  input.fire("input");
  await wait(15);
  input.fire("pointerup");
  await wait(60);
  assert.equal(h.state.commits.length, 1, "预览失败仍一次确认末值");
  assert.equal(h.state.doc.portrait.entries[0].texture.smooth, 0.6);
  assert.equal(h.state.lastFail, "");
  const before = h.state.previews;
  await h.controller.awaitSettleDecision();
  h.workspace.setVisible(true);
  await wait(10);
  assert.ok(h.state.previews >= before);
});

test("V4-17/14 部位参数：慢开始与连续反向一次确认；折叠风险保留原值", async () => {
  const h = createHarness({ doc: shapeDoc(), state: { beginDelay: 25 } });
  h.workspace.setVisible(true);
  h.workspace.setCategory("faceShape");
  const input = paramInput(h.nodes, "portrait.shape.jaw");
  input.fire("pointerdown");
  for (const value of ["0.5", "0.2", "0.4"]) {
    input.value = value;
    input.fire("input");
  }
  input.fire("change");
  await wait(150);
  assert.equal(h.state.begins, 1);
  assert.equal(h.state.commits.length, 1);
  const jaw = h.state.doc.refine.shaping.entries[0].parts[0];
  assert.equal(jaw.params.amount, 0.4);

  // 折叠风险：预检拒绝、提示上限、保留原值，不产生新历史。
  const hintNode = () => findById(h.nodes.get("pw-params"), "pw-shape-hint");
  const afterFirst = h.state.revision;
  const risk = paramInput(h.nodes, "portrait.shape.jaw");
  risk.value = "0.9";
  risk.fire("input");
  risk.fire("change");
  await wait(80);
  assert.equal(h.state.commits.length, 1, "折叠风险不提交");
  assert.equal(h.state.revision, afterFirst);
  assert.equal(h.state.doc.refine.shaping.entries[0].parts[0].params.amount, 0.4);
  assert.match(hintNode().textContent, /折叠|0\.25/);
  // 继续操作：合法值仍可提交一次。
  const ok = paramInput(h.nodes, "portrait.shape.jaw");
  ok.value = "0.3";
  ok.fire("input");
  ok.fire("change");
  await wait(80);
  assert.equal(h.state.commits.length, 2);
  assert.equal(h.state.doc.refine.shaping.entries[0].parts[0].params.amount, 0.3);
});

test("V4-17/14 部位参数：回执丢失与松手换人后的有效基线", async () => {
  const h = createHarness({ doc: shapeDoc(), state: { commitDelay: 30 } });
  h.workspace.setVisible(true);
  h.workspace.setCategory("faceShape");
  h.state.commitReceiptLost = true;
  const input = paramInput(h.nodes, "portrait.shape.jaw");
  input.value = "0.5";
  input.fire("input");
  input.fire("change");
  await wait(100);
  assert.ok(h.calls.some(([name]) => name === "prod_gesture_settle_status"));
  assert.equal(h.state.commits.length, 1);
  assert.equal(h.state.doc.refine.shaping.entries[0].parts[0].params.amount, 0.5);

  // 松手后立刻切到第二人并调其部位：第一人先结算，第二笔基于已确认修订。
  const first = paramInput(h.nodes, "portrait.shape.jaw");
  first.value = "0.2";
  first.fire("input");
  await wait(5);
  first.fire("change");
  h.nodes.get("pw-people").children[1].fire("click");
  const second = paramInput(h.nodes, "portrait.shape.jaw");
  second.value = "0.35";
  second.fire("input");
  second.fire("change");
  await wait(260);
  assert.equal(h.state.commits.length, 3);
  const entries = h.state.doc.refine.shaping.entries;
  assert.equal(entries.find((item) => item.entry_id === "se1").parts[0].params.amount, 0.2);
  assert.equal(entries.find((item) => item.entry_id === "se2").parts[0].params.amount, 0.35);
});

test("V4-17/14 部位参数：预检失败后可继续，取消草稿不写历史", async () => {
  const h = createHarness({ doc: shapeDoc() });
  h.workspace.setVisible(true);
  h.workspace.setCategory("faceShape");
  h.state.previewInvokeFailures = 1;
  const input = paramInput(h.nodes, "portrait.shape.jaw");
  input.value = "0.4";
  input.fire("input");
  input.fire("change");
  await wait(80);
  assert.equal(h.state.commits.length, 0, "预检失败不提交");
  assert.match(h.state.lastFail, /budget|service/);
  const retry = paramInput(h.nodes, "portrait.shape.jaw");
  retry.value = "0.45";
  retry.fire("input");
  retry.fire("change");
  await wait(80);
  assert.equal(h.state.commits.length, 1);
  assert.equal(h.state.doc.refine.shaping.entries[0].parts[0].params.amount, 0.45);

  // 未松手切类别：取消未确认草稿，下一次仍可提交。
  const cancel = paramInput(h.nodes, "portrait.shape.jaw");
  cancel.value = "0.5";
  cancel.fire("input");
  await wait(15);
  h.workspace.setCategory("texture");
  await wait(30);
  assert.equal(h.state.commits.length, 1, "取消草稿不写历史");
  assert.equal(h.state.doc.refine.shaping.entries[0].parts[0].params.amount, 0.45);
  h.workspace.setCategory("faceShape");
  const again = paramInput(h.nodes, "portrait.shape.jaw");
  again.value = "0.25";
  again.fire("input");
  again.fire("change");
  await wait(80);
  assert.equal(h.state.commits.length, 2);
  assert.equal(h.state.doc.refine.shaping.entries[0].parts[0].params.amount, 0.25);
});

function makeRefineDoc() {
  const nodes = new Map();
  const doc = {
    activeElement: null,
    createElement(tag) { return makeNode(tag); },
    getElementById(id) {
      if (!nodes.has(id)) nodes.set(id, makeNode("div"));
      return nodes.get(id);
    },
    querySelectorAll() { return []; },
  };
  return { doc, nodes };
}

test("V4-17/14 形变笔迹：慢开始合并末笔、回执丢失查回、取消后继续", async () => {
  const { doc } = makeRefineDoc();
  const calls = [];
  const state = {
    revision: 3,
    doc: { refine: emptySegment() },
    draft: null,
    pending: null,
    settled: new Map(),
    commits: [],
    begins: 0,
    beginDelay: 25,
    applyDelay: 10,
    commitReceiptLost: false,
    previewFailures: 0,
    previews: 0,
    lastFail: "",
  };
  const delay = (ms, value) => new Promise((resolve) => setTimeout(() => resolve(value), ms));
  const invoke = async (name, args = {}) => {
    calls.push([name, args]);
    if (name === "prod_refine_diagnostics") return [];
    if (name === "prod_gesture_begin_intent") {
      if (state.beginDelay) await delay(state.beginDelay);
      state.begins += 1;
      state.token = { session: 1, gesture: args.req.intent };
      state.pending = { intent: args.req.intent, seq: 0, doc: null };
      return state.token;
    }
    if (name === "prod_gesture_apply_intent") {
      if (state.applyDelay) await delay(state.applyDelay);
      const req = args.req;
      let base = state.pending?.doc ?? state.draft ?? state.doc;
      for (const patch of req.patches) {
        if (patch.kind === "refine") base = { ...base, refine: JSON.parse(patch.segmentJson) };
      }
      state.pending = { intent: req.intent, seq: req.seq, doc: base };
      state.draft = base;
      return { draft: base, renderGeneration: 1 };
    }
    if (name === "prod_gesture_commit_intent") {
      const intent = args.req.intent;
      const pending = state.pending;
      let settlement;
      if (!pending || pending.intent !== intent || !pending.doc) {
        settlement = {
          status: "unchanged", activation: 1, intent,
          revision: state.revision, document: state.doc, renderGeneration: 1,
        };
      } else {
        state.revision += 1;
        state.doc = pending.doc;
        state.draft = null;
        state.pending = null;
        state.commits.push(state.doc);
        settlement = {
          status: "confirmed", activation: 1, intent,
          revision: state.revision, document: state.doc, renderGeneration: 1,
        };
      }
      state.settled.set(intent, settlement);
      if (state.commitReceiptLost) {
        state.commitReceiptLost = false;
        throw new Error("ipc.receipt_lost");
      }
      return settlement;
    }
    if (name === "prod_gesture_settle_status") {
      return state.settled.get(args.req.intent) ?? { status: "unknown", activation: 1, intent: args.req.intent };
    }
    if (name === "prod_gesture_cancel_intent") {
      if (state.pending && state.pending.intent === args.req.intent) {
        state.pending = null;
        state.draft = null;
      }
      state.settled.set(args.req.intent, { status: "cancelled", activation: 1, intent: args.req.intent });
      return {};
    }
    return {};
  };
  const controller = createGestureController({
    invoke,
    readActivation: () => 1,
    readSourceId: () => "photo-1",
    readEditContext: () => 1,
    requestPreview: () => {
      state.previews += 1;
      if (state.previewFailures > 0) {
        state.previewFailures -= 1;
        return Promise.reject(new Error("service.budget.preview_frame"));
      }
      return Promise.resolve();
    },
    requestClearFrame: () => {},
    onDraft: (receipt) => { if (receipt.draft != null) state.draft = receipt.draft; },
    onConfirmed: (result) => {
      if (result.revision != null) state.revision = result.revision;
      if (result.document != null) state.doc = result.document;
      state.draft = null;
    },
    onSettled: (result) => {
      if (result.status === "cancelled" || result.status === "rejected") state.draft = null;
    },
  });
  const refine = createRefineController({
    document: doc,
    invoke,
    status: () => {},
    fail: (message) => { state.lastFail = message; },
    applyRevision: (out) => {
      if (out?.document) state.doc = out.document;
      if (out?.revision != null) state.revision = out.revision;
      return true;
    },
    applyDraft: (segment) => controller.apply([{ kind: "refine", segmentJson: JSON.stringify(segment) }]),
    finishDraft: () => controller.finish(),
    cancelDraft: () => controller.cancel(),
    onCompare: () => {},
    requestPreview: () => {},
    requestOverlay: () => {},
    requestMarking: () => {},
    readActivation: () => 1,
    readRevision: () => state.revision,
    readSegment: () => state.doc?.refine ?? null,
    selectedCandidate: () => null,
  });
  refine.setVisible(true);
  refine.setTab("liquify");
  refine.setBrush("push");

  // 慢开始 + 预览帧预算失败：连续两笔草稿只登记一次，松手确认末笔。
  state.previewFailures = 2;
  refine.beginStroke();
  const firstDraft = refine.previewStroke(
    [{ x: 12, y: 24 }, { x: 20, y: 24 }],
    state.doc.refine,
    { size: 6, strength: 0.4, softness: 0 },
    "push",
  );
  void controller.apply([{ kind: "refine", segmentJson: JSON.stringify(firstDraft) }]);
  await wait(25);
  const finalDraft = refine.previewStroke(
    [{ x: 20, y: 24 }, { x: 12, y: 24 }],
    state.doc.refine,
    { size: 6, strength: 0.4, softness: 0 },
    "push",
  );
  void controller.apply([{ kind: "refine", segmentJson: JSON.stringify(finalDraft) }]);
  await wait(25);
  await controller.finish();
  await wait(120);
  assert.equal(state.begins, 1, "只登记一次意图");
  assert.equal(state.commits.length, 1, "只确认一次");
  assert.ok(state.previews > 0, "预览帧预算失败仍不阻断笔迹确认");
  assert.deepEqual(
    state.doc.refine.liquify.strokes[0].anchors,
    finalDraft.liquify.strokes[0].anchors,
    "末笔完整写入",
  );
  refine.cancelStroke();

  // 回执丢失：按原意图查回结算，不重复写入。
  state.commitReceiptLost = true;
  refine.beginStroke();
  const lostDraft = refine.previewStroke(
    [{ x: 16, y: 20 }, { x: 24, y: 28 }],
    state.doc.refine,
    { size: 5, strength: 0.35, softness: 0 },
    "push",
  );
  void controller.apply([{ kind: "refine", segmentJson: JSON.stringify(lostDraft) }]);
  await controller.finish();
  await wait(80);
  assert.ok(calls.some(([name]) => name === "prod_gesture_settle_status"));
  assert.equal(state.commits.length, 2);
  assert.equal(state.doc.refine.liquify.strokes.length, 2);
  assert.equal(state.lastFail, "");
  refine.cancelStroke();

  // 未确认草稿取消：不写历史，下一笔可继续。
  refine.beginStroke();
  const cancelledDraft = refine.previewStroke(
    [{ x: 10, y: 30 }, { x: 22, y: 30 }],
    state.doc.refine,
    { size: 4, strength: 0.3, softness: 0 },
    "push",
  );
  void controller.apply([{ kind: "refine", segmentJson: JSON.stringify(cancelledDraft) }]);
  await wait(20);
  await controller.cancel();
  refine.cancelStroke();
  await wait(30);
  assert.equal(state.commits.length, 2, "取消不写历史");
  assert.equal(state.doc.refine.liquify.strokes.length, 2);

  refine.beginStroke();
  const nextDraft = refine.previewStroke(
    [{ x: 18, y: 18 }, { x: 28, y: 26 }],
    state.doc.refine,
    { size: 5, strength: 0.4, softness: 0 },
    "push",
  );
  void controller.apply([{ kind: "refine", segmentJson: JSON.stringify(nextDraft) }]);
  await controller.finish();
  await wait(80);
  assert.equal(state.commits.length, 3, "取消后可继续操作");
  assert.equal(state.doc.refine.liquify.strokes.length, 3);
});
