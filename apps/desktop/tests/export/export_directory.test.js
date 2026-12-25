// V4-11 T09 · 默认目录：核验身份直接使用、旧路径确认、离线/换绑提示与选址取消保留。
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

function harness({ defaultDir = null, confirmDir = null } = {}) {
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
  const dialogs = [];
  const statuses = [];
  const failures = [];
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
  const controller = createExportController({
    document: doc,
    invoke: async (command, args) => {
      calls.push({ command, args });
      if (command === "prod_export_capabilities") return [];
      if (command === "prod_publish_reconcile") return { available: true, items: [] };
      if (command === "prod_export_directory_default") return defaultDir;
      if (command === "prod_export_directory_confirm") {
        if (typeof confirmDir === "function") return confirmDir(args);
        return confirmDir;
      }
      if (command === "prod_export_manifest") return null;
      if (command === "prod_export_preflight") {
        return {
          id: 810,
          rows: [{ photoId: "p1", name: "一.jpg", fileName: "一.jpg", dimensions: [20, 12], reason: null }],
        };
      }
      if (command === "plugin:dialog|open") {
        return new Promise((resolve) => dialogs.push({ resolve, args }));
      }
      if (command === "prod_export_row_preview") return new Uint8Array(8);
      return null;
    },
    listen: () => {},
    readExportContext: () => context,
    status: (text) => statuses.push(String(text)),
    clearError: () => {},
    fail: (message) => failures.push(String(message)),
  });
  return { controller, calls, dialogs, elements, statuses, failures };
}

const dispatched = async () => {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
};

const preflights = (h) => h.calls.filter((call) => call.command === "prod_export_preflight");

test("初次未设置目录时提示选址，手动选址后按该目录预检", async () => {
  const h = harness();
  h.controller.bindButtons();
  h.controller.openExportDialog();
  await dispatched();
  assert.equal(h.elements.get("export-location-text").textContent, "尚未选择文件夹");
  assert.equal(h.elements.get("export-use-default").hidden, true);
  assert.equal(preflights(h).length, 0);
  const picking = h.controller.pickDirectory();
  await dispatched();
  h.dialogs[0].resolve("/picked");
  await picking;
  await new Promise((resolve) => setTimeout(resolve, 90));
  assert.equal(h.elements.get("export-location-text").textContent, "/picked");
  const preflight = preflights(h).at(-1);
  assert.equal(preflight.args.req.targetDir, "/picked");
  assert.equal(h.elements.get("export-start").textContent, "导出 1 张");
});

test("重开时已核验目录身份仍可用即直接预检", async () => {
  const h = harness({
    defaultDir: { path: "/saved", available: true, identity: "/saved:1:2", identityMatches: true },
  });
  h.controller.bindButtons();
  h.controller.openExportDialog();
  await dispatched();
  await new Promise((resolve) => setTimeout(resolve, 90));
  assert.equal(h.elements.get("export-location-text").textContent, "/saved");
  assert.equal(h.elements.get("export-use-default").hidden, true);
  const preflight = preflights(h).at(-1);
  assert.ok(preflight, "无需再选目录");
  assert.equal(preflight.args.req.targetDir, "/saved");
  assert.equal(h.elements.get("export-location").textContent, "位置：/saved");
});

test("仅有路径的旧偏好显示位置并由用户确认使用后绑定身份", async () => {
  const h = harness({
    defaultDir: { path: "/legacy", available: true, identity: null, identityMatches: false },
    confirmDir: { path: "/legacy", available: true, identity: "/legacy:9:9", identityMatches: true },
  });
  h.controller.bindButtons();
  h.controller.openExportDialog();
  await dispatched();
  assert.equal(h.elements.get("export-use-default").hidden, false);
  assert.match(h.elements.get("export-location-text").textContent, /仅记录路径/);
  assert.equal(preflights(h).length, 0, "旧偏好未确认前不直接预检");
  h.elements.get("export-use-default").fire("click");
  await dispatched();
  await new Promise((resolve) => setTimeout(resolve, 90));
  const confirm = h.calls.find((call) => call.command === "prod_export_directory_confirm");
  assert.deepEqual(confirm.args, { path: "/legacy" });
  assert.equal(h.elements.get("export-use-default").hidden, true);
  assert.equal(h.elements.get("export-location-text").textContent, "/legacy");
  const preflight = preflights(h).at(-1);
  assert.equal(preflight.args.req.targetDir, "/legacy");
});

test("目录离线或同路径换绑时提示重新选址，不直接使用", async () => {
  for (const [defaultDir, pattern] of [
    [{ path: "/gone", available: false, identity: "/gone:1:1", identityMatches: false }, /不可用/],
    [{ path: "/same", available: true, identity: "/same:1:1", identityMatches: false }, /已被其他目录替换/],
  ]) {
    const h = harness({ defaultDir });
    h.controller.bindButtons();
    h.controller.openExportDialog();
    await dispatched();
    await new Promise((resolve) => setTimeout(resolve, 30));
    assert.match(h.elements.get("export-location-text").textContent, pattern);
    assert.equal(h.elements.get("export-use-default").hidden, true);
    assert.equal(preflights(h).length, 0);
    assert.equal(h.elements.get("export-start").disabled, true);
  }
});

test("取消系统选址保留先前已用目录与面板状态", async () => {
  const h = harness({
    defaultDir: { path: "/saved", available: true, identity: "/saved:1:2", identityMatches: true },
  });
  h.controller.bindButtons();
  h.controller.openExportDialog();
  await dispatched();
  await new Promise((resolve) => setTimeout(resolve, 90));
  const before = preflights(h).length;
  const picking = h.controller.pickDirectory();
  await dispatched();
  h.dialogs[0].resolve(null);
  await picking;
  assert.equal(h.elements.get("export-location-text").textContent, "/saved");
  assert.equal(h.elements.get("export-location").textContent, "位置：/saved");
  assert.equal(preflights(h).length, before, "取消选址不重新预检");
  assert.match(h.statuses.at(-1), /已取消选择文件夹/);
  assert.equal(h.elements.get("export-dialog").hidden, false);
});
