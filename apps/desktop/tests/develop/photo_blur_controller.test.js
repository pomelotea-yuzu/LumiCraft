// V4-15/1-2 · 景深与动态模糊控制器回归：共用参数行、精确值与复位、激活/状态代次、
// 命令字段、旧版镜头虚化标示与零长度提示。
import assert from "node:assert/strict";
import test from "node:test";
import { createGestureController } from "../../src/develop/gesture_controller.js";
import {
  createPhotoBlurController,
  dofParamValues,
  dofPatchFor,
  motionParamValues,
  motionPatchFor,
} from "../../src/develop/photo_blur_controller.js";

function element(tag, register) {
  const listeners = {};
  const el = {
    tagName: String(tag ?? "div").toUpperCase(),
    disabled: false,
    checked: false,
    hidden: true,
    textContent: "",
    value: "0",
    type: "",
    classList: { add() {}, remove() {} },
    children: [],
    dataset: {},
    attrs: {},
    _id: "",
    get id() { return this._id; },
    set id(value) { this._id = String(value); if (register) register(this._id, this); },
    appendChild(child) { this.children.push(child); return child; },
    append(...nodes) { this.children.push(...nodes); },
    replaceChildren(...nodes) { this.children = [...nodes]; },
    setAttribute(name, value) { this.attrs[name] = String(value); },
    getAttribute(name) { return this.attrs[name] ?? null; },
    removeAttribute(name) { delete this.attrs[name]; },
    querySelector() { return null; },
    querySelectorAll() { return []; },
    closest() { return null; },
    focus() {},
    select() {},
    addEventListener(name, fn) { (listeners[name] ??= []).push(fn); },
    removeEventListener(name, fn) {
      const list = listeners[name] ?? [];
      const index = list.indexOf(fn);
      if (index >= 0) list.splice(index, 1);
    },
    fire(name, event) {
      const payload = event ?? { target: this, preventDefault() {} };
      for (const fn of [...(listeners[name] ?? [])]) fn(payload);
      return payload;
    },
  };
  return el;
}

function mockDom() {
  const ids = {};
  const created = [];
  const register = (id, el) => { ids[id] = el; };
  for (const id of [
    "dof-on", "dof-source", "dof-bokeh", "dof-hint", "dof-state", "dof-status",
    "dof-estimate", "dof-cancel", "dof-manual", "dof-hold", "dof-adopt", "dof-discard", "dof-focus-row",
    "dof-focus-text", "dof-layer-tag", "dof-params", "dof-focus-pick", "dof-brush-clear",
    "dof-mask-pick", "dof-mask-target", "dof-mask-apply", "dof-copy-motion-protection",
    "motion-on", "motion-mode", "motion-hint", "motion-status", "motion-hold",
    "motion-center-row", "motion-center-text", "motion-params", "motion-center-params",
    "motion-copy-dof-protection", "motion-center-pick",
    "lens-active-note", "lens-layer-tag",
  ]) {
    const el = element("div", register);
    el._id = id;
    ids[id] = el;
  }
  const brushButtons = ["foreground", "background", "clear", "erase"].map((kind) => {
    const button = element("button", register);
    button.dataset.dofBrush = kind;
    return button;
  });
  ids["dof-source"].value = "manual";
  ids["motion-mode"].value = "directional";
  const resetDof = element("button", register);
  const resetMotion = element("button", register);
  const winListeners = {};
  return {
    activeElement: null,
    ids,
    created,
    defaultView: {
      addEventListener(name, fn) { (winListeners[name] ??= []).push(fn); },
      removeEventListener(name, fn) {
        const list = winListeners[name] ?? [];
        const index = list.indexOf(fn);
        if (index >= 0) list.splice(index, 1);
      },
      fire(name) { for (const fn of [...(winListeners[name] ?? [])]) fn(); },
    },
    getElementById: (id) => ids[id] ?? null,
    querySelector: (sel) => (sel === ".dof-reset" ? resetDof : sel === ".motion-reset" ? resetMotion : null),
    querySelectorAll: (sel) => (sel === "[data-dof-brush]" ? brushButtons : []),
    brushButtons,
    createElement(tag) {
      const el = element(tag, register);
      created.push(el);
      return el;
    },
  };
}

