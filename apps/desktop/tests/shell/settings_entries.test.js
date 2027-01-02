// V4-21/任务1 · 设置入口接线回归：新增「个人资源」「存储」「导出」页与备份两类入口。
// 用轻量 DOM 桩验证搜索可达、页切换、入口回调、离页释放与迟到结果归原请求。

import test from "node:test";
import assert from "node:assert/strict";
import { createSettingsLoader } from "../../src/shell/settings_async.js";
import { createSettingsDialog } from "../../src/shell/settings_dialog.js";

// ---- 轻量 DOM 桩：只实现 settings_dialog 用到的面 ---------------------------------

function makeElement(doc, { id = "", tag = "div", cls = "", text = "" } = {}) {
  const listeners = [];
  const el = {
    id,
    tagName: tag.toUpperCase(),
    className: cls,
    hidden: false,
    textContent: text,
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
    getAttribute(name) {
      return el.attrs.get(name) ?? null;
    },
    addEventListener(type, fn, opts) {
      listeners.push({ type, fn, signal: opts?.signal ?? null });
    },
    dispatch(type, event) {
      for (const { type: t, fn, signal } of [...listeners]) {
        if (t !== type) continue;
        if (signal?.aborted) continue;
        fn(event ?? {});
      }
    },
    listenerCount() {
      return listeners.length;
    },
    querySelectorAll(selector) {
      return collectDescendants(el).filter((candidate) => matchesSelector(candidate, selector));
    },
  };
  return el;
}

function collectDescendants(root) {
  const out = [];
  const walk = (node) => {
    for (const child of node.children ?? []) {
      out.push(child);
      walk(child);
    }
  };
  walk(root);
  return out;
}

function matchesSelector(el, selector) {
  return selector.split(",").some((chain) => {
    const parts = chain.trim().split(/\s+/).filter(Boolean);
    if (!parts.length) return false;
    let node = el;
    for (let i = parts.length - 1; i >= 0; i -= 1) {
      if (!node || !matchesSimple(node, parts[i])) return false;
      node = node.parent;
    }
    return true;
  });
}

function matchesSimple(el, part) {
  if (part.startsWith(".")) {
    return el.className.split(/\s+/).includes(part.slice(1));
  }
  const attr = /^\[(.+?)(?:="(.+)"|='(.+)'|=(.+?))?\]$/.exec(part);
  if (attr) {
    const name = attr[1];
    const expected = attr[2] ?? attr[3] ?? attr[4];
    const datasetKey = name.startsWith("data-")
      ? name.slice(5).replace(/-([a-z])/g, (_, c) => c.toUpperCase())
      : null;
    const actual = el.attrs.get(name)
      ?? (datasetKey && datasetKey in el.dataset ? el.dataset[datasetKey] : undefined);
    if (expected === undefined) return actual !== undefined;
    return String(actual) === expected;
  }
  return el.tagName === part.toUpperCase();
}

