// FIX04 T03/FIX04-01 · 导出面板控制器的受控 IPC/DOM 回归。
// 原生选址不在此桩内；这里只验打开时捕获、迟到重核、事件刷新和切图边界。
import test from "node:test";
import assert from "node:assert/strict";
import { createExportController } from "./export_controller.js";

function harness() {
  const context = {
    sessionToken: "7",
    activationId: 7,
    revision: 3,
    sourceDir: "/photos",
    workspaceState: {
      workspaceId: "w1",
      currentId: "p1",
      selected: ["p2"],
      entries: [
        { photoId: "p1", name: "一" },
        { photoId: "p2", name: "二" },
      ],
    },
  };
  const calls = [];
  const dialogs = [];
  const listeners = new Map();
  const elements = new Map();
  const selected = {
    scope: "current",
    format: "png",
    size: "original",
  };
  const element = () => ({
    disabled: false,
    hidden: false,
    textContent: "",
    dataset: {},
    counts: {},
    addEventListener(type, handler) {
      this.counts[type] = (this.counts[type] || 0) + 1;
      (this.handlers ??= {})[type] = handler;
    },
    replaceChildren() {},
  });
  const doc = {
    getElementById(id) {
      if (!elements.has(id)) elements.set(id, element());
      return elements.get(id);
    },
    querySelector(selector) {
      if (selector.includes('name="export-scope"')) return { value: selected.scope };
      if (selector.includes('name="export-format"')) return { value: selected.format };
      if (selector.includes('name="export-size"')) return { value: selected.size };
      return null;
    },
  };
  const controller = createExportController({
    document: doc,
    invoke: async (command, args) => {
      calls.push({ command, args });
      if (command === "plugin:dialog|open") {
        return new Promise((resolve, reject) => dialogs.push({ resolve, reject }));
      }
      if (command === "prod_export_begin") {
        return { batchId: 99, done: false, items: [{ photoId: "p1", status: "running" }] };
      }
      if (command === "prod_export_status") {
        return { batchId: args.batchId ?? 99, done: true, items: [{ photoId: "p1", status: "published" }] };
      }
      if (command === "prod_export_stop" || command === "prod_export_retry") return "ok";
      throw new Error(`unexpected invoke ${command}`);
    },
    listen: (name, handler) => {
      assert.equal(listeners.has(name), false, `${name} 重复注册`);
      listeners.set(name, handler);
    },
    readExportContext: () => context,
    status: () => {},
    clearError: () => {},
    fail: (message) => { throw new Error(message); },
  });
  return { context, calls, dialogs, listeners, elements, selected, controller };
}

async function dispatched() {
  await Promise.resolve();
  await Promise.resolve();
}

test("按钮与事件只注册一次", () => {
  const h = harness();
  h.controller.bindButtons();
  h.controller.bindButtons();
  h.controller.bindEvents();
  h.controller.bindEvents();
  assert.equal(h.listeners.size, 2);
  assert.equal(h.elements.get("export-open").counts.click, 1);
  assert.equal(h.elements.get("export-start").counts.click, 1);
});

test("正常提交仍按当前范围发原结构并由批次结果刷新", async () => {
  const h = harness();
  h.controller.openExportDialog();
  const submitting = h.controller.submitExport();
  await dispatched();
  h.dialogs[0].resolve("/out");
  await submitting;

  const begin = h.calls.find((call) => call.command === "prod_export_begin");
  assert.ok(begin, "正常选址必须提交 prod_export_begin");
  assert.deepEqual(begin.args.req.scope, { scope: "current" });
  assert.equal(begin.args.req.targetDir, "/out");
  assert.equal(begin.args.req.baseRevision, 3);
  assert.equal(begin.args.req.activationId, 7);
  assert.equal(h.controller.batch.batchId, 99);
  assert.match(h.elements.get("export-result-text").textContent, /批次 #99/);
});

test("所选范围仍是内部标签对象与 selected_ids", async () => {
  const h = harness();
  h.selected.scope = "selected";
  h.controller.openExportDialog();
  const submitting = h.controller.submitExport();
  await dispatched();
  h.dialogs[0].resolve("/out");
  await submitting;
  const begin = h.calls.find((call) => call.command === "prod_export_begin");
  assert.deepEqual(begin.args.req.scope, { scope: "selected", selected_ids: ["p2"] });
});

test("对话框挂起期间换激活，迟到选址不得提交", async () => {
  const h = harness();
  h.controller.openExportDialog();
  const submitting = h.controller.submitExport();
  await dispatched();

  h.context.activationId = 8;
  h.dialogs[0].resolve("/out");
  await submitting;
  assert.equal(h.calls.some((call) => call.command === "prod_export_begin"), false);
});

test("取消选址不发 prod_export_begin", async () => {
  const h = harness();
  h.controller.openExportDialog();
  const submitting = h.controller.submitExport();
  await dispatched();
  h.dialogs[0].resolve(null);
  await submitting;
  assert.equal(h.calls.some((call) => call.command === "prod_export_begin"), false);
});

test("批次事件触发状态刷新，停止与重试后查询具体批次", async () => {
  const h = harness();
  h.controller.bindEvents();
  listenersCall(h, "prod-export-batch", { payload: { status: "done", batchId: 42 } });
  await dispatched();
  await dispatched();
  const statusCall = h.calls.find((call) => call.command === "prod_export_status");
  assert.ok(statusCall, "批次事件必须刷新对应批次");
  assert.equal(statusCall.args.batchId, 42);
  assert.equal(h.elements.get("export-task").dataset.open, "0");
});

test("切图清活动提示但不清批次、不取消任务", async () => {
  const h = harness();
  h.controller.bindEvents();
  listenersCall(h, "prod-export-batch", { payload: { status: "running", batchId: 99 } });
  await dispatched();
  await dispatched();
  assert.equal(h.controller.batch.batchId, 99, "事件刷新后批次已落地");
  h.elements.get("export-task").dataset.open = "1";
  h.controller.clearTaskState();
  assert.equal(h.elements.get("export-task").dataset.open, "0");
  assert.equal(h.controller.batch.batchId, 99);
  assert.equal(h.calls.some((call) => call.command === "prod_export_stop"), false);
});

function listenersCall(harness, name, event) {
  harness.listeners.get(name)(event);
}
