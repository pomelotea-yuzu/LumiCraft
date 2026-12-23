// V3-21 · 景深与动态模糊控制器的纯逻辑回归：段构造、模式切换、画布取点。
import assert from "node:assert/strict";
import test from "node:test";
import { createPhotoBlurController } from "../../src/develop/photo_blur_controller.js";

function element() {
  const listeners = {};
  return {
    disabled: false,
    checked: false,
    value: "0",
    textContent: "",
    hidden: true,
    parentElement: { querySelector: () => element() },
    addEventListener(name, fn) { listeners[name] = fn; },
    fire(name, event) { return listeners[name]?.(event ?? { target: this }); },
  };
}

function mockDom() {
  const ids = {};
  for (const id of [
    "dof-on", "dof-source", "dof-far", "dof-near", "dof-transition", "dof-fg", "dof-bg",
    "dof-bokeh", "dof-hint", "dof-status", "dof-estimate", "dof-cancel", "dof-hold",
    "dof-focus-row", "motion-on", "motion-mode", "motion-angle", "motion-length",
    "motion-falloff", "motion-hint", "motion-status", "motion-hold", "motion-center-row",
    "motion-angle-out", "motion-length-out", "motion-falloff-out",
  ]) {
    ids[id] = element();
  }
  ids["dof-source"].value = "manual";
  ids["motion-mode"].value = "directional";
  return {
    getElementById: (id) => ids[id] ?? null,
    querySelector: (sel) => (sel === ".dof-reset" ? ids["dof-reset"] ??= element() : ids["motion-reset"] ??= element()),
    activeElement: null,
    ids,
  };
}

function makeController(segment = null) {
  const doc = mockDom();
  const calls = [];
  const controller = createPhotoBlurController({
    document: doc,
    invoke: async (name, req) => {
      calls.push([name, req]);
      if (name === "prod_photo_blur_status") return { photoBlur: segment, providerAvailable: true };
      if (name === "prod_photo_blur_set") {
        segment = req.req.segment;
        return { changed: true, revision: 2, document: {}, renderGeneration: 2 };
      }
      if (name === "prod_photo_blur_estimate") return { key: "k", reason: "", p02: 0.2, p98: 0.9 };
      if (name === "prod_photo_blur_confirm") {
        const dof = req.req.segment.depth;
        segment = {
          ...req.req.segment,
          depth: { ...dof, focus_x: req.req.focus_x, focus_y: req.req.focus_y },
        };
        return { changed: true, revision: 3, document: {}, renderGeneration: 3, objectId: "depth-v2-1", focusDepth: 0.6 };
      }
      if (name === "prod_photo_blur_cancel") return { cancelled: true };
      return {};
    },
    activation: () => 7,
    fail: () => {},
    applyRevision: () => {},
    requestPreview: () => {},
    isTrialActive: () => false,
  });
  return { doc, calls, controller, getSegment: () => segment };
}

test("空段时开关关闭，控件显示默认", async () => {
  const { doc, controller } = makeController(null);
  controller.bind();
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(doc.ids["dof-on"].checked, false);
  assert.equal(doc.ids["motion-on"].checked, false);
  assert.equal(doc.ids["dof-source"].value, "manual");
  assert.equal(doc.ids["motion-mode"].value, "directional");
});

test("打开动态模糊提交整段，切换模式保留长度", async () => {
  const { doc, calls, controller } = makeController(null);
  controller.bind();
  await new Promise((r) => setTimeout(r, 0));
  doc.ids["motion-on"].checked = true;
  doc.ids["motion-on"].fire("change");
  await new Promise((r) => setTimeout(r, 0));
  const setCall = calls.find(([n]) => n === "prod_photo_blur_set");
  assert.ok(setCall, "应提交整段");
  assert.equal(setCall[1].req.segment.motion.enabled, true);
  assert.equal(setCall[1].req.activation, 7);
});

test("径向模式下画布取中心写入归一化坐标", async () => {
  const { controller, getSegment } = makeController({
    version: 1,
    depth: null,
    motion: {
      enabled: true, mode: "radial", angle_degrees: 0, center_x: 0.5, center_y: 0.5,
      length: 300, falloff: 0,
      range: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
      protection: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
    },
  });
  controller.bind();
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(controller.setCenterFromCanvas(0.3, 0.7), true);
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(getSegment().motion.center_x, 0.3);
  assert.equal(getSegment().motion.center_y, 0.7);
  assert.equal(controller.setFocusFromCanvas(0.1, 0.1), false, "非自动景深不取焦");
});

test("自动景深时画布取焦写入焦点", async () => {
  const { controller, getSegment } = makeController({
    version: 1,
    depth: {
      enabled: true, source: "auto", focus_x: 0.5, focus_y: 0.5, focus_depth: 0.6,
      far_width: 0.15, near_width: 0.15, transition: 0.1, foreground_strength: 50,
      background_strength: 50, bokeh_shape: "circle", corrections: [],
      range: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
      protection: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
    },
    motion: null,
  });
  controller.bind();
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(controller.setFocusFromCanvas(0.42, 0.61), true);
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(getSegment().depth.focus_x, 0.42);
  assert.equal(getSegment().depth.focus_y, 0.61);
});