function buildSettingsDom() {
  const registry = new Map();
  const all = [];
  const doc = {
    defaultView: { localStorage: (() => {
      const map = new Map();
      return {
        getItem: (k) => map.get(k) ?? null,
        setItem: (k, v) => map.set(k, String(v)),
      };
    })() },
    events: [],
    getElementById(id) {
      return registry.get(id) ?? null;
    },
    createElement(tag) {
      return makeElement(doc, { tag });
    },
    querySelectorAll(selector) {
      return all.filter((el) => matchesSelector(el, selector));
    },
    dispatchEvent(event) {
      doc.events.push(event?.type ?? "");
    },
  };
  const add = (opts) => {
    const el = makeElement(doc, opts);
    if (el.id) registry.set(el.id, el);
    all.push(el);
    return el;
  };

  // 顶层与状态行
  add({ id: "settings-title", text: "外观" });
  add({ id: "settings-note" });
  add({ id: "settings-search-empty", cls: "settings-help", hidden: true });
  add({ id: "settings-search", tag: "input", cls: "settings-search" });
  add({ id: "settings-back", cls: "settings-back" });

  // 导航：三个分组，偏好组含导出，功能与数据组含个人资源与存储
  const navPrefs = add({ cls: "settings-nav-group" });
  const navData = add({ cls: "settings-nav-group" });
  const navOther = add({ cls: "settings-nav-group" });
  const navItem = (group, page, text, current = false) => {
    const item = add({ tag: "button", cls: "settings-nav-item", text });
    item.parent = group;
    item.dataset.settingsPage = page;
    item.setAttribute("aria-current", String(current));
    group.children.push(item);
    return item;
  };
  navItem(navPrefs, "appearance", "外观", true);
  navItem(navPrefs, "culling", "选片");
  navItem(navPrefs, "shortcuts", "快捷键");
  navItem(navPrefs, "workspace", "工作区");
  navItem(navPrefs, "export", "导出");
  navItem(navData, "resources", "个人资源");
  navItem(navData, "storage", "存储");
  navItem(navData, "backup", "备份与恢复");
  navItem(navData, "models", "本机模型");
  navItem(navData, "generative", "生成式处理");
  navItem(navOther, "about", "关于 LumiCraft");

  // 面板（textContent 代表整页文字，供搜索命中断言）
  const panel = (page, text) => {
    const p = add({ cls: "settings-page-panel", text });
    p.dataset.settingsPanel = page;
    p.hidden = page !== "appearance";
    return p;
  };
  panel("appearance", "界面主题 菜单语言与快捷切换");
  panel("culling", "打标后自动前进 缩略图大小 常用打标键");
  panel("shortcuts", "常用键位 工具定位键");
  panel("workspace", "常用工具固定 显示直方图 恢复默认布局");
  panel("export", "单张导出 命名导出预设 批量出片 打开修图");
  panel("resources", "预设与 LUT 排版模板 标识与文字水印 打开风格 打开排版");
  panel("storage", "数据位置 备份占用 模型占用 打开备份与恢复");
  panel("backup", "日常副本 完整备份与迁移 启动检查 打开备份与恢复");
  panel("models", "本机模型 模型状态");
  panel("generative", "外部服务 OpenAI API 密钥 逐操作可用状态");
  panel("about", "应用 版本 引擎版本 界面主题 支持格式 数据位置");

  // 各页控件
  add({ id: "settings-theme-light", tag: "button" });
  add({ id: "settings-theme-dark", tag: "button" });
  add({ id: "settings-theme-system", tag: "button" });
  add({ id: "settings-auto-advance", tag: "input" });
  add({ id: "settings-thumb-size", tag: "input" });
  add({ id: "settings-thumb-size-value", tag: "output" });
  add({ id: "settings-histogram-visible", tag: "input" });
  add({ id: "settings-endpoints-visible", tag: "input" });
  add({ id: "settings-history-open", tag: "input" });
  add({ id: "settings-backup-auto", tag: "output", text: "—" });
  add({ id: "settings-boot-status", tag: "output", text: "—" });
  add({ id: "settings-models-status", tag: "output", text: "—" });
  add({ id: "settings-mark-keys", cls: "settings-row" });
  add({ id: "settings-mark-key-list", cls: "settings-key-list" });
  add({ id: "settings-shortcut-list", cls: "settings-key-list" });
  add({ id: "settings-favorite-list", cls: "settings-favorite-list" });
  add({ id: "settings-shortcut-help" });
  add({ id: "settings-shortcut-tool", tag: "select" });
  add({ id: "settings-shortcut-input", tag: "input" });
  add({ id: "settings-shortcut-apply", tag: "button" });
  add({ id: "settings-shortcut-clear", tag: "button" });
  add({ id: "settings-reset-layout", tag: "button" });
  add({ id: "settings-about-version", tag: "output", text: "—" });
  add({ id: "settings-about-engine-version", tag: "output", text: "—" });
  add({ id: "settings-about-data-dir", tag: "output", text: "—" });
  add({ id: "settings-storage-data-dir", tag: "output", text: "—" });
  // 新入口按钮
  add({ id: "settings-open-style", tag: "button" });
  add({ id: "settings-open-layout", tag: "button" });
  add({ id: "settings-open-editor", tag: "button" });

  return { doc, registry };
}

const themeStub = { mode: "light", resolved: "light", warning: "", setMode() {} };

/** 受控 invoke：每个调用挂起，测试按命令名取回并放行。 */
function controlledInvoke() {
  const pending = [];
  const invoke = (cmd) => new Promise((resolve) => pending.push({ cmd, resolve }));
  return {
    invoke,
    of(cmd, index = 0) {
      const found = pending.filter((entry) => entry.cmd === cmd);
      return found[index] ?? null;
    },
    size() {
      return pending.length;
    },
  };
}

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

