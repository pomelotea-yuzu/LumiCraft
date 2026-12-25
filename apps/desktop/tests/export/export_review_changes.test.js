// V4-11 T08 · 预检变化行的列出、明确排除与重新核对后的余项提交。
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

function harness({ manifestsAuto = false } = {}) {
  const context = {
    sessionToken: "7", activationId: 7, editContext: 9, revision: 5,
    sourceSha256: "a".repeat(64), sourceDir: "/photos",
    variant: { variantId: "v1", revisionToken: "r1" },
    workspaceState: {
      workspaceId: "w1", currentId: "p1", selected: ["p1", "p2", "p3"], stars: [],
      entries: [
        { photoId: "p1", name: "一.jpg" },
        { photoId: "p2", name: "二.jpg" },
        { photoId: "p3", name: "三.jpg" },
      ],
    },
  };
  const calls = [];
  const manifests = [];
  const elements = new Map();
  const radios = radioGroups();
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
  let preflightScript = [
    [
      { photoId: "p1", name: "一.jpg", fileName: "一.jpg", dimensions: [30, 20], reason: null, changed: false },
      { photoId: "p2", name: "二.jpg", fileName: "二.jpg", dimensions: [30, 20], reason: null, changed: true, change: "revision" },
      { photoId: "p3", name: "三.jpg", fileName: "三.jpg", dimensions: [30, 20], reason: null, changed: false },
    ],
  ];
  let beginBehaviour = null;
  const failures = [];
  const controller = createExportController({
    document: doc,
    invoke: async (command, args) => {
      calls.push({ command, args });
      if (command === "prod_export_capabilities") return [];
      if (command === "prod_publish_reconcile") return { available: true, items: [] };
      if (command === "prod_boot_hint") return { c23ExportDir: "/out" };
      if (command === "prod_export_manifest") {
        const manifest = {
          manifestId: 500 + manifests.length + 1,
          workspaceId: "w1",
          currentPhotoId: "p1",
          activationId: 7,
          baseRevision: 5,
          variantId: "v1",
          revisionToken: "r1",
          scope: args.req.scope,
          rows: [
            { photoId: "p1", name: "一.jpg", kind: "currentConfirmed", revision: 5, variantId: "v1", revisionToken: "r1" },
            { photoId: "p2", name: "二.jpg", kind: "archiveConfirmed", variantId: "a", variantName: "方案 A", revision: 4, revisionToken: "t-a" },
            { photoId: "p3", name: "三.jpg", kind: "noRecord" },
          ],
        };
        if (manifestsAuto) return manifest;
        return new Promise((resolve) => manifests.push({ resolve, reject: null, args, manifest }));
      }
      if (command === "prod_export_manifest_cancel") return "ok";
      if (command === "prod_export_preflight") {
        const rows = preflightScript.length > 1 ? preflightScript.shift() : preflightScript[0];
        return { id: 700 + calls.filter((call) => call.command === "prod_export_preflight").length, rows };
      }
      if (command === "prod_export_row_preview") return new Uint8Array(8);
      if (command === "prod_export_begin") {
        if (typeof beginBehaviour === "function") {
          const result = beginBehaviour(args);
          if (result instanceof Error) throw result;
          return result;
        }
        return { batchId: 900, done: false, items: [] };
      }
      if (command === "prod_export_status") return { batchId: 900, done: true, items: [] };
      return null;
    },
    listen: () => {},
    readExportContext: () => context,
    status: () => {},
    clearError: () => {},
    fail: (message) => { failures.push(String(message)); },
  });
  const choose = (name, value) => {
    for (const node of radios.get(name)) node.checked = node.value === value;
    radios.get(name).find((node) => node.value === value)?.change(true);
  };
  return {
    controller, calls, manifests, elements, radios, failures, choose,
    setPreflight(rows) { preflightScript = [rows]; },
    setPreflightScript(scripts) { preflightScript = scripts; },
    setBegin(fn) { beginBehaviour = fn; },
  };
}

const dispatched = async () => {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
};

async function openSelectedWithReview(h) {
  h.controller.bindButtons();
  h.controller.openExportDialog();
  h.choose("export-scope", "selected");
  await dispatched();
  h.manifests[0].resolve(h.manifests[0].manifest);
  await dispatched();
  await h.controller.pickDirectory();
  await new Promise((resolve) => setTimeout(resolve, 90));
}

