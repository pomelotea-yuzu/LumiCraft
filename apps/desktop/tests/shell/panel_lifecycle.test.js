// V4-01/3.1 · 右栏实例作用域、重建代次与窗口监听清理回归。
import test from "node:test";
import assert from "node:assert/strict";
import { createPanelRebuild, createPanelScope } from "../../src/shell/panel_lifecycle.js";
import { createPanel, panelModel } from "../../src/shared/panel.js";
import { createColorMixPanel } from "../../src/develop/color_mix_panel.js";
import { createHdrControls } from "../../src/develop/hdr_controls.js";

function fakeWindow() {
  const listeners = new Map();
  return {
    listeners,
    addEventListener(type, fn) {
      if (!listeners.has(type)) listeners.set(type, new Set());
      listeners.get(type).add(fn);
    },
    removeEventListener(type, fn) {
      listeners.get(type)?.delete(fn);
    },
    count(type) { return listeners.get(type)?.size ?? 0; },
  };
}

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
    replaceChildren(...items) { this.children = [...items]; },
    setAttribute(name, value) { this.attributes[name] = value; },
    getAttribute(name) { return this.attributes[name] ?? null; },
    addEventListener(name, handler) { (this.listeners[name] ??= []).push(handler); },
    dispatchEvent(event) { for (const fn of this.listeners[event.type] ?? []) fn(event); },
  });
  return { createElement: create, activeElement: null };
}

function bindWindowBlur(win) {
  const fn = () => {};
  win.addEventListener("blur", fn);
  return () => win.removeEventListener("blur", fn);
}

test("scope 幂等释放，逆序执行且失败不阻断其余资源", () => {
  const scope = createPanelScope();
  const order = [];
  scope.add(() => order.push("first"));
  scope.add(() => { order.push("throw"); throw new Error("cleanup"); });
  scope.add(() => order.push("last"));
  scope.add(() => order.push("late"));
  scope.dispose();
  scope.dispose();
  assert.deepEqual(order, ["late", "last", "throw", "first"]);
  assert.equal(scope.disposed, true);
  assert.equal(scope.size, 0);
});

test("连续 100 次重建只保留当前实例的窗口回调", () => {
  const rebuild = createPanelRebuild();
  const win = fakeWindow();
  const identity = { activation: 7, sourceId: "photo-a" };
  for (let i = 0; i < 100; i++) {
    const candidate = rebuild.begin(identity);
    // 全图滑块 + 混色面板 + HDR 控件的窗口监听均由候选实例持有
    for (let k = 0; k < 20; k++) candidate.scope.add(bindWindowBlur(win));
    for (let k = 0; k < 3; k++) {
      const fn = () => {};
      win.addEventListener("pointerup", fn);
      win.addEventListener("pointercancel", fn);
      candidate.scope.add(() => {
        win.removeEventListener("pointerup", fn);
        win.removeEventListener("pointercancel", fn);
      });
    }
    assert.equal(
      rebuild.commit(candidate, { identity, mount() {} }),
      true,
    );
  }
  assert.equal(win.count("blur"), 20);
  assert.equal(win.count("pointerup"), 3);
  assert.equal(win.count("pointercancel"), 3);
  rebuild.close();
  assert.equal(win.count("blur"), 0);
  assert.equal(win.count("pointerup"), 0);
  assert.equal(win.count("pointercancel"), 0);
});

test("过期候选成功或失败只释放自身，不替换当前栏", () => {
  const rebuild = createPanelRebuild();
  const identity = { activation: 1, sourceId: "a" };
  const first = rebuild.begin(identity);
  let released = 0;
  first.scope.add(() => { released++; });
  rebuild.commit(first, { identity, mount() {} });

  const stale = rebuild.begin({ activation: 2, sourceId: "b" });
  let staleReleased = 0;
  stale.scope.add(() => { staleReleased++; });
  // 之后开始了更新的重建，stale 成为过期候选
  const newer = rebuild.begin({ activation: 3, sourceId: "c" });
  assert.equal(rebuild.commit(stale, { identity: { activation: 2, sourceId: "b" }, mount() {} }), false);
  assert.equal(staleReleased, 1);
  assert.equal(released, 0, "当前栏未被释放");
  assert.equal(rebuild.active, first);

  const staleFail = rebuild.begin({ activation: 4, sourceId: "d" });
  let staleFailReleased = 0;
  staleFail.scope.add(() => { staleFailReleased++; });
  rebuild.begin({ activation: 5, sourceId: "e" }); // 使 staleFail 成为过期候选
  assert.equal(rebuild.fail(staleFail, { identity: { activation: 4, sourceId: "d" } }), "stale");
  assert.equal(staleFailReleased, 1);
  assert.equal(released, 0, "过期失败不影响当前栏");
});

test("当前重建失败按激活保留旧栏；已换片则停用并隐藏", () => {
  const rebuild = createPanelRebuild();
  const identity = { activation: 1, sourceId: "a" };
  const first = rebuild.begin(identity);
  let released = 0;
  first.scope.add(() => { released++; });
  rebuild.commit(first, { identity, mount() {} });

  const retry = rebuild.begin(identity);
  let retryReleased = 0;
  retry.scope.add(() => { retryReleased++; });
  assert.equal(rebuild.fail(retry, { identity }), "keep");
  assert.equal(retryReleased, 1);
  assert.equal(released, 0);
  assert.equal(rebuild.active, first);

  const switched = rebuild.begin({ activation: 2, sourceId: "b" });
  let hidden = 0;
  assert.equal(
    rebuild.fail(switched, { identity: { activation: 2, sourceId: "b" }, hide: () => { hidden++; } }),
    "hide",
  );
  assert.equal(released, 1, "已换片时旧栏被停用");
  assert.equal(hidden, 1);
  assert.equal(rebuild.active, null);
});

test("正式控件 dispose 释放各自挂载的 window 监听", () => {
  const doc = fakeDocument();
  const win = fakeWindow();
  globalThis.window = win;
  try {
    const spec = {
      groups: [{ id: "1", label: "基础", items: [{ key: "exposure_ev", label: "曝光", min: -2, max: 2, step: 0.01, default: 0, applicable: true }] }],
      local: [],
      maskParams: [],
    };
    const panel = createPanel(doc, panelModel(spec), { onBind: () => bindWindowBlur(win) });
    const mix = createColorMixPanel(doc, { onBind: () => bindWindowBlur(win) });
    const hdr = createHdrControls(doc, {}, win);
    const beforeBlur = win.count("blur");
    const beforeUp = win.count("pointerup");
    assert.ok(beforeBlur > 0);
    assert.ok(beforeUp > 0);
    panel.dispose();
    mix.dispose();
    hdr.dispose();
    assert.equal(win.count("blur"), 0);
    assert.equal(win.count("pointerup"), 0);
    assert.equal(win.count("pointercancel"), 0);
  } finally {
    delete globalThis.window;
  }
});
