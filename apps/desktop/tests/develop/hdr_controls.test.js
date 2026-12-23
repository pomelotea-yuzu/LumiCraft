// V3-19 · HDR 高光控件：可见性、数值回读、失联禁用、手势收尾与复位。
import assert from "node:assert/strict";
import { test } from "node:test";
import { createHdrControls } from "../../src/develop/hdr_controls.js";

function fakeDocument() {
  const create = (tag) => ({
    tagName: tag,
    className: "",
    dataset: {},
    children: [],
    attributes: {},
    listeners: {},
    textContent: "",
    value: "",
    checked: false,
    disabled: false,
    hidden: false,
    appendChild(child) { this.children.push(child); return child; },
    append(...items) { this.children.push(...items); },
    setAttribute(name, value) { this.attributes[name] = value; },
    addEventListener(name, handler) { this.listeners[name] = handler; },
    dispatchEvent(event) { this.listeners[event.type]?.(); },
  });
  return { createElement: create };
}

function fakeWindow() {
  const listeners = {};
  return {
    listeners,
    addEventListener(name, handler) { listeners[name] = handler; },
  };
}

const hdrDoc = (over = {}) => ({
  hdr: {
    version: 1,
    input: { branch: "apple_gain_map", input_rule: 1, sdr_base: "verified" },
    highlight_ev: 0.5,
    enabled: true,
    ...over,
  },
});

function find(root, predicate) {
  for (const child of root.children) {
    if (predicate(child)) return child;
    const nested = find(child, predicate);
    if (nested) return nested;
  }
  return null;
}

test("非 HDR 文档控件隐藏，HDR 文档可见并回读 EV", () => {
  const c = createHdrControls(fakeDocument());
  c.setDocument({});
  assert.equal(c.visible, false);
  c.setDocument(hdrDoc());
  assert.equal(c.visible, true);
  const input = find(c.root, (n) => n.id === "hdr-highlight-ev");
  assert.equal(input.value, "50");
  const out = find(c.root, (n) => n.dataset.testid === "hdr-ev-readout");
  assert.equal(out.textContent, "+0.5 EV");
  const note = find(c.root, (n) => n.dataset.testid === "hdr-input-note");
  assert.match(note.textContent, /Apple 增益图/);
});

test("失联解释禁用滑杆与复位，开关不可用", () => {
  const c = createHdrControls(fakeDocument());
  c.setDocument(hdrDoc({ blocked: "dependency_missing" }));
  const input = find(c.root, (n) => n.id === "hdr-highlight-ev");
  const reset = find(c.root, (n) => n.id === "hdr-highlight-reset");
  const toggle = find(c.root, (n) => n.id === "hdr-highlight-enabled");
  assert.equal(input.disabled, true);
  assert.equal(reset.disabled, true);
  assert.equal(toggle.disabled, true);
});

test("滑杆输入发出高光意图，松手确认一次", () => {
  const events = [];
  const c = createHdrControls(fakeDocument(), {
    onHighlight: (v) => events.push(["input", v]),
    onGestureEnd: () => events.push(["end"]),
  });
  c.setDocument(hdrDoc());
  const input = find(c.root, (n) => n.id === "hdr-highlight-ev");
  input.value = "125";
  input.listeners.input();
  input.listeners.pointerdown();
  input.listeners.pointerup();
  assert.deepEqual(events, [["input", 125], ["end"]]);
});

test("窗口失焦取消在途手势，不确认", () => {
  let ended = 0, cancelled = 0;
  const win = fakeWindow();
  const c = createHdrControls(fakeDocument(), {
    onGestureEnd: () => { ended += 1; },
    onGestureCancel: () => { cancelled += 1; },
  }, win);
  c.setDocument(hdrDoc());
  const input = find(c.root, (n) => n.id === "hdr-highlight-ev");
  input.listeners.pointerdown();
  win.listeners.blur();
  assert.equal(ended, 0);
  assert.equal(cancelled, 1);
});

test("复位按钮把滑杆归零并发出一次复位", () => {
  let reset = 0;
  const c = createHdrControls(fakeDocument(), {
    onReset: () => { reset += 1; },
  });
  c.setDocument(hdrDoc());
  const input = find(c.root, (n) => n.id === "hdr-highlight-ev");
  const out = find(c.root, (n) => n.dataset.testid === "hdr-ev-readout");
  const resetBtn = find(c.root, (n) => n.id === "hdr-highlight-reset");
  resetBtn.listeners.click();
  assert.equal(reset, 1);
  assert.equal(input.value, "0");
  assert.equal(out.textContent, "0.0 EV");
});