function wait(ms = 0) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function harness(initial = {}) {
  const doc = mockDom();
  const calls = [];
  let segment = initial.segment ?? null;
  let activation = initial.activation ?? 7;
  let providerAvailable = initial.providerAvailable ?? true;
  let lensActive = initial.lensActive ?? false;
  const deferredStatus = [];
  let holdCompare = initial.holdCompare ?? null;
  const estimateQueue = [...(initial.estimates ?? [])];
  let presentedFrame = initial.presentedFrame ?? null;
  let candidatePreview = false;
  let candidateGeneration = 0;
  let candidateFocus = { x: 0.5, y: 0.5 };
  let canvasOp = null;
  let depthOverlay = null;
  const adoptSettlements = [];
  const adoptQueue = [...(initial.adoptResponses ?? [])];
  const controller = createPhotoBlurController({
    document: doc,
    invoke: async (name, req) => {
      calls.push([name, req]);
      if (name === "prod_photo_blur_status") {
        if (deferredStatus.length) return deferredStatus.shift();
        return { photoBlur: segment, providerAvailable, lensActive };
      }
      if (name === "prod_photo_blur_set") {
        segment = req.req.segment;
        return { changed: true, revision: 2, document: { photo_blur: segment }, renderGeneration: 2 };
      }
      if (name === "prod_photo_blur_gesture_begin") return { session: 1, gesture: 3 };
      if (name === "prod_photo_blur_gesture_draft") {
        segment = req.req.segment;
        return { draft: { photo_blur: segment } };
      }
      if (name === "prod_photo_blur_gesture_commit") {
        return { changed: true, revision: 3, document: { photo_blur: segment }, renderGeneration: 3 };
      }
      if (name === "prod_photo_blur_estimate") {
        if (estimateQueue.length) return estimateQueue.shift();
        return { key: "k", reason: "", status: "ready", request_id: 11, p02: 0.2, p98: 0.9 };
      }
      if (name === "prod_photo_blur_refocus") {
        segment = {
          ...segment,
          depth: { ...segment.depth, focus_x: req.req.focusX, focus_y: req.req.focusY, focus_depth: 0.7 },
        };
        return { changed: true, revision: 5, document: { photo_blur: segment }, renderGeneration: 5, focusDepth: 0.7 };
      }
      if (name === "prod_photo_blur_candidate_update") {
        if (initial.rejectCandidateFocus && req.req.focusX != null && candidateGeneration >= 1) {
          throw new Error("service.fault.depth.focus_invalid");
        }
        candidateGeneration += 1;
        if (req.req.focusX != null) candidateFocus = { x: req.req.focusX, y: req.req.focusY };
        return {
          requestId: req.req.requestId,
          generation: candidateGeneration,
          focusX: candidateFocus.x,
          focusY: candidateFocus.y,
          focusDepth: 0.6,
          key: "k",
        };
      }
      if (name === "prod_photo_blur_candidate_leave") return { left: true };
      if (name === "prod_freeze_mask_for_repair") {
        return { object_id: `frozen-mask-${req.maskId}`, develop_prefix: "dev", content_id: "cid" };
      }
      if (name === "prod_photo_blur_depth_overlay") {
        return { rgba: [80, 200, 120, 60], width: 1, height: 1 };
      }
      if (name === "prod_photo_blur_adopt") {
        const next = adoptQueue.shift();
        if (next?.throw) {
          if (next.settle) adoptSettlements.push(next.settle);
          throw new Error(next.message ?? "io.timeout");
        }
        const settled = next?.result ?? {
          status: "confirmed", changed: true, revision: 6,
          document: { photo_blur: segment }, renderGeneration: 6,
          objectId: "depth-v2-9", focusDepth: 0.6,
          requestId: req.req.requestId, generation: req.req.generation, planId: req.req.framePlanId,
        };
        adoptSettlements.push(settled);
        return settled;
      }
      if (name === "prod_photo_blur_adopt_query") {
        const hit = adoptSettlements.find((entry) =>
          entry.requestId === req.req.requestId && entry.generation === req.req.generation
          && entry.planId === req.req.framePlanId);
        return hit ?? { status: "unknown" };
      }
      if (name === "prod_photo_blur_confirm") {
        const dof = req.req.segment.depth;
        segment = {
          ...req.req.segment,
          depth: { ...dof, focus_x: req.req.focusX, focus_y: req.req.focusY },
        };
        return { changed: true, revision: 4, document: { photo_blur: segment }, renderGeneration: 4, objectId: "depth-v2-1", focusDepth: 0.6 };
      }
      if (name === "prod_photo_blur_cancel") return { cancelled: true };
      return {};
    },
    activation: () => activation,
    fail: () => {},
    applyRevision: () => {},
    requestPreview: () => {},
    isTrialActive: () => false,
    holdCompare: holdCompare ?? {
      begin() {},
      end() {},
    },
    readPresentedFrame: () => presentedFrame,
    setCandidatePreview: (active) => { candidatePreview = active; },
    setCanvasOp: (op) => { canvasOp = op; },
    setDepthOverlay: (overlay) => { depthOverlay = overlay; },
    readMasks: () => initial.masks ?? [],
    sharedIntent: initial.sharedIntent ?? undefined,
  });
  return {
    doc,
    calls,
    controller,
    getSegment: () => segment,
    setActivation: (value) => { activation = value; },
    setLensActive: (value) => { lensActive = value; },
    setProvider: (value) => { providerAvailable = value; },
    pushStatus: (payload) => deferredStatus.push(payload),
    findCreated: (id) => doc.created.find((el) => el.id === id) ?? doc.ids[id] ?? null,
    setPresentedFrame: (frame) => { presentedFrame = frame; },
    candidatePreviewActive: () => candidatePreview,
    adoptSettlements: () => adoptSettlements,
    canvasOp: () => canvasOp,
    depthOverlay: () => depthOverlay,
  };
}

