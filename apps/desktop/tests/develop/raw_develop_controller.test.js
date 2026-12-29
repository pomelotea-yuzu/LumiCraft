// V3-04 · 显影面板控制器：mock DOM 上验证绑定、回填、受限禁用与命令调用。
import assert from "node:assert/strict";
import { test } from "node:test";
import { createRawDevelopController } from "../../src/develop/raw_develop_controller.js";

const KEYS = [
  "highlightRecovery", "luminanceDenoise", "colorDenoise", "sharpen",
  "distortionCorrection", "lateralCa", "vignette", "defringe",
];

function element() {
  const listeners = {};
  return {
    hidden: false,
    disabled: false,
    checked: false,
    value: "0",
    textContent: "",
    addEventListener(name, fn) { listeners[name] = fn; },
    fire(name) { return listeners[name]?.(); },
  };
}

function mockDom() {
  const rows = {};
  for (const key of KEYS) {
    const input = element();
    const output = element();
    const limit = element();
    const reset = element();
    const number = element();
    const row = element();
    row.querySelector = (sel) => {
      if (sel === "input") return input;
      if (sel === "output") return output;
      if (sel === ".develop-limit") return limit;
      if (sel === ".develop-reset") return reset;
      if (sel === ".develop-num") return number;
      return null;
    };
    rows[key] = { row, input, output, limit, reset, number };
  }
  const box = element();
  box.querySelector = (sel) => {
    const m = /\[data-develop="(\w+)"\]/.exec(sel);
    return m ? rows[m[1]]?.row : null;
  };
  const ids = {
    "raw-develop-box": box,
    "raw-develop-decoder": element(),
    "raw-develop-wb": element(),
    "raw-develop-style": element(),
    "raw-develop-basis": element(),
    "raw-develop-extra": element(),
    "raw-develop-limits": element(),
  };
  return {
    box, rows, ids,
    getElementById(id) { return ids[id] ?? null; },
    querySelector(sel) {
      const m = /\[data-develop="(\w+)"\]/.exec(sel);
      return m ? rows[m[1]]?.row : null;
    },
  };
}

function developInfo(overrides = {}) {
  return {
    decoder: "com.nikon.raw-image|8",
    wbBasis: "as_shot",
    neutralTemperatureK: 5000,
    highlightRecoverySupported: true,
    luminanceDenoiseSupported: true,
    colorDenoiseSupported: false, // 受限
    sharpenSupported: true,
    lensCorrectionSupported: false,
    luminanceDenoiseDefault: 30,
    colorDenoiseDefault: 50,
    sharpenDefault: 100,
    ...overrides,
  };
}

function harness(info = developInfo(), doc = {}) {
  const dom = mockDom();
  const calls = [];
  const ctx = { developInfo: info, document: doc, activationId: 7 };
  let revision = { document: doc, revision: 1, renderGeneration: 1 };
  const c = createRawDevelopController({
    document: dom,
    invoke: async (name, args) => {
      calls.push({ name, args });
      return { document: { raw_develop: args.req }, revision: 2, renderGeneration: 2 };
    },
    readContext: () => ctx,
    status: () => {},
    fail: (m) => { ctx.lastError = m; },
    applyRevision: (out) => { revision = out; ctx.document = out.document; },
    refreshStatus: async () => {},
    requestPreview: async () => {},
  });
  return { dom, calls, ctx, c, get revision() { return revision; } };
}

