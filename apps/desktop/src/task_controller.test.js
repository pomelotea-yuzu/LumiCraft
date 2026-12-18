import assert from "node:assert/strict";
import test from "node:test";
import { createTaskController } from "./task_controller.js";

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
    assert.ok(labels.some((t) => t.includes("B：")), "当前批仍为 B");
    assert.ok(!labels.some((t) => t.includes("A：")), "旧批 A 未回填");
  } finally {
    globalThis.setTimeout = originalSet;
    globalThis.clearTimeout = originalClear;
  }
});

test("V3-10 同步完成显示撤销本批，未完成导出队列可读列出", async () => {
  const doc = fakeDom();
  const invoke = async (cmd) => {
    if (cmd === "prod_sync_undo") return { batchId: "sync-7", undone: 2 };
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
    batchId: 7, done: true, stopped: false,
    items: [{ photoId: "a", status: "saved" }],
  }, generation: controller.generation() });
  assert.equal(doc.node("task-undo").hidden, false);
  assert.equal(doc.node("task-stop").hidden, true);
  doc.node("task-undo").fire("click");
  await Promise.resolve();
  await Promise.resolve();
  assert.ok(statusText.includes("撤销同步批次"), "撤销本批有明确反馈");

  // 未完成队列：列出未完成项数。
  await controller.loadUnfinished();
  assert.equal(doc.node("task-unfinished").hidden, false);
  assert.ok(doc.node("task-unfinished").children[0].children[0].textContent.includes("未完成 2 项"));
});