test("参数换算：远/近/过渡/强度与角度/长度/衰减/中心的精确值", () => {
  const dof = {
    far_width: 0.15, near_width: 0.2, transition: 0.1,
    foreground_strength: 50, background_strength: 70,
  };
  assert.deepEqual(dofParamValues(dof), { far: 150, near: 200, transition: 100, fg: 500, bg: 700 });
  assert.deepEqual(dofPatchFor("far", 250), { far_width: 0.25 });
  assert.deepEqual(dofPatchFor("bg", 800), { background_strength: 80 });
  assert.deepEqual(dofPatchFor("fg", 0), { foreground_strength: 0 });
  assert.equal(dofPatchFor("unknown", 1), null);

  const motion = { angle_degrees: 90, center_x: 0.3, center_y: 0.7, length: 300, falloff: 50 };
  assert.deepEqual(motionParamValues(motion), { angle: 900, length: 300, falloff: 50 });
  assert.deepEqual(motionPatchFor("angle", -450), { angle_degrees: -45 });
  assert.deepEqual(motionPatchFor("length", 1000), { length: 1000 });
  assert.deepEqual(motionPatchFor("center-x", 250), { center_x: 0.25 });
});

test("空段：默认关闭、手工来源、共用参数行已建出且初始零长度无提示", async () => {
  const { doc, controller, findCreated } = harness();
  controller.bind();
  await wait();
  assert.equal(doc.ids["dof-on"].checked, false);
  assert.equal(doc.ids["motion-on"].checked, false);
  assert.equal(doc.ids["dof-source"].value, "manual");
  assert.equal(doc.ids["motion-mode"].value, "directional");
  // 共用参数行：每个参数有滑杆与可编辑读数，初始值与默认一致。
  const far = findCreated("dof-far");
  assert.ok(far, "远侧清晰参数行应使用共用参数行 id");
  assert.equal(far.value, "150");
  assert.equal(findCreated("dof-bg").value, "500");
  assert.equal(findCreated("motion-length").value, "0");
  assert.equal(findCreated("motion-center-x").value, "500");
  assert.equal(doc.ids["motion-status"].hidden, true);
  // 零长度：开启动态模糊后说明不会产生拖影并指向长度。
  const toggle = doc.ids["motion-on"];
  toggle.checked = true;
  toggle.fire("change");
  await wait();
  assert.equal(doc.ids["motion-status"].hidden, false);
  assert.match(doc.ids["motion-status"].textContent, /长度为 0/);
  assert.match(doc.ids["motion-status"].textContent, /长度/);
});

test("开启动态模糊提交修正段版本，携带激活身份", async () => {
  const { doc, calls, controller } = harness();
  controller.bind();
  await wait();
  doc.ids["motion-on"].checked = true;
  doc.ids["motion-on"].fire("change");
  await wait();
  const call = calls.find(([name]) => name === "prod_photo_blur_set");
  assert.ok(call);
  assert.equal(call[1].req.segment.version, 2);
  assert.equal(call[1].req.segment.motion.enabled, true);
  assert.equal(call[1].req.activation, 7);
});

test("模式和数值保留：切到径向隐藏角度、露出中心精确输入且角度不丢", async () => {
  const { doc, calls, controller, findCreated } = harness({
    segment: {
      version: 2,
      depth: null,
      motion: {
        enabled: true, mode: "directional", angle_degrees: 33, center_x: 0.4, center_y: 0.6,
        length: 300, falloff: 100,
        range: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
        protection: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
      },
    },
  });
  controller.bind();
  await wait();
  assert.equal(findCreated("motion-angle").value, "330");
  assert.equal(doc.created.find((el) => el.dataset.param === "angle").hidden, false);
  assert.equal(doc.created.find((el) => el.dataset.param === "center-x").hidden, true);
  doc.ids["motion-mode"].value = "radial";
  doc.ids["motion-mode"].fire("change");
  await wait();
  const call = calls.find(([name]) => name === "prod_photo_blur_set");
  assert.equal(call[1].req.segment.motion.mode, "radial");
  assert.equal(call[1].req.segment.motion.angle_degrees, 33, "切模式保留角度和中心");
  assert.equal(call[1].req.segment.motion.center_x, 0.4);
  assert.equal(doc.created.find((el) => el.dataset.param === "angle").hidden, true);
  assert.equal(doc.created.find((el) => el.dataset.param === "center-x").hidden, false);
  assert.equal(doc.ids["motion-center-row"].hidden, false);
});

test("复位只移除当前子项并保留另一项", async () => {
  const { doc, calls, controller } = harness({
    segment: {
      version: 2,
      depth: {
        enabled: true, source: "manual", focus_x: 0.4, focus_y: 0.6, focus_depth: 0.5,
        far_width: 0.2, near_width: 0.2, transition: 0.1,
        foreground_strength: 40, background_strength: 60, bokeh_shape: "circle",
        corrections: [],
        range: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
        protection: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
      },
      motion: null,
    },
  });
  controller.bind();
  await wait();
  doc.querySelector(".dof-reset").fire("click");
  await wait();
  const call = calls.find(([name]) => name === "prod_photo_blur_set");
  assert.equal(call[1].req.segment.depth, null);
});

