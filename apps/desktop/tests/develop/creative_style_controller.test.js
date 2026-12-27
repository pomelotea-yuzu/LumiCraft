// V4-14/2 · 创意风格右栏控制器回归：13 项完整首次参数、统一 creativeStyle 补丁、
// 共享意图手势的草稿合并/末值确认/取消，以及色标、形状与换序的一次性提交。
import assert from "node:assert/strict";
import test from "node:test";
import { DEFAULT_COLOR_ORDER, EFFECT_DEFINITIONS } from "../../src/develop/creative_style_model.js";
import { createCreativeStyleController } from "../../src/develop/creative_style_controller.js";
import { createGestureController } from "../../src/develop/gesture_controller.js";

function element(tag) {
  const listeners = {};
  return {
    tagName: String(tag ?? "div").toUpperCase(),
    hidden: true,
    disabled: false,
    checked: false,
    value: "0",
    textContent: "",
    children: [],
    attrs: {},
    dataset: {},
    append(...nodes) { this.children.push(...nodes); },
    replaceChildren(...nodes) { this.children = [...nodes]; },
    after(node) { this.afterNode = node; },
    setAttribute(name, value) { this.attrs[name] = String(value); },
    getAttribute(name) { return this.attrs[name] ?? null; },
    querySelector() { return null; },
    addEventListener(name, fn) { listeners[name] = fn; },
    removeEventListener(name) { delete listeners[name]; },
    fire(name, event) { return listeners[name]?.(event); },
  };
}

function mockDom() {
  const rows = {};
  for (const def of EFFECT_DEFINITIONS) {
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
    rows[def.key] = {
      row,
      toggle: parts[".creative-on"],
      slider: parts[".creative-strength"],
      output: parts["output"],
      reset: parts[".creative-reset"],
      up: parts[".creative-up"],
      down: parts[".creative-down"],
    };
  }
  const winListeners = {};
  const ids = {
    "creative-trial-hint": element(),
    "creative-status": element(),
    "creative-order-list": element(),
    "creative-order-actions": element(),
    "creative-order-confirm": element(),
    "creative-order-cancel": element(),
    "creative-box": element(),
  };
  ids["creative-order-list"].children = [];
  ids["creative-order-list"].replaceChildren = function (...items) { this.children = [...items]; };
  return {
    rows,
    activeElement: null,
    defaultView: {
      addEventListener(name, fn) { winListeners[name] = fn; },
      removeEventListener(name) { delete winListeners[name]; },
      fire(name, event) { return winListeners[name]?.(event); },
    },
    querySelector(selector) {
      const match = /data-creative="(\w+)"/.exec(selector);
      return match ? rows[match[1]]?.row ?? null : null;
    },
    getElementById: (id) => ids[id] ?? null,
    createElement: (tag) => element(tag),
    fireWindow: (name, event) => winListeners[name]?.(event),
  };
}