test("变化行被列出并在明确排除后按余项提交，保持原序位与文件名", async () => {
  const h = harness();
  await openSelectedWithReview(h);
  assert.equal(h.elements.get("export-start").textContent, "导出 3 张");
  assert.equal(h.elements.get("export-changed-actions").hidden, false);
  assert.match(h.elements.get("export-changed-note").textContent, /有 1 行与上次核对不同/);
  // 文件名对照里标出变化原因。
  const rowsHost = h.elements.get("export-file-rows");
  const changedRow = rowsHost.children[1];
  assert.ok(changedRow.children.some((child) => /已变化：版本已推进/.test(child.textContent)));

  h.elements.get("export-exclude-changed").fire("click");
  assert.equal(h.elements.get("export-start").textContent, "导出 2 张");
  assert.match(h.elements.get("export-note").textContent, /已排除 1 行变化/);
  assert.match(h.elements.get("export-note").textContent, /原序位与文件名/);
  assert.equal(h.elements.get("export-exclude-changed").textContent, "恢复包含变化行");
  assert.match(h.elements.get("export-changed-note").textContent, /已排除 1 行变化/);
  await h.controller.submitExport();
  const begin = h.calls.find((call) => call.command === "prod_export_begin");
  assert.ok(begin);
  assert.deepEqual(begin.args.excludedRows, ["p2"]);
  assert.equal(begin.args.req.manifestId, 501, "提交同一份已核对计划");
});

test("排除可切换恢复，未排除时仍按重新核对后的全部行提交", async () => {
  const h = harness();
  await openSelectedWithReview(h);
  h.elements.get("export-exclude-changed").fire("click");
  assert.equal(h.elements.get("export-start").textContent, "导出 2 张");
  h.elements.get("export-exclude-changed").fire("click");
  assert.equal(h.elements.get("export-start").textContent, "导出 3 张");
  assert.equal(h.elements.get("export-exclude-changed").textContent, "排除变化行");
  assert.equal(h.elements.get("export-note").textContent.includes("已排除"), false);
  await h.controller.submitExport();
  const begin = h.calls.find((call) => call.command === "prod_export_begin");
  assert.equal(begin.args.excludedRows, undefined);
});

test("接纳返回清单已变化时重新核对，列出变化行后排除并再次提交", async () => {
  const h = harness({ manifestsAuto: true });
  h.setBegin(() => {
    const attempts = h.calls.filter((call) => call.command === "prod_export_begin").length;
    if (attempts === 1) return new Error("service.stale.export.review_changed");
    return { batchId: 901, done: false, items: [] };
  });
  h.setPreflightScript([
    [
      { photoId: "p1", name: "一.jpg", fileName: "一.jpg", dimensions: [30, 20], reason: null, changed: false },
      { photoId: "p2", name: "二.jpg", fileName: "二.jpg", dimensions: [30, 20], reason: null, changed: false },
      { photoId: "p3", name: "三.jpg", fileName: "三.jpg", dimensions: [30, 20], reason: null, changed: false },
    ],
    [
      { photoId: "p1", name: "一.jpg", fileName: "一.jpg", dimensions: [30, 20], reason: null, changed: false },
      { photoId: "p2", name: "二.jpg", fileName: "二.jpg", dimensions: [30, 20], reason: null, changed: true, change: "revision" },
      { photoId: "p3", name: "三.jpg", fileName: "三.jpg", dimensions: [30, 20], reason: null, changed: false },
    ],
  ]);
  h.controller.bindButtons();
  h.controller.openExportDialog();
  h.choose("export-scope", "selected");
  await dispatched();
  await h.controller.pickDirectory();
  await new Promise((resolve) => setTimeout(resolve, 90));
  assert.equal(h.elements.get("export-changed-actions").hidden, true, "首次预检无变化行");
  await h.controller.submitExport();
  await dispatched();
  await new Promise((resolve) => setTimeout(resolve, 160));
  // 服务端拒绝后以新意图重取清单并重新预检：变化行列出，旧排除状态已清空。
  assert.ok(h.calls.filter((call) => call.command === "prod_export_manifest").length >= 2);
  assert.equal(h.elements.get("export-changed-actions").hidden, false);
  assert.match(h.elements.get("export-changed-note").textContent, /1 行/);
  assert.equal(h.elements.get("export-start").textContent, "导出 3 张");
  h.elements.get("export-exclude-changed").fire("click");
  assert.equal(h.elements.get("export-start").textContent, "导出 2 张");
  await h.controller.submitExport();
  const begins = h.calls.filter((call) => call.command === "prod_export_begin");
  assert.equal(begins.length, 2);
  assert.deepEqual(begins[1].args.excludedRows, ["p2"]);
  assert.equal(h.elements.get("export-dialog").hidden, true);
});
