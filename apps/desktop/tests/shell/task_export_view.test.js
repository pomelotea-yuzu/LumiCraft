// V4-11 T11–T14 · 统一导出任务视图：固定结果不被其他批次替换、过期回任务列表、
// 行级打开/定位、换目录重试核对、停止/继续/核对、组图返回与焦点保持。
import test from "node:test";
import assert from "node:assert/strict";
import { createTaskController } from "../../src/shell/task_controller.js";
import {
  exportRowStatusLabel,
  exportTaskSummary,
  taskReasonLabel,
} from "../../src/shell/task_panel.js";

function fakeDom() {
  const nodes = new Map();
  const make = (tag = "div") => {
    const node = {
      tag,
      className: "",
      dataset: {},
      textContent: "",
      hidden: false,
      disabled: false,
      focused: false,
      children: [],
      listeners: new Map(),
      addEventListener(type, fn) { this.listeners.set(type, fn); },
      fire(type, event = {}) { this.listeners.get(type)?.(event); },
      replaceChildren(...items) { this.children = items; },
      append(...items) { this.children.push(...items); },
      setAttribute(name, value) { this[name] = value; },
      focus() { this.focused = true; doc.activeElement = this; },
      closest() { return null; },
    };
    return node;
  };
  const doc = {
    activeElement: null,
    getElementById(id) {
      if (!nodes.has(id)) {
        const node = make();
        node.id = id;
        nodes.set(id, node);
      }
      return nodes.get(id);
    },
    createElement(tag) { return make(tag); },
    node(id) { return doc.getElementById(id); },
  };
  return doc;
}

function findAction(root, action, rowKey) {
  const stack = [root];
  while (stack.length) {
    const node = stack.pop();
    if (!node) continue;
    if (node.dataset?.action === action && node.dataset?.rowKey === rowKey) return node;
    for (const child of node.children ?? []) stack.push(child);
  }
  return null;
}

function findError(root, rowKey) {
  const stack = [root];
  while (stack.length) {
    const node = stack.pop();
    if (!node) continue;
    if (node.className === "task-row-error" && node.dataset?.rowKey === rowKey) return node;
    for (const child of node.children ?? []) stack.push(child);
  }
  return null;
}

const flush = async (n = 10) => { for (let i = 0; i < n; i += 1) await Promise.resolve(); };

function manualTimers() {
  const originalSet = globalThis.setTimeout;
  const originalClear = globalThis.clearTimeout;
  const timers = [];
  globalThis.setTimeout = (fn) => { timers.push(fn); return timers.length; };
  globalThis.clearTimeout = () => {};
  return {
    run() { const pending = timers.splice(0); for (const fn of pending) fn(); },
    restore() { globalThis.setTimeout = originalSet; globalThis.clearTimeout = originalClear; },
  };
}

function harness({ taskView = null, statuses = [], reconcileReport = null, onNewExportRow = null } = {}) {
  const doc = fakeDom();
  const calls = [];
  const state = {
    taskView,
    reconcileReport,
    onNewExportRow,
    dialogs: [],
    returnCount: 0,
  };
  const invoke = async (command, args) => {
    calls.push({ command, args });
    if (command === "prod_export_unfinished") return { queues: [] };
    if (command === "prod_sync_pending_undo") return null;
    if (command === "prod_export_task") {
      return typeof state.taskView === "function" ? state.taskView(args) : state.taskView;
    }
    if (command === "plugin:dialog|open") {
      return new Promise((resolve) => state.dialogs.push({ resolve, args }));
    }
    if (command === "prod_export_retry_target_check") {
      return typeof state.retryCheck === "function" ? state.retryCheck(args) : state.retryCheck ?? { ready: true, fileName: "a.png" };
    }
    if (command === "prod_export_retry" || command === "prod_export_stop" || command === "prod_export_continue") return {};
    if (command === "prod_export_reveal_row") {
      if (state.revealError) throw state.revealError;
      return { path: "/out/a.png" };
    }
    if (command === "prod_publish_reconcile") {
      if (state.reconcileError) throw state.reconcileError;
      return state.reconcileReport ?? { available: true, items: [] };
    }
    return {};
  };
  const controller = createTaskController({
    document: doc,
    invoke,
    status: (text) => statuses.push(String(text)),
    fail: (message) => { throw new Error(message); },
    onNewExportRow: state.onNewExportRow,
    runReconcile: state.runReconcile,
    readCurrentExportBatch: () => state.currentBatch ?? null,
  });
  return { doc, controller, calls, state };
}

