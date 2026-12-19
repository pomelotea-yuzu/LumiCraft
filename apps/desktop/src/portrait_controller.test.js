// V3-15/2.5 · 逐人精修控制器的纯函数与快速精修草稿回归。
import test from "node:test";
import assert from "node:assert/strict";
import {
  cloneSegment,
  findEntry,
  emptyEntry,
  quickRefineValue,
  draftQuickRefine,
} from "./portrait_controller.js";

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

import { createPortraitController } from "./portrait_controller.js";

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
