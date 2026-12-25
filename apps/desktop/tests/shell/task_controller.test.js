import assert from "node:assert/strict";
import test from "node:test";
import { createTaskController } from "../../src/shell/task_controller.js";

function fakeDom() {
  const nodes = new Map();
  const make = (tag = "div") => ({
    tag,
    dataset: {},
    textContent: "",
    hidden: false,
    disabled: false,
    children: [],
    listeners: new Map(),
    addEventListener(type, fn) { this.listeners.set(type, fn); },
    fire(type, event = {}) { this.listeners.get(type)?.(event); },
    replaceChildren(...items) { this.children = items; },
    append(...items) { this.children.push(...items); },
    focus() {},
  });
  return {
    getElementById(id) {
      if (!nodes.has(id)) nodes.set(id, make());
      return nodes.get(id);
    },
    createElement(tag) { return make(tag); },
    node(id) { return nodes.get(id); },
  };
}

test("V3-13 辅助任务行按 kind+id 路由，不与批次互串", () => {
  const doc = fakeDom();
  const ctrl = createTaskController({ document: doc, invoke: async () => ({}), status() {}, fail() {} });
  let cullStop = 0;
  let modelRetry = 0;
  ctrl.showAux("culling", 7, { label: "检查中 2/5", stoppable: true }, {
    view() {}, stop() { cullStop += 1; },
  });
  ctrl.showAux("model", "sky-v1", { label: "下载中", retryable: true }, {
    view() {}, retry() { modelRetry += 1; },
  });
  const aux = doc.node("task-aux");
  assert.equal(aux.children.length, 2);
  assert.equal(aux.children[0].dataset.taskKind, "culling");
  assert.equal(aux.children[1].dataset.taskKind, "model");
  // 停止按钮只触发对应任务。
  const cullStopBtn = aux.children[0].children.find((c) => c.textContent === "停止");
  const modelRetryBtn = aux.children[1].children.find((c) => c.textContent === "重试");
  cullStopBtn.fire("click");
  modelRetryBtn.fire("click");
  assert.equal(cullStop, 1);
  assert.equal(modelRetry, 1);
  // 同一 key 更新不新增行。
  ctrl.showAux("culling", 7, { label: "完成", stoppable: false }, { view() {} });
  assert.equal(aux.children.length, 2);
  assert.match(aux.children[0].children[0].textContent, /完成/);
  // 移除后消失。
  ctrl.dropAux("model", "sky-v1");
  assert.equal(aux.children.length, 1);
});

test("旧批查询迟到不覆盖当前批，焦点与保存状态不被抢占", async () => {
  const timers = [];
  const originalSet = globalThis.setTimeout;
  const originalClear = globalThis.clearTimeout;
  globalThis.setTimeout = (fn) => { timers.push(fn); return timers.length; };
  globalThis.clearTimeout = () => {};
  try {
    const doc = fakeDom();
    let resolveStatus;
    const batchA = {
      batchId: 41, done: false, stopped: false,
      items: [{ photoId: "a", status: "failed", retryable: true, attempt: 1 }],
    };
    const batchB = {
      batchId: 42, done: false, stopped: false,
      items: [{ photoId: "b", status: "running" }],
    };
    const invoke = async (cmd) => {
      if (cmd === "plugin:dialog|open") return "/tmp/alt";
      if (cmd === "prod_export_retry") return {};
      if (cmd === "prod_export_status") {
        return new Promise((resolve) => { resolveStatus = resolve; });
      }
      return {};
    };
    const controller = createTaskController({ document: doc, invoke, status() {}, fail() {} });
    controller.rememberName("a", "A.png");
    controller.rememberName("b", "B.png");
    controller.show({ kind: "export", batch: batchA, generation: controller.generation() });
    const retry = doc.node("task-rows").children[0].children
      .find((el) => el.tag === "button");
    assert.ok(retry, "失败行带重试按钮");
    retry.fire("click");
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(timers.length, 1, "接纳后挂一次有界刷新");
    const tick = timers.shift();

    controller.show({ kind: "export", batch: batchB, generation: controller.generation() });
    void tick();
    await Promise.resolve();
    resolveStatus(batchA);
    await Promise.resolve();
    await Promise.resolve();

    assert.equal(controller.current().batchId, 42);
    const labels = doc.node("task-rows").children[0].children.map((el) => el.textContent);
    assert.ok(labels.includes("B.png"), "当前批仍为 B");
    assert.ok(!labels.includes("A.png"), "旧批 A 未回填");
  } finally {
    globalThis.setTimeout = originalSet;
    globalThis.clearTimeout = originalClear;
  }
});

