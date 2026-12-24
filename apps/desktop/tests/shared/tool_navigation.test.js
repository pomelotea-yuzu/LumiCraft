// V4-08/1.1：基础工具的项目标题显示类别与作用对象，专业面板保留自身标题。
import assert from "node:assert/strict";
import { test } from "node:test";
import { createToolNavigation } from "../../src/shared/tool_navigation.js";

function fakeDoc() {
  const elements = new Map();
  const make = (id, extra = {}) => {
    const el = {
      id,
      dataset: {},
      textContent: "",
      hidden: false,
      attributes: {},
      setAttribute(name, value) { this.attributes[name] = String(value); },
      addEventListener() {},
      ...extra,
    };
    elements.set(id, el);
    return el;
  };
  const buttons = [
    make("tool-view", { dataset: { label: "光色", toolTab: "view" } }),
    make("tool-crop", { dataset: { label: "构图", toolTab: "crop" } }),
    make("tool-local", { dataset: { label: "局部", toolTab: "gradient" } }),
    make("tool-style", { dataset: { label: "风格", toolAction: "style" } }),
  ];
  make("tool-tabs", { querySelectorAll: () => buttons });
  make("panel", { dataset: {} });
  make("panel-dock");
  make("panel-title");
  return {
    getElementById: (id) => elements.get(id) ?? null,
    querySelectorAll: () => [],
  };
}

test("光色与构图标题带作用对象，专业面板维持原标签", () => {
  const doc = fakeDoc();
  const navigation = createToolNavigation({
    document: doc,
    readLocalTool: () => "linear",
    confirmCrop: async () => true,
    expandPanel: () => {},
    setTool: async () => {},
    setLocalTool: async () => {},
    setPanelMode: () => {},
    fail: () => {},
  });
  navigation.show("view");
  assert.equal(doc.getElementById("panel-title").textContent, "光色 · 整张照片");
  assert.equal(doc.getElementById("panel-dock").hidden, false);
  assert.equal(doc.getElementById("tool-view").dataset.active, "1");

  navigation.show("crop");
  assert.equal(doc.getElementById("panel-title").textContent, "构图 · 当前版本");
  assert.equal(doc.getElementById("panel-dock").hidden, true);

  navigation.show("gradient");
  assert.equal(doc.getElementById("panel-title").textContent, "局部");
});

test("V4-08/5.2 等待守门期间的新选择替换旧目标，草稿决定只处理一次", async () => {
  const elements = new Map();
  const make = (id, extra = {}) => {
    const el = {
      id, dataset: {}, textContent: "", hidden: false, attributes: {}, children: [], scrollTop: 0,
      setAttribute(name, value) { this.attributes[name] = String(value); },
      addEventListener() {},
      querySelectorAll: () => [],
      ...extra,
    };
    elements.set(id, el);
    return el;
  };
  const buttons = [
    make("tool-view", { dataset: { label: "光色", toolTab: "view" } }),
    make("tool-repair", { dataset: { label: "修复", toolTab: "repair" } }),
  ];
  make("tool-tabs", { querySelectorAll: () => buttons });
  make("panel");
  make("panel-dock");
  make("panel-title");
  make("panel-home");
  make("panel-develop");
  make("develop-unavailable");
  make("raw-develop-box");
  make("panel-body");
  const doc = { getElementById: (id) => elements.get(id) ?? null, querySelectorAll: () => [] };
  let resolveGuard = null;
  let guardCalls = 0;
  const applied = [];
  const navigation = createToolNavigation({
    document: doc,
    readLocalTool: () => "linear",
    confirmCrop: () => {
      guardCalls += 1;
      return new Promise((resolve) => { resolveGuard = resolve; });
    },
    expandPanel: () => {},
    setTool: async (tool) => { applied.push(tool); },
    setLocalTool: async () => {},
    setPanelMode: () => {},
    fail: () => {},
  });
  const first = navigation.select("view");
  const second = navigation.select("repair");
  // 守门在等待：等它开始后再替换目标。
  await Promise.resolve();
  assert.equal(guardCalls, 1);
  resolveGuard(true);
  await Promise.all([first, second]);
  assert.deepEqual(applied, ["repair"], "等待期间的旧目标不执行，只执行最新选择");
  assert.equal(guardCalls, 1, "草稿决定只处理一次");
  assert.equal(elements.get("panel-title").textContent, "修复");
});

test("V4-08/5.2 守门拒绝或继续编辑时保留原工具并丢弃过期目标", async () => {
  const elements = new Map();
  const make = (id, extra = {}) => {
    const el = { id, dataset: {}, textContent: "", hidden: false, attributes: {}, scrollTop: 0,
      setAttribute() {}, addEventListener() {}, querySelectorAll: () => [], ...extra };
    elements.set(id, el);
    return el;
  };
  const buttons = [make("tool-view", { dataset: { label: "光色", toolTab: "view" } })];
  make("tool-tabs", { querySelectorAll: () => buttons });
  for (const id of ["panel", "panel-dock", "panel-title", "panel-home", "panel-develop", "develop-unavailable", "raw-develop-box", "panel-body"]) make(id);
  const doc = { getElementById: (id) => elements.get(id) ?? null, querySelectorAll: () => [] };
  const applied = [];
  const navigation = createToolNavigation({
    document: doc,
    readLocalTool: () => "linear",
    confirmCrop: async () => false,
    expandPanel: () => {},
    setTool: async (tool) => { applied.push(tool); },
    setLocalTool: async () => {},
    setPanelMode: () => {},
    fail: () => {},
  });
  const ok = await navigation.select("view");
  assert.equal(ok, false);
  assert.deepEqual(applied, []);
});