test("syncFromContext 构建规格并回填：白平衡/风格/本片初值与摘要", () => {
  const h = harness();
  h.c.syncFromContext();
  assert.equal(h.dom.ids["raw-develop-box"].hidden, false);
  // V4-12：技术解码器标识移入「文件与色彩」，显影摘要先显示白平衡依据与入口。
  assert.equal(h.c.spec.decoder, "com.nikon.raw-image|8");
  assert.equal(h.dom.ids["raw-develop-decoder"].textContent, "");
  assert.equal(h.dom.ids["raw-develop-wb"].textContent, "拍摄值 · 5000K");
  assert.equal(h.dom.ids["raw-develop-style"].textContent, "风格 · 无");
  assert.match(h.dom.ids["raw-develop-basis"].textContent, /镜头校正依据：/);
  assert.match(h.dom.ids["raw-develop-extra"].textContent, /额外细节：未启用/);
  assert.ok(h.dom.ids["raw-develop-limits"].textContent.includes("已知限制"));
  // 亮度降噪继承初值 30；锐化初值 100（满）
  assert.equal(h.dom.rows.luminanceDenoise.input.value, "30");
  assert.equal(h.dom.rows.sharpen.input.value, "100");
});

test("高光恢复本片初值为开时按初值显示，覆盖/复位沿用继承语义", () => {
  const h = harness(developInfo({ highlightRecoveryDefault: true }));
  h.c.syncFromContext();
  assert.equal(h.dom.rows.highlightRecovery.input.checked, true);
  const off = harness(developInfo({ highlightRecoveryDefault: true }), {
    raw_develop: { overrides: { highlightRecovery: false } },
  });
  off.c.syncFromContext();
  assert.equal(off.dom.rows.highlightRecovery.input.checked, false, "显式关闭覆盖本片初值");
});

test("受限项禁用并给出说明，暗角/紫边自研恒可用", () => {
  const h = harness();
  h.c.syncFromContext();
  assert.equal(h.dom.rows.colorDenoise.input.disabled, true);
  assert.ok(h.dom.rows.colorDenoise.limit.textContent.includes("彩色降噪"));
  assert.equal(h.dom.rows.distortionCorrection.input.disabled, true);
  assert.equal(h.dom.rows.lateralCa.input.disabled, true, "横向色差无可靠数据恒禁用");
  assert.ok(h.dom.rows.lateralCa.limit.textContent.includes("分通道"));
  assert.equal(h.dom.rows.vignette.input.disabled, false);
  assert.equal(h.dom.rows.defringe.input.disabled, false);
});

test("普通图无 developInfo：面板隐藏", () => {
  const h = harness(null);
  h.c.syncFromContext();
  assert.equal(h.dom.ids["raw-develop-box"].hidden, true);
});

test("控件 change → 调 prod_set_raw_develop 并回填修订", async () => {
  const h = harness();
  h.c.syncFromContext();
  h.c.bind();
  h.dom.rows.vignette.input.value = "35";
  h.dom.rows.vignette.input.fire("change");
  // 等微任务链完成
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(h.calls.length, 1);
  assert.equal(h.calls[0].name, "prod_set_raw_develop");
  assert.equal(h.calls[0].args.req.vignette, 35);
  assert.equal(h.calls[0].args.req.activation, 7);
  // 未改的锐化发 null（继承初值），不是把初值 100 当覆盖写回
  assert.equal(h.calls[0].args.req.sharpen, null);
  assert.equal(h.revision.revision, 2);
});

test("重开后从 document 段回填覆盖值", () => {
  const doc = {
    raw_develop: {
      overrides: { colorDenoise: 0 },
      lens: { vignette: 40 },
    },
  };
  const h = harness(developInfo(), doc);
  h.c.syncFromContext();
  assert.equal(h.dom.rows.colorDenoise.input.value, "0");
  assert.equal(h.dom.rows.vignette.input.value, "40");
});

test("复位按钮：有覆盖时可用，点击发 null 继承初值", async () => {
  const doc = {
    raw_develop: {
      overrides: { colorDenoise: 0 },
      lens: { vignette: 40 },
    },
  };
  const h = harness(developInfo(), doc);
  h.c.syncFromContext();
  h.c.bind();
  assert.equal(h.dom.rows.vignette.reset.disabled, false, "有覆盖时复位可用");
  assert.equal(h.dom.rows.sharpen.reset.disabled, true, "无覆盖时复位禁用");

  h.dom.rows.vignette.reset.fire("click");
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(h.calls.length, 1);
  assert.equal(h.calls[0].name, "prod_set_raw_develop");
  assert.equal(h.calls[0].args.req.vignette, null, "复位发 null 继承本片初值");
  // 其它未动项保持原覆盖或 null
  assert.equal(h.calls[0].args.req.colorDenoise, 0, "其它覆盖不受影响");
});