test("V3-10 同步完成显示撤销本批，未完成导出队列可读列出", async () => {
  const doc = fakeDom();
  const credential = {
    photoId: "a", rowId: 0, bindingSha256: "sha", variantId: "v1",
    revision: 2, revisionToken: "tok", action: "replaced",
  };
  const invoked = [];
  const invoke = async (cmd, args) => {
    if (cmd === "prod_sync_undo_preview") {
      assert.deepEqual(args, { batchId: "sync-7" });
      return {
        batchId: "sync-7", token: 11, recoverableCount: 1,
        rows: [{ photoId: "a", variantId: "v1", variantName: "默认方案", revision: 2, action: "replaced", recoverable: true, reason: null, credential }],
      };
    }
    if (cmd === "prod_sync_undo_execute") {
      invoked.push(args);
      assert.equal(args.batchId, "sync-7");
      assert.equal(args.token, 11);
      assert.deepEqual(args.credentials, [credential]);
      return {
        batchId: "sync-7", token: 11, remaining: 0, reloadedActive: false, refreshError: null,
        rows: [{ credential, restored: true, reason: null, newRevision: 3, newRevisionToken: "tok2" }],
      };
    }
    if (cmd === "prod_export_unfinished") {
      return {
        queues: [{ batchId: "export-3", items: [
          { state: "published" }, { state: "failed" }, { state: "notRun" },
        ] }],
      };
    }
    return {};
  };
  let statusText = "";
  const controller = createTaskController({
    document: doc, invoke, status(t) { statusText = t; }, fail() {},
  });
  // 同步完成批次：撤销按钮可见。
  controller.show({ kind: "sync", batch: {
    id: 7, undoBatchId: "sync-7", done: true, stopped: false,
    items: [{ photoId: "a", outcome: { kind: "saved" } }],
  }, generation: controller.generation() });
  assert.equal(doc.node("task-undo").hidden, false);
  assert.equal(doc.node("task-stop").hidden, true);
  assert.equal(doc.node("task-batch-progress").hidden, true);
  assert.equal(doc.node("task-retry-sync").hidden, true, "全成功批次不显示重试未完成");
  doc.node("task-undo").fire("click");
  await Promise.resolve();
  await Promise.resolve();
  const preview = doc.node("task-undo-preview");
  assert.equal(preview.hidden, false, "先展示撤回预查");
  const actions = preview.children[2];
  const confirm = actions.children.find((child) => child.textContent.startsWith("确认撤回"));
  assert.equal(confirm.disabled, false);
  confirm.fire("click");
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(invoked.length, 1, "只执行已展示可恢复行");
  assert.ok(statusText.includes("已撤回同步批次（1 项）"), "撤销本批有明确反馈");
  assert.equal(doc.node("task-undo").hidden, true);

  // 未完成队列：列出未完成项数。
  await controller.loadUnfinished();
  assert.equal(doc.node("task-unfinished").hidden, false);
  assert.ok(doc.node("task-unfinished").children[0].children[0].textContent.includes("未完成 2 项"));
});

test("FIX09/7.2 重试按钮按批次打开待确认预览", () => {
  const doc = fakeDom();
  const controller = createTaskController({
    document: doc, invoke: async () => ({ queues: [] }), status() {}, fail() {},
  });
  let reviewed;
  controller.setSyncRetry((id) => { reviewed = id; });
  controller.show({ kind: "sync", batch: {
    id: 9, undoBatchId: "sync-9", done: true, stopped: false,
    items: [
      { photoId: "a", outcome: { kind: "saved" } },
      { photoId: "b", outcome: { kind: "skipped", reason: "sync.target_stale" } },
    ],
  }, generation: controller.generation() });
  const retryBtn = doc.node("task-retry-sync");
  assert.equal(retryBtn.hidden, false);
  retryBtn.fire("click");
  assert.equal(reviewed, 9);
  assert.equal(controller.current().batchId, 9);
});

test("V4-10/13 撤回预查受阻行不可勾选，安全行继续且刷新失败分开提示", async () => {
  const doc = fakeDom();
  const ok = {
    photoId: "a", rowId: 0, bindingSha256: "sha", variantId: "v1",
    revision: 1, revisionToken: "t1", action: "replaced",
  };
  const blocked = {
    photoId: "b", rowId: 1, bindingSha256: "sha2", variantId: "v2",
    revision: 1, revisionToken: "t2", action: "created",
  };
  const errors = [];
  const statuses = [];
  const invoke = async (cmd, args) => {
    if (cmd === "prod_sync_undo_preview") {
      return {
        batchId: "sync-8", token: 22, recoverableCount: 1,
        rows: [
          { photoId: "a", variantId: "v1", variantName: "默认方案", revision: 1, action: "replaced", recoverable: true, reason: null, credential: ok },
          { photoId: "b", variantId: "v2", variantName: "同步副本 1", revision: 1, action: "created", recoverable: false, reason: "undo.referenced", credential: blocked },
        ],
      };
    }
    if (cmd === "prod_sync_undo_execute") {
      assert.deepEqual(args.credentials, [ok], "只发送已展示且勾选的可恢复行");
      return {
        batchId: "sync-8", token: 22, remaining: 1, reloadedActive: false, refreshError: "service.stale.sync.source",
        rows: [{ credential: ok, restored: true, reason: null, newRevision: 2, newRevisionToken: "t1b" }],
      };
    }
    return {};
  };
  let reloaded = 0;
  const controller = createTaskController({
    document: doc, invoke,
    status(text) { statuses.push(text); },
    fail(text) { errors.push(text); },
    onSyncUndo: async () => { reloaded += 1; },
  });
  controller.rememberName("a", "A.png");
  controller.rememberName("b", "B.png");
  controller.show({ kind: "sync", batch: {
    id: 8, undoBatchId: "sync-8", done: true, stopped: false,
    items: [{ photoId: "a", outcome: { kind: "saved" } }],
  }, generation: controller.generation() });
  doc.node("task-undo").fire("click");
  await Promise.resolve();
  await Promise.resolve();
  const preview = doc.node("task-undo-preview");
  const list = preview.children[1];
  const boxes = list.children.map((line) => line.children[0]);
  assert.equal(boxes[0].disabled, false);
  assert.equal(boxes[1].disabled, true, "受阻行不可勾选");
  assert.match(list.children[1].children[1].textContent, /被组图成员或保存点引用/);
  const confirm = preview.children[2].children[0];
  assert.equal(confirm.textContent, "确认撤回 1 行");
  confirm.fire("click");
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(reloaded, 0);
  assert.ok(statuses.some((text) => text.includes("已撤回同步批次（1 项）")));
  assert.ok(errors.some((text) => text.includes("刷新失败")), "刷新失败与撤回结果分开提示");
  assert.equal(doc.node("task-undo").hidden, false, "仍有剩余行可撤回");
});
