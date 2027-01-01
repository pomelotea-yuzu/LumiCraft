// V4-21/任务6-7 · 分享包导入对话框接线回归：预检渲染、另名输入、跳过与确认上送。

import test from "node:test";
import assert from "node:assert/strict";
import { createResourceImportDialog } from "../../src/shell/settings_import.js";

function makeElement(doc, { tag = "div", cls = "", text = "" } = {}) {
  const listeners = [];
  const el = {
    tagName: tag.toUpperCase(),
    className: cls,
    hidden: false,
    value: "",
    checked: false,
    disabled: false,
    children: [],
    dataset: {},
    attrs: new Map(),
    append(...nodes) {
      for (const node of nodes) {
        node.parent = el;
        el.children.push(node);
      }
    },
    replaceChildren() {
      el.children = [];
    },
    setAttribute(name, value) {
      el.attrs.set(name, String(value));
    },
    getAttribute(name) {
      return el.attrs.get(name) ?? null;
    },
    addEventListener(type, fn, opts) {
      listeners.push({ type, fn, signal: opts?.signal ?? null });
    },
    dispatch(type) {
      for (const { type: t, fn, signal } of [...listeners]) {
        if (t !== type) continue;
        if (signal?.aborted) continue;
        fn();
      }
    },
    listenerCount() {
      return listeners.length;
    },
  };
  let ownText = text;
  Object.defineProperty(el, "textContent", {
    get() {
      if (ownText || !el.children.length) return ownText;
      return el.children.map((child) => String(child.textContent ?? "")).join("");
    },
    set(value) {
      ownText = String(value ?? "");
      el.children = [];
    },
    configurable: true,
  });
  return el;
}

function buildDom() {
  const registry = new Map();
  const doc = {
    getElementById(id) {
      return registry.get(id) ?? null;
    },
    createElement(tag) {
      return makeElement(doc, { tag });
    },
    querySelectorAll(selector) {
      if (selector.startsWith("input[data-import-name]")) {
        const rows = registry.get("resource-import-rows") ?? { children: [] };
        const out = [];
        const walk = (node) => {
          for (const child of node.children ?? []) {
            if (child.dataset?.importName) out.push(child);
            walk(child);
          }
        };
        walk(rows);
        return out;
      }
      return [];
    },
    querySelector(selector) {
      const match = /^input\[data-import-skip="(.+?)"\]$/.exec(selector);
      if (!match) return null;
      const rows = registry.get("resource-import-rows") ?? { children: [] };
      let found = null;
      const walk = (node) => {
        for (const child of node.children ?? []) {
          if (child.dataset?.importSkip === match[1]) found = child;
          walk(child);
        }
      };
      walk(rows);
      return found;
    },
  };
  const add = (id, opts = {}) => {
    const el = makeElement(doc, { ...opts, tag: opts.tag ?? "div" });
    registry.set(id, el);
    return el;
  };
  const layers = [];
  return {
    doc,
    add,
    registry,
    openTopLayer: (el) => layers.push(el),
    closeTopLayer: (el) => {
      const index = layers.indexOf(el);
      if (index >= 0) layers.splice(index, 1);
    },
    layers,
  };
}

function controlledInvoke() {
  const pending = [];
  const calls = [];
  const invoke = (cmd, args = {}) => {
    calls.push({ cmd, args });
    return new Promise((resolve) => pending.push({ cmd, args, resolve }));
  };
  return {
    invoke,
    calls,
    of(cmd) {
      return pending.filter((entry) => entry.cmd === cmd).at(-1) ?? null;
    },
  };
}

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

const PRECHECK = {
  key: "key-1",
  packagePath: "/tmp/pack",
  rows: [
    {
      entryId: "lut:l-1",
      category: "lut",
      shareName: "电影感",
      decision: "name_conflict",
      reason: "share.name_taken",
      matchedId: "",
      suggestedName: "电影感（导入）",
    },
    {
      entryId: "template:t-1",
      category: "template",
      shareName: "署名画框",
      decision: "add",
      reason: "",
      matchedId: "",
      suggestedName: "署名画框",
    },
  ],
  pendingDependencies: ["Songti SC（缺失）"],
  targetFingerprint: "fp",
};

