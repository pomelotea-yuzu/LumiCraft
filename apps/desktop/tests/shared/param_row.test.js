// V4-08/1.1：共用参数行的显示换算、回车/非法/复位与单项作用域。
import assert from "node:assert/strict";
import { test } from "node:test";
import { createParamRow } from "../../src/shared/param_row.js";

function fakeDocument() {
  const create = (tag) => ({
    tagName: tag,
    className: "",
    dataset: {},
    children: [],
    attributes: {},
    listeners: {},
    style: {},
    textContent: "",
    value: "",
    hidden: false,
    disabled: false,
    appendChild(child) { this.children.push(child); return child; },
    setAttribute(name, value) { this.attributes[name] = String(value); },
    getAttribute(name) { return this.attributes[name] ?? null; },
    removeAttribute(name) { delete this.attributes[name]; },
    addEventListener(name, handler) { this.listeners[name] = handler; },
    focus() { this.focused = true; },
    select() { this.selected = true; },
  });
  return { createElement: create, activeElement: null };
}

function keyEvent(key, extra = {}) {
  return { key, isComposing: false, keyCode: 0, preventDefault() {}, ...extra };
}

const percentItem = {
  key: "geo-aspect", label: "长宽", min: 300, max: 3000, step: 50, default: 1000, unit: "percent",
};
const degreeItem = {
  key: "angle", label: "角度", min: -450, max: 450, step: 1, default: 0, unit: "degree",
};
const evItem = {
  key: "exposure.ev", label: "曝光", min: -5, max: 5, step: 0.05, default: 0, unit: "ev",
};
const rawItem = {
  key: "persp-p", label: "透视水平", min: -350, max: 350, step: 10, default: 0, unit: "raw",
};

test("单位与显示换算：EV、百分比、角度与整数各自可辨", () => {
  const doc = fakeDocument();
  const pct = createParamRow(doc, percentItem);
  assert.equal(pct.output.textContent, "100");
  assert.equal(pct.unit.textContent, "%");
  assert.equal(pct.input.value, "1000");

  const deg = createParamRow(doc, degreeItem);
  assert.equal(deg.output.textContent, "0.0");
  assert.equal(deg.unit.textContent, "°");
  deg.setValue(-15);
  assert.equal(deg.output.textContent, "-1.5");

  const ev = createParamRow(doc, evItem);
  assert.equal(ev.output.textContent, "0.00");
  assert.equal(ev.unit.textContent, "EV");
  ev.setValue(0.5);
  assert.equal(ev.output.textContent, "0.50");

  const raw = createParamRow(doc, rawItem);
  assert.equal(raw.unit.hidden, true);
  raw.setValue(120);
  assert.equal(raw.output.textContent, "120");
});

test("读数回车按显示单位换算为内部值；越界就地提示且保留上次有效值", () => {
  const doc = fakeDocument();
  const committed = [];
  const invalid = [];
  const row = createParamRow(doc, percentItem, {
    onCommit: (key, value) => committed.push([key, value]),
    onInvalid: (key, message) => invalid.push([key, message]),
  });
  row.output.listeners.click();
  assert.equal(row.number.hidden, false);
  assert.equal(row.number.value, "100");

  row.number.value = "125%";
  row.number.listeners.keydown(keyEvent("Enter"));
  assert.deepEqual(committed, [["geo-aspect", 1250]]);
  assert.equal(row.number.hidden, true);
  assert.equal(row.input.value, "1250");
  assert.equal(row.output.textContent, "125");

  row.output.listeners.click();
  row.number.value = "999";
  row.number.listeners.keydown(keyEvent("Enter"));
  assert.deepEqual(committed, [["geo-aspect", 1250]], "越界不能提交");
  assert.equal(invalid.length, 1);
  assert.match(invalid[0][1], /30…300/);
  assert.equal(row.number.getAttribute("aria-invalid"), "true");
  assert.equal(row.input.value, "1250", "滑杆保留上次有效值");
  assert.equal(row.number.hidden, false, "光标留回输入框");
});

test("Esc 不提交、方向键按步长微调、输入法组字不触发", () => {
  const doc = fakeDocument();
  const committed = [];
  const row = createParamRow(doc, degreeItem, {
    onCommit: (key, value) => committed.push([key, value]),
  });
  row.output.listeners.click();
  row.number.value = "1.5";
  row.number.listeners.keydown(keyEvent("Escape"));
  assert.deepEqual(committed, []);
  assert.equal(row.number.hidden, true);

  row.output.listeners.click();
  row.number.value = "1.5";
  row.number.listeners.keydown(keyEvent("ArrowUp"));
  assert.equal(row.number.value, "1.6");
  row.number.listeners.keydown(keyEvent("ArrowDown"));
  assert.equal(row.number.value, "1.5");
  row.number.listeners.keydown(keyEvent("ArrowUp", { isComposing: true }));
  assert.equal(row.number.value, "1.5");
  row.number.listeners.keydown(keyEvent("ArrowUp", { keyCode: 229 }));
  assert.equal(row.number.value, "1.5");
});

test("单项复位只回调目标参数；滑杆即时输入更新读数", () => {
  const doc = fakeDocument();
  const resets = [];
  const inputs = [];
  const row = createParamRow(doc, evItem, {
    onReset: (key) => resets.push(key),
    onInput: (key, value) => inputs.push([key, value]),
  });
  row.reset.listeners.click();
  assert.deepEqual(resets, ["exposure.ev"]);

  row.input.value = "0.25";
  row.input.listeners.input();
  assert.equal(row.output.textContent, "0.25");
  assert.deepEqual(inputs, [["exposure.ev", 0.25]]);
});

test("禁用时读数与滑杆不可操作；释放时运行绑定清理", () => {
  const doc = fakeDocument();
  let cleaned = 0;
  const row = createParamRow(doc, percentItem, {
    onBind: () => () => { cleaned += 1; },
  });
  row.setDisabled(true);
  assert.equal(row.input.disabled, true);
  assert.equal(row.number.disabled, true);
  assert.equal(row.reset.disabled, true);
  row.setDisabled(false);
  assert.equal(row.input.disabled, false);
  row.dispose();
  row.dispose();
  assert.equal(cleaned, 1);
});
