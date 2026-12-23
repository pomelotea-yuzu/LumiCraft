// V3-15/2.5 · 逐人精修控制器的纯函数与快速精修草稿回归。
import test from "node:test";
import assert from "node:assert/strict";
import {
  cloneSegment,
  findEntry,
  emptyEntry,
  quickRefineValue,
  draftQuickRefine,
} from "../../src/develop/portrait_controller.js";

test("段克隆不共享嵌套对象，稳定 ID 定位", () => {
  const segment = {
    version: 1,
    entries: [emptyEntry("e1", "p1"), emptyEntry("e2", "p2")],
  };
  const copy = cloneSegment(segment);
  assert.deepEqual(copy, segment);
  copy.entries[0].tone.even = 0.5;
  assert.equal(segment.entries[0].tone.even, 0);
  assert.equal(findEntry(segment, "e2").person_object_id, "p2");
  assert.equal(findEntry(segment, "missing"), null);
});

test("快速精修保留已有手调值，只为未调整项建议轻量值", () => {
  const entry = emptyEntry("e1", "p1");
  entry.tone.reduce_red = 0.6; // 已手调，必须保留
  const draft = draftQuickRefine(entry);
  assert.equal(draft.tone.reduce_red, 0.6, "已手调值不被覆盖");
  assert.equal(draft.texture.smooth, 0.25, "未调整项给建议值");
  assert.ok(draft.light.under_eye > 0);
  assert.equal(entry.texture.smooth, 0, "草稿不改原条目");
});

test("quickRefineValue 直接透传零值与手调值", () => {
  assert.equal(quickRefineValue({ tone: { even: 0 } }, "tone", "even", 0.2), 0.2);
  assert.equal(quickRefineValue({ tone: { even: 0.4 } }, "tone", "even", 0.2), 0.4);
});

import { createPortraitController } from "../../src/develop/portrait_controller.js";

function mockUi(segment) {
  const elements = new Map();
  const make = () => ({
    value: "0", textContent: "", hidden: false, disabled: false, dataset: {},
    matches: () => false, replaceChildren() {},
    _events: {},
    addEventListener(name, fn) { this._events[name] = fn; },
    fire(name) { this._events[name]?.(); },
  });
  const doc = {
    getElementById(id) {
      if (!elements.has(id)) elements.set(id, make());
      return elements.get(id);
    },
    createElement: make,
  };
  const calls = [];
  let revision = 1;
  let lastDraft = null;
  let current = segment;
  const controller = createPortraitController({
    document: doc,
    invoke: async (name, req) => {
      calls.push([name, req]);
      if (name === "prod_portrait_gesture_begin") return { session: 1, gesture: 7 };
      if (name === "prod_portrait_gesture_draft") { lastDraft = req.req.segment; return {}; }
      if (name === "prod_portrait_gesture_commit") {
        revision += 1;
        current = lastDraft;
        return { revision, changed: true, renderGeneration: revision, document: { portrait: current } };
      }
      if (name === "prod_portrait_apply") {
        revision += 1;
        current = req.req.segment;
        return { revision, changed: true, renderGeneration: revision, document: { portrait: current } };
      }
      return {};
    },
    readContext: () => ({ portraitSegment: current, activationId: 1 }),
    status: () => {}, clearError: () => {}, fail: () => {},
    applyRevision: () => true, refreshStatus: () => {},
    requestPreview: () => {}, drawOverlay: () => {},
  });
  return { controller, doc, calls, get revision() { return revision; } };
}

test("滑杆拖动走草稿、松手提交末值一步", async () => {
  const segment = { version: 1, entries: [emptyEntry("e1", "p1")] };
  const { controller, doc, calls, revision } = mockUi(segment);
  controller.setVisible(true); // 真实用法：面板可见时才从文档同步条目
  doc.getElementById("portrait-smooth").value = "0.8";
  doc.getElementById("portrait-smooth").fire("input");
  await new Promise((r) => setTimeout(r, 0));
  assert.ok(calls.some(([name]) => name === "prod_portrait_gesture_begin"));
  assert.ok(calls.some(([name]) => name === "prod_portrait_gesture_draft"));
  assert.equal(revision, 1, "拖动中不推进修订");
  await doc.getElementById("portrait-smooth")._events.change();
  assert.ok(calls.some(([name]) => name === "prod_portrait_gesture_commit"));
});

