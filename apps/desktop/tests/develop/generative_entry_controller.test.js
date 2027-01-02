// V4-24/1.1 · 三处工具入口控制器回归：构造与开工具只读取本机偏好、不外发；
// 不可用时导向生成式设置或本机工具，可用时仅显式进入入口；设置页状态变化同步三处。
import test from "node:test";
import assert from "node:assert/strict";

import { createGenerativeEntryController } from "../../src/develop/generative_entry_controller.js";

const OPERATIONS = ["erase", "replace", "background", "outpaint"];

function makeView(reason) {
  return {
    service: "openai",
    enabled: reason !== "disabled",
    configured: reason !== "credential_missing",
    offline: reason === "offline",
    credentialInvalid: reason === "credential_invalid",
    credentialReason: reason === "credential_missing" ? "credential_missing" : null,
    operations: OPERATIONS.map((operation) => ({
      operation,
      available: reason === null,
      reason,
    })),
  };
}

function attrValue(node, name) {
  if (Object.prototype.hasOwnProperty.call(node.attrs, name)) return node.attrs[name];
  if (name.startsWith("data-")) {
    const key = name.slice(5).replace(/-([a-z])/g, (_, c) => c.toUpperCase());
    if (key in node.dataset) return node.dataset[key];
  }
  return undefined;
}

function matchesSelector(node, selector) {
  const parsed = /^\[([\w-]+)(?:="([^"]*)")?\]$/.exec(selector.trim());
  if (!parsed) return false;
  const value = attrValue(node, parsed[1]);
  if (value === undefined) return false;
  return parsed[2] === undefined ? true : String(value) === parsed[2];
}

function descendants(root) {
  const out = [];
  const walk = (node) => {
    for (const child of node.children) {
      out.push(child);
      walk(child);
    }
  };
  walk(root);
  return out;
}

function makeNode(tag, { dataset = {}, attrs = {}, text = "" } = {}) {
  const listeners = new Map();
  const node = {
    tagName: tag.toUpperCase(),
    dataset: { ...dataset },
    attrs: { ...attrs },
    hidden: false,
    disabled: false,
    textContent: text,
    title: "",
    focused: false,
    children: [],
    append(...items) {
      for (const item of items) {
        item.parent = node;
        node.children.push(item);
      }
      return node;
    },
    focus() {
      node.focused = true;
    },
    addEventListener(type, fn) {
      const list = listeners.get(type) ?? [];
      list.push(fn);
      listeners.set(type, list);
    },
    removeEventListener(type, fn) {
      const list = listeners.get(type) ?? [];
      listeners.set(type, list.filter((item) => item !== fn));
    },
    listenerCount(type) {
      return (listeners.get(type) ?? []).length;
    },
    dispatch(type, event = {}) {
      for (const fn of [...(listeners.get(type) ?? [])]) fn(event);
    },
    querySelectorAll(selector) {
      return descendants(node).filter((child) => matchesSelector(child, selector));
    },
    querySelector(selector) {
      return node.querySelectorAll(selector)[0] ?? null;
    },
  };
  return node;
}

function buildGroup(tool, operations) {
  const group = makeNode("div", { dataset: { generativeGroup: tool } });
  for (const operation of operations) {
    group.append(makeNode("button", { dataset: { generativeOperation: operation } }));
  }
  group.append(
    makeNode("button", { attrs: { "data-generative-guide": "settings" } }),
    makeNode("button", { attrs: { "data-generative-guide": "manual" } }),
    makeNode("p", { attrs: { "data-generative-status": "" } }),
    makeNode("p", { attrs: { "data-generative-hint": "" } }),
  );
  return group;
}