const baseRows = [
  { rowKey: "p1", photoId: "p1", name: "一.jpg", fileName: "一.jpg", status: "published", publishedPath: "/out/一.jpg", plannedPath: "/out/一.jpg", locationConfirmed: true, resumable: false },
  { rowKey: "p2", photoId: "p2", name: "二.jpg", fileName: "二.jpg", status: "skipped", reason: "export.target_exists", plannedPath: "/out/二.jpg", resumable: false, note: "预检已跳过；需要时请另发新导出" },
];

test("导出任务视图按已确认顺序显示汇总与行状态，纯投影文案可复用", async () => {
  assert.equal(exportRowStatusLabel("receiptPending"), "待核对");
  assert.equal(exportRowStatusLabel("skipped"), "预检跳过");
  assert.equal(taskReasonLabel("service.fault.export.target_exists"), "同名文件已存在");
  assert.equal(taskReasonLabel("service.fault.queue.directory_changed"), "目标文件夹与接纳时不一致，未写出");
  const summary = exportTaskSummary({ state: "done", total: 3, published: 1, failed: 1, skipped: 1, pending: 0, queueId: "export-1" });
  assert.match(summary.text, /导出完成：成功 1 \/ 3 · 失败 1 · 预检跳过 1 · 队列 export-1/);

  const { doc, controller, calls } = harness({
    taskView: { batchId: 5, queueId: "export-1", state: "done", done: true, total: 2, published: 1, failed: 0, skipped: 1, pending: 0, expired: false, canContinue: false, rows: baseRows },
  });
  controller.openExportResult({ batchId: 5 });
  await flush();
  assert.equal(doc.node("task-panel").hidden, false);
  assert.equal(doc.node("task-export-view").hidden, false);
  assert.equal(doc.node("task-batch").hidden, true);
  assert.match(doc.node("task-export-title").textContent, /导出完成/);
  assert.match(doc.node("task-export-summary").textContent, /成功 1 \/ 2 · 预检跳过 1/);
  const rows = doc.node("task-export-rows").children;
  assert.equal(rows.length, 2);
  assert.equal(rows[0].dataset.rowKey, "p1");
  assert.equal(rows[0].dataset.status, "published");
  assert.match(rows[0].children[0].children[1].textContent, /已发布/);
  assert.ok(findAction(rows[0], "open-dir", "p1"));
  assert.ok(findAction(rows[0], "reveal", "p1"));
  assert.ok(findAction(rows[1], "new-export", "p2"), "预检跳过行可另发新导出");
  assert.equal(calls.at(-1).command, "prod_export_task");
  assert.deepEqual(calls.at(-1).args, { batchId: 5 });
});