test("旧版镜头虚化已生效时明确标示，并与新版景深分开", async () => {
  const { doc, controller } = harness({ lensActive: true });
  controller.bind();
  await wait();
  assert.equal(doc.ids["lens-active-note"].hidden, false);
  assert.match(doc.ids["lens-active-note"].textContent, /旧版镜头虚化/);
  assert.equal(doc.ids["lens-layer-tag"].hidden, false);
  assert.equal(controller.lensActive, true);
});

test("迟到状态与另一激活的回执不能改写当前面板", async () => {
  const doc = mockDom();
  const resolvers = [];
  let activation = 7;
  const statusPayload = (degrees) => ({
    photoBlur: {
      version: 2,
      depth: null,
      motion: {
        enabled: true, mode: "directional", angle_degrees: degrees, center_x: 0.5, center_y: 0.5,
        length: 200, falloff: 0,
        range: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
        protection: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
      },
    },
    providerAvailable: true,
    lensActive: false,
  });
  const controller = createPhotoBlurController({
    document: doc,
    invoke: (name) => {
      if (name === "prod_photo_blur_status") {
        return new Promise((resolve) => resolvers.push(resolve));
      }
      return Promise.resolve({});
    },
    activation: () => activation,
    fail: () => {},
    applyRevision: () => {},
    requestPreview: () => {},
    isTrialActive: () => false,
  });
  controller.bind();
  const firstResolve = resolvers.shift();
  const second = controller.refresh();
  const secondResolve = resolvers.shift();
  secondResolve(statusPayload(12));
  await second;
  firstResolve(statusPayload(99));
  await wait();
  assert.equal(controller.segment.motion.angle_degrees, 12, "较早发出的状态晚到也不得覆盖较新状态");
  // 激活变化后，旧激活的迟到状态不能改写新激活面板。
  activation = 9;
  const third = controller.refresh();
  const thirdResolve = resolvers.shift();
  activation = 10;
  thirdResolve(statusPayload(77));
  await third;
  await wait();
  assert.equal(controller.segment.motion.angle_degrees, 12, "旧激活的迟到状态不得改写当前面板");
});

test("画布点焦走确认事务，动态径向画布取中心保留归一坐标", async () => {
  const { calls, controller } = harness({
    segment: {
      version: 2,
      depth: {
        enabled: true, source: "auto", focus_x: 0.5, focus_y: 0.5, focus_depth: 0.5,
        far_width: 0.15, near_width: 0.15, transition: 0.1,
        foreground_strength: 50, background_strength: 50, bokeh_shape: "circle",
        corrections: [],
        depth_ref: { object_id: "obj-1" },
        range: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
        protection: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
      },
      motion: {
        enabled: true, mode: "radial", angle_degrees: 0, center_x: 0.5, center_y: 0.5,
        length: 100, falloff: 0,
        range: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
        protection: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
      },
    },
  });
  controller.bind();
  await wait();
  assert.equal(controller.setFocusFromCanvas(0.42, 0.61), true);
  await wait();
  // 已采用自动景深换焦走普通编辑事务（只读 v2 栅格），不再走候选确认。
  const refocus = calls.find(([name]) => name === "prod_photo_blur_refocus");
  assert.ok(refocus);
  assert.equal(refocus[1].req.focusX, 0.42, "Rust 侧字段为 camelCase focusX/focusY");
  assert.equal(refocus[1].req.focusY, 0.61);
  assert.equal(calls.some(([name]) => name === "prod_photo_blur_confirm"), false);
  assert.equal(controller.setCenterFromCanvas(0.3, 0.7), true);
  await wait();
  const set = calls.findLast(([name]) => name === "prod_photo_blur_set");
  assert.equal(set[1].req.segment.motion.center_x, 0.3);
  assert.equal(set[1].req.segment.motion.center_y, 0.7);
  assert.equal(set[1].req.segment.depth.focus_x, 0.42, "改中心保留景深");
});

test("按住对照走共享钩子，松开只结束同一持有者", async () => {
  const events = [];
  const { doc, controller } = harness({
    holdCompare: { begin: (which) => events.push(["begin", which]), end: (which) => events.push(["end", which]) },
    segment: {
      version: 2,
      depth: {
        enabled: true, source: "manual", focus_x: 0.5, focus_y: 0.5, focus_depth: 0.5,
        far_width: 0.15, near_width: 0.15, transition: 0.1,
        foreground_strength: 50, background_strength: 50, bokeh_shape: "circle",
        corrections: [],
        range: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
        protection: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
      },
      motion: null,
    },
  });
  controller.bind();
  await wait();
  assert.equal(doc.ids["dof-hold"].disabled, false);
  doc.ids["dof-hold"].fire("pointerdown", { preventDefault() {} });
  doc.ids["motion-hold"].fire("pointerdown", { preventDefault() {} });
  doc.ids["dof-hold"].fire("pointerup");
  doc.ids["motion-hold"].fire("pointerup");
  assert.deepEqual(events, [["begin", "dof"], ["end", "dof"]]);
});