function buildDom() {
  const groups = [
    buildGroup("repair", ["erase", "replace"]),
    buildGroup("layer", ["background"]),
    buildGroup("crop", ["outpaint"]),
  ];
  const listeners = new Map();
  const doc = {
    events: [],
    querySelectorAll(selector) {
      if (selector === "[data-generative-group]") return groups;
      return groups.flatMap((group) => group.querySelectorAll(selector));
    },
    addEventListener(type, fn) {
      const list = listeners.get(type) ?? [];
      list.push(fn);
      listeners.set(type, list);
    },
    removeEventListener(type, fn) {
      const list = listeners.get(type) ?? [];
      listeners.set(type, list.filter((item) => item !== fn));
    },
    listenerCount(type) {
      return (listeners.get(type) ?? []).length;
    },
    dispatch(type, event = {}) {
      for (const fn of [...(listeners.get(type) ?? [])]) fn(event);
    },
    dispatchEvent(event) {
      doc.events.push(event);
      return true;
    },
  };
  const buttonOf = (group, operation) =>
    group.querySelectorAll("[data-generative-operation]").find((button) => button.dataset.generativeOperation === operation);
  const part = (group, selector) => group.querySelector(selector);
  return { doc, groups, repair: groups[0], layer: groups[1], crop: groups[2], buttonOf, part };
}

function recordingInvoke(result) {
  const calls = [];
  const invoke = async (cmd, args) => {
    calls.push({ cmd, args });
    if (result instanceof Error) throw result;
    return result;
  };
  return { calls, invoke };
}

test("construction is silent and only an explicit refresh reads local preferences", async () => {
  const { doc, repair, buttonOf, part } = buildDom();
  const backend = recordingInvoke(makeView("disabled"));
  const controller = createGenerativeEntryController({ document: doc, invoke: backend.invoke });
  assert.equal(backend.calls.length, 0, "构造入口不得读取状态或联网");
  assert.equal(part(repair, "[data-generative-status]").textContent, "正在读取生成式处理状态…");
  assert.equal(buttonOf(repair, "erase").disabled, true);

  await controller.refresh();
  assert.deepEqual(backend.calls.map((call) => call.cmd), ["prod_generative_preferences"]);
  assert.equal(part(repair, "[data-generative-status]").textContent, "服务已停用");
  assert.equal(buttonOf(repair, "erase").disabled, true);
  assert.equal(buttonOf(repair, "erase").title, "服务已停用");
  assert.equal(part(repair, '[data-generative-guide="settings"]').hidden, false);
  assert.equal(part(repair, '[data-generative-guide="manual"]').hidden, true);
  assert.match(part(repair, "[data-generative-hint]").textContent, /启用外部服务/);
  assert.match(part(repair, "[data-generative-hint]").textContent, /本机修复/);
  controller.dispose();
});

test("credentials missing or invalid guide to settings page without sending", async () => {
  const { doc, repair, crop } = buildDom();
  const opened = [];
  const started = [];
  const backend = recordingInvoke(makeView("credential_missing"));
  const controller = createGenerativeEntryController({
    document: doc,
    invoke: backend.invoke,
    onStart: (detail) => started.push(detail),
    onOpenSettings: (page) => opened.push(page),
  });
  await controller.refresh();
  assert.equal(repair.querySelector("[data-generative-status]").textContent, "未配置 API 密钥");
  assert.match(repair.querySelector("[data-generative-hint]").textContent, /配置 OpenAI API 密钥/);
  repair.querySelector('[data-generative-guide="settings"]').dispatch("click");
  assert.deepEqual(opened, ["generative"]);
  // 禁用按钮点击不进入草稿。
  repair.querySelectorAll("[data-generative-operation]")[0].dispatch("click");
  assert.deepEqual(started, []);

  controller.applyView(makeView("credential_invalid"));
  assert.equal(crop.querySelector("[data-generative-status]").textContent, "API 密钥无效或已失效");
  assert.match(crop.querySelector("[data-generative-hint]").textContent, /重新保存 API 密钥/);
  assert.equal(backend.calls.length, 1, "视图更新不额外触发读取或发送");
  assert.deepEqual(backend.calls.map((call) => call.cmd), ["prod_generative_preferences"]);
  controller.dispose();
});

