// V4-21/任务9 · 存储页接线回归：分类占用渲染（含离线）、限额应用、清理回执与换位置。

import test from "node:test";
import assert from "node:assert/strict";
import { createSettingsStorage, formatBytes } from "../../src/shell/settings_storage.js";

function makeElement(doc, { tag = "div", cls = "", text = "" } = {}) {
  const listeners = [];
  const el = {
    tagName: tag.toUpperCase(),
    className: cls,
    hidden: false,
    value: "",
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
  };
  const add = (id, opts = {}) => {
    const el = makeElement(doc, { ...opts, tag: opts.tag ?? "div" });
    registry.set(id, el);
    return el;
  };
  return { doc, add, registry };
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

const INVENTORY = {
  dataRoot: "/data",
  generatedAt: 100,
  categories: [
    { key: "archive", bytes: 1024 * 1024 * 3, entries: 12, available: true },
    { key: "materials", bytes: 512, entries: 2, available: true },
    { key: "models", bytes: 0, entries: 0, available: false },
  ],
  cache: {
    dir: "/data/thumb-cache",
    softLimitBytes: 512 * 1024 * 1024,
    entries: 4,
    bytes: 1024 * 512,
    available: true,
  },
};

async function setup() {
  const dom = buildDom();
  dom.add("settings-storage-categories");
  dom.add("settings-storage-status");
  dom.add("settings-storage-cache-view");
  dom.add("settings-storage-cache-desc");
  dom.add("settings-storage-limit", { tag: "input" });
  dom.add("settings-storage-data-dir");
  dom.add("settings-storage-limit-apply", { tag: "button" });
  dom.add("settings-storage-location", { tag: "button" });
  dom.add("settings-storage-clean", { tag: "button" });
  const backend = controlledInvoke();
  let picked = null;
  const controller = createSettingsStorage({
    document: dom.doc,
    invoke: backend.invoke,
    pickDirectory: () => Promise.resolve(picked),
  });
  backend.of("prod_storage_inventory").resolve(INVENTORY);
  await tick();
  await tick();
  return { dom, backend, controller, setPicked: (p) => { picked = p; } };
}

test("formatBytes 阶梯显示", () => {
  assert.equal(formatBytes(512), "512 B");
  assert.equal(formatBytes(1024 * 512), "512 KiB");
  assert.equal(formatBytes(1024 * 1024 * 3), "3.0 MiB");
  assert.equal(formatBytes(Number.NaN), "—");
});

test("清单渲染分类占用与缓存视图；离线类别如实标注", async () => {
  const { dom, controller } = await setup();
  const categories = dom.registry.get("settings-storage-categories");
  assert.match(categories.textContent, /档库与作品 · 3\.0 MiB/);
  assert.match(categories.textContent, /个人素材 · 512 B/);
  assert.match(categories.textContent, /本机模型 · 不可核实/);
  assert.match(dom.registry.get("settings-storage-cache-view").textContent, /\/data\/thumb-cache/);
  assert.equal(dom.registry.get("settings-storage-limit").value, "512", "限额回填当前值");
  controller.dispose();
});

test("限额应用换算 MiB→字节并回读实际状态", async () => {
  const { dom, backend, controller } = await setup();
  const limit = dom.registry.get("settings-storage-limit");
  limit.value = "64";
  dom.registry.get("settings-storage-limit-apply").dispatch("click");
  await tick();
  const call = backend.of("prod_storage_cache_set_limit");
  assert.ok(call, "限额请求已发出");
  assert.equal(call.args.softLimitBytes, 64 * 1024 * 1024);
  call.resolve({ ...INVENTORY.cache, softLimitBytes: 64 * 1024 * 1024 });
  await tick();
  // runOp 完成后 refresh 再拉一次清单：放行并核对回读状态。
  backend.of("prod_storage_inventory").resolve({
    ...INVENTORY,
    cache: { ...INVENTORY.cache, softLimitBytes: 64 * 1024 * 1024 },
  });
  await tick();
  await tick();
  assert.match(dom.registry.get("settings-storage-cache-view").textContent, /64\.0 MiB/);
  controller.dispose();
});

test("清理回执显示实际释放；换位置走目录选择", async () => {
  const { dom, backend, controller, setPicked } = await setup();
  dom.registry.get("settings-storage-clean").dispatch("click");
  await tick();
  const cleanCall = backend.of("prod_storage_cache_clean");
  assert.ok(cleanCall, "清理请求已发出");
  cleanCall.resolve({ freedBytes: 1024 * 1024 * 7, cache: INVENTORY.cache });
  await tick();
  assert.match(dom.registry.get("settings-storage-status").textContent, /释放 7\.0 MiB/);

  setPicked("/external/cache");
  dom.registry.get("settings-storage-location").dispatch("click");
  await tick();
  const switchCall = backend.of("prod_storage_cache_switch_location");
  assert.ok(switchCall, "换位置请求已发出");
  assert.equal(switchCall.args.path, "/external/cache");
  switchCall.resolve({ ...INVENTORY.cache, dir: "/external/cache" });
  await tick();
  backend.of("prod_storage_inventory").resolve({
    ...INVENTORY,
    cache: { ...INVENTORY.cache, dir: "/external/cache" },
  });
  await tick();
  await tick();
  assert.match(dom.registry.get("settings-storage-cache-view").textContent, /\/external\/cache/);
  controller.dispose();
});