test("V4-15/3 自动来源选择只改界面态；估计成功进入待采用且不写编辑", async () => {
  const { doc, calls, controller } = harness({
    estimates: [{ key: "k1", status: "ready", request_id: 21, reason: "", p02: 0.2, p98: 0.9 }],
  });
  controller.bind();
  await wait();
  doc.ids["dof-source"].value = "auto";
  doc.ids["dof-source"].fire("change");
  await wait();
  assert.ok(!calls.some(([name]) => name === "prod_photo_blur_set"), "选择自动来源不写编辑");
  assert.equal(doc.ids["dof-source"].value, "auto");
  await controller.estimate();
  assert.ok(!calls.some(([name]) => name === "prod_photo_blur_set"), "估计成功不写编辑");
  assert.match(doc.ids["dof-state"].textContent, /点选焦点/);
  // 候选就绪后由「放弃候选」结算（不写编辑）；取消按钮只在估计在途时出现。
  assert.equal(doc.ids["dof-discard"].hidden, false);
  doc.ids["dof-discard"].fire("click");
  await wait();
  const cancel = calls.find(([name]) => name === "prod_photo_blur_cancel");
  assert.equal(cancel[1].req.requestId, 21, "放弃候选携带请求代次结算");
  assert.equal(doc.ids["dof-discard"].hidden, true);
});

test("V4-15/3 估计失败给出可重试与手工入口，不写历史", async () => {
  const { doc, calls, controller } = harness({
    estimates: [{ key: "", status: "failed", request_id: 22, reason: "depth.no_result" }],
  });
  controller.bind();
  await wait();
  doc.ids["dof-source"].value = "auto";
  doc.ids["dof-source"].fire("change");
  await wait();
  await controller.estimate();
  assert.match(doc.ids["dof-state"].textContent, /变化不足/);
  assert.equal(doc.ids["dof-manual"].hidden, false);
  assert.match(doc.ids["dof-estimate"].textContent, /重试/);
  assert.ok(!calls.some(([name]) => name === "prod_photo_blur_set"));
});

test("V4-15/3 取消/过期回执不呈现错误", async () => {
  const { doc, controller } = harness({
    estimates: [
      { key: "", status: "cancelled", request_id: 23, reason: "cancelled" },
      { key: "", status: "stale", request_id: 24, reason: "stale" },
    ],
  });
  controller.bind();
  await wait();
  doc.ids["dof-source"].value = "auto";
  doc.ids["dof-source"].fire("change");
  await wait();
  await controller.estimate();
  assert.equal(doc.ids["dof-state"].textContent.includes("变化不足"), false, "取消不报失败原因");
  assert.equal(doc.ids["dof-state"].textContent.includes("不可用"), false);
  await controller.estimate();
  assert.equal(doc.ids["dof-state"].textContent.includes("变化不足"), false, "stale 不报失败原因");
});

test("V4-15/3 换片后清掉上一激活的候选与原因", async () => {
  const { doc, controller, setActivation } = harness({
    estimates: [{ key: "k9", status: "ready", request_id: 25, reason: "" }],
  });
  controller.bind();
  await wait();
  doc.ids["dof-source"].value = "auto";
  doc.ids["dof-source"].fire("change");
  await controller.estimate();
  assert.match(doc.ids["dof-state"].textContent, /点选焦点/);
  setActivation(8);
  await controller.refresh();
  assert.equal(doc.ids["dof-state"].textContent.includes("点选焦点"), false, "换片清掉旧候选");
  assert.equal(doc.ids["dof-cancel"].hidden, true);
});

test("V4-15/3 在途取消后迟到的成功回执不恢复候选", async () => {
  const doc = mockDom();
  let resolveEstimate;
  const calls = [];
  let activation = 7;
  const controller = createPhotoBlurController({
    document: doc,
    invoke: (name, req) => {
      calls.push([name, req]);
      if (name === "prod_photo_blur_status") return Promise.resolve({ photoBlur: null, providerAvailable: true, lensActive: false });
      if (name === "prod_photo_blur_estimate") {
        return new Promise((resolve) => { resolveEstimate = resolve; });
      }
      return Promise.resolve({});
    },
    activation: () => activation,
    fail: () => {}, applyRevision: () => {}, requestPreview: () => {}, isTrialActive: () => false,
  });
  controller.bind();
  await wait();
  doc.ids["dof-source"].value = "auto";
  doc.ids["dof-source"].fire("change");
  const pending = controller.estimate();
  await wait();
  assert.match(doc.ids["dof-state"].textContent, /正在估计/);
  await controller.cancelEstimate();
  resolveEstimate({ key: "late", status: "ready", request_id: 26, reason: "", p02: 0.1, p98: 0.9 });
  await pending;
  await wait();
  assert.equal(doc.ids["dof-state"].textContent.includes("待采用"), false, "迟到回执不恢复候选");
  assert.equal(doc.ids["dof-cancel"].hidden, true);
  const cancel = calls.find(([name]) => name === "prod_photo_blur_cancel");
  assert.equal(cancel[1].req.requestId, null, "在途取消按当前代次结算");
});