test("固定查看结果时同步或其他批次不替换当前内容，晚回执与刷新保持焦点", async () => {
  const timers = manualTimers();
  try {
    let resolveTask = null;
    const viewDone = { batchId: 5, queueId: "export-1", state: "done", done: true, total: 1, published: 1, failed: 0, skipped: 0, pending: 0, expired: false, canContinue: false, rows: [baseRows[0]] };
    const viewActive = { ...viewDone, published: 0, pending: 1, done: false, state: "active", rows: [{ rowKey: "p1", photoId: "p1", name: "一.jpg", status: "running", plannedPath: "/out/一.jpg" }] };
    const h = harness();
    h.state.taskView = () => new Promise((resolve) => { resolveTask = resolve; });
    h.controller.openExportResult({ batchId: 5 });
    await flush();
    resolveTask(viewActive);
    await flush();
    assert.match(h.doc.node("task-export-summary").textContent, /正在导出：成功 0 \/ 1 · 待处理 1/);
    assert.equal(h.doc.node("task-export-stop").hidden, false);
    // 同步与其他批次的进度不得替换当前查看结果。
    h.controller.show({ kind: "sync", batch: { id: 9, items: [{ photoId: "s1", outcome: { kind: "saved" } }] }, generation: 1 });
    h.controller.show({ kind: "export", batch: { batchId: 6, done: true, items: [{ photoId: "x", status: "published" }] }, generation: 1 });
    assert.match(h.doc.node("task-export-summary").textContent, /正在导出/);
    assert.equal(h.doc.node("task-export-rows").children.length, 1);
    // 同批次完成刷新：保持整体焦点在原来的行动作上。
    const before = findAction(h.doc.node("task-export-rows"), "open-dir", "p1");
    h.doc.activeElement = { dataset: { action: "open-dir", rowKey: "p1" } };
    h.state.taskView = () => viewDone;
    h.controller.show({ kind: "export", batch: { batchId: 5, done: true, items: [{ photoId: "p1", status: "published" }] }, generation: 1 });
    await flush();
    assert.match(h.doc.node("task-export-summary").textContent, /导出完成：成功 1 \/ 1/);
    const after = findAction(h.doc.node("task-export-rows"), "open-dir", "p1");
    assert.ok(after && after !== before);
    assert.equal(after.focused, true, "完成刷新保持原操作焦点");
  } finally {
    timers.restore();
  }
});

test("原批超出可查范围提示结果已过期并可打开任务列表；未完成队列可进入结果", async () => {
  const h = harness();
  h.state.taskView = (args) => (args.batchId === 99
    ? { batchId: 99, state: "expired", done: true, total: 0, published: 0, failed: 0, skipped: 0, pending: 0, expired: true, canContinue: false, rows: [] }
    : { queueId: args.queueId, state: "durable", done: true, total: 2, published: 0, failed: 1, skipped: 0, pending: 1, expired: false, canContinue: true, pausedReason: null, rows: [
      { rowKey: "p1", photoId: "p1", name: "a.png", fileName: "a.png", status: "notRun", resumable: true, note: "可继续派工" },
      { rowKey: "p2", photoId: "p2", name: "b.png", fileName: "b.png", status: "failed", reason: "source.unavailable", retryable: false, note: "可按当前版本另发新导出" },
    ] });
  h.controller.openExportResult({ batchId: 99 });
  await flush();
  assert.match(h.doc.node("task-export-summary").textContent, /超出现有可查范围/);
  assert.equal(h.doc.node("task-export-back").hidden, false);
  h.doc.node("task-export-back").fire("click");
  await flush();
  assert.equal(h.doc.node("task-export-view").hidden, true);
  assert.equal(h.doc.node("task-batch").hidden, false);
  // 通过未完成队列打开结果并继续余项。
  h.controller.openExportResult({ queueId: "export-7" });
  await flush();
  assert.deepEqual(h.calls.filter((c) => c.command === "prod_export_task").at(-1).args, { queueId: "export-7" });
  assert.equal(h.doc.node("task-export-continue").hidden, false);
  h.doc.node("task-export-continue").fire("click");
  await flush();
  const continued = h.calls.find((c) => c.command === "prod_export_continue");
  assert.deepEqual(continued.args, { batchId: "export-7" });
});

test("已发布行打开目录与定位；文件移动时行内说明原因", async () => {
  const statuses = [];
  const h = harness({ statuses, taskView: null });
  h.state.taskView = { batchId: 5, queueId: "export-1", state: "done", done: true, total: 1, published: 1, failed: 0, skipped: 0, pending: 0, expired: false, canContinue: false, rows: [baseRows[0]] };
  h.controller.openExportResult({ batchId: 5 });
  await flush();
  findAction(h.doc.node("task-export-rows"), "open-dir", "p1").fire("click");
  await flush();
  assert.deepEqual(h.calls.filter((c) => c.command === "prod_export_reveal_row").at(-1).args, {
    batchId: 5, rowKey: "p1", locate: false,
  });
  const reveal = findAction(h.doc.node("task-export-rows"), "reveal", "p1");
  reveal.fire("click");
  await flush();
  // 模拟成片已移动：命令返回明确原因，行内显示。
  h.state.revealError = new Error("service.fault.export.reveal.missing");
  findAction(h.doc.node("task-export-rows"), "reveal", "p1").fire("click");
  await flush();
  const error = findError(h.doc.node("task-export-rows"), "p1");
  assert.equal(error.hidden, false);
  assert.match(error.textContent, /成片已不在原位置/);
});

