// V3-20 · 创意风格右栏控制器回归：开关/强度/复位/换序/采用匹配的 IPC 与状态同步。
import assert from "node:assert/strict";
import test from "node:test";
import { DEFAULT_COLOR_ORDER } from "../../src/develop/creative_style_model.js";
import { createCreativeStyleController } from "../../src/develop/creative_style_controller.js";

function element() {
  const listeners = {};
  return {
    hidden: true,
    disabled: false,
    checked: false,
    value: "0",
    textContent: "",
    querySelector() { return null; },
    addEventListener(name, fn) { listeners[name] = fn; },
    fire(name, event) { return listeners[name]?.(event); },
  };
}

function mockDom() {
  const rows = {};
  const keys = [
    "gradient", "duotone", "selective", "split_tone", "film_tone",
    "fade", "vignette", "spot", "leak", "local_light", "soft_focus", "glow_ext", "grain_size",
  ];
  for (const key of keys) {
    const parts = {
      ".creative-on": element(),
      ".creative-strength": element(),
      "output": element(),
      ".creative-reset": element(),
      ".creative-up": element(),
      ".creative-down": element(),
    };
    const row = element();
    row.querySelector = (selector) => parts[selector] ?? null;
    rows[key] = {
      row,
      toggle: parts[".creative-on"],
      slider: parts[".creative-strength"],
      output: parts["output"],
      reset: parts[".creative-reset"],
      up: parts[".creative-up"],
      down: parts[".creative-down"],
    };
  }
  const ids = {
    "creative-trial-hint": element(),
    "creative-status": element(),
  };
  return {
    rows,
    activeElement: null,
    querySelector(selector) {
      const match = /data-creative="(\w+)"/.exec(selector);
      return match ? rows[match[1]].row : null;
    },
    getElementById: (id) => ids[id] ?? null,
  };
}

function harness() {
  const doc = mockDom();
  const calls = [];
  let confirmed = null;
  const ctx = { creativeStyle: null, activationId: 7 };
  const invoke = async (name, req) => {
    calls.push({ name, req });
    if (name === "prod_creative_style_gesture_begin") return { session: 1, gesture: 2 };
    if (name === "prod_creative_style_set" || name === "prod_creative_style_gesture_commit") {
      confirmed = name === "prod_creative_style_set" ? req.req.segment : calls.find((c) => c.name === "prod_creative_style_gesture_draft")?.req.req.segment;
      ctx.creativeStyle = confirmed;
      return { revision: 2, changed: true, document: { creative_style: confirmed }, renderGeneration: 1 };
    }
    return {};
  };
  const controller = createCreativeStyleController({
    document: doc, invoke, readContext: () => ctx,
    isTrialActive: () => false,
    status() {}, fail(error) { throw new Error(error); },
    applyRevision() {}, refreshStatus: async () => {}, refreshPanel: async () => {},
    requestPreview: async () => {},
  });
  controller.bind();
  return { doc, calls, controller, ctx, getConfirmed: () => confirmed };
}

test("开关走一次性确认并把段写回权威上下文", async () => {
  const h = harness();
  h.doc.rows.gradient.toggle.checked = true;
  h.doc.rows.gradient.toggle.fire("change");
  await new Promise((r) => setImmediate(r));
  const set = h.calls.find((c) => c.name === "prod_creative_style_set");
  assert.ok(set);
  assert.equal(set.req.req.segment.color.gradient.component.enabled, true);
  assert.equal(h.ctx.creativeStyle.color.gradient.component.enabled, true);
});

test("强度拖动走手势草稿→提交，松手只确认一次", async () => {
  const h = harness();
  h.doc.rows.fade.slider.fire("pointerdown");
  await new Promise((r) => setImmediate(r));
  h.doc.rows.fade.slider.value = "45";
  h.doc.rows.fade.slider.fire("input");
  await new Promise((r) => setImmediate(r));
  h.doc.rows.fade.slider.fire("pointerup");
  await new Promise((r) => setImmediate(r));
  assert.ok(h.calls.some((c) => c.name === "prod_creative_style_gesture_begin"));
  assert.ok(h.calls.some((c) => c.name === "prod_creative_style_gesture_commit"));
  assert.equal(h.getConfirmed().effects.fade.component.strength_percent, 45);
});

