// V4-21/任务12 · 持久偏好快照接线：轻量迁入、白名单应用、按组重置与导出默认值。

import test from "node:test";
import assert from "node:assert/strict";
import {
  applyPreferenceValues,
  createSettingsPreferences,
  migrateLegacy,
  normalizeExportDefaults,
  PORTABLE_KEYS,
} from "../../src/shell/settings_preferences.js";

function memoryStorage(initial = {}) {
  const map = new Map(Object.entries(initial));
  return {
    getItem: (key) => (map.has(key) ? map.get(key) : null),
    setItem: (key, value) => map.set(key, String(value)),
    removeItem: (key) => map.delete(key),
    snapshot: () => Object.fromEntries(map),
  };
}

function makeElement(doc, { tag = "div", text = "" } = {}) {
  const listeners = [];
  const el = {
    tagName: tag.toUpperCase(),
    className: "",
    hidden: false,
    disabled: false,
    type: "",
    value: "",
    checked: false,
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
    querySelectorAll() {
      return el.children.flatMap((child) => [
        ...(child.checked && child.dataset.prefGroup ? [child] : []),
        ...(child.querySelectorAll ? child.querySelectorAll() : []),
      ]);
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
    createElement: (tag) => makeElement(doc, { tag }),
    createTextNode: (text) => makeElement(doc, { text }),
    getElementById: (id) => registry.get(id) ?? null,
    querySelectorAll: () => [],
  };
  const add = (id, opts) => {
    const el = makeElement(doc, opts);
    registry.set(id, el);
    return el;
  };
  return { doc, add, registry };
}

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

test("纯逻辑：白名单迁入、显式空集合与导出默认值归一", () => {
  const storage = memoryStorage({
    "lumicraft.theme": "dark",
    "lumicraft.toolPrefs.v1": "",
    "lumicraft.exportDir": "/Volumes/private",
    "serviceEnabled": "true",
  });
  const migrated = migrateLegacy(storage, { format: 1, values: { "lumicraft.theme": "light" } });
  assert.equal(migrated["lumicraft.theme"], "light", "已有快照优先于旧键");
  assert.equal(migrated["lumicraft.toolPrefs.v1"], "", "显式空集合保留");
  assert.equal(migrated["lumicraft.exportDir"], undefined, "机器路径不迁入");
  assert.equal(PORTABLE_KEYS.length, 8);
  applyPreferenceValues(storage, migrated, ["lumicraft.culling.thumbSize"]);
  assert.equal(storage.getItem("lumicraft.theme"), "light");
  assert.equal(storage.getItem("lumicraft.toolPrefs.v1"), "");
  assert.equal(normalizeExportDefaults({ format: "jpeg", size: "fit2048" }).size, "fit2048");
  assert.equal(normalizeExportDefaults(null).format, "png");
});

test("首次读取迁入并提交到持久服务；按组恢复默认值移除消费者键", async () => {
  const dom = buildDom();
  dom.add("settings-prefs-groups");
  dom.add("settings-prefs-note");
  dom.add("settings-prefs-submit", { tag: "button" });
  dom.add("settings-prefs-reset", { tag: "button" });
  dom.add("settings-prefs-export-format", { tag: "select" });
  dom.add("settings-prefs-export-size", { tag: "select" });
  const storage = memoryStorage({ "lumicraft.theme": "dark" });
  const calls = [];
  let resolver = null;
  const invoke = (cmd, args) => {
    calls.push({ cmd, args });
    return new Promise((resolve) => {
      resolver = resolve;
    });
  };
  let applied = 0;
  const controller = createSettingsPreferences({
    document: dom.doc,
    invoke,
    storage,
    onApplied: () => {
      applied += 1;
    },
  });
  controller.refresh();
  assert.equal(calls[0].cmd, "prod_prefs_view");
  resolver({ snapshot: { format: 1, values: {} }, groups: ["appearance", "tools", "culling", "workspace", "export"], conflicts: [], candidates: [] });
  await tick();
  assert.equal(calls[1].cmd, "prod_prefs_commit", "首次读触发迁入提交");
  assert.equal(calls[1].args.values["lumicraft.theme"], "dark");
  resolver({ snapshot: { format: 1, values: calls[1].args.values }, groups: ["appearance"], conflicts: [], candidates: [] });
  await tick();
  assert.equal(storage.getItem("lumicraft.theme"), "dark");
  assert.equal(applied, 1);

  // 勾选外观组 → 恢复默认值移除消费者键。
  const groups = dom.registry.get("settings-prefs-groups");
  const checkbox = dom.doc.createElement("input");
  checkbox.dataset.prefGroup = "appearance";
  checkbox.checked = true;
  groups.append(checkbox);
  dom.registry.get("settings-prefs-reset").dispatch("click");
  assert.equal(calls[2].cmd, "prod_prefs_reset_groups");
  resolver({ snapshot: { format: 1, values: {} }, groups: ["appearance"], conflicts: [], candidates: [] });
  await tick();
  assert.equal(storage.getItem("lumicraft.theme"), null, "消费者回到内建默认值");
  assert.equal(applied, 2);
  controller.dispose();
});
