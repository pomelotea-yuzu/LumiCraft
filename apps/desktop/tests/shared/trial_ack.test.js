// V4-13 · 风格候选回执归属回归（新严格 TS 控制器）：迟到回执不得点亮或覆盖候选。
import test from "node:test";
import assert from "node:assert/strict";
import { createStyleController } from "../../src/develop/style_controller.js";

function element() {
  return {
    disabled: false,
    hidden: false,
    textContent: "",
    value: "",
    checked: false,
    scrollTop: 0,
    dataset: {},
    append() {},
    replaceChildren() {},
    querySelector() { return null; },
    querySelectorAll() { return []; },
    addEventListener() {},
    setAttribute() {},
    removeAttribute() {},
    remove() {},
    focus() {},
    scrollIntoView() {},
    getBoundingClientRect() { return { left: 0, top: 0, right: 0, bottom: 0 }; },
  };
}

function harness() {
  const context = {
    sourceId: "photo-1",
    activationId: 41,
    editContext: 7,
    revision: 3,
    document: null,
  };
  const calls = { trial: [], cancels: [], previews: [], statuses: [] };
  const acks = [];
  const elements = new Map();
  const doc = {
    body: { dataset: {} },
    defaultView: {},
    activeElement: null,
    createElement: element,
    addEventListener() {},
    querySelectorAll() { return []; },
    getElementById(id) {
      if (!elements.has(id)) elements.set(id, element());
      return elements.get(id);
    },
  };
  let controller;
  controller = createStyleController({
    document: doc,
    invoke: async (command, args) => {
      if (command === "prod_preset_trial") {
        calls.trial.push(args.req);
        return new Promise((resolve, reject) => acks.push({ resolve, reject }));
      }
      if (command === "prod_lut_trial_cancel") {
        calls.cancels.push(args.req);
        return {};
      }
      throw new Error(`unexpected invoke ${command}`);
    },
    readContext: () => context,
    publishViewport: async () => {},
    requestPreview: async () => { calls.previews.push(controller.trialToken); },
    status: (text) => calls.statuses.push(text),
    clearError: () => {},
    fail: (text) => calls.statuses.push(`error:${text}`),
    applyRevision: (out) => { context.revision = out.revision; },
    refreshStatus: async () => {},
    refreshPanel: async () => {},
    refreshStack: async () => {},
  });
  return { context, calls, acks, controller };
}

async function dispatched() {
  await Promise.resolve();
  await Promise.resolve();
}

function entry(id, name) {
  return {
    id: `preset:${id}`,
    kind: "preset",
    resourceId: id,
    name,
    originalName: name,
    categories: [],
    favorite: false,
    shortDigest: "",
    digest: "",
    patchId: "",
    usable: true,
    reason: null,
    defaultKeys: ["exposure.ev"],
    missingValues: false,
    partial: false,
  };
}

function task(id, name, keys) {
  return {
    kind: "preset",
    entry: entry(id, name),
    mode: "pin",
    presetId: id,
    keys,
    reports: [],
  };
}

function ackFor(req, token) {
  return {
    intent: req.intent,
    activationId: req.activation,
    editContext: req.editContext,
    baseRevision: req.baseRevision,
    token,
    keys: req.keys,
  };
}

test("有效取消后迟到的开始成功回执不得重新点亮试用", async () => {
  const h = harness();
  const started = h.controller.startTrial(task("1", "暖调", ["exposure.ev"]));
  await dispatched();
  assert.equal(h.controller.trialToken, 0);

  await h.controller.notifyTrialInvalidated(true);
  assert.equal(h.controller.trialToken, 0);
  const cancels = h.calls.cancels.length;
  assert.ok(cancels >= 1, "取消按更高意图发给服务");
  assert.ok(h.calls.cancels[0].intent > h.calls.trial[0].intent);
  assert.equal(h.calls.cancels[0].activation, 41);
  assert.equal(h.calls.cancels[0].editContext, 7);
  const previews = h.calls.previews.length;

  h.acks[0].resolve(ackFor(h.calls.trial[0], 11));
  await started;
  assert.equal(h.controller.trialToken, 0, "旧成功回执不安装令牌");
  assert.equal(h.calls.previews.length, previews, "旧成功回执不触发预览");
});

test("切换激活后迟到的开始成功回执不得覆盖当前试用", async () => {
  const h = harness();
  const started = h.controller.startTrial(task("1", "暖调", ["exposure.ev"]));
  await dispatched();
  h.context.activationId = 42;
  h.acks[0].resolve(ackFor(h.calls.trial[0], 11));
  await started;
  assert.equal(h.controller.trialToken, 0);
  assert.equal(h.calls.previews.length, 0);
});

test("B 先返回、A 后返回：旧回执不回退令牌也不再预览", async () => {
  const h = harness();
  const a = h.controller.startTrial(task("1", "A", ["exposure.ev"]));
  await dispatched();
  const b = h.controller.startTrial(task("2", "B", ["tone.contrast"]));
  await dispatched();

  h.acks[1].resolve(ackFor(h.calls.trial[1], 12));
  await b;
  assert.equal(h.controller.trialToken, 12);

  h.acks[0].resolve(ackFor(h.calls.trial[0], 11));
  await a;
  assert.equal(h.controller.trialToken, 12, "旧令牌 11 不得覆盖新令牌 12");
  assert.equal(h.calls.previews.length, 1, "旧回执不得再请求一次预览");
});

test("A 先返回、B 后返回：旧回执不清新请求的在途状态", async () => {
  const h = harness();
  const a = h.controller.startTrial(task("1", "A", ["exposure.ev"]));
  await dispatched();
  const b = h.controller.startTrial(task("2", "B", ["tone.contrast"]));
  await dispatched();

  h.acks[0].resolve(ackFor(h.calls.trial[0], 11));
  await a;
  assert.equal(h.controller.trialToken, 0, "旧回执此时不该安装");
  assert.equal(h.controller.trialPending, true, "A 的收尾不能清掉 B 的 pending");
  assert.equal(h.calls.previews.length, 0);

  h.acks[1].resolve(ackFor(h.calls.trial[1], 12));
  await b;
  assert.equal(h.controller.trialToken, 12);
  assert.equal(h.calls.previews.length, 1);
});

test("正常顺序的成功回执按原路径安装令牌并请求一次预览", async () => {
  const h = harness();
  const started = h.controller.startTrial(task("1", "暖调", ["exposure.ev"]));
  await dispatched();
  h.acks[0].resolve(ackFor(h.calls.trial[0], 11));
  await started;

  assert.equal(h.controller.trialToken, 11);
  assert.equal(h.calls.previews.length, 1);
  assert.equal(h.calls.trial[0].intent, 1);
  assert.deepEqual(h.calls.trial[0].keys, ["exposure.ev"]);
  assert.equal(h.calls.trial[0].all, false);
});