test("V4-15/4 估计就绪进入候选，点焦更新候选，凭据齐全才可采用（一步）", async () => {
  const { doc, calls, controller, setPresentedFrame, candidatePreviewActive } = harness({
    estimates: [{ key: "k1", status: "ready", request_id: 31, reason: "" }],
  });
  controller.bind();
  await wait();
  doc.ids["dof-source"].value = "auto";
  doc.ids["dof-source"].fire("change");
  await controller.estimate();
  assert.match(doc.ids["dof-state"].textContent, /点选焦点/);
  assert.equal(controller.setFocusFromCanvas(0.4, 0.6), true);
  await wait(5);
  const update = calls.find(([name]) => name === "prod_photo_blur_candidate_update");
  assert.ok(update, "应更新候选");
  assert.equal(update[1].req.focusX, 0.4);
  assert.equal(update[1].req.focusY, 0.6);
  assert.equal(update[1].req.segment.depth.source, "auto");
  assert.equal(update[1].req.segment.version, 2);
  assert.ok(!calls.some(([name]) => name === "prod_photo_blur_set"), "候选更新不写编辑");
  assert.equal(candidatePreviewActive(), true, "候选预览应开启");
  assert.equal(doc.ids["dof-adopt"].hidden, false);
  assert.equal(doc.ids["dof-discard"].hidden, false);
  // 无正常效果帧凭据：拒绝采用并请求最新画面。
  await controller.adoptCandidate();
  assert.equal(calls.some(([name]) => name === "prod_photo_blur_adopt"), false);
  assert.match(doc.ids["dof-hint"].textContent, /等待最新正常效果画面/);
  // 对照帧只供查看，不能作为采用凭据。
  setPresentedFrame({ planId: "p1", seq: 5, revision: 1, editGeneration: 1, observe: "blur:dof", activation: 7 });
  await controller.adoptCandidate();
  assert.equal(calls.some(([name]) => name === "prod_photo_blur_adopt"), false);
  // 正常效果帧：携带候选身份 + 帧凭据采用。
  setPresentedFrame({ planId: "p1", seq: 6, revision: 1, editGeneration: 1, observe: "after", activation: 7 });
  await controller.adoptCandidate();
  const adopt = calls.find(([name]) => name === "prod_photo_blur_adopt");
  assert.ok(adopt, "应发送采用");
  assert.deepEqual(
    [adopt[1].req.requestId, adopt[1].req.generation, adopt[1].req.framePlanId, adopt[1].req.frameSeq, adopt[1].req.frameRevision],
    [31, 1, "p1", 6, 1],
  );
  assert.match(doc.ids["dof-hint"].textContent, /已采用/);
  assert.equal(candidatePreviewActive(), false);
  assert.equal(doc.ids["dof-adopt"].hidden, true);
});

test("V4-15/4 第二次点焦失败保留上次焦点；改区间只更新候选", async () => {
  const { doc, calls, controller, findCreated } = harness({
    rejectCandidateFocus: true,
    estimates: [{ key: "k1", status: "ready", request_id: 32, reason: "" }],
  });
  controller.bind();
  await wait();
  doc.ids["dof-source"].value = "auto";
  doc.ids["dof-source"].fire("change");
  await controller.estimate();
  assert.equal(controller.setFocusFromCanvas(0.3, 0.4), true);
  await wait(5);
  assert.equal(calls.filter(([name]) => name === "prod_photo_blur_candidate_update").length, 1);
  // 第二次点焦：服务拒绝，保留上次焦点 (0.3,0.4) 与候选代次。
  assert.equal(controller.setFocusFromCanvas(0.8, 0.9), true);
  await wait(5);
  assert.match(doc.ids["dof-hint"].textContent, /没有可用深度|候选更新失败/);
  // 改区间：只更新候选，不写编辑。
  doc.ids["dof-far"].value = "300";
  doc.ids["dof-far"].fire("input");
  doc.ids["dof-far"].fire("change");
  await wait(10);
  const updates = calls.filter(([name]) => name === "prod_photo_blur_candidate_update");
  assert.ok(updates.length >= 2);
  const lastUpdate = updates[updates.length - 1][1].req;
  assert.equal(lastUpdate.segment.depth.far_width, 0.3);
  assert.equal(lastUpdate.segment.depth.focus_x, 0.3, "无效点焦保留上次焦点");
  assert.ok(!calls.some(([name]) => name === "prod_photo_blur_set"));
  void findCreated;
});