const OUTCOME = {
  opId: "op-1",
  imported: [{ entryId: "template:t-1", category: "template", resourceId: "tpl-new", name: "署名画框" }],
  reused: [],
  skipped: ["lut:l-1"],
  pendingDependencies: ["Songti SC（缺失）"],
};

async function setup() {
  const dom = buildDom();
  dom.add("resource-import-dialog");
  dom.add("resource-import-rows");
  dom.add("resource-import-pending");
  dom.add("resource-import-note");
  dom.add("resource-import-cancel", { tag: "button" });
  dom.add("resource-import-recheck", { tag: "button" });
  dom.add("resource-import-confirm", { tag: "button" });
  const backend = controlledInvoke();
  let picked = "/tmp/pack";
  const dialog = createResourceImportDialog({
    document: dom.doc,
    invoke: backend.invoke,
    openTopLayer: dom.openTopLayer,
    closeTopLayer: dom.closeTopLayer,
    pickDirectory: () => Promise.resolve(picked),
  });
  return { dom, backend, dialog, setPicked: (p) => { picked = p; } };
}

test("预检按真实索引渲染决策、另名输入与待补项", async () => {
  const { dom, backend, dialog } = await setup();
  dialog.open();
  await tick();
  backend.of("prod_share_import_precheck").resolve(PRECHECK);
  await tick();
  const rows = dom.registry.get("resource-import-rows");
  assert.match(rows.textContent, /同名异内容/);
  assert.match(rows.textContent, /新增/);
  assert.match(dom.registry.get("resource-import-pending").textContent, /Songti SC/);
  const confirmButton = dom.registry.get("resource-import-confirm");
  assert.equal(confirmButton.disabled, false, "预检成功后可确认");
  dialog.dispose();
});

test("确认按行上送选择：另名走输入值、跳过行进 skip；成功后关闭", async () => {
  const { dom, backend, dialog } = await setup();
  dialog.open();
  await tick();
  backend.of("prod_share_import_precheck").resolve(PRECHECK);
  await tick();
  // 跳过 LUT 行（另名行保留默认建议名）。
  const rows = dom.registry.get("resource-import-rows");
  const walk = (node, fn) => {
    for (const child of node.children ?? []) {
      fn(child);
      walk(child, fn);
    }
  };
  const skips = [];
  walk(rows, (node) => {
    if (node.dataset?.importSkip) skips.push(node);
  });
  skips[0].checked = true;
  dom.registry.get("resource-import-confirm").dispatch("click");
  await tick();
  const confirmCall = backend.of("prod_share_import_confirm");
  assert.ok(confirmCall, "确认请求已发出");
  assert.equal(confirmCall.args.req.precheckKey, "key-1");
  assert.equal(confirmCall.args.req.selections[0].action, "skip");
  assert.equal(confirmCall.args.req.selections[1].name, "署名画框");
  confirmCall.resolve(OUTCOME);
  await tick();
  assert.equal(dom.layers.length, 0, "导入成功关闭对话框");
  dialog.dispose();
});

test("目标变化退回重新预检且不关闭对话框", async () => {
  const { dom, backend, dialog, setPicked } = await setup();
  dialog.open();
  await tick();
  backend.of("prod_share_import_precheck").resolve(PRECHECK);
  await tick();
  dom.registry.get("resource-import-confirm").dispatch("click");
  await tick();
  backend.of("prod_share_import_confirm").resolve(Promise.reject("share.target_changed"));
  await tick();
  await tick();
  assert.equal(dom.layers.length, 1, "失败不关闭");
  assert.match(dom.registry.get("resource-import-note").textContent, /重新预检/);
  // 重新预检走同一入口。
  setPicked("/tmp/pack2");
  dom.registry.get("resource-import-recheck").dispatch("click");
  await tick();
  const recheck = backend.of("prod_share_import_precheck");
  assert.ok(recheck, "重新预检已发出");
  assert.equal(recheck.args.path, "/tmp/pack2");
  dialog.dispose();
});