test("offline guides to manual local tool and never enables generation", async () => {
  const { doc, layer, buttonOf, part } = buildDom();
  const manual = [];
  const backend = recordingInvoke(makeView("offline"));
  const controller = createGenerativeEntryController({
    document: doc,
    invoke: backend.invoke,
    onManual: (tool) => manual.push(tool),
  });
  await controller.refresh();
  assert.equal(part(layer, "[data-generative-status]").textContent, "当前离线，联网后可重试");
  assert.equal(part(layer, '[data-generative-guide="settings"]').hidden, true);
  const manualButton = part(layer, '[data-generative-guide="manual"]');
  assert.equal(manualButton.hidden, false);
  assert.equal(manualButton.textContent, "改用本机换背景");
  assert.match(part(layer, "[data-generative-hint]").textContent, /纯色底/);
  manualButton.dispatch("click");
  assert.deepEqual(manual, ["layer"]);
  assert.equal(buttonOf(layer, "background").disabled, true);
  buttonOf(layer, "background").dispatch("click");
  assert.equal(backend.calls.length, 1);
  controller.dispose();
});

test("available entries start explicitly and settings state syncs all three groups", async () => {
  const { doc, repair, layer, crop, buttonOf, part } = buildDom();
  const started = [];
  const backend = recordingInvoke(makeView(null));
  const controller = createGenerativeEntryController({
    document: doc,
    invoke: backend.invoke,
    onStart: (detail) => started.push(detail),
  });
  await controller.refresh();
  for (const [group, operation] of [[repair, "erase"], [layer, "background"], [crop, "outpaint"]]) {
    assert.equal(buttonOf(group, operation).disabled, false);
    assert.equal(part(group, '[data-generative-guide="settings"]').hidden, true);
    assert.equal(part(group, '[data-generative-guide="manual"]').hidden, true);
    assert.match(part(group, "[data-generative-status]").textContent, /每次发送前仍需确认/);
  }
  buttonOf(repair, "erase").dispatch("click");
  buttonOf(layer, "background").dispatch("click");
  buttonOf(crop, "outpaint").dispatch("click");
  assert.deepEqual(started, [
    { tool: "repair", operation: "erase" },
    { tool: "layer", operation: "background" },
    { tool: "crop", operation: "outpaint" },
  ]);
  // 仅读取本机偏好；没有发送、准备或确认命令。
  assert.deepEqual(backend.calls.map((call) => call.cmd), ["prod_generative_preferences"]);

  // 设置页读取或切换后派发最新投影，三处入口同步变为不可用并导向设置。
  doc.dispatch("lumicraft:generative-state", { detail: makeView("disabled") });
  for (const group of [repair, layer, crop]) {
    assert.equal(part(group, "[data-generative-status]").textContent, "服务已停用");
    assert.equal(part(group, '[data-generative-guide="settings"]').hidden, false);
  }
  buttonOf(repair, "erase").dispatch("click");
  assert.equal(started.length, 3, "停用后不再进入生成入口");
  controller.dispose();
});

test("preference read failure disables entries without throwing or sending", async () => {
  const { doc, crop, buttonOf, part } = buildDom();
  const backend = recordingInvoke(new Error("keychain locked"));
  const controller = createGenerativeEntryController({ document: doc, invoke: backend.invoke });
  await controller.refresh();
  assert.match(part(crop, "[data-generative-status]").textContent, /无法读取生成式处理状态：keychain locked/);
  assert.equal(buttonOf(crop, "outpaint").disabled, true);
  assert.equal(part(crop, '[data-generative-guide="settings"]').hidden, true);
  assert.equal(part(crop, '[data-generative-guide="manual"]').hidden, true);
  controller.dispose();
});

test("dispose removes document and control listeners", async () => {
  const { doc, repair } = buildDom();
  const backend = recordingInvoke(makeView(null));
  const controller = createGenerativeEntryController({ document: doc, invoke: backend.invoke });
  assert.equal(doc.listenerCount("lumicraft:generative-state"), 1);
  const firstButton = repair.querySelectorAll("[data-generative-operation]")[0];
  assert.equal(firstButton.listenerCount("click"), 1);
  controller.dispose();
  assert.equal(doc.listenerCount("lumicraft:generative-state"), 0);
  assert.equal(firstButton.listenerCount("click"), 0);
});