test("失败行按原票重试，重名换目录先核对目标冲突，跳过行可另发新导出", async () => {
  const statuses = [];
  const newExports = [];
  const h = harness({ statuses, onNewExportRow: (id) => newExports.push(id) });
  h.state.taskView = {
    batchId: 5, queueId: "export-1", state: "done", done: true, total: 3, published: 0, failed: 2, skipped: 1, pending: 0,
    expired: false, canContinue: false, rows: [
      { rowKey: "p1", photoId: "p1", name: "一.jpg", fileName: "一.jpg", status: "failed", reason: "service.fault.io", retryable: true, attempt: 2, note: "可在原位置重试或换目录重试" },
      { rowKey: "p2", photoId: "p2", name: "二.jpg", fileName: "二.jpg", status: "failed", reason: "io.publish.target_exists", retryable: true, attempt: 1, note: "可在原位置重试或换目录重试" },
      { rowKey: "p3", photoId: "p3", name: "三.jpg", fileName: "三.jpg", status: "skipped", reason: "export.target_exists", note: "预检已跳过；需要时请另发新导出" },
    ],
  };
  h.controller.openExportResult({ batchId: 5 });
  await flush();
  // 临时失败：原位置重试沿用失败尝试身份。
  findAction(h.doc.node("task-export-rows"), "retry", "p1").fire("click");
  await flush();
  assert.deepEqual(h.calls.filter((c) => c.command === "prod_export_retry").at(-1).args, {
    batchId: 5, photoId: "p1", targetDir: undefined, expectedAttempt: 2,
  });
  // 重名行只提供换目录重试；目标冲突先核对并阻止派单。
  assert.equal(findAction(h.doc.node("task-export-rows"), "retry", "p2"), null);
  h.state.retryCheck = { ready: false, fileName: "二.jpg" };
  findAction(h.doc.node("task-export-rows"), "retry-dir", "p2").fire("click");
  await flush();
  h.state.dialogs.at(-1).resolve("/alt");
  await flush();
  assert.equal(h.calls.filter((c) => c.command === "prod_export_retry").length, 1, "目标冲突不派单");
  const conflictError = findError(h.doc.node("task-export-rows"), "p2");
  assert.equal(conflictError.hidden, false);
  assert.match(conflictError.textContent, /目标位置已有同名文件/);
  // 改选无冲突目录后重试成功，计划名保持不变。
  h.state.retryCheck = { ready: true, fileName: "二.jpg" };
  findAction(h.doc.node("task-export-rows"), "retry-dir", "p2").fire("click");
  await flush();
  h.state.dialogs.at(-1).resolve("/clean");
  await flush();
  const retried = h.calls.filter((c) => c.command === "prod_export_retry").at(-1);
  assert.deepEqual(retried.args, { batchId: 5, photoId: "p2", targetDir: "/clean", expectedAttempt: 1 });
  // 预检跳过行另发新导出。
  findAction(h.doc.node("task-export-rows"), "new-export", "p3").fire("click");
  await flush();
  assert.deepEqual(newExports, ["p3"]);
});

test("待核对行与迁移暂停队列可只读核对，暂停时不提供继续", async () => {
  const statuses = [];
  const h = harness({ statuses });
  h.state.reconcileReport = { available: true, items: [{ status: "published" }, { status: "needs_review" }], damaged: [], readError: null };
  h.state.taskView = {
    batchId: null, queueId: "export-9", state: "durable", done: true, total: 2, published: 1, failed: 0, skipped: 0, pending: 1,
    expired: false, canContinue: false, pausedReason: "migration.paused",
    rows: [
      { rowKey: "p1", photoId: "p1", name: "a.png", status: "published", publishedPath: "/out/a.png", locationConfirmed: true },
      { rowKey: "p2", photoId: "p2", name: "b.png", status: "receiptPending", reason: "queue.publish_receipt_pending", note: "发布结果待核对，可只读核对后补记回执" },
    ],
  };
  h.controller.openExportResult({ queueId: "export-9" });
  await flush();
  assert.equal(h.doc.node("task-export-paused").hidden, false);
  assert.match(h.doc.node("task-export-paused").textContent, /migration.paused/);
  assert.equal(h.doc.node("task-export-continue").hidden, true, "暂停队列不提供继续");
  assert.equal(h.doc.node("task-export-reconcile").hidden, false);
  const reconcileBtn = findAction(h.doc.node("task-export-rows"), "reconcile", "p2");
  assert.ok(reconcileBtn, "待核对行提供核对动作");
  reconcileBtn.fire("click");
  await flush();
  assert.ok(h.calls.some((c) => c.command === "prod_publish_reconcile"));
  assert.match(statuses.join("\n"), /1 行已确认发布/);
  assert.match(statuses.join("\n"), /1 行仍待核对/);
});

