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
    _text: "",
    get textContent() {
      return this._text + this.children.map((child) => child.textContent ?? "").join("");
    },
    set textContent(value) { this._text = String(value); },
    value: "",
    hidden: false,
    type: "",
    style: {},
    focused: false,
    appendChild(child) { this.children.push(child); return child; },
    append(...children) { for (const child of children) this.children.push(child); },
    replaceChildren(...children) { this.children = [...children]; },
    setAttribute(name, value) { this.attributes[name] = String(value); },
    getAttribute(name) { return this.attributes[name] ?? null; },
    addEventListener(name, handler) { this.listeners[name] = handler; },
    querySelectorAll() { return []; },
    querySelector() { return null; },
    focus() { this.focused = true; },
    blur() { this.focused = false; },
    closest() { return null; },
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
  for (const id of ["find-input", "find-results", "tool-find"]) {
    make(id);
  }
  elements.get("find-results").hidden = true;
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
    local: [{ key: "local.exposure", label: "曝光", default: 0 }],
    maskParams: [{ key: "mask.exposure", label: "曝光", default: 0 }],
  };
  createToolFinder({
    document,
    locateTool: async (loc) => { located.push(loc); },
    status() {},
    fail() {},
    readPanelModel: () => model,
    readDocument: () => ({ global: { "color.temperature": 0.3 } }),
    canLocate: () => true,
  });
  return { document, elements, located };
}

test("空查询固定/近期置顶，其余按面板分区分组，状态用右侧徽章", () => {
  const { elements, located } = setup();
  elements.get("tool-find").listeners.click();
  const list = elements.get("find-results");
  assert.equal(list.hidden, false, "点击搜索框就地展开下拉");
  const heads = list.children.filter((el) => el.className === "find-section").map((el) => el.textContent);
  assert.deepEqual(heads.slice(0, 2), ["固定", "近期"]);
  for (const title of ["光色", "局部", "蒙版", "工具"]) assert.ok(heads.includes(title));
  assert.doesNotMatch(heads.join("|"), /已调整|全局/);

  const rowsUnder = (title) => {
    const start = list.children.findIndex((el) => el.className === "find-section" && el.textContent === title);
    const out = [];
    for (let i = start + 1; i < list.children.length && list.children[i].className !== "find-section"; i += 1) {
      if (list.children[i].className !== "find-result") continue;
      const row = list.children[i].children[0];
      out.push({
        label: row.children.find((c) => c.className === "find-label")?.textContent ?? "",
        badges: row.children.filter((c) => c.className?.startsWith("find-badge")).map((c) => c.textContent),
      });
    }
    return out;
  };
  assert.equal(rowsUnder("光色")[0].label, "★ 曝光");
  assert.deepEqual(rowsUnder("光色")[0].badges, []);
  assert.equal(rowsUnder("光色").find((r) => r.label === "色温").badges[0], "已调整");
  assert.equal(rowsUnder("局部")[0].label, "曝光");
  assert.equal(rowsUnder("蒙版")[0].label, "曝光");

  // 固定段第一项为曝光，点击定位描述与查找一致。
  const firstRow = list.children.find((el) => el.className === "find-result").children[0];
  firstRow.listeners.click();
  assert.equal(located.length, 1);
  assert.deepEqual([located[0].key, located[0].scope, located[0].kind], ["exposure.ev", "global", "slider"]);
  assert.equal(Object.hasOwn(located[0], "value"), false);
  assert.equal(list.hidden, true, "定位后收起下拉");
});

test("查询曲线定位到曲线项目通道，近期偏好保存最近使用", () => {
  const { elements, located } = setup();
  elements.get("tool-find").listeners.click();
  const input = elements.get("find-input");
  input.value = "明度曲线";
  input.listeners.input();
  assert.equal(elements.get("find-results").hidden, false, "输入时下拉保持展开");
  assert.deepEqual(
    elements.get("find-results").children
      .filter((el) => el.className === "find-section").map((el) => el.textContent),
    ["工具"],
    "有查询时同样按面板分区分组",
  );
  const rows = elements.get("find-results").children
    .filter((el) => el.className === "find-result")
    .map((el) => el.children[0]);
  assert.ok(rows.length >= 1);
  assert.match(rows[0].textContent, /明度曲线/);
  rows[0].listeners.click();
  assert.equal(located.length, 1);
  assert.deepEqual([located[0].project, located[0].channel], ["curve", "luma"]);
});

test("Esc 收起下拉并清空搜索，重新聚焦沿用当前查询", () => {
  const { elements } = setup();
  const input = elements.get("find-input");
  const list = elements.get("find-results");
  input.listeners.focus();
  assert.equal(list.hidden, false);
  input.value = "曝光";
  input.listeners.input();
  input.listeners.keydown({ key: "Escape", preventDefault() {}, stopPropagation() {} });
  assert.equal(list.hidden, true);
  assert.equal(input.value, "");
  input.value = "曲线";
  input.listeners.focus();
  assert.equal(list.hidden, false);
  assert.equal(input.value, "曲线", "重新聚焦不清空输入");
});
