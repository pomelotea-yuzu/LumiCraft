// V3-03/1.3：面板数值框的确认/取消/越界/微调交互（可单测，不启 GUI）。
import assert from "node:assert/strict";
import { test } from "node:test";
import { createPanel, panelModel } from "../../src/shared/panel.js";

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

function spec() {
  return {
    sourceKind: "ordinary",
    groups: [{
      id: "light", title: "光色",
      items: [
        { key: "exposure.ev", label: "曝光", min: -5, max: 5, step: 0.05, unit: "ev", applicable: true, default: 0 },
      ],
    }],
    discs: [],
    local: [],
  };
}

function keyEvent(key, extra = {}) {
  return { key, isComposing: false, keyCode: 0, preventDefault() {}, ...extra };
}

test("点击读数进数值框：回车确认一次，越界就地标明且不提交", () => {
  const doc = fakeDocument();
  const committed = [];
  const invalid = [];
  const panel = createPanel(doc, panelModel(spec()), {
    onCommit: (key, value) => committed.push([key, value]),
    onInvalid: (key, msg) => invalid.push([key, msg]),
  });
  const out = panel.outputs.get("exposure.ev");
  const num = panel.numbers.get("exposure.ev");

  out.listeners.click(); // 进入编辑
  assert.equal(num.hidden, false);
  assert.equal(num.value, "0.00"); // EV 两位小数

  num.value = "0.5";
  num.listeners.keydown(keyEvent("Enter"));
  assert.deepEqual(committed, [["exposure.ev", 0.5]]);
  assert.equal(num.hidden, true);
  assert.equal(invalid.length, 0);

  // 越界：不提交，标明范围，光标留回输入框
  out.listeners.click();
  num.value = "99";
  num.listeners.keydown(keyEvent("Enter"));
  assert.deepEqual(committed, [["exposure.ev", 0.5]], "越界不能提交");
  assert.equal(num.getAttribute("aria-invalid"), "true");
  assert.match(num.title ?? invalid[0][1], /-5\.00…5\.00/);
  assert.equal(num.hidden, false, "越界时光标留回输入框");
});

test("Esc 不提交、方向键按 step 微调、仅查看/聚焦保留原值", () => {
  const doc = fakeDocument();
  const committed = [];
  const panel = createPanel(doc, panelModel(spec()), {
    onCommit: (key, value) => committed.push([key, value]),
  });
  const out = panel.outputs.get("exposure.ev");
  const num = panel.numbers.get("exposure.ev");

  out.listeners.click();
  num.value = "1";
  num.listeners.keydown(keyEvent("Escape"));
  assert.deepEqual(committed, [], "Esc 不提交");
  assert.equal(num.hidden, true);

  out.listeners.click();
  num.value = "0.5";
  num.listeners.keydown(keyEvent("ArrowUp"));
  assert.equal(num.value, "0.55", "上键加一步 step（保留精度文本）");
  num.listeners.keydown(keyEvent("ArrowDown"));
  assert.equal(num.value, "0.5");

  // 中文输入法组字不触发微调
  num.listeners.keydown(keyEvent("ArrowUp", { isComposing: true }));
  assert.equal(num.value, "0.5");
  num.listeners.keydown(keyEvent("ArrowUp", { keyCode: 229 }));
  assert.equal(num.value, "0.5");
});
