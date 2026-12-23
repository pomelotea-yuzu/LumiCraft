// C20 · 胶片效果右栏与草稿手势的纯逻辑回归。
import assert from "node:assert/strict";
import test from "node:test";
import { createFilmController } from "../../src/develop/film_controller.js";

function element() {
  const listeners = {};
  return {
    hidden: true,
    disabled: false,
    checked: false,
    value: "0",
    textContent: "",
    addEventListener(name, fn) { listeners[name] = fn; },
    fire(name, event) { return listeners[name]?.(event); },
  };
}

function mockDom() {
  const rows = {};
  for (const key of ["texture", "grain", "glow"]) {
    rows[key] = {
      row: element(),
      toggle: element(),
      slider: element(),
      output: element(),
      reset: element(),
    };
  }
  const ids = {
    "film-trial-hint": element(),
    "film-status": element(),
  };
  return {
    rows,
    querySelector(selector) {
      const match = /data-film="(\w+)"/.exec(selector);
      return match ? rows[match[1]].row : null;
    },
    getElementById: (id) => ids[id] ?? null,
    activeElement: null,
  };
}

function makeController({ filmStyle = null, trialActive = false } = {}) {
  const doc = mockDom();
  // 挂子控件：控制器在 row 上 querySelector 各自类。
  for (const [key, row] of Object.entries(doc.rows)) {
    row.row.querySelector = (cls) => {
      if (cls === ".film-on") return row.toggle;
      if (cls === ".film-strength") return row.slider;
      if (cls === "output") return row.output;
      if (cls === ".film-reset") return row.reset;
      return null;
    };
  }
  const calls = [];
  let revision = 1;
  let lastDraft = filmStyle;
  const controller = createFilmController({
    document: doc,
    invoke: async (name, req) => {
      calls.push([name, req]);
      if (name === "prod_film_gesture_begin") return { session: 1, gesture: 7 };
      if (name === "prod_film_gesture_draft") { lastDraft = req.req.style; return {}; }
      if (name === "prod_film_gesture_commit") {
        revision += 1;
        return { revision, changed: true, renderGeneration: revision, document: { film_style: lastDraft } };
      }
      if (name === "prod_film_set") {
        revision += 1;
        return { revision, changed: true, renderGeneration: revision, document: { film_style: req.req.style } };
      }
      return {};
    },
    readContext: () => ({ filmStyle, activationId: 1 }),
    isTrialActive: () => trialActive,
    status: () => {},
    fail: () => {},
    applyRevision: () => {},
    refreshStatus: async () => {},
    refreshPanel: async () => {},
    requestPreview: async () => {},
  });
  return { controller, doc, calls, get revision() { return revision; } };
}

test("默认无段时三项关闭并显示建议强度", () => {
  const { controller, doc } = makeController();
  controller.syncFromContext();
  assert.equal(doc.rows.texture.toggle.checked, false);
  assert.equal(doc.rows.texture.slider.value, "35");
  assert.equal(doc.rows.grain.slider.value, "25");
  assert.equal(doc.rows.glow.slider.value, "30");
});

test("已确认段回填开关与强度", () => {
  const style = {
    version: 1,
    texture: { enabled: true, strength_percent: 60 },
    grain: { enabled: false, strength_percent: 40 },
    glow: { enabled: true, strength_percent: 10 },
  };
  const { controller, doc } = makeController({ filmStyle: style });
  controller.syncFromContext();
  assert.equal(doc.rows.texture.toggle.checked, true);
  assert.equal(doc.rows.texture.slider.value, "60");
  assert.equal(doc.rows.grain.toggle.checked, false);
  assert.equal(doc.rows.glow.toggle.checked, true);
});

test("试用在途时控件禁用", () => {
  const { controller, doc } = makeController({ trialActive: true });
  controller.syncFromContext();
  assert.equal(doc.rows.texture.toggle.disabled, true);
  assert.equal(doc.rows.grain.slider.disabled, true);
  assert.equal(doc.rows.glow.reset.disabled, true);
});

test("开关走一次性 set，不借手势令牌", async () => {
  const { controller, doc, calls } = makeController();
  controller.bind();
  controller.syncFromContext();
  doc.rows.texture.toggle.checked = true;
  await doc.rows.texture.toggle.fire("change");
  const setCall = calls.find(([name]) => name === "prod_film_set");
  assert.ok(setCall, "应调用一次性 set");
  assert.equal(setCall[1].req.style.texture.enabled, true);
  assert.equal(calls.some(([name]) => name === "prod_film_gesture_begin"), false);
});

test("滑块提交后下一次开关保留刚确认的强度", async () => {
  const ctx = makeController();
  const { controller, doc, calls } = ctx;
  controller.bind();
  // 模拟拖动：pointerdown → input → pointerup(触发 commit)。
  doc.rows.grain.slider.value = "88";
  await doc.rows.grain.slider.fire("pointerdown");
  await new Promise((r) => setTimeout(r, 30));
  await doc.rows.grain.slider.fire("input");
  await new Promise((r) => setTimeout(r, 30));
  await doc.rows.grain.slider.fire("pointerup");
  await new Promise((r) => setTimeout(r, 30));
  assert.equal(ctx.revision, 2, "拖动应提交一次修订");
  // 随后切换质感开关：请求里必须保留颗粒 88。
  doc.rows.texture.toggle.checked = true;
  await doc.rows.texture.toggle.fire("change");
  const setCall = calls.filter(([name]) => name === "prod_film_set").at(-1);
  assert.equal(setCall[1].req.style.grain.strength_percent, 88,
    "开关不能把刚拖出的强度回退到旧基线");
});

test("丢弃草稿只取消手势且不写修订", async () => {
  const { controller, calls, revision } = makeController();
  controller.bind();
  await controller.discardDraft();
  assert.equal(controller.hasPendingDraft, false);
  assert.equal(revision, 1);
  assert.equal(calls.some(([name]) => name === "prod_film_gesture_commit"), false);
});