// ---- loader 纯逻辑 -----------------------------------------------------------------

test("V4-21/1 请求代次：晚到的结果不再归属当前轮", async () => {
  const loader = createSettingsLoader();
  loader.begin();
  const first = loader.run(async () => "old");
  // 重开设置：新一轮开始，旧请求作废。
  loader.begin();
  const second = await loader.run(async () => "new");
  assert.deepEqual(second, { current: true, value: "new" });
  assert.deepEqual(await first, { current: false });
});

test("V4-21/1 请求代次：离页 invalidate 后在途失败不打扰新上下文", async () => {
  const loader = createSettingsLoader();
  loader.begin();
  const doomed = loader.run(async () => {
    throw new Error("late failure");
  });
  loader.invalidate();
  assert.deepEqual(await doomed, { current: false });
  // 当前代次的失败照常上抛。
  await assert.rejects(
    () => loader.run(async () => {
      throw new Error("now");
    }),
    /now/,
  );
});

test("V4-21/1 同轮并发加载互不挤占归属", async () => {
  const loader = createSettingsLoader();
  loader.begin();
  const preview = loader.run(async () => "preview");
  const usage = loader.run(async () => "usage");
  assert.deepEqual(await preview, { current: true, value: "preview" });
  assert.deepEqual(await usage, { current: true, value: "usage" });
});

// ---- 设置入口接线 -------------------------------------------------------------------

test("V4-21/1 新页可切换且标题跟随：个人资源、存储、导出", () => {
  const { doc } = buildSettingsDom();
  const calls = { style: 0, layout: 0, editor: 0 };
  const dialog = createSettingsDialog({
    document: doc,
    theme: themeStub,
    readPanelModel: () => null,
    readWorkspaceView: () => null,
    readCuration: () => null,
    onOpen: () => {},
    onOpenStyle: () => { calls.style += 1; },
    onOpenLayout: () => { calls.layout += 1; },
    onOpenEditor: () => { calls.editor += 1; },
  });

  const navOf = (page) => doc.querySelectorAll(".settings-nav-item").find((item) => item.dataset.settingsPage === page);
  const panelOf = (page) => doc.querySelectorAll("[data-settings-panel]").find((p) => p.dataset.settingsPanel === page);

  navOf("resources").dispatch("click");
  assert.equal(navOf("resources").getAttribute("aria-current"), "true");
  assert.equal(panelOf("resources").hidden, false);
  assert.equal(panelOf("appearance").hidden, true);
  assert.equal(doc.getElementById("settings-title").textContent, "个人资源");

  navOf("storage").dispatch("click");
  assert.equal(doc.getElementById("settings-title").textContent, "存储");
  navOf("export").dispatch("click");
  assert.equal(doc.getElementById("settings-title").textContent, "导出");

  doc.getElementById("settings-open-style").dispatch("click");
  doc.getElementById("settings-open-layout").dispatch("click");
  doc.getElementById("settings-open-editor").dispatch("click");
  assert.deepEqual(calls, { style: 1, layout: 1, editor: 1 });
  dialog.dispose?.();
});

test("V4-21/1 搜索可命中新页且分组随成员收起", () => {
  const { doc } = buildSettingsDom();
  const dialog = createSettingsDialog({
    document: doc,
    theme: themeStub,
    readPanelModel: () => null,
    readWorkspaceView: () => null,
    readCuration: () => null,
    onOpen: () => {},
  });
  const search = doc.getElementById("settings-search");
  const navOf = (page) => doc.querySelectorAll(".settings-nav-item").find((item) => item.dataset.settingsPage === page);
  const groups = doc.querySelectorAll(".settings-nav-group");

  search.value = "存储";
  search.dispatch("input");
  assert.equal(navOf("storage").hidden, false);
  assert.equal(navOf("appearance").hidden, true);
  // 功能与数据组仍有可见成员，偏好组全部隐藏。
  assert.equal(groups[1].hidden, false);
  assert.equal(groups[0].hidden, true);
  assert.equal(doc.getElementById("settings-title").textContent, "存储");

  search.value = "打开风格";
  search.dispatch("input");
  assert.equal(navOf("resources").hidden, false);

  search.value = "不存在的设置项";
  search.dispatch("input");
  assert.equal(doc.getElementById("settings-search-empty").hidden, false);
  dialog.dispose?.();
});