test("发布核对失败时如实提示可重试且不宣称已核对", async () => {
  const statuses = [];
  const h = harness({ statuses });
  h.state.reconcileError = new Error("service.fault.publish.read");
  h.state.taskView = {
    batchId: null, queueId: "export-10", state: "durable", done: true, total: 1, published: 0, failed: 0, skipped: 0, pending: 1,
    expired: false, canContinue: false, pausedReason: "migration.paused",
    rows: [{ rowKey: "p1", photoId: "p1", name: "a.png", status: "receiptPending", reason: "queue.publish_receipt_pending" }],
  };
  h.controller.openExportResult({ queueId: "export-10" });
  await flush();
  findAction(h.doc.node("task-export-rows"), "reconcile", "p1").fire("click");
  await flush();
  const text = statuses.join("\n");
  assert.match(text, /发布记录核对失败/);
  assert.match(text, /service\.fault\.publish\.read/);
  assert.doesNotMatch(text, /已核对：/);
});

test("停止批结果继续余项后改按队列身份刷新到完成", async () => {
  const h = harness();
  const stopped = {
    batchId: 5, queueId: "export-5", state: "stopped", done: true, total: 1, published: 0, failed: 0, skipped: 0, pending: 0,
    expired: false, canContinue: true, pausedReason: null,
    rows: [{ rowKey: "p1", photoId: "p1", name: "一.jpg", fileName: "一.jpg", status: "notRun", note: "已停止未执行，可通过继续处理" }],
  };
  const done = { ...stopped, batchId: 6, state: "done", published: 1, canContinue: false,
    rows: [{ ...stopped.rows[0], status: "published", publishedPath: "/out/一.jpg", locationConfirmed: true }] };
  h.state.taskView = (args) => (args.queueId === "export-5" ? done : stopped);
  h.controller.openExportResult({ batchId: 5 });
  await flush();
  assert.match(h.doc.node("task-export-summary").textContent, /已停止/);
  assert.equal(h.doc.node("task-export-continue").hidden, false);
  h.doc.node("task-export-continue").fire("click");
  await flush();
  assert.deepEqual(h.calls.filter((c) => c.command === "prod_export_continue").at(-1).args, { batchId: "export-5" });
  assert.deepEqual(h.calls.filter((c) => c.command === "prod_export_task").at(-1).args, { queueId: "export-5" });
  assert.match(h.doc.node("task-export-summary").textContent, /导出完成：成功 1 \/ 1/);
  assert.equal(h.doc.node("task-export-continue").hidden, true);
});

test("从组图打开结果时保留返回锚点，收起结果交还组图", async () => {
  const h = harness({
    taskView: { batchId: 8, queueId: "export-8", state: "done", done: true, total: 1, published: 1, failed: 0, skipped: 0, pending: 0, expired: false, canContinue: false, rows: [baseRows[0]] },
  });
  let returned = 0;
  h.controller.openExportResult({ batchId: 8, returnTo: () => { returned += 1; } });
  await flush();
  assert.equal(h.doc.node("task-panel").hidden, false);
  h.doc.node("task-close").fire("click");
  assert.equal(returned, 1, "关闭结果回到原组");
  assert.equal(h.doc.node("task-panel").hidden, true);
  assert.equal(h.doc.node("task-export-view").hidden, true);
});
