// C17 · 美妆右栏与草稿手势的纯逻辑回归。
import assert from "node:assert/strict";
import test from "node:test";
import { confirmParams, createMakeupController, makeupStrength } from "../../src/develop/makeup_controller.js";

function element() {
  const listeners = {};
  return {
    hidden: true,
    disabled: false,
    value: "0",
    textContent: "",
    dataset: {},
    addEventListener(name, fn) {
      listeners[name] = fn;
    },
    fire(name, event) {
      return listeners[name]?.(event);
    },
    replaceChildren(...children) {
      this.children = children;
    },
    matches() {
      return false;
    },
  };
}

function mockDom() {
  const ids = [
    "makeup-controls", "makeup-detect", "makeup-apply", "makeup-disable", "makeup-candidates",
    "makeup-status", "makeup-lip", "makeup-lip-out", "makeup-blush", "makeup-blush-out",
    "makeup-reset-lip", "makeup-reset-blush",
  ];
  const elements = Object.fromEntries(ids.map((id) => [id, element()]));
  return {
    getElementById: (id) => elements[id] ?? null,
    createElement: () => element(),
    activeElement: null,
    elements,
  };
}

const slot = {
  object_id: "makeup-1",
  provider_version: "vision",
  person_range_id: "range-1",
  interpretation: 1,
  lip_available: false,
  blush_available: true,
  params: { lip: 0.6, blush: 0.2 },
};

test("confirmParams 不静默清除不可用的非零部位", () => {
  const params = confirmParams(slot, { parts: ["blush"] }, 0.5, 0.9);
  assert.equal(params.lip, 0.6);
  assert.equal(params.blush, 0.9);
  assert.equal(makeupStrength(slot, "blush"), 0.2);
});

test("部分可用的候选只开放可用部位，且确认前不改修订", async () => {
  const doc = mockDom();
  const calls = [];
  let currentSlot = null;
  const controller = createMakeupController({
    document: doc,
    invoke: async (name, req) => {
      calls.push([name, req]);
      if (name === "prod_makeup_detect") {
        return {
          candidates: [{ handle: "makeup-1", parts: ["blush"], x0: 1, y0: 2, x1: 9, y1: 8 }],
          reason: "",
        };
      }
      throw new Error(`unexpected ${name}`);
    },
    readContext: () => ({ activationId: 4, makeupSlot: currentSlot, serviceFrozen: false }),
    status: () => {},
    clearError: () => {},
    fail: (message) => {
      throw new Error(message);
    },
    applyRevision: () => true,
    requestPreview: () => {},
    refreshStatus: () => {},
    drawOverlay: () => {},
  });
  controller.setVisible(true);
  await doc.elements["makeup-detect"].fire("click");
  assert.equal(doc.elements["makeup-lip"].disabled, true);
  assert.equal(doc.elements["makeup-blush"].disabled, false);
  assert.equal(doc.elements["makeup-apply"].disabled, false);
  assert.deepEqual(controller.overlay()?.rect, { x0: 1, y0: 2, x1: 9, y1: 8 });
  assert.equal(calls.length, 1);
});

test("一次拖动只提交一个修订，离开会取消未提交手势", async () => {
  const doc = mockDom();
  const calls = [];
  const confirmed = {
    ...slot,
    lip_available: true,
    params: { lip: 0.2, blush: 0.2 },
  };
  const controller = createMakeupController({
    document: doc,
    invoke: async (name, req) => {
      calls.push([name, req]);
      if (name === "prod_makeup_gesture_begin") return { session: 1, gesture: 7 };
      if (name === "prod_makeup_gesture_commit") {
        return { revision: 5, changed: true, document: { makeup: confirmed }, renderGeneration: 9 };
      }
      if (name === "prod_makeup_gesture_cancel") return { draft: "cancelled" };
      return {};
    },
    readContext: () => ({ activationId: 4, makeupSlot: confirmed, serviceFrozen: false }),
    status: () => {},
    clearError: () => {},
    fail: (message) => {
      throw new Error(message);
    },
    applyRevision: () => true,
    requestPreview: () => {},
    refreshStatus: () => {},
    drawOverlay: () => {},
  });
  controller.setVisible(true);
  doc.elements["makeup-lip"].value = "55";
  await doc.elements["makeup-lip"].fire("input");
  await new Promise((resolve) => setImmediate(resolve));
  await doc.elements["makeup-lip"].fire("change");
  assert.deepEqual(
    calls.map(([name]) => name),
    ["prod_makeup_gesture_begin", "prod_makeup_gesture_draft", "prod_makeup_gesture_commit"],
  );
  assert.equal(calls[2][1].req.token.gesture, 7);

  doc.elements["makeup-lip"].value = "80";
  await doc.elements["makeup-lip"].fire("input");
  await new Promise((resolve) => setImmediate(resolve));
  await controller.setVisible(false);
  assert.equal(
    calls.at(-1)[0],
    "prod_makeup_gesture_cancel",
    "离开必须撤销未提交草稿，不写新修订",
  );
  assert.equal(controller.overlay(), null);
});