test("V4-21/1 切库重开后晚到的用量/预览结果归原请求，不覆盖新轮", async () => {
  const { doc } = buildSettingsDom();
  const backend = controlledInvoke();
  const dialog = createSettingsDialog({
    document: doc,
    theme: themeStub,
    readPanelModel: () => null,
    readWorkspaceView: () => null,
    readCuration: () => null,
    onOpen: () => {},
    invoke: backend.invoke,
  });

  // 第一轮挂起后重开设置（模拟另一次打开/上下文切换），再放行两轮结果。
  assert.ok(backend.of("prod_boot_hint", 0), "首轮应发出 boot_hint");
  dialog.sync();
  const first = backend.of("prod_boot_hint", 0);
  const second = backend.of("prod_boot_hint", 1);
  assert.ok(first && second, "重开应再发一轮 boot_hint");

  first.resolve({ version: "1.0", engineVersion: "0.5.0", dataDir: "/stale-archive" });
  await tick();
  // 过期结果不得应用：存储页数据位置保持占位。
  assert.equal(doc.getElementById("settings-storage-data-dir").textContent, "—");
  assert.equal(doc.getElementById("settings-about-data-dir").textContent, "—");
  assert.equal(doc.getElementById("settings-about-engine-version").textContent, "—");

  second.resolve({ version: "2.0", engineVersion: "0.5.0", dataDir: "/current-archive" });
  await tick();
  assert.equal(doc.getElementById("settings-storage-data-dir").textContent, "/current-archive");
  assert.equal(doc.getElementById("settings-about-data-dir").textContent, "/current-archive");
  assert.equal(doc.getElementById("settings-about-version").textContent, "2.0");
  assert.equal(doc.getElementById("settings-about-engine-version").textContent, "0.5.0");
  dialog.dispose?.();
});

test("V4-21/1 离页释放：监听随 dispose 失效，迟到结果不再应用", async () => {
  const { doc } = buildSettingsDom();
  const backend = controlledInvoke();
  const calls = { style: 0 };
  const dialog = createSettingsDialog({
    document: doc,
    theme: themeStub,
    readPanelModel: () => null,
    readWorkspaceView: () => null,
    readCuration: () => null,
    onOpen: () => {},
    invoke: backend.invoke,
    onOpenStyle: () => { calls.style += 1; },
  });

  const styleButton = doc.getElementById("settings-open-style");
  styleButton.dispatch("click");
  assert.equal(calls.style, 1);

  const hint = backend.of("prod_boot_hint", 0);
  dialog.dispose();
  styleButton.dispatch("click");
  assert.equal(calls.style, 1, "dispose 后入口监听应已释放");

  hint?.resolve({ version: "9.9", dataDir: "/after-dispose" });
  await tick();
  assert.equal(doc.getElementById("settings-storage-data-dir").textContent, "—");
  assert.equal(doc.getElementById("settings-about-data-dir").textContent, "—");
});

test("V4-24/1.1 openPage 把工具入口导向生成式处理页", () => {
  const { doc } = buildSettingsDom();
  const dialog = createSettingsDialog({
    document: doc,
    theme: themeStub,
    readPanelModel: () => null,
    readWorkspaceView: () => null,
    readCuration: () => null,
    onOpen: () => {},
  });
  const navOf = (page) => doc.querySelectorAll(".settings-nav-item").find((item) => item.dataset.settingsPage === page);
  const panelOf = (page) => doc.querySelectorAll("[data-settings-panel]").find((p) => p.dataset.settingsPanel === page);

  dialog.openPage("generative");
  assert.equal(navOf("generative").getAttribute("aria-current"), "true");
  assert.equal(panelOf("generative").hidden, false);
  assert.equal(panelOf("appearance").hidden, true);
  assert.equal(doc.getElementById("settings-title").textContent, "生成式处理");
  assert.ok(doc.events.includes("lumicraft:settings-generative"), "进入生成式页时通知按需读取状态");

  // 未知页面不改变当前页。
  dialog.openPage("not-a-page");
  assert.equal(panelOf("generative").hidden, false);
  assert.equal(navOf("generative").getAttribute("aria-current"), "true");
  dialog.dispose?.();
});