test("V4-15/4 采用成功丢回执时按原事务查询结算；放弃候选不写编辑", async () => {
  const { doc, calls, controller, setPresentedFrame, candidatePreviewActive } = harness({
    estimates: [{ key: "k1", status: "ready", request_id: 33, reason: "" }],
    adoptResponses: [{
      throw: true,
      message: "io.timeout",
      settle: {
        status: "confirmed", changed: true, revision: 6, document: { photo_blur: null },
        renderGeneration: 6, objectId: "depth-v2-9", focusDepth: 0.6,
        requestId: 33, generation: 1, planId: "p33",
      },
    }],
  });
  controller.bind();
  await wait();
  doc.ids["dof-source"].value = "auto";
  doc.ids["dof-source"].fire("change");
  await controller.estimate();
  controller.setFocusFromCanvas(0.5, 0.5);
  await wait(5);
  setPresentedFrame({ planId: "p33", seq: 9, revision: 1, editGeneration: 1, observe: "after", activation: 7 });
  await controller.adoptCandidate();
  assert.ok(calls.some(([name]) => name === "prod_photo_blur_adopt"), "首次采用已发出");
  const query = calls.find(([name]) => name === "prod_photo_blur_adopt_query");
  assert.ok(query, "回执丢失后按原事务查询");
  assert.equal(query[1].req.framePlanId, "p33");
  assert.match(doc.ids["dof-hint"].textContent, /已采用/);
  // 放弃候选：不发编辑，只取消并离开候选。
  const second = harness({
    estimates: [{ key: "k2", status: "ready", request_id: 34, reason: "" }],
  });
  second.controller.bind();
  await wait();
  second.doc.ids["dof-source"].value = "auto";
  second.doc.ids["dof-source"].fire("change");
  await second.controller.estimate();
  second.controller.setFocusFromCanvas(0.5, 0.5);
  await wait(5);
  await second.controller.discardCandidate();
  assert.ok(second.calls.some(([name]) => name === "prod_photo_blur_cancel"));
  assert.ok(second.calls.some(([name]) => name === "prod_photo_blur_candidate_leave"));
  assert.ok(!second.calls.some(([name]) => name === "prod_photo_blur_set"));
  assert.equal(second.candidatePreviewActive(), false);
  assert.match(second.doc.ids["dof-hint"].textContent, /放弃/);
  void candidatePreviewActive;
});

test("V4-15/6-7 画布操作切换：点焦、中心与涂画互斥并传到页面", async () => {
  const { doc, controller, canvasOp, findCreated } = harness();
  controller.bind();
  await wait();
  doc.ids["dof-source"].value = "auto";
  doc.ids["dof-source"].fire("change");
  doc.ids["dof-focus-pick"].fire("click");
  assert.equal(canvasOp(), "focus");
  // 涂画按钮：前景修正进入 paint，取消点焦；再点一次退出。
  doc.brushButtons[0].fire("click");
  assert.equal(canvasOp(), "paint");
  assert.equal(controller.brushKind, "foreground");
  doc.brushButtons[0].fire("click");
  assert.equal(canvasOp(), null);
  assert.equal(controller.brushKind, null);
  // 径向模式下才可启用中心操作。
  doc.ids["motion-center-pick"].fire("click");
  assert.equal(canvasOp(), null, "非径向不启用中心操作");
  doc.ids["motion-mode"].value = "radial";
  doc.ids["motion-mode"].fire("change");
  await wait();
  doc.ids["motion-center-pick"].fire("click");
  assert.equal(canvasOp(), "center");
  controller.clearCanvasOp();
  assert.equal(canvasOp(), null);
  void findCreated;
});

test("V4-15/6 手工修正与清除按段提交；蒙版覆盖复制为范围/修正", async () => {
  const { doc, calls, controller, getSegment } = harness({
    masks: [{ id: 3, name: "背景蒙版", inverted: true, edge: { inset: 2, smooth: 1, feather: 3 }, refine: [] }],
  });
  controller.bind();
  await wait();
  // 手工景深：涂一笔前景修正 → 作为一步整段提交。
  doc.ids["dof-on"].checked = true;
  doc.ids["dof-on"].fire("change");
  await wait();
  const stroke = { erase: false, radius: 8, feather: 0.5, paths: [[{ x: 12, y: 12 }]] };
  controller.commitCorrection("foreground", stroke);
  await wait();
  let seg = getSegment();
  assert.equal(seg.depth.corrections.length, 1);
  assert.equal(seg.depth.corrections[0].kind, "foreground");
  assert.equal(seg.depth.corrections[0].stroke.radius, 8);
  controller.clearCorrections();
  await wait();
  seg = getSegment();
  assert.equal(seg.depth.corrections.length, 0);
  // 从命名蒙版复制覆盖副本到景深范围：保留反选、软边与补擦，只引用冻结副本对象。
  doc.ids["dof-mask-pick"].value = "3";
  doc.ids["dof-mask-target"].value = "range";
  doc.ids["dof-mask-apply"].fire("click");
  await wait(5);
  const freeze = calls.find(([name]) => name === "prod_freeze_mask_for_repair");
  assert.equal(freeze[1].maskId, 3);
  seg = getSegment();
  assert.equal(seg.depth.range.mode, "local");
  assert.equal(seg.depth.range.cover.object_id, "frozen-mask-3");
  assert.equal(seg.depth.range.invert, true);
  assert.equal(seg.depth.range.refine.edge.feather, 3);
  // 复制为背景修正：有序修正里带覆盖副本。
  doc.ids["dof-mask-target"].value = "background";
  doc.ids["dof-mask-apply"].fire("click");
  await wait(5);
  seg = getSegment();
  assert.equal(seg.depth.corrections.length, 1);
  assert.equal(seg.depth.corrections[0].kind, "background");
  assert.equal(seg.depth.corrections[0].coverage.cover.object_id, "frozen-mask-3");
});