test("数值精确输入：合法值提交、非法值就地提示且不发命令", async () => {
  const h = harness();
  h.c.syncFromContext();
  h.c.bind();

  // 亮度降噪输入 55（合法）：发命令，值为 55。
  h.dom.rows.luminanceDenoise.number.value = "55";
  h.dom.rows.luminanceDenoise.number.fire("change");
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(h.calls.length, 1, "合法值应提交一次");
  assert.equal(h.calls[0].args.req.luminanceDenoise, 55);

  // 越界 150：提示范围，不发新命令，输入框回填原值。
  const before = h.calls.length;
  h.dom.rows.luminanceDenoise.number.value = "150";
  h.dom.rows.luminanceDenoise.number.fire("change");
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(h.calls.length, before, "越界值不得提交");
  assert.match(h.ctx.lastError ?? "", /超出范围/);
});

function gestureHarness() {
  const dom = mockDom();
  const calls = [];
  const doc = { raw_develop: { overrides: {}, lens: {} } };
  const ctx = { developInfo: developInfo(), document: doc, activationId: 7 };
  const c = createRawDevelopController({
    document: dom,
    invoke: async (name, args) => {
      calls.push({ name, args });
      if (name === "prod_raw_develop_gesture_begin") return { session: 3, gesture: 9 };
      if (name === "prod_raw_develop_gesture_draft") return { draft: "raw_develop" };
      if (name === "prod_raw_develop_gesture_commit") {
        return { draft: "raw_develop", changed: true, revision: 5, document: doc };
      }
      if (name === "prod_raw_develop_gesture_cancel") return { document: doc };
      return { document: doc, revision: 5 };
    },
    readContext: () => ctx,
    status: () => {},
    fail: (m) => { ctx.lastError = m; },
    applyRevision: (out) => { ctx.document = out.document; },
    refreshStatus: async () => {},
    requestPreview: async () => {},
  });
  return { dom, calls, ctx, c };
}

test("滑杆拖动：input 走草稿手势，松手 change 用同一令牌确认", async () => {
  const h = gestureHarness();
  h.c.syncFromContext();
  h.c.bind();
  const slider = h.dom.rows.luminanceDenoise.input;
  slider.value = "42";
  slider.fire("input");
  await new Promise((r) => setTimeout(r, 0));
  slider.fire("change");
  await new Promise((r) => setTimeout(r, 10));
  assert.deepEqual(
    h.calls.map((x) => x.name),
    [
      "prod_raw_develop_gesture_begin",
      "prod_raw_develop_gesture_draft",
      "prod_raw_develop_gesture_commit",
    ],
  );
  assert.deepEqual(h.calls[1].args.req.token, { session: 3, gesture: 9 });
  assert.equal(h.calls[1].args.req.req.luminanceDenoise, 42);
  assert.deepEqual(h.calls[2].args.req, { token: { session: 3, gesture: 9 } });
  assert.equal(h.ctx.lastError, undefined);
});

test("滑杆拖动被取消：pointercancel 用解析后的令牌撤销", async () => {
  const h = gestureHarness();
  h.c.syncFromContext();
  h.c.bind();
  const slider = h.dom.rows.vignette.input;
  slider.value = "30";
  slider.fire("input");
  await new Promise((r) => setTimeout(r, 0));
  slider.fire("pointercancel");
  await new Promise((r) => setTimeout(r, 10));
  const cancel = h.calls.find((x) => x.name === "prod_raw_develop_gesture_cancel");
  assert.ok(cancel, "应调用取消命令");
  assert.deepEqual(cancel.args.req, { token: { session: 3, gesture: 9 } });
});