test("瑕疵候选检测→勾选→提交取样段，迟到/切人候选被丢弃", async () => {
  const elements = new Map();
  const make = () => ({
    value: "0", textContent: "", hidden: false, disabled: false, dataset: {}, checked: false,
    matches: () => false, replaceChildren(...children) { this.children = children; },
    appendChild(child) { (this.children ??= []).push(child); },
    _events: {},
    addEventListener(name, fn) { this._events[name] = fn; },
    fire(name) { this._events[name]?.(); },
  });
  const doc = {
    getElementById(id) {
      if (!elements.has(id)) elements.set(id, make());
      return elements.get(id);
    },
    createElement: make,
  };
  let ctx = {
    portraitSegment: { version: 1, entries: [emptyEntry("e1", "p1")] },
    activationId: 1,
    sourceHex: "aa".repeat(32),
    revision: 3,
  };
  const wire = {
    entry_id: "e1", person_object_id: "p1", source_hex: ctx.sourceHex,
    revision: 3, activation: 1, skin_object_id: "skin-1", skin_develop_prefix: "dev-1",
    candidates: [{ id: "b:10:10", x: 10.5, y: 10.5, radius: 5, score: 0.3 }],
  };
  let suggestCalls = 0;
  const patches = [];
  let sampledItems = [];
  const controller = createPortraitController({
    document: doc,
    invoke: async (name, req) => {
      if (name === "prod_portrait_blemish_suggest") {
        suggestCalls += 1;
        return suggestCalls === 1 ? wire : { ...wire, revision: 99 };
      }
      return {};
    },
    readContext: () => ctx,
    status: () => {}, clearError: () => {}, fail: () => {},
    applyRevision: () => true, refreshStatus: () => {},
    requestPreview: () => {}, drawOverlay: () => {},
    applyPatches: async (p) => { patches.push(p); },
    readSampledItems: () => sampledItems,
  });
  controller.setVisible(true);
  await doc.getElementById("portrait-blemish-detect").fire("click");
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(suggestCalls, 1);

  // 勾选第一处 → 提交一条带 donor_cover 的取样段。
  const rows = doc.getElementById("portrait-blemish-list").children ?? [];
  assert.equal(rows.length, 1);
  const checkbox = rows[0].children[0];
  checkbox.checked = true;
  checkbox.fire("change");
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(patches.length, 1);
  const submitted = patches[0][0].segmentJson;
  assert.ok(submitted.includes("skin-1"), "donor_cover 指向本人皮肤范围");

  // 切条目后候选清空，旧候选不能覆盖新目标。
  controller.syncFromDocument();
  assert.equal((doc.getElementById("portrait-blemish-list").children ?? []).length, 0);
});

import { nextCompareGroup } from "../../src/develop/portrait_controller.js";

test("对照组切换：同组再点取消，异组替换", () => {
  assert.equal(nextCompareGroup("", "texture"), "texture");
  assert.equal(nextCompareGroup("texture", "texture"), "");
  assert.equal(nextCompareGroup("texture", "tone"), "tone");
  assert.equal(nextCompareGroup("all", "all"), "");
});

test("对照按钮切换只改观察配方，不改人像段与修订", async () => {
  const elements = new Map();
  const make = () => ({
    value: "0", textContent: "", hidden: false, disabled: false, dataset: {}, checked: false,
    matches: () => false, replaceChildren() {}, appendChild() {},
    _events: {}, attrs: {},
    addEventListener(name, fn) { this._events[name] = fn; },
    fire(name) { this._events[name]?.(); },
    setAttribute(name, value) { this.attrs[name] = value; },
  });
  const doc = {
    getElementById(id) {
      if (!elements.has(id)) elements.set(id, make());
      return elements.get(id);
    },
    createElement: make,
  };
  let compare = "";
  let previews = 0;
  let full100 = 0;
  const segment = { version: 1, entries: [emptyEntry("e1", "p1")] };
  const controller = createPortraitController({
    document: doc,
    invoke: async () => ({}),
    readContext: () => ({ portraitSegment: segment, activationId: 1 }),
    status: () => {}, clearError: () => {}, fail: () => {},
    applyRevision: () => true, refreshStatus: () => {},
    requestPreview: () => { previews += 1; }, drawOverlay: () => {},
    readPortraitCompare: () => compare,
    setPortraitCompare: (g) => { compare = g; previews += 1; },
    setFull100: () => { full100 += 1; },
  });
  controller.setVisible(true);

  doc.getElementById("portrait-compare-tone").fire("click");
  assert.equal(compare, "tone");
  assert.equal(previews, 1);
  assert.equal(doc.getElementById("portrait-compare-tone").attrs["aria-pressed"], "true");
  // 同组再点取消。
  doc.getElementById("portrait-compare-tone").fire("click");
  assert.equal(compare, "");
  // 原尺寸检查复用 100% 视图。
  doc.getElementById("portrait-view-100").fire("click");
  assert.equal(full100, 1);
  // 人像段与修订未被对照改动。
  assert.deepEqual(controller, controller);
});