test("换序按钮一次性提交新顺序", async () => {
  const h = harness();
  // 先有一个分项，段才非空（空段会被归一为 null）。
  h.ctx.creativeStyle = {
    version: 1, color_order: DEFAULT_COLOR_ORDER,
    color: { gradient: { component: { enabled: true, strength_percent: 50 } } },
  };
  h.controller.syncFromContext();
  h.doc.rows.gradient.up.fire("click");
  await new Promise((r) => setImmediate(r));
  const set = h.calls.find((c) => c.name === "prod_creative_style_set");
  assert.equal(set.req.req.segment.color_order[1], "style.color.gradient");
});

test("采用匹配合并勾选分项", async () => {
  const h = harness();
  await h.controller.adoptReferenceMatch(
    { interpretation: 2, luminance: { component: { enabled: true, strength_percent: 100 } } },
    { luminance: true, hue: false, saturation: false },
  );
  const set = h.calls.find((c) => c.name === "prod_creative_style_set");
  assert.equal(set.req.req.segment.color.reference_match.luminance.component.strength_percent, 100);
  assert.equal(set.req.req.segment.color.reference_match.hue ?? null, null);
});

test("渐变色标编辑走一次性确认并写回归一化色标", async () => {
  const h = harness();
  h.ctx.creativeStyle = {
    version: 1, color_order: DEFAULT_COLOR_ORDER,
    color: { gradient: {
      component: { enabled: true, strength_percent: 50 },
      range: {},
      stops: [{ position: 0, color: [0, 0, 0] }, { position: 1000, color: [255, 255, 255] }],
    } },
  };
  h.controller.syncFromContext();
  const stops = h.controller.getGradientStops("gradient");
  await h.controller.setGradientStops("gradient", [
    { position: 0, color: [0, 0, 0] },
    { position: 600, color: [10, 20, 30] },
    { position: 1000, color: [255, 255, 255] },
  ]);
  const set = h.calls.find((c) => c.name === "prod_creative_style_set");
  assert.equal(set.req.req.segment.color.gradient.stops[1].position, 600);
  assert.equal(set.req.req.segment.color.gradient.stops[1].color[2], 30);
});

test("光效手柄拖动写回归一形状", async () => {
  const h = harness();
  h.ctx.creativeStyle = {
    version: 1, color_order: DEFAULT_COLOR_ORDER,
    effects: { spot: {
      component: { enabled: true, strength_percent: 50 },
      color: [255, 0, 0],
      shape: { center_x: 500, center_y: 500, radius_x: 400, radius_y: 400, feather: 300, rotation: 0 },
    } },
  };
  h.controller.syncFromContext();
  const shape = h.controller.getShape("spot");
  assert.equal(shape.center_x, 500);
  await h.controller.moveShape("spot", { ...shape, center_x: 700, center_y: 250 });
  const set = h.calls.find((c) => c.name === "prod_creative_style_set");
  assert.equal(set.req.req.segment.effects.spot.shape.center_x, 700);
  assert.equal(set.req.req.segment.effects.spot.shape.center_y, 250);
});

test("试用激活时控件被禁用", () => {
  const doc = mockDom();
  const controller = createCreativeStyleController({
    document: doc, invoke: async () => ({}), readContext: () => ({ creativeStyle: null }),
    isTrialActive: () => true, status() {}, fail() {},
    applyRevision() {}, refreshStatus: async () => {}, refreshPanel: async () => {}, requestPreview: async () => {},
  });
  controller.bind();
  controller.syncFromContext();
  assert.equal(doc.rows.gradient.toggle.disabled, true);
});