test("V4-15/6 两项间复制保护：景深<->动态模糊", async () => {
  const { doc, controller, getSegment } = harness({
    segment: {
      version: 2,
      depth: {
        enabled: true, source: "manual", focus_x: 0.5, focus_y: 0.5, focus_depth: 0.5,
        far_width: 0.15, near_width: 0.15, transition: 0.1,
        foreground_strength: 50, background_strength: 50, bokeh_shape: "circle",
        corrections: [],
        range: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
        protection: { mode: "local", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [{ erase: false, radius: 6, feather: 0.5, paths: [[{ x: 8, y: 8 }]] }] } },
      },
      motion: {
        enabled: true, mode: "directional", angle_degrees: 0, center_x: 0.5, center_y: 0.5,
        length: 200, falloff: 0,
        range: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
        protection: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
      },
    },
  });
  controller.bind();
  await wait();
  // 动态模糊「复制景深保护」：把景深保护复制到动态模糊。
  doc.ids["motion-copy-dof-protection"].fire("click");
  await wait();
  let seg = getSegment();
  assert.equal(seg.motion.protection.mode, "local");
  assert.equal(seg.motion.protection.refine.strokes.length, 1);
  // 景深「复制动态保护」：把动态保护复制回景深（覆盖原保护）。
  doc.ids["dof-copy-motion-protection"].fire("click");
  await wait();
  seg = getSegment();
  assert.equal(seg.depth.protection.mode, "local");
  assert.equal(seg.depth.protection.refine.strokes.length, 1);
});

test("V4-15/5 自动景深刷新清晰区间覆盖预览（只读）", async () => {
  const { calls, controller, depthOverlay } = harness({
    estimates: [{ key: "k1", status: "ready", request_id: 41, reason: "" }],
  });
  controller.bind();
  await wait();
  await controller.estimate();
  assert.ok(calls.some(([name]) => name === "prod_photo_blur_depth_overlay"));
  assert.deepEqual(depthOverlay(), { rgba: [80, 200, 120, 60], width: 1, height: 1 });
  assert.ok(!calls.some(([name]) => name === "prod_photo_blur_set"));
});

test("V4-15/9 滑杆走统一意图手势：photoBlur 补丁、松手一次确认", async () => {
  const doc = mockDom();
  const calls = [];
  const seg = {
    version: 2,
    depth: null,
    motion: {
      enabled: true, mode: "directional", angle_degrees: 0, center_x: 0.5, center_y: 0.5,
      length: 0, falloff: 0,
      range: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
      protection: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
    },
  };
  let committed = seg;
  let draft = null;
  let gesture = 0;
  const invoke = async (name, req) => {
    calls.push([name, req]);
    if (name === "prod_photo_blur_status") {
      return { photoBlur: draft ?? committed, providerAvailable: true, lensActive: false };
    }
    if (name === "prod_gesture_begin_intent") return { session: 1, gesture: ++gesture };
    if (name === "prod_gesture_apply_intent") {
      const patch = req.req.patches[0];
      draft = JSON.parse(patch.segmentJson);
      return { draft: { photo_blur: draft }, renderGeneration: 1 };
    }
    if (name === "prod_gesture_commit_intent") {
      committed = draft;
      draft = null;
      return { status: "confirmed", revision: 3, document: { photo_blur: committed }, renderGeneration: 3, save: {} };
    }
    if (name === "prod_gesture_settle_status") return { status: "unknown" };
    if (name === "prod_photo_blur_depth_overlay") return null;
    return {};
  };
  const sharedIntent = createGestureController({
    invoke,
    readActivation: () => 7,
    readSourceId: () => "photo-1",
    readEditContext: () => 1,
    requestPreview: () => {},
    requestClearFrame: () => {},
  });
  const controller = createPhotoBlurController({
    document: doc,
    invoke,
    activation: () => 7,
    fail: () => {},
    applyRevision: () => {},
    requestPreview: () => {},
    isTrialActive: () => false,
    sharedIntent,
  });
  controller.bind();
  await wait();
  const length = doc.ids["motion-length"] ?? doc.created.find((el) => el.id === "motion-length");
  assert.ok(length);
  length.fire("pointerdown");
  length.value = "300";
  length.fire("input");
  length.value = "400";
  length.fire("input");
  length.fire("pointerup");
  await wait(20);
  const applies = calls.filter(([name]) => name === "prod_gesture_apply_intent");
  assert.ok(applies.length >= 1, "草稿经统一意图手势发出");
  assert.equal(applies[0][1].req.patches[0].kind, "photoBlur");
  const lastJson = JSON.parse(applies.at(-1)[1].req.patches[0].segmentJson);
  assert.equal(lastJson.motion.length, 400, "只保留最新草稿值");
  const commits = calls.filter(([name]) => name === "prod_gesture_commit_intent");
  assert.equal(commits.length, 1, "松手只确认一次");
  assert.equal(controller.segment.motion.length, 400);
  assert.ok(!calls.some(([name]) => name === "prod_photo_blur_set"), "不再走旧段提交");
});
