// V4-11 T10 · 接纳确认状态：回执丢失查询、重复提交、启动失败等待继续、送交后关闭与晚回包隔离。
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createExportController } from "../../src/export/export_controller.js";

const html = readFileSync(new URL("../../src/production.html", import.meta.url), "utf8");

function radioGroups() {
  const groups = new Map(["export-scope", "export-format", "export-size"].map((name) => [name, []]));
  for (const match of html.matchAll(/<input\b[^>]*>/g)) {
    const tag = match[0];
    const name = tag.match(/name="([^"]+)"/)?.[1];
    if (!groups.has(name)) continue;
    const label = { hidden: false, dataset: {} };
    groups.get(name).push({
      name,
      value: tag.match(/value="([^"]+)"/)?.[1] ?? "",
      checked: /\bchecked\b/.test(tag),
      disabled: false,
      handlers: {},
      addEventListener(type, handler) { this.handlers[type] = handler; },
      change(arg) { this.handlers.change?.(arg); },
      closest(selector) { return selector === "label" ? label : null; },
      label,
    });
  }
  return groups;
}

function makeNode(tag) {
  const node = {
    tag, type: "", className: "", value: "", checked: false, hidden: false, disabled: false,
    textContent: "", dataset: {}, children: [], handlers: {}, focused: false,
    setAttribute(name, value) { this[name] = value; },
    addEventListener(type, handler) { this.handlers[type] = handler; },
    appendChild(child) { this.children.push(child); return child; },
    replaceChildren() { this.children = []; },
    focus() { this.focused = true; },
    fire(type, event) { this.handlers[type]?.(event); },
  };
  Object.defineProperty(node, "innerHTML", {
    get() { return ""; },
    set(value) { if (value === "") node.children = []; },
  });
  return node;
}

function harness() {
  const context = {
    sessionToken: "7", activationId: 7, editContext: 9, revision: 5,
    sourceSha256: "a".repeat(64), sourceDir: "/photos",
    variant: { variantId: "v1", revisionToken: "r1" },
    workspaceState: {
      workspaceId: "w1", currentId: "p1", selected: [],
      entries: [{ photoId: "p1", name: "一.jpg" }],
    },
  };
  const calls = [];
  const elements = new Map();
  const radios = radioGroups();
  const statuses = [];
  const failures = [];
  const states = { acceptState: null, beginHandler: null, statusHandler: null, closedCount: 0 };
  const element = (id) => {
    if (!elements.has(id)) {
      const node = makeNode("div");
      node.id = id;
      elements.set(id, node);
    }
    return elements.get(id);
  };
  for (const match of html.matchAll(/id="([^"]+)"/g)) element(match[1]);
  const doc = {
    getElementById: element,
    createElement: (tag) => makeNode(tag),
    activeElement: null,
    defaultView: {
      addEventListener() {},
      localStorage: { getItem: () => null, setItem() {} },
    },
    querySelector(selector) {
      const name = selector.match(/name="([^"]+)"/)?.[1];
      const group = radios.get(name);
      if (!group) return null;
      if (selector.includes(":checked")) return group.find((node) => node.checked) ?? null;
      return group[0] ?? null;
    },
    querySelectorAll(selector) {
      return radios.get(selector.match(/name="([^"]+)"/)?.[1]) ?? [];
    },
  };
  const controller = createExportController({
    document: doc,
    invoke: async (command, args) => {
      calls.push({ command, args });
      if (command === "prod_export_capabilities") return [];
      if (command === "prod_publish_reconcile") return { available: true, items: [] };
      if (command === "prod_boot_hint") return { c23ExportDir: "/out" };
      if (command === "prod_export_directory_default") return null;
      if (command === "prod_export_preflight") {
        return {
          id: 610,
          rows: [{ photoId: "p1", name: "一.jpg", fileName: "一.jpg", dimensions: [20, 12], reason: null }],
        };
      }
      if (command === "prod_export_row_preview") return new Uint8Array(8);
      if (command === "prod_export_begin") {
        if (typeof states.beginHandler === "function") return states.beginHandler(args);
        return { batchId: 77, done: false, items: [{ photoId: "p1", status: "pending" }] };
      }
      if (command === "prod_export_accept_state") {
        return typeof states.acceptState === "function" ? states.acceptState(args) : states.acceptState;
      }
      if (command === "prod_export_status") {
        if (typeof states.statusHandler === "function") return states.statusHandler(args);
        return null;
      }
      return null;
    },
    listen: () => {},
    readExportContext: () => context,
    status: (text) => statuses.push(String(text)),
    clearError: () => {},
    fail: (message) => failures.push(String(message)),
    onDialogClose: () => { states.closedCount += 1; },
  });
  return { controller, calls, elements, radios, statuses, failures, states };
}

async function flush(n = 12) {
  for (let i = 0; i < n; i += 1) await Promise.resolve();
}

