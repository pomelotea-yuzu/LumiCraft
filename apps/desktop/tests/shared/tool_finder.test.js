// V4-08/1.2：查找面板分段展示固定/近期/已调整，并统一走同一实际控件定位。
import assert from "node:assert/strict";
import { test } from "node:test";
import { createToolFinder } from "../../src/shared/tool_finder.js";
import { TOOL_PREFS_KEY } from "../../src/shared/tool_prefs.js";

function fakeElement(tag) {
  return {
    tagName: String(tag).toUpperCase(),
    className: "",
    dataset: {},
    children: [],
    attributes: {},
    listeners: {},
    textContent: "",
    value: "",
    hidden: false,
    type: "",
    appendChild(child) { this.children.push(child); return child; },
    append(...children) { for (const child of children) this.children.push(child); },
    replaceChildren(...children) { this.children = [...children]; },
    setAttribute(name, value) { this.attributes[name] = String(value); },
    getAttribute(name) { return this.attributes[name] ?? null; },
    addEventListener(name, handler) { this.listeners[name] = handler; },
    querySelectorAll() { return []; },
    querySelector() { return null; },
  };
}

function setup() {
  const elements = new Map();
  const make = (id) => {
    const el = fakeElement("div");
    el.id = id;
    elements.set(id, el);
    return el;
  };
  for (const id of ["find-dialog", "find-input", "find-results", "tool-find"]) {
    make(id);
  }
  elements.get("find-dialog").hidden = true;
  const storage = new Map();
  storage.set(TOOL_PREFS_KEY, JSON.stringify({
    favorites: ["exposure.ev"],
    recent: ["light.curve"],
    shortcuts: {},
  }));
  const document = {
    getElementById: (id) => elements.get(id) ?? null,
    createElement: (tag) => fakeElement(tag),
    querySelectorAll: () => [],
    defaultView: {
      localStorage: {
        getItem: (key) => (storage.has(key) ? storage.get(key) : null),
        setItem: (key, value) => { storage.set(key, String(value)); },
      },
      addEventListener() {},
      prompt: null,
    },
  };
  const located = [];
  const model = {
    sourceKind: "ordinary",
    groups: [{
      id: "light",
      title: "光色",
      items: [
        { key: "exposure.ev", label: "曝光", min: -5, max: 5, step: 0.05, unit: "ev", default: 0 },
        { key: "color.temperature", label: "色温", min: -1, max: 1, step: 0.01, unit: "offset", default: 0 },
      ],
    }],
    local: [],
    maskParams: [],
  };
  createToolFinder({
    document,
    openTopLayer() {},
    closeTopLayer() {},
    locateTool: async (loc) => { located.push(loc); },
    status() {},
    fail() {},
    readPanelModel: () => model,
    readDocument: () => ({ global: { "color.temperature": 0.3 } }),
    canLocate: () => true,
  });
  return { document, elements, located };
}

test("空查询按固定/近期/已调整/全部工具分段，点击走同一控件定位", () => {
  const { elements, located } = setup();
  elements.get("tool-find").listeners.click();
  const list = elements.get("find-results");
  const heads = list.children.filter((el) => el.className === "find-section").map((el) => el.textContent);
  assert.deepEqual(heads, ["固定", "近期", "已调整", "全部工具"]);

  // 固定段第一项为曝光，点击定位描述与查找一致。
  const firstRow = list.children.find((el) => el.className === "find-result").children[0];
  firstRow.listeners.click();
  assert.equal(located.length, 1);
  assert.deepEqual([located[0].key, located[0].scope, located[0].kind], ["exposure.ev", "global", "slider"]);
  assert.equal(Object.hasOwn(located[0], "value"), false);
  assert.equal(elements.get("find-dialog").hidden, true);
});

test("查询曲线定位到曲线项目通道，近期偏好保存最近使用", () => {
  const { elements, located } = setup();
  elements.get("tool-find").listeners.click();
  const input = elements.get("find-input");
  input.value = "明度曲线";
  input.listeners.input();
  const rows = elements.get("find-results").children
    .filter((el) => el.className === "find-result")
    .map((el) => el.children[0]);
  assert.ok(rows.length >= 1);
  assert.match(rows[0].textContent, /明度曲线/);
  rows[0].listeners.click();
  assert.equal(located.length, 1);
  assert.deepEqual([located[0].project, located[0].channel], ["curve", "luma"]);
});
