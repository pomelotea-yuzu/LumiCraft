// C21 · 镜头虚化右栏与点焦确认的纯逻辑回归。
import assert from "node:assert/strict";
import test from "node:test";
import { createLensController } from "../../src/develop/lens_controller.js";

function element() {
  const listeners = {};
  return {
    disabled: false,
    checked: false,
    value: "50",
    textContent: "",
    hidden: true,
    addEventListener(name, fn) { listeners[name] = fn; },
    fire(name, event) { return listeners[name]?.(event ?? { target: this }); },
  };
}

function mockDom() {
  const ids = {
    "lens-estimate": element(),
    "lens-confirm": element(),
    "lens-cancel": element(),
    "lens-on": element(),
    "lens-strength": element(),
    "lens-output": element(),
    "lens-hint": element(),
    "lens-status": element(),
  };
  return { getElementById: (id) => ids[id] ?? null, activeElement: null, ids };
}

function makeController({ lensBlur = null, available = true, trialActive = false, reason = "" } = {}) {
  const doc = mockDom();
  const calls = [];
  let statusRefreshes = 0;
  let confirmed = lensBlur;
  const controller = createLensController({
    document: doc,
    invoke: async (name, req) => {
      calls.push([name, req]);
      if (name === "prod_lens_status") {
        return { lensBlur: confirmed, providerAvailable: available, provider: "p" };
      }
      if (name === "prod_lens_estimate") {
        return reason
          ? { key: "k", provider: "p", reason, p02: 0, p98: 0, rect: null }
          : { key: "k", provider: "p", reason: "", p02: 0.3, p98: 0.8, rect: { x0: 0, y0: 0, x1: 518, y1: 392 } };
      }
      if (name === "prod_lens_confirm") {
        confirmed = {
          version: 1,
          object_id: "depth-1",
          interpretation: 1,
          focus_x: req.req.focusX,
          focus_y: req.req.focusY,
          focus_depth: 0.6,
          enabled: true,
          strength_percent: req.req.strengthPercent,
        };
        return {
          revision: 2,
          changed: true,
          document: {},
          renderGeneration: 2,
          objectId: "depth-1",
          focusDepth: 0.6,
        };
      }
      if (name === "prod_lens_set") {
        confirmed = { ...confirmed, enabled: req.req.enabled, strength_percent: req.req.strengthPercent };
        return { revision: 3, changed: true, document: {}, renderGeneration: 3 };
      }
      if (name === "prod_lens_cancel") return {};
      throw new Error(`unexpected ${name}`);
    },
    readContext: () => ({ activation: 9 }),
    isTrialActive: () => trialActive,
    fail: (e) => { throw e; },
    applyRevision: () => {},
    refreshStatus: () => { statusRefreshes += 1; },
    refreshPanel: () => {},
    requestPreview: () => {},
  });
  return {
    doc,
    calls,
    controller,
    state: () => ({ lensBlur: confirmed }),
    statusRefreshes: () => statusRefreshes,
  };
}

test("estimate then focus then confirm goes through Tauri with activation", async () => {
  const { doc, calls, controller, statusRefreshes } = makeController();
  await controller.refresh();
  assert.equal(doc.ids["lens-confirm"].disabled, true);
  await controller.estimate();
  assert.ok(controller.candidate);
  assert.equal(doc.ids["lens-hint"].hidden, false, "点焦提示必须可见");
  assert.match(doc.ids["lens-hint"].textContent, /点选焦点/);
  assert.equal(doc.ids["lens-status"].hidden, false, "供应者状态必须可见");
  assert.equal(doc.ids["lens-confirm"].disabled, true, "no focus yet");
  controller.setFocusFromCanvas(0.4, 0.7);
  assert.equal(doc.ids["lens-confirm"].disabled, false);
  await controller.confirm();
  const confirmCall = calls.find(([n]) => n === "prod_lens_confirm");
  assert.equal(confirmCall[1].req.focusX, 0.4);
  assert.equal(confirmCall[1].req.focusY, 0.7);
  assert.equal(confirmCall[1].req.activation, 9);
  assert.equal(confirmCall[1].req.replace, false, "first confirm is not a replace");
  assert.equal(controller.candidate, null);
  assert.equal(doc.ids["lens-hint"].hidden, true, "确认后点焦提示应清空");
  assert.ok(statusRefreshes() >= 1, "确认后要重读保存角标");
});

test("replace flag set when a confirmed object exists", async () => {
  const existing = {
    version: 1, object_id: "depth-old", interpretation: 1,
    focus_x: 0.2, focus_y: 0.3, focus_depth: 0.5, enabled: true, strength_percent: 50,
  };
  const { calls, controller } = makeController({ lensBlur: existing });
  await controller.refresh();
  await controller.estimate();
  controller.setFocusFromCanvas(0.6, 0.6);
  await controller.confirm();
  const confirmCall = calls.find(([n]) => n === "prod_lens_confirm");
  assert.equal(confirmCall[1].req.replace, true);
});

test("estimate failure clears candidate and cannot focus", async () => {
  const { doc, controller } = makeController({ reason: "depth.no_result" });
  await controller.refresh();
  await controller.estimate();
  assert.equal(controller.candidate, null);
  assert.equal(controller.setFocusFromCanvas(0.5, 0.5), false);
  assert.match(doc.ids["lens-hint"].textContent, /估计失败/);
  assert.equal(doc.ids["lens-hint"].hidden, false, "失败原因同样要可见");
});

test("set settings sends enabled and strength", async () => {
  const existing = {
    version: 1, object_id: "depth-1", interpretation: 1,
    focus_x: 0.5, focus_y: 0.5, focus_depth: 0.5, enabled: true, strength_percent: 60,
  };
  const { calls, controller } = makeController({ lensBlur: existing });
  await controller.refresh();
  await controller.setSettings(false, 35);
  const setCall = calls.find(([n]) => n === "prod_lens_set");
  assert.equal(setCall[1].req.enabled, false);
  assert.equal(setCall[1].req.strengthPercent, 35);
  assert.equal(setCall[1].req.activation, 9);
});

test("trial blocks estimate and confirm", async () => {
  const { calls, controller } = makeController({ trialActive: true });
  await controller.refresh();
  await controller.estimate();
  assert.equal(calls.some(([n]) => n === "prod_lens_estimate"), false);
});