function harness() {
  const doc = mockDom();
  const calls = [];
  let confirmed = null;
  let draft = null;
  let gesture = 0;
  const ctx = { creativeStyle: null, activationId: 7 };
  const invoke = async (name, req) => {
    calls.push({ name, req });
    if (name === "prod_gesture_begin_intent") return { session: 1, gesture: ++gesture };
    if (name === "prod_gesture_apply_intent") {
      const patch = req.req.patches[0];
      draft = patch.clear ? null : JSON.parse(patch.segmentJson);
      return { draft: { creative_style: draft }, renderGeneration: 1 };
    }
    if (name === "prod_gesture_commit_intent") {
      confirmed = draft;
      ctx.creativeStyle = confirmed;
      draft = null;
      return {
        status: confirmed == null ? "unchanged" : "confirmed",
        revision: 2, document: { creative_style: confirmed }, renderGeneration: 2, save: {},
      };
    }
    if (name === "prod_gesture_cancel_intent") { draft = null; return {}; }
    if (name === "prod_gesture_settle_status") return { status: "unknown" };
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
  const controller = createCreativeStyleController({
    document: doc, invoke, readContext: () => ctx, sharedIntent,
    readRangeOptions: async () => [
      { id: "range-ok", label: "color · ok", kind: "color", usable: true, reason: null },
      { id: "range-broken", label: "范围损坏", kind: "", usable: false, reason: "range.mask_mismatch" },
    ],
    isTrialActive: () => false,
    status() {}, fail(error) { throw new Error(error); },
    applyRevision() {}, refreshStatus: async () => {}, refreshPanel: async () => {},
    requestPreview: async () => {},
  });
  controller.bind();
  const flush = () => new Promise((r) => setImmediate(r));
  return { doc, calls, controller, sharedIntent, ctx, flush, getConfirmed: () => confirmed };
}

const patchesOf = (h, name) => h.calls
  .filter((c) => c.name === name)
  .flatMap((c) => c.req.req.patches ?? []);

const segmentOf = (patch) => patch.clear ? null : JSON.parse(patch.segmentJson);

test("13 项首次开启各走一次 creativeStyle 补丁，携带完整参数", async () => {
  for (const def of EFFECT_DEFINITIONS) {
    const h = harness();
    h.doc.rows[def.key].toggle.checked = true;
    h.doc.rows[def.key].toggle.fire("change");
    await h.flush();
    const applied = patchesOf(h, "prod_gesture_apply_intent").filter((p) => p.kind === "creativeStyle");
    assert.equal(applied.length, 1, `${def.key} 应只发一次补丁`);
    const seg = segmentOf(applied[0]);
    const expected = def.create();
    assert.deepEqual(
      seg[def.group][def.key],
      { ...expected, component: { ...expected.component, enabled: true } },
      `${def.key} 首次参数应完整`,
    );
    assert.equal(seg[def.group][def.key].component.strength_percent, 35);
  }
});

test("强度拖动走共享开始→草稿→结算，松手只确认一次末值", async () => {
  const h = harness();
  h.doc.rows.fade.slider.fire("pointerdown");
  await h.flush();
  h.doc.rows.fade.slider.value = "20";
  h.doc.rows.fade.slider.fire("input");
  await h.flush();
  h.doc.rows.fade.slider.value = "45";
  h.doc.rows.fade.slider.fire("input");
  await h.flush();
  h.doc.rows.fade.slider.fire("pointerup");
  await h.flush();
  await h.flush();
  assert.equal(h.calls.filter((c) => c.name === "prod_gesture_begin_intent").length, 1);
  assert.equal(h.calls.filter((c) => c.name === "prod_gesture_commit_intent").length, 1);
  const seqs = h.calls
    .filter((c) => c.name === "prod_gesture_apply_intent")
    .map((c) => c.req.req.seq);
  assert.deepEqual(seqs, [1, 2], "缓慢输入按补丁序号递增，末值冲刷");
  assert.equal(h.getConfirmed().effects.fade.component.strength_percent, 45);
  const fadeDef = EFFECT_DEFINITIONS.find((d) => d.key === "fade");
  const fadeExpected = fadeDef.create();
  assert.deepEqual(
    h.getConfirmed().effects.fade,
    { ...fadeExpected, component: { ...fadeExpected.component, enabled: true, strength_percent: 45 } },
  );
});

test("指针取消不写历史并恢复确认值", async () => {
  const h = harness();
  h.doc.rows.gradient.toggle.checked = true;
  h.doc.rows.gradient.toggle.fire("change");
  await h.flush();
  const baseline = JSON.stringify(h.getConfirmed());
  h.doc.rows.gradient.slider.fire("pointerdown");
  await h.flush();
  h.doc.rows.gradient.slider.value = "80";
  h.doc.rows.gradient.slider.fire("input");
  await h.flush();
  h.doc.rows.gradient.slider.fire("pointercancel");
  await h.flush();
  assert.ok(h.calls.some((c) => c.name === "prod_gesture_cancel_intent"));
  assert.equal(JSON.stringify(h.getConfirmed()), baseline);
});

test("停用保留参数、显式零保留开关、复位恢复建议初值", async () => {
  const h = harness();
  h.doc.rows.duotone.toggle.checked = true;
  h.doc.rows.duotone.toggle.fire("change");
  await h.flush();
  const full = h.getConfirmed().color.duotone;
  assert.equal(full.component.strength_percent, 35);
  h.doc.rows.duotone.toggle.checked = false;
  h.doc.rows.duotone.toggle.fire("change");
  await h.flush();
  assert.equal(h.getConfirmed().color.duotone.component.enabled, false);
  assert.deepEqual(h.getConfirmed().color.duotone.shadow, full.shadow);
  h.doc.rows.duotone.reset.fire("click");
  await h.flush();
  assert.deepEqual(h.getConfirmed().color.duotone, EFFECT_DEFINITIONS.find((d) => d.key === "duotone").create());
});

test("V4-14/4 换序先预览候选，确认一步、撤回复原，LUT 锚点走同一顺序", async () => {
  const h = harness();
  h.ctx.creativeStyle = {
    version: 1, color_order: DEFAULT_COLOR_ORDER,
    color: { gradient: { component: { enabled: true, strength_percent: 50 } } },
  };
  h.controller.syncFromContext();
  h.doc.rows.gradient.up.fire("click");
  await h.flush();
  assert.equal(h.calls.filter((c) => c.name === "prod_gesture_commit_intent").length, 0, "预览不写历史");
  assert.equal(h.controller.hasOrderCandidate, true);
  assert.equal(h.doc.getElementById("creative-order-actions").hidden, false);
  h.doc.getElementById("creative-order-cancel").fire("click");
  await h.flush();
  assert.deepEqual(h.ctx.creativeStyle.color_order, DEFAULT_COLOR_ORDER, "撤回不写新确认顺序");
  assert.equal(h.controller.hasOrderCandidate, false);

  h.doc.rows.gradient.up.fire("click");
  await h.flush();
  h.doc.getElementById("creative-order-confirm").fire("click");
  await h.flush();
  assert.equal(h.getConfirmed().color_order[1], "style.color.gradient");
  assert.equal(h.calls.filter((c) => c.name === "prod_gesture_commit_intent").length, 1);
  await h.controller.setColorOrder(DEFAULT_COLOR_ORDER);
  await h.flush();
  assert.deepEqual(h.getConfirmed().color_order, DEFAULT_COLOR_ORDER);
});

test("V4-14/4 调色列表按实际 color_order 排列，渐变色标与双色调暗亮部可编辑", async () => {
  const h = harness();
  const def = EFFECT_DEFINITIONS.find((d) => d.key === "gradient");
  h.doc.rows.gradient.toggle.checked = true;
  h.doc.rows.gradient.toggle.fire("change");
  await h.flush();
  const gradientDetail = h.doc.rows.gradient.row.afterNode;
  assert.ok(gradientDetail, "渐变映射应展开色标详情");
  const stopsBox = gradientDetail.children.find((c) => c.attrs?.["data-creative-stops"] === "gradient");
  assert.ok(stopsBox, "应有色标容器");
  assert.equal(stopsBox.children.length, 2, "初次为两端色标");
  const add = gradientDetail.children.find((c) => c.className === "creative-stop-add");
  add.fire("click");
  await h.flush();
  assert.equal(h.getConfirmed().color.gradient.stops.length, 3, "可添加中间色标");
  const colorInput = stopsBox.children[0].children[0];
  colorInput.value = "#102030";
  colorInput.fire("change");
  await h.flush();
  assert.deepEqual(h.getConfirmed().color.gradient.stops[0].color, [16, 32, 48]);

  const duoDef = EFFECT_DEFINITIONS.find((d) => d.key === "duotone");
  h.doc.rows.duotone.toggle.checked = true;
  h.doc.rows.duotone.toggle.fire("change");
  await h.flush();
  const duoDetail = h.doc.rows.duotone.row.afterNode;
  const shadowInput = duoDetail.children
    .map((c) => c.children?.[0])
    .find((c) => c?.attrs?.["aria-label"] === "双色调暗部颜色");
  shadowInput.value = "#112233";
  shadowInput.fire("change");
  await h.flush();
  assert.deepEqual(h.getConfirmed().color.duotone.shadow, [17, 34, 51]);
  assert.deepEqual(h.getConfirmed().color.duotone.highlight, duoDef.create().highlight, "只改暗部色");

  const orderKids = h.doc.getElementById("creative-order-list").children;
  assert.ok(orderKids.length >= 5, "有序列表应包含调色行与槽位");
  assert.ok(orderKids.some((c) => c.attrs?.["data-color-slot"] === "style.color.lut"));
  assert.ok(orderKids.some((c) => c.attrs?.["data-color-slot"] === "style.color.match"));
});

test("采用匹配合并勾选分项", async () => {
  const h = harness();
  await h.controller.adoptReferenceMatch(
    {
      interpretation: 2,
      luminance: {
        spec: { component: { enabled: true, strength_percent: 100 }, range: { mask_id: "" }, protection: 1000 },
        points: [],
      },
    },
    { luminance: true, hue: false, saturation: false },
  );
  await h.flush();
  const match = h.getConfirmed().color.reference_match;
  assert.equal(match.luminance.spec.component.strength_percent, 100);
  assert.equal(match.luminance.component, undefined);
  assert.equal(match.hue ?? null, null);
});

test("渐变色标编辑与光效手柄拖动写回归一化参数", async () => {
  const h = harness();
  h.ctx.creativeStyle = {
    version: 1, color_order: DEFAULT_COLOR_ORDER,
    color: { gradient: {
      component: { enabled: true, strength_percent: 50 },
      range: { mask_id: "" },
      stops: [{ position: 0, color: [0, 0, 0] }, { position: 1000, color: [255, 255, 255] }],
    } },
    effects: { spot: {
      component: { enabled: true, strength_percent: 50 },
      color: [255, 0, 0],
      shape: { center_x: 500, center_y: 500, radius_x: 400, radius_y: 400, feather: 300, rotation: 0 },
    } },
  };
  h.controller.syncFromContext();
  const stops = h.controller.getGradientStops("gradient");
  assert.equal(stops.length, 2);
  await h.controller.setGradientStops("gradient", [
    { position: 0, color: [0, 0, 0] },
    { position: 600, color: [10, 20, 30] },
    { position: 1000, color: [255, 255, 255] },
  ]);
  assert.equal(h.getConfirmed().color.gradient.stops[1].position, 600);
  assert.equal(h.getConfirmed().color.gradient.stops[1].color[2], 30);
  const shape = h.controller.getShape("spot");
  assert.equal(shape.center_x, 500);
  await h.controller.moveShape("spot", { ...shape, center_x: 700, center_y: 250 });
  assert.equal(h.getConfirmed().effects.spot.shape.center_x, 700);
  assert.equal(h.getConfirmed().effects.spot.shape.center_y, 250);
});

test("V4-14/3 光效详情参数与复位只改当前项，定位目标随启用变化", async () => {
  const h = harness();
  const softDef = EFFECT_DEFINITIONS.find((d) => d.key === "soft_focus");
  const glowDef = EFFECT_DEFINITIONS.find((d) => d.key === "glow_ext");
  h.doc.rows.soft_focus.toggle.checked = true;
  h.doc.rows.soft_focus.toggle.fire("change");
  await h.flush();
  h.doc.rows.glow_ext.toggle.checked = true;
  h.doc.rows.glow_ext.toggle.fire("change");
  await h.flush();
  const detail = h.doc.rows.soft_focus.row.afterNode;
  assert.ok(detail, "光效行应生成详情区");
  const softRadiusInput = detail.children[1].children[0];
  softRadiusInput.value = "12";
  softRadiusInput.fire("change");
  await h.flush();
  assert.equal(h.getConfirmed().effects.soft_focus.radius, 12);
  assert.equal(h.getConfirmed().effects.glow_ext.threshold, glowDef.create().threshold);

  h.doc.rows.soft_focus.reset.fire("click");
  await h.flush();
  assert.deepEqual(h.getConfirmed().effects.soft_focus, softDef.create());
  assert.equal(h.getConfirmed().effects.glow_ext.component.enabled, true, "复位不改其他效果");

  h.doc.rows.spot.toggle.checked = true;
  h.doc.rows.spot.toggle.fire("change");
  await h.flush();
  const targets = h.controller.shapeTargets();
  assert.equal(targets.length, 1);
  assert.equal(targets[0].key, "spot");
  assert.deepEqual(targets[0].shape, h.controller.getShape("spot"));
});

test("V4-14/5 作用范围绑定、损坏范围拒绝及匹配保护独立选择", async () => {
  const h = harness();
  await h.controller.refreshRangeOptions();
  h.doc.rows.gradient.toggle.checked = true;
  h.doc.rows.gradient.toggle.fire("change");
  await h.flush();
  const detail = h.doc.rows.gradient.row.afterNode;
  const rangeSelect = detail.children
    .map((c) => c.children?.[0])
    .find((c) => c?.attrs?.["aria-label"] === "渐变映射作用范围");
  assert.ok(rangeSelect, "调色项应有作用范围选择");
  assert.ok(rangeSelect.innerHTML.includes('value="range-ok"'));
  assert.ok(!rangeSelect.innerHTML.includes('value="range-broken"'), "损坏对象不列入可选范围");
  rangeSelect.value = "range-ok";
  rangeSelect.fire("change");
  await h.flush();
  assert.deepEqual(h.getConfirmed().color.gradient.range, { mask_id: "range-ok" });
  rangeSelect.value = "range-broken";
  rangeSelect.fire("change");
  await h.flush();
  assert.deepEqual(h.getConfirmed().color.gradient.range, { mask_id: "range-ok" }, "损坏范围不得静默改写");

  await h.controller.adoptReferenceMatch(
    { interpretation: 1, luminance: { component: { enabled: true, strength_percent: 50 }, spec: { component: { enabled: true, strength_percent: 50 }, range: { mask_id: "" }, protection: 1000 } } },
    { luminance: true },
  );
  await h.flush();
  const matchDetail = h.doc.getElementById("creative-box").children
    .find((c) => c.attrs?.["data-creative-detail"] === "reference_match");
  assert.ok(matchDetail, "参考匹配范围与保护详情应存在");
  const neutral = matchDetail.children
    .map((c) => c.children?.[0])
    .find((c) => c?.attrs?.["aria-label"] === "参考匹配保护中性色");
  neutral.checked = true;
  neutral.fire("change");
  await h.flush();
  assert.equal(h.getConfirmed().color.reference_match.protect_neutral, true);
  const skin = matchDetail.children
    .map((c) => c.children?.[0])
    .find((c) => c?.attrs?.["aria-label"] === "参考匹配皮肤保护范围");
  skin.value = "range-ok";
  skin.fire("change");
  await h.flush();
  assert.equal(h.getConfirmed().color.reference_match.protect_skin_range_id, "range-ok");
  assert.deepEqual(h.getConfirmed().color.gradient.range, { mask_id: "range-ok" });
});

test("V4-14/7 写入 v2 语义并在扩展接管基础时给出标示", async () => {
  const h = harness();
  h.ctx.filmStyle = {
    glow: { enabled: true, strength_percent: 60 },
    grain: { enabled: true, strength_percent: 60 },
  };
  h.doc.rows.glow_ext.toggle.checked = true;
  h.doc.rows.glow_ext.toggle.fire("change");
  await h.flush();
  assert.equal(h.getConfirmed().version, 2, "新创意写入使用 v2 语义");
  assert.equal(h.doc.rows.glow_ext.row.attrs["data-takeover"], "1", "扩展接管基础强度");
  assert.equal(h.doc.rows.grain_size.row.attrs["data-takeover"], "0");

  h.doc.rows.glow_ext.toggle.checked = false;
  h.doc.rows.glow_ext.toggle.fire("change");
  await h.flush();
  assert.equal(h.doc.rows.glow_ext.row.attrs["data-takeover"], "0", "停用扩展恢复基础");
  assert.equal(h.getConfirmed().version, 2);
});

test("V4-14/8 暗角快速拖到 45：慢开始与草稿回执下只开始一次、只确认一次末值", async () => {
  const doc = mockDom();
  const calls = [];
  let confirmed = null;
  let draft = null;
  const ctx = { creativeStyle: null, activationId: 7 };
  const delay = (ms, value) => new Promise((r) => setTimeout(() => r(value), ms));
  const invoke = async (name, req) => {
    calls.push({ name, req });
    if (name === "prod_gesture_begin_intent") return delay(30, { session: 1, gesture: 1 });
    if (name === "prod_gesture_apply_intent") {
      const patch = req.req.patches[0];
      draft = patch.clear ? null : JSON.parse(patch.segmentJson);
      return delay(35, { draft: { creative_style: draft }, renderGeneration: 1 });
    }
    if (name === "prod_gesture_commit_intent") {
      confirmed = draft;
      ctx.creativeStyle = confirmed;
      return { status: "confirmed", revision: 2, document: { creative_style: confirmed }, renderGeneration: 2, save: {} };
    }
    if (name === "prod_gesture_cancel_intent") return {};
    return {};
  };
  const sharedIntent = createGestureController({
    invoke, readActivation: () => 7, readSourceId: () => "photo-1",
    readEditContext: () => 1, requestPreview: () => {}, requestClearFrame: () => {},
  });
  const controller = createCreativeStyleController({
    document: doc, invoke, readContext: () => ctx, sharedIntent,
    isTrialActive: () => false, status() {}, fail(error) { throw new Error(error); },
    applyRevision() {}, refreshStatus: async () => {}, refreshPanel: async () => {},
    requestPreview: async () => {},
  });
  controller.bind();
  const row = doc.rows.vignette;
  row.slider.fire("pointerdown");
  for (const v of ["10", "25", "40", "45"]) {
    row.slider.value = v;
    row.slider.fire("input");
  }
  row.slider.fire("pointerup"); // 松手时开始回执仍在等待
  await new Promise((r) => setTimeout(r, 180));
  assert.equal(calls.filter((c) => c.name === "prod_gesture_begin_intent").length, 1);
  assert.equal(calls.filter((c) => c.name === "prod_gesture_commit_intent").length, 1);
  const drafts = calls.filter((c) => c.name === "prod_gesture_apply_intent");
  assert.deepEqual(drafts.map((c) => c.req.req.seq), drafts.map((_, i) => i + 1), "补丁序号严格递增");
  assert.equal(confirmed.effects.vignette.component.strength_percent, 45, "末值像素对应的强度为 45");
  assert.equal(confirmed.version, 2);
});

test("V4-14/9 键盘连续调整与失焦结束：一次提交末值", async () => {
  const h = harness();
  const row = h.doc.rows.vignette;
  row.slider.fire("keydown", { key: "ArrowRight" });
  for (const v of ["20", "35", "45"]) {
    row.slider.value = v;
    row.slider.fire("input");
  }
  row.slider.fire("keyup", { key: "ArrowRight" });
  await h.flush();
  await h.flush();
  assert.equal(h.calls.filter((c) => c.name === "prod_gesture_begin_intent").length, 1);
  assert.equal(h.calls.filter((c) => c.name === "prod_gesture_commit_intent").length, 1);
  assert.equal(h.getConfirmed().effects.vignette.component.strength_percent, 45);
});

test("V4-14/9 数值框离散提交一次，非法格式保留上个有效值", async () => {
  const h = harness();
  const number = h.doc.rows.fade.row.children.find((c) => c.className === "creative-number");
  assert.ok(number, "每行应有可读写的数值框");
  number.value = "abc";
  number.fire("change");
  await h.flush();
  assert.equal(h.getConfirmed(), null, "非法输入不写历史");
  number.value = "45";
  number.fire("change");
  await h.flush();
  assert.equal(h.calls.filter((c) => c.name === "prod_gesture_commit_intent").length, 1);
  assert.equal(h.getConfirmed().effects.fade.component.strength_percent, 45);
});

test("V4-14/9 丢捕获、Esc、窗口失焦与重复松手均不重复写历史", async () => {
  for (const cancel of ["lostpointercapture", "escape", "window-blur", "double-up"]) {
    const h = harness();
    const row = h.doc.rows.vignette;
    row.slider.fire("pointerdown");
    await h.flush();
    row.slider.value = "80";
    row.slider.fire("input");
    await h.flush();
    if (cancel === "lostpointercapture") row.slider.fire("lostpointercapture");
    else if (cancel === "escape") h.doc.fireWindow("keydown", { key: "Escape" });
    else if (cancel === "window-blur") h.doc.fireWindow("blur");
    else {
      row.slider.fire("pointerup");
      row.slider.fire("pointerup"); // 次生重复结束
      row.slider.fire("change");    // 次生 change
    }
    await h.flush();
    await h.flush();
    assert.equal(h.calls.filter((c) => c.name === "prod_gesture_commit_intent").length,
      cancel === "double-up" ? 1 : 0, `${cancel} 的提交次数`);
    if (cancel !== "double-up") {
      assert.equal(h.getConfirmed(), null, `${cancel} 不写历史`);
    }
  }
});

test("V4-14/9 确认拒绝与回执丢失按原身份核对，不重复写入", async () => {
  const doc = mockDom();
  const calls = [];
  let confirmed = null;
  let draft = null;
  const ctx = { creativeStyle: null, activationId: 7 };
  const invoke = async (name, req) => {
    calls.push({ name, req });
    if (name === "prod_gesture_begin_intent") return { session: 1, gesture: 1 };
    if (name === "prod_gesture_apply_intent") {
      draft = JSON.parse(req.req.patches[0].segmentJson);
      return { draft: { creative_style: draft }, renderGeneration: 1 };
    }
    if (name === "prod_gesture_commit_intent") {
      throw new Error("service.commit_lost");
      confirmed = draft;
      ctx.creativeStyle = confirmed;
      return { status: "confirmed", revision: 2, document: { creative_style: confirmed }, renderGeneration: 2, save: {} };
    }
    if (name === "prod_gesture_settle_status") {
      return { status: "confirmed", revision: 2, document: { creative_style: draft }, renderGeneration: 2, save: {} };
    }
    return {};
  };
  const sharedIntent = createGestureController({
    invoke, readActivation: () => 7, readSourceId: () => "photo-1",
    readEditContext: () => 1, requestPreview: () => {}, requestClearFrame: () => {},
  });
  const controller = createCreativeStyleController({
    document: doc, invoke, readContext: () => ctx, sharedIntent,
    isTrialActive: () => false, status() {}, fail() {},
    applyRevision() {}, refreshStatus: async () => {}, refreshPanel: async () => {},
    requestPreview: async () => {},
  });
  controller.bind();
  doc.rows.fade.toggle.checked = true;
  doc.rows.fade.toggle.fire("change");
  await new Promise((r) => setTimeout(r, 40));
  await new Promise((r) => setTimeout(r, 40));
  assert.ok(calls.some((c) => c.name === "prod_gesture_settle_status"), "回执丢失后按原意图查询结算");
  assert.equal(calls.filter((c) => c.name === "prod_gesture_commit_intent").length, 1, "不重复写入");
  assert.equal(await sharedIntent.retryUncertain(), null, "已确认后无未明结算");
});

test("试用激活时控件被禁用", () => {
  const doc = mockDom();
  const sharedIntent = createGestureController({
    invoke: async () => ({}), readActivation: () => 7, readSourceId: () => "p",
    readEditContext: () => 1, requestPreview: () => {}, requestClearFrame: () => {},
  });
  const controller = createCreativeStyleController({
    document: doc, invoke: async () => ({}), readContext: () => ({ creativeStyle: null }),
    sharedIntent, isTrialActive: () => true, status() {}, fail() {},
    applyRevision() {}, refreshStatus: async () => {}, refreshPanel: async () => {}, requestPreview: async () => {},
  });
  controller.bind();
  controller.syncFromContext();
  assert.equal(doc.rows.gradient.toggle.disabled, true);
});
