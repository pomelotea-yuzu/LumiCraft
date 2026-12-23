// V4-05/2.1 · 正式滑杆绑定：鼠标、键盘、辅助功能单步、窗口失焦与读数即时更新。
import assert from "node:assert/strict";
import { test } from "node:test";
import { bindSliderControl } from "../../src/develop/slider_binding.js";

function createHarness() {
  const handlers = {};
  const listeners = new Map();
  const el = {
    value: 0,
    getAttribute() { return "曝光"; },
    addEventListener(type, fn) { (handlers[type] ??= []).push(fn); },
  };
  const windowTarget = {
    addEventListener(type, fn) { (listeners.get(type) ?? listeners.set(type, []).get(type)).push(fn); },
    removeEventListener(type, fn) {
      const list = listeners.get(type) ?? [];
      const index = list.indexOf(fn);
      if (index >= 0) list.splice(index, 1);
    },
  };
  const events = { readout: [], applies: [], finishes: 0, cancels: 0, targets: [], errors: 0 };
  const cleanup = bindSliderControl(el, (value) => ({ kind: "global", key: "exposure.ev", value }), {
    setReadout: () => events.readout.push(Number(el.value)),
    syncVisuals: () => {},
    traceTarget: (value) => events.targets.push(value),
    apply: (patches) => { events.applies.push(patches); return Promise.resolve(); },
    finish: () => { events.finishes += 1; return Promise.resolve(); },
    cancel: () => { events.cancels += 1; return Promise.resolve(); },
    fail: () => { events.errors += 1; },
    windowTarget,
  });
  const fire = (type, event) => {
    for (const fn of handlers[type] ?? []) fn(event);
  };
  return { el, fire, events, listeners, windowTarget, cleanup };
}

test("鼠标拖动：读数即时更新、补丁跟随、pointerup 只收尾一次", async () => {
  const h = createHarness();
  h.fire("pointerdown");
  h.el.value = 0.5;
  h.fire("input");
  assert.deepEqual(h.events.readout, [0.5], "输入即更新读数");
  assert.equal(h.events.applies.at(-1)[0].value, 0.5);
  h.el.value = 1.25;
  h.fire("input");
  assert.equal(h.events.applies.at(-1)[0].value, 1.25, "连续输入逐次发往控制器合并");
  h.fire("change"); // 指针拖动中的合成 change 不收尾
  assert.equal(h.events.finishes, 0);
  h.fire("pointerup");
  assert.equal(h.events.finishes, 1);
  h.fire("change"); // pointerup 紧随的合成 change 不再确认
  assert.equal(h.events.finishes, 1);
  await Promise.resolve();
  assert.equal(h.events.errors, 0);
});

test("键盘连发到抬键是一段；合成 change 不二次确认", () => {
  const h = createHarness();
  h.fire("keydown");
  for (const value of [0.1, 0.2, 0.3]) {
    h.el.value = value;
    h.fire("input");
  }
  h.fire("change");
  assert.equal(h.events.finishes, 0);
  h.fire("keyup");
  assert.equal(h.events.finishes, 1);
  h.fire("change");
  assert.equal(h.events.finishes, 1, "抬键后的 change 不再确认");
  assert.deepEqual(h.events.readout, [0.1, 0.2, 0.3]);
});

test("辅助功能单步 change 独立收尾（无在途指针/键盘）", () => {
  const h = createHarness();
  h.el.value = 0.35;
  h.fire("input");
  h.fire("change");
  assert.equal(h.events.finishes, 1, "辅助功能单步立即确认");
});

test("窗口失焦取消优先；控件失焦只让键盘收尾；清理函数移除窗口监听", () => {
  const h = createHarness();
  h.fire("pointerdown");
  h.fire("blur");
  assert.equal(h.events.finishes, 0, "指针手势不因控件失焦提交");
  for (const fn of [...h.listeners.get("blur")]) fn();
  assert.equal(h.events.cancels, 1, "窗口失焦取消在途指针手势");

  h.fire("keydown");
  h.fire("keyup");
  assert.equal(h.events.finishes, 1);

  h.cleanup();
  assert.equal((h.listeners.get("blur") ?? []).length, 0, "清理函数移除窗口级监听");
});

test("读数格式与失败回传", async () => {
  const handlers = {};
  const el = { value: 0, addEventListener(type, fn) { handlers[type] = fn; } };
  let text = "";
  const errors = [];
  bindSliderControl(el, (value) => value, {
    setReadout: () => { text = `EV ${Number(el.value).toFixed(2)}`; },
    syncVisuals: () => {},
    traceTarget: () => {},
    apply: () => Promise.reject(new Error("apply.failed")),
    finish: () => Promise.resolve(),
    cancel: () => Promise.resolve(),
    fail: (error) => errors.push(String(error.message)),
    windowTarget: { addEventListener() {}, removeEventListener() {} },
  });
  el.value = 1.5;
  handlers.input();
  assert.equal(text, "EV 1.50");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(errors, ["apply.failed"]);
});