async function readyToSubmit(h) {
  h.controller.bindButtons();
  h.controller.openExportDialog();
  await flush();
  h.statuses.length = 0;
  h.failures.length = 0;
  await h.controller.pickDirectory();
  await new Promise((resolve) => setTimeout(resolve, 90));
  assert.equal(h.elements.get("export-start").textContent, "导出 1 张");
  h.failures.length = 0;
}

test("回执丢失但服务已接纳：查询状态后按已接纳收尾并可从任务进入", async () => {
  const h = harness();
  await readyToSubmit(h);
  h.states.beginHandler = () => { throw new Error("ipc.receipt_lost"); };
  h.states.acceptState = { state: "accepted", batchId: 77, queueId: "export-1" };
  h.states.statusHandler = () => ({ batchId: 77, done: true, items: [{ photoId: "p1", status: "published" }] });
  await h.controller.submitExport();
  const beginCalls = h.calls.filter((call) => call.command === "prod_export_begin");
  assert.equal(beginCalls.length, 1);
  const stateCall = h.calls.find((call) => call.command === "prod_export_accept_state");
  assert.deepEqual(stateCall.args, { preflightId: 610 });
  assert.equal(h.elements.get("export-dialog").hidden, true, "已接纳后收起面板");
  assert.match(h.elements.get("export-task-text").textContent, /已导出/);
  assert.equal(h.failures.length, 0, "已接纳不算失败");
  assert.match(h.statuses.at(-1), /已接纳导出.*正在后台执行/);
});

test("平台已接纳但工作线程未启动：面板收起并提示等待任务继续", async () => {
  const h = harness();
  await readyToSubmit(h);
  h.states.beginHandler = () => { throw new Error("service.busy.batch.thread"); };
  h.states.acceptState = { state: "accepted", batchId: 78, queueId: "export-2" };
  h.states.statusHandler = () => null;
  await h.controller.submitExport();
  assert.equal(h.elements.get("export-dialog").hidden, true);
  assert.equal(h.elements.get("export-task-text").textContent, "已接纳导出 · 可在任务中继续");
  assert.match(h.statuses.join("\n"), /尚未开始/);
  assert.equal(h.failures.length, 0);
});

test("状态未明时维持同一请求并禁止同一计划再次起批，明确未接纳后可重新打开", async () => {
  const h = harness();
  await readyToSubmit(h);
  h.states.beginHandler = () => { throw new Error("ipc.receipt_lost"); };
  h.states.acceptState = { state: "unknown" };
  await h.controller.submitExport();
  assert.equal(h.elements.get("export-dialog").hidden, false, "状态未明不收起面板");
  assert.equal(h.elements.get("export-start").textContent, "正在确认导出…");
  assert.equal(h.elements.get("export-start").disabled, true);
  assert.equal(h.elements.get("export-task-text").textContent, "正在确认导出…");
  // 再次提交被接纳状态保护，不发出第二次接纳请求。
  await h.controller.submitExport();
  assert.equal(h.calls.filter((call) => call.command === "prod_export_begin").length, 1);
  // 关闭后显示正在确认导出，不再声称未写任何文件。
  h.controller.closeDialog();
  assert.equal(h.elements.get("export-dialog").hidden, true);
  assert.match(h.statuses.at(-1), /正在确认导出/);
  assert.equal(h.statuses.at(-1).includes("未写任何文件"), false);
  // 再次打开被拦截并查询状态；明确未接纳后允许重新打开。
  h.controller.openExportDialog();
  assert.equal(h.elements.get("export-dialog").hidden, true);
  assert.match(h.failures.at(-1), /状态尚未确认/);
  await flush();
  h.controller.openExportDialog();
  assert.equal(h.elements.get("export-dialog").hidden, true, "仍为未明时继续拦截");
  h.states.acceptState = { state: "notAccepted" };
  h.controller.openExportDialog();
  await flush();
  h.controller.openExportDialog();
  assert.equal(h.elements.get("export-dialog").hidden, false, "确认未接纳后可重新进入");
});

test("送交后关闭保留在途确认并返回原位，晚回包只更新任务不改新面板", async () => {
  const h = harness();
  await readyToSubmit(h);
  let resolveBegin = null;
  h.states.beginHandler = () => new Promise((resolve) => { resolveBegin = resolve; });
  const submitting = h.controller.submitExport();
  await flush();
  h.controller.closeDialog();
  assert.equal(h.elements.get("export-dialog").hidden, true);
  assert.match(h.statuses.at(-1), /正在确认导出/);
  // 已返回原位后重新打开新面板；原请求的晚回包不得关闭新面板。
  h.controller.openExportDialog();
  assert.equal(h.elements.get("export-dialog").hidden, false, "新面板已打开");
  resolveBegin({ batchId: 79, done: true, items: [{ photoId: "p1", status: "published" }] });
  await submitting;
  await flush();
  assert.equal(h.elements.get("export-dialog").hidden, false, "晚回包不关闭新面板");
  assert.match(h.elements.get("export-task-text").textContent, /已导出/);
});
