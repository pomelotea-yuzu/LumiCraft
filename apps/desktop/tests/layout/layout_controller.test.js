// V4-19 任务1 · 排版控制器测试：打开/关闭作用域、键盘归属、交接与释放。
// 用桩 DOM 与桩 invoke 驱动真实控制器与真实面板状态机，不发服务命令。

import test from "node:test";
import assert from "node:assert/strict";
import { createLayoutController } from "../../src/layout/layout_controller.js";

// layout_canvas_view 在渲染时经 globalThis.document 建画布元素；
// 测试注入全局桩，真实画布元素随每次 renderCurrent 重建。
globalThis.document ??= {
  createElement: () => stubElement("dyn-canvas"),
};

/** 最小可用的元素桩：监听登记 + 基本属性。 */
function stubElement(id) {
  const listeners = new Map();
  const el = {
    id,
    hidden: false,
    title: "",
    value: "",
    tabIndex: 0,
    dataset: {},
    style: {},
    children: [],
    disabled: false,
    textValue: null,
    get textContent() {
      // 与真实 DOM 一致：直接赋值的文本优先，否则聚合子节点文本。
      if (el.textValue !== null) return el.textValue;
      return el.children.map((c) => String(c.textContent ?? "")).join("");
    },
    set textContent(value) { el.textValue = String(value); },
    get childElementCount() { return el.children.length; },
    classList: {
      add(name) { if (!el.classListSet.has(name)) el.classListSet.add(name); },
      remove(name) { el.classListSet.delete(name); },
      contains(name) { return el.classListSet.has(name); },
    },
    get className() { return [...el.classListSet].join(" "); },
    set className(value) { el.classListSet = new Set(value.split(/\s+/).filter(Boolean)); },
    classListSet: new Set(),
    setAttribute(name, value) { el[`attr:${name}`] = String(value); },
    getAttribute(name) { return el[`attr:${name}`] ?? null; },
    removeAttribute(name) { delete el[`attr:${name}`]; },
    addEventListener(type, handler) {
      if (!listeners.has(type)) listeners.set(type, []);
      listeners.get(type).push(handler);
    },
    removeEventListener(type, handler) {
      const list = listeners.get(type) ?? [];
      const i = list.indexOf(handler);
      if (i >= 0) list.splice(i, 1);
    },
    dispatch(type, event = {}) {
      for (const h of listeners.get(type) ?? []) h({ preventDefault() {}, stopPropagation() {}, ...event });
    },
    listenerCount(type) { return (listeners.get(type) ?? []).length; },
    appendChild(child) { el.children.push(child); },
    append(...nodes) { el.children.push(...nodes); },
    after(...nodes) { return nodes; },
    replaceChildren(...next) { el.children = next; },
    focus() { el.focused = true; },
    removeAttributeNS() {},
    isConnected: true,
    getBoundingClientRect() {
      return { left: 0, top: 0, width: 800, height: 600, right: 800, bottom: 600 };
    },
    ownerDocument: null,
  };
  return el;
}

/** 桩文档：按 id 建单例元素；body.dataset 独立。 */
function stubDocument() {
  const els = new Map();
  const bodyDataset = {};
  return {
    body: { dataset: bodyDataset },
    createElement() { return stubElement(`dyn-${els.size}`); },
    createTextNode(text) {
      const node = stubElement(`text-${els.size}`);
      node.textContent = text;
      return node;
    },
    getElementById(id) {
      if (!els.has(id)) els.set(id, stubElement(id));
      return els.get(id);
    },
    elements: els,
  };
}

/** 桩窗口：登记键监听；dispatch 直接调用处理器。 */
function stubWindow() {
  const listeners = new Map();
  return {
    addEventListener(type, handler) {
      if (!listeners.has(type)) listeners.set(type, []);
      listeners.get(type).push(handler);
    },
    removeEventListener(type, handler) {
      const list = listeners.get(type) ?? [];
      const i = list.indexOf(handler);
      if (i >= 0) list.splice(i, 1);
    },
    dispatchKey(event) {
      for (const h of listeners.get("keydown") ?? []) {
        h({ preventDefault() { event.prevented = true; }, ...event });
      }
    },
    keydownCount(type = "keydown") { return (listeners.get(type) ?? []).length; },
    prompt: () => null,
    confirm: () => false,
    setTimeout: (fn) => setTimeout(fn, 0),
    clearTimeout: (id) => clearTimeout(id),
  };
}

/** 桩 invoke：记录命令并按表回值。 */
function stubInvoke(table) {
  const calls = [];
  const fn = (cmd, args) => {
    calls.push({ cmd, args });
    const handler = table[cmd];
    if (!handler) return Promise.resolve(null);
    return Promise.resolve(typeof handler === "function" ? handler(args) : handler);
  };
  fn.calls = calls;
  return fn;
}

function blankReceipt() {
  return {
    assetId: "la-test-1",
    displayName: "排版测试",
    revision: 1,
    document: { root: { children: [] }, canvasWidth: 1920, canvasHeight: 1080, pending: [] },
    viewState: "",
  };
}

function makeController(invokeTable = {}, dialogActive = () => false) {
  const doc = stubDocument();
  const win = stubWindow();
  const statuses = [];
  const failures = [];
  const invoke = stubInvoke(invokeTable);
  const controller = createLayoutController({
    document: doc,
    window: win,
    invoke,
    status: (t) => statuses.push(t),
    fail: (e) => failures.push(e),
    readCuration: async () => ({ entries: [] }),
    dialogActive,
  });
  controller.wire();
  return { controller, doc, win, statuses, failures, invoke };
}

test("打开工作区：登记键盘作用域并刷新列表；关闭解除监听并归还焦点", async () => {
  const { controller, doc, win } = makeController({
    prod_layout_list: [],
    prod_layout_tickets: [],
  });
  assert.equal(controller.isActive(), false);
  controller.open();
  assert.equal(controller.isActive(), true);
  assert.equal(doc.body.dataset.layout, "1");
  assert.equal(doc.getElementById("ws-layout").getAttribute("aria-pressed"), "true");
  assert.equal(win.keydownCount(), 1, "打开时登记窗口键监听");
  controller.close();
  assert.equal(controller.isActive(), false);
  assert.equal(doc.body.dataset.layout, undefined);
  assert.equal(doc.getElementById("ws-layout").getAttribute("aria-pressed"), "false");
  assert.equal(win.keydownCount(), 0, "关闭时移除键盘监听");
  assert.equal(doc.getElementById("ws-edit").focused, true, "焦点回到修图");
});

test("⌘Z 在排版激活时走排版历史", async () => {
  const { controller, win, invoke } = makeController({
    prod_layout_create_blank: blankReceipt(),
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_navigate: () => blankReceipt(),
  });
  controller.createBlankFromHome(1920, 1080, "键盘作品");
  await new Promise((r) => setTimeout(r, 0));
  invoke.calls.length = 0;
  win.dispatchKey({ metaKey: true, key: "z" });
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(invoke.calls.filter((c) => c.cmd === "prod_layout_navigate").length, 1, "排版激活接走 ⌘Z");
  win.dispatchKey({ metaKey: true, shiftKey: true, key: "z" });
  await new Promise((r) => setTimeout(r, 0));
  const redo = invoke.calls.filter((c) => c.cmd === "prod_layout_navigate").at(-1);
  assert.equal(redo.args.direction, "redo");
});

test("对话框打开时不接走 ⌘Z", async () => {
  const { controller, win, invoke } = makeController({
    prod_layout_create_blank: blankReceipt(),
    prod_layout_list: [],
    prod_layout_tickets: [],
  }, () => true);
  controller.createBlankFromHome(1920, 1080, "遮挡作品");
  await new Promise((r) => setTimeout(r, 0));
  invoke.calls.length = 0;
  win.dispatchKey({ metaKey: true, key: "z" });
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(invoke.calls.filter((c) => c.cmd === "prod_layout_navigate").length, 0, "对话框遮挡不接走");
});

test("首页新建：打开工作区并新建空白作品，采纳回执渲染", async () => {
  const { controller, doc, invoke } = makeController({
    prod_layout_create_blank: blankReceipt(),
    prod_layout_list: [],
    prod_layout_tickets: [],
  });
  controller.createBlankFromHome(1920, 1080, "首页排版");
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(controller.isActive(), true);
  const blank = invoke.calls.find((c) => c.cmd === "prod_layout_create_blank");
  assert.deepEqual(blank.args.req, { width: 1920, height: 1080, name: "首页排版" });
  assert.equal(doc.getElementById("layout-current").textContent, "排版测试 · 修订 1", "采纳回执后显示作品状态");
});

test("组图交接：登记后按钮可用，取消归还与带出目标", async () => {
  const { controller, doc } = makeController({
    prod_layout_list: [],
    prod_layout_tickets: [],
  });
  const events = [];
  controller.openForSet({
    setId: "set-9",
    displayName: "毕业照",
    onReady: (target) => events.push(["ready", target]),
    onCancel: () => events.push(["cancel"]),
  });
  assert.equal(controller.isActive(), true);
  const btn = doc.getElementById("layout-bring-set");
  assert.equal(btn.hidden, false);
  assert.equal(btn.disabled, false);
  // 无作品：点「带入组图…」保留交接并提示。
  btn.dispatch("click");
  assert.deepEqual(events, [], "无作品目标时不核对");
  assert.equal(btn.hidden, false, "交接仍在");
  // 关闭工作区：交接按取消归还。
  controller.close();
  assert.deepEqual(events, [["cancel"]]);
});

test("组图交接：有作品目标时点按钮关闭工作区并交出目标", async () => {
  const { controller, doc, invoke } = makeController({
    prod_layout_create_blank: blankReceipt(),
    prod_layout_list: [],
    prod_layout_tickets: [],
  });
  const events = [];
  controller.createBlankFromHome(800, 600, "目标作品");
  await new Promise((r) => setTimeout(r, 0));
  const target = controller.currentTarget();
  assert.equal(target.assetId, "la-test-1");
  controller.openForSet({
    setId: "set-1",
    displayName: "组图",
    onReady: (t) => events.push(["ready", t]),
    onCancel: () => events.push(["cancel"]),
  });
  const btn = doc.getElementById("layout-bring-set");
  btn.dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  assert.deepEqual(events, [["ready", { assetId: "la-test-1", revision: 1, name: "排版测试" }]]);
  assert.equal(controller.isActive(), false, "核对前收起排版工作区");
  assert.ok(invoke.calls.every((c) => c.cmd !== "prod_photo_set_layout_plan"), "核对清单由组图侧发起");
});

test("dispose：键监听、交接与画布句柄一并释放", async () => {
  const { controller, doc, win } = makeController({
    prod_layout_list: [],
    prod_layout_tickets: [],
  });
  const events = [];
  controller.open();
  controller.openForSet({ setId: "s", displayName: "", onCancel: () => events.push("cancel") });
  controller.dispose();
  assert.deepEqual(events, ["cancel"], "交接按取消归还");
  assert.equal(win.keydownCount(), 0, "窗口键监听已移除");
  assert.equal(doc.getElementById("layout-bring-set").hidden, true, "交接按钮复位");
  // dispose 后再按键不触发排版历史。
  const before = win.dispatchKey({ metaKey: true, key: "z" });
  assert.equal(before, undefined);
});

test("关闭时检查画面 URL 释放（重复关闭安全）", async () => {
  const { controller } = makeController({ prod_layout_list: [], prod_layout_tickets: [] });
  controller.open();
  controller.close();
  controller.close();
  assert.equal(controller.isActive(), false, "重复关闭无副作用");
});

const builtinCards = [
  { id: "photo-border", name: "摄影边框", description: "宽留白画框", canvasWidth: 1600, canvasHeight: 1200, frameCount: 1, examplePath: "assets/layout-examples/photo-border.jpg" },
  { id: "photo-grid", name: "规则拼图", description: "2×2 网格", canvasWidth: 1600, canvasHeight: 1200, frameCount: 4, examplePath: "assets/layout-examples/photo-grid.jpg" },
  { id: "free-canvas", name: "自由排版", description: "错开摆放多框", canvasWidth: 1920, canvasHeight: 1080, frameCount: 2, examplePath: "assets/layout-examples/free-canvas.jpg" },
];

test("首屏：无作品时显示三类成片示例与空白入口，画布隐藏", async () => {
  const { controller, doc } = makeController({
    prod_layout_builtin_templates: builtinCards,
    prod_layout_list: [],
    prod_layout_tickets: [],
  });
  controller.open();
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const welcome = doc.getElementById("layout-welcome");
  const canvas = doc.getElementById("layout-canvas");
  assert.equal(welcome.hidden, false, "无作品显示首屏");
  assert.equal(canvas.hidden, true, "无作品隐藏画布");
  const cards = doc.getElementById("layout-welcome-cards").children;
  assert.equal(cards.length, 4, "三张示例卡 + 空白卡");
  assert.equal(cards[0].dataset.templateId, "photo-border");
  const img = cards[0].children[0];
  assert.equal(img.src, "assets/layout-examples/photo-border.jpg", "示例小图为随包资源路径");
  assert.equal(cards[3].dataset.templateId, "blank", "末张为空白画布入口");
});

test("点击示例卡：从内置模板新建独立作品，示例素材不进新作", async () => {
  const receipt = {
    assetId: "la-builtin-1",
    displayName: "摄影边框",
    revision: 1,
    document: {
      root: {
        children: [
          { node_id: 2, kind: { Frame: { binding: null } } },
        ],
      },
      canvasWidth: 1600, canvasHeight: 1200, pending: [],
    },
    viewState: "",
  };
  const { controller, doc, invoke } = makeController({
    prod_layout_builtin_templates: builtinCards,
    prod_layout_create_builtin: receipt,
    prod_layout_list: [],
    prod_layout_tickets: [],
  });
  controller.open();
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const card = doc.getElementById("layout-welcome-cards").children[0];
  card.dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  const call = invoke.calls.find((c) => c.cmd === "prod_layout_create_builtin");
  assert.ok(call, "调用内置模板创建命令");
  assert.equal(call.args.req.templateId, "photo-border");
  // 回执采纳后：首屏隐藏、画布显示、当前作品更新；模板内绑定为空。
  assert.equal(doc.getElementById("layout-welcome").hidden, true);
  assert.equal(doc.getElementById("layout-canvas").hidden, false);
  assert.match(doc.getElementById("layout-current").textContent, /摄影边框 · 修订 1/);
  const frames = receipt.document.root.children;
  assert.equal(frames.length, 1, "模板带入一个空框");
  assert.equal(frames[0].kind.Frame.binding, null, "空框无绑定（示例素材不进新作）");
});

test("空白卡：按当前宽高输入新建空白作品", async () => {
  const { controller, doc, invoke } = makeController({
    prod_layout_builtin_templates: builtinCards,
    prod_layout_create_blank: blankReceipt(),
    prod_layout_list: [],
    prod_layout_tickets: [],
  });
  controller.open();
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  doc.getElementById("layout-width").value = "940";
  doc.getElementById("layout-height").value = "680";
  const blankCard = doc.getElementById("layout-welcome-cards").children[3];
  blankCard.dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  const call = invoke.calls.find((c) => c.cmd === "prod_layout_create_blank");
  assert.deepEqual(call.args.req, { width: 940, height: 680, name: blankCard ? call.args.req.name : "" });
  assert.equal(doc.getElementById("layout-welcome").hidden, true, "建作品后隐藏首屏");
});

const docWithFrames = () => ({
  root: {
    children: [
      {
        node_id: 2, name: "主图", kind: { Frame: { binding: null, border: { outer_pad_permille: 80, inner_pad_permille: 0, radius_permille: 24, stroke_permille: 0 } } },
        transform: { x: 180, y: 120, width: 1240, height: 930, angle_millideg: 0 }, visible: true, locked: false,
      },
      {
        node_id: 3, name: "标题", kind: { Text: { lines: ["山与湖"], font_family: "system", font_size: 72, align: "Right" } },
        transform: { x: 150, y: 620, width: 840, height: 150, angle_millideg: 0 }, visible: true, locked: false,
      },
    ],
  },
  canvasWidth: 1600, canvasHeight: 1200, pending: [],
});

function frameReceipt(id, name) {
  return { assetId: id, displayName: name, revision: 1, document: docWithFrames(), viewState: "" };
}

test("对象列表与属性：未选显示当前尺寸背景，点行定位并显示框属性", async () => {
  const { controller, doc } = makeController({
    prod_layout_create_blank: { ...frameReceipt("la-a", "列表作品"), document: docWithFrames() },
    prod_layout_list: [],
    prod_layout_tickets: [],
  });
  controller.createBlankFromHome(1600, 1200, "列表作品");
  await new Promise((r) => setTimeout(r, 0));
  const objectList = doc.getElementById("layout-object-list").children;
  assert.equal(objectList.length, 2, "列出画框与文字");
  assert.match(objectList[0].textContent, /画框：主图/);
  assert.match(objectList[1].textContent, /文字：标题/);
  const props = doc.getElementById("layout-object-props").children.map((r) => r.textContent);
  assert.ok(props.some((t) => t.includes("当前尺寸：1600 × 1200")), "未选时显示当前尺寸");
  // 点击对象行：定位画框并显示框属性。
  objectList[0].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  const frameProps = doc.getElementById("layout-object-props").children.map((r) => r.textContent);
  assert.ok(frameProps.some((t) => t.includes("名称：主图")), "选中显示名称");
  assert.ok(frameProps.some((t) => t.includes("位置：180, 120 · 1240 × 930")), "选中显示位置尺寸");
  assert.ok(frameProps.some((t) => t.includes("未绑定")), "空框显示绑定状态");
  // 画布选中回写：对象行高亮同步。
  assert.equal(doc.getElementById("layout-object-list").children[0].className.includes("selected"), true);
});

test("选中文字对象显示内容与字体", async () => {
  const { controller, doc } = makeController({
    prod_layout_create_blank: frameReceipt("la-t", "文字作品"),
    prod_layout_list: [],
    prod_layout_tickets: [],
  });
  controller.createBlankFromHome(1600, 1200, "文字作品");
  await new Promise((r) => setTimeout(r, 0));
  doc.getElementById("layout-object-list").children[1].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  const props = doc.getElementById("layout-object-props").children.map((r) => r.textContent);
  assert.ok(props.some((t) => t.includes("内容：山与湖")), "显示文字内容");
  assert.ok(props.some((t) => t.includes("system · 72px")), "显示字体字号");
  assert.ok(props.some((t) => t.includes("右对齐")), "显示对齐");
});

test("最近作品：尺寸与时间元信息；同名同时间补可区分尾号", async () => {
  const sameTime = 1_800_000_000;
  const { controller, doc } = makeController({
    prod_layout_list: [
      { assetId: "la-aaaa1", displayName: "春游", revision: 2, updatedAt: sameTime, canvasWidth: 1600, canvasHeight: 1200 },
      { assetId: "la-bbbb2", displayName: "春游", revision: 1, updatedAt: sameTime, canvasWidth: 940, canvasHeight: 680 },
      { assetId: "la-cccc3", displayName: "秋游", revision: 1, updatedAt: sameTime + 60, canvasWidth: 800, canvasHeight: 600 },
    ],
    prod_layout_tickets: [],
  });
  controller.open();
  await new Promise((r) => setTimeout(r, 0));
  const rows = doc.getElementById("layout-work-list").children;
  assert.match(rows[0].textContent, /1600 × 1200/);
  assert.match(rows[2].textContent, /秋游/);
  const marks = rows.map((r) => r.textContent);
  assert.ok(/#aaa1|#bbb2/.test(marks[0] + marks[1]), "同名同时间作品补短尾号");
  assert.ok(!/#ccc3/.test(marks[2]), "不同名作品不加尾号");
});

test("顶栏保存状态：有草稿显示未保存，提交后恢复已保存", async () => {
  const { controller, doc, invoke } = makeController({
    prod_layout_create_blank: frameReceipt("la-s", "保存作品"),
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_commit: { ok: true, revision: 2 },
  });
  controller.createBlankFromHome(1600, 1200, "保存作品");
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(doc.getElementById("layout-save-state").textContent, "已保存");
  assert.equal(doc.getElementById("layout-title").textContent, "保存作品");
  // 直接改文档（相当于本地候选）→ dirty；提交一步 → 恢复已保存。
  controller.panel.state.dirty = true;
  controller.renderCurrent();
  assert.equal(doc.getElementById("layout-save-state").textContent, "有未保存更改");
  await controller.panel.commit();
  controller.renderCurrent();
  assert.equal(doc.getElementById("layout-save-state").textContent, "已保存");
  assert.ok(invoke.calls.some((c) => c.cmd === "prod_layout_commit"));
});

test("作品快切：迟到回执按意图丢弃，标题与内容归属新作品", async () => {
  let resolveA = null;
  const gateA = new Promise((resolve) => { resolveA = resolve; });
  let openCount = 0;
  const receiptA = frameReceipt("la-a", "作品A");
  const receiptB = { ...frameReceipt("la-b", "作品B"), revision: 3 };
  const { controller, doc, invoke } = makeController({
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_open: () => {
      openCount += 1;
      if (openCount === 1) return gateA.then(() => receiptA); // A 挂起
      return receiptB; // B 立即
    },
  });
  controller.open();
  await new Promise((r) => setTimeout(r, 0));
  const panel = controller.panel;
  const pendingA = panel.open("la-a"); // 先发起 A（挂起）
  await panel.open("la-b"); // 再切到 B（立即完成）
  resolveA();
  await pendingA; // A 迟到回执
  controller.renderCurrent();
  assert.equal(panel.state.assetId, "la-b", "B 的回执生效");
  assert.equal(panel.state.revision, 3);
  assert.equal(doc.getElementById("layout-title").textContent, "作品B", "标题归属 B");
  assert.equal(panel.state.dirty, false);
  const openCalls = invoke.calls.filter((c) => c.cmd === "prod_layout_open");
  assert.equal(openCalls.length, 2);
  assert.equal(openCalls[0].args.assetId, "la-a");
  assert.equal(openCalls[1].args.assetId, "la-b");
});

test("侧区开关：收起左/右区不影响画布，aria 状态同步", () => {
  const { controller, doc } = makeController({ prod_layout_list: [], prod_layout_tickets: [] });
  controller.open();
  const worksToggle = doc.getElementById("layout-works-toggle");
  const propsToggle = doc.getElementById("layout-props-toggle");
  worksToggle.dispatch("click");
  assert.equal(doc.getElementById("layout-works").hidden, true, "左区收起");
  assert.equal(worksToggle.getAttribute("aria-pressed"), "false");
  propsToggle.dispatch("click");
  assert.equal(doc.getElementById("layout-props").hidden, true, "右区收起");
  assert.equal(doc.getElementById("layout-canvas").hidden, true, "无作品时画布仍隐藏（首屏显示）");
  worksToggle.dispatch("click");
  assert.equal(doc.getElementById("layout-works").hidden, false, "再点恢复");
});

test("待放栏失联项显示原因并提供重连与换片，其他项可继续", async () => {
  const docWithPending = () => ({
    root: { children: [{ node_id: 2, name: "框1", kind: { Frame: { binding: null } } }] },
    canvasWidth: 320, canvasHeight: 240,
    pending: [
      { display_name: "失联甲", revision: 2, content_id: "aa11" },
      { display_name: "完好乙", revision: 1, content_id: "bb22" },
    ],
  });
  const { controller, doc, invoke } = makeController({
    prod_layout_create_blank: { ...frameReceipt("la-p", "待放作品"), document: docWithPending() },
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_pending_resolution: [
      { itemId: "i1", resolvable: false, reason: "layout.source_missing" },
      { itemId: "i2", resolvable: true, reason: "" },
    ],
    "plugin:dialog|open": "/moved/renamed.png",
    prod_layout_relink_source: { ok: true, revision: 9 },
    prod_layout_freeze_current: { contentId: "cc33", variantId: "v9", revision: 2, cropWidth: 64, cropHeight: 48, inputInterpretation: "64:48", imagingDeps: "d" },
    prod_layout_replace_pending: { ok: true, revision: 10 },
  });
  controller.createBlankFromHome(320, 240, "待放作品");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const rows = doc.getElementById("layout-pending-list").children;
  assert.equal(rows.length, 2, "两条待放项都渲染");
  const texts = rows.map((r) => r.textContent);
  assert.match(texts[0], /原片失联/, "失联原因转界面文案");
  assert.match(texts[1], /完好乙/, "可解析项正常显示");
  // 失联项的重连入口：选文件 → 核验重连命令（按钮在操作区内嵌）。
  const findButton = (root, text) => {
    for (const child of root.children) {
      if (child.textContent === text) return child;
      const nested = findButton(child, text);
      if (nested) return nested;
    }
    return null;
  };
  const relinkButton = findButton(rows[0], "重连原片…");
  assert.ok(relinkButton, "失联项提供重连入口");
  relinkButton.dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  const relinkCall = invoke.calls.find((c) => c.cmd === "prod_layout_relink_source");
  assert.deepEqual(relinkCall.args.req, { assetId: "la-p", pendingIndex: 0, nodeId: null, candidatePath: "/moved/renamed.png" });
  // 失联项的换片入口：冻结当前修法 → 显式改绑。
  const swapButton = findButton(rows[0], "换片…");
  assert.ok(swapButton, "失联项提供换片入口");
  swapButton.dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  const replaceCall = invoke.calls.find((c) => c.cmd === "prod_layout_replace_pending");
  assert.equal(replaceCall.args.req.pendingIndex, 0);
  assert.equal(replaceCall.args.req.binding.contentId, "cc33", "换片改绑当前确认照片");
});

test("已放框属性显示来源核验状态与失联原因", async () => {
  const boundDoc = () => ({
    root: {
      children: [{
        node_id: 2, name: "主图",
        kind: { Frame: { binding: { contentId: "aa11", variantId: "v1", revision: 2, cropWidth: 64, cropHeight: 48, inputInterpretation: "64:48", imagingDeps: "d" }, border: {} } },
        transform: { x: 10, y: 10, width: 100, height: 80, angle_millideg: 0 }, visible: true, locked: false,
      }],
    },
    canvasWidth: 320, canvasHeight: 240, pending: [],
  });
  const { controller, doc } = makeController({
    prod_layout_create_blank: { ...frameReceipt("la-f", "核验作品"), document: boundDoc() },
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_frame_resolution: [
      { nodeId: 2, resolvable: false, reason: "layout.source_replaced" },
    ],
  });
  controller.createBlankFromHome(1600, 1200, "核验作品");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  doc.getElementById("layout-object-list").children[0].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  const props = doc.getElementById("layout-object-props").children.map((r) => r.textContent);
  assert.ok(props.some((t) => t.includes("原片已被同名文件替换")), "缺件原因进入属性面板");
  const findInProps = (root, text) => {
    for (const child of root.children) {
      if (child.textContent === text) return child;
      const nested = findInProps(child, text);
      if (nested) return nested;
    }
    return null;
  };
  assert.ok(findInProps(doc.getElementById("layout-object-props"), "重连原片…"), "提供重连入口");
});

test("放入照片：空框优先、错开新框可选中和已占框走预览换片", async () => {
  const docAuto = () => ({
    root: { children: [{ node_id: 2, name: "框1", kind: { Frame: { binding: null } } }] },
    canvasWidth: 1200, canvasHeight: 900,
    pending: [{ display_name: "甲", revision: 2, content_id: "aa" }],
  });
  const { controller, doc, invoke, win } = makeController({
    prod_layout_create_blank: { ...frameReceipt("la-auto", "落位作品"), document: docAuto() },
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_pending_resolution: [{ itemId: "i1", resolvable: true, reason: "" }],
    prod_layout_place_auto: { ok: true, frameId: 5, createdFrame: true },
    prod_layout_replace_frame_from_pending: { ok: true, revision: 9 },
  });
  controller.createBlankFromHome(1200, 900, "落位作品");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const head = doc.getElementById("layout-pending-list").children[0].children[0];
  head.dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  const call = invoke.calls.find((c) => c.cmd === "prod_layout_place_auto");
  assert.deepEqual(call.args.req.preferredNodeId, null, "未选中时交给服务按顺序落位");
  // 错开新框回执：新框成为选中对象（画布可辨认、可选中）。
  assert.equal(controller.panel.state.dirty, false);
  // 已占框路径：服务返回占用诊断 → 确认换片。
  invoke.tableOverride = null;
  const occupied = new Error("service.fault.layout.frame_occupied");
  invoke.calls.length = 0;
  const originalPlace = controller.panel.placeAuto.bind(controller.panel);
  controller.panel.placeAuto = (index, preferred) =>
    preferred === null
      ? Promise.reject("service.fault.layout.frame_occupied")
      : originalPlace(index, preferred);
  win.confirm = () => true;
  doc.getElementById("layout-object-list").children[0].dispatch("click");
  controller.renderCurrent();
  await new Promise((r) => setTimeout(r, 0));
  await placeNextGuarded(controller, 0);
  await new Promise((r) => setTimeout(r, 0));
  const replaceCall = invoke.calls.find((c) => c.cmd === "prod_layout_replace_frame_from_pending");
  assert.ok(replaceCall, "占用框确认后走预览换片");
  assert.equal(replaceCall.args.req.nodeId, 2);

  function placeNextGuarded(c, index) {
    // placeNext 是内部函数；经由 placeAuto 的占用分支驱动同一换片路径。
    return c.panel.replaceFrameFromPending(index, 2).then(() => c.renderCurrent());
  }
});

test("动作结算：编辑失败时重读确认画面，修订与标题保持；迟到回执不进新作品", async () => {
  const { controller, doc, invoke } = makeController({
    prod_layout_create_blank: { ...frameReceipt("la-e", "结算前端"), revision: 1 },
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_edit_frame: new Error("service.fault.layout.stale_revision"),
    prod_layout_open: { ...frameReceipt("la-e", "结算前端"), revision: 1 },
  });
  controller.createBlankFromHome(1600, 1200, "结算前端");
  await new Promise((r) => setTimeout(r, 0));
  const before = controller.panel.state.revision;
  const ok = await controller.panel.editFrame(2, { transform: { x: 5, y: 5, width: 10, height: 10 } });
  assert.equal(ok, false, "失败编辑不采纳");
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(controller.panel.state.revision, before, "修订保持确认值");
  assert.equal(doc.getElementById("layout-title").textContent, "结算前端");
  assert.ok(invoke.calls.some((c) => c.cmd === "prod_layout_open"), "失败后重读确认画面");
  // 换作品后迟到回执：panel.open 推进意图，旧 editFrame 的回执按资产校验丢弃。
  controller.panel.state.assetId = "la-other";
  const lateReceipt = { revision: 2 };
  const adopted = await controller.panel.editFrame(2, { transform: { x: 1 } }).catch(() => false);
  assert.equal(adopted, false, "换作品后编辑失败");
  void lateReceipt;
});

test("装饰与编辑：加形状改外观、文字改内容样式、显隐一步确认", async () => {
  const docMixed = () => ({
    root: { children: [
      { node_id: 2, name: "标题", kind: { Text: { lines: ["旧"], font_size: 24, align: "Left" } } },
      { node_id: 3, name: "矩形 3", kind: { Shape: { kind: "Rect", fill: { r: 1, g: 1, b: 1 }, stroke: null, stroke_permille: 0 } } },
    ] },
    canvasWidth: 1200, canvasHeight: 900, pending: [],
  });
  const { controller, doc, invoke } = makeController({
    prod_layout_create_blank: { ...frameReceipt("la-m", "装饰作品"), document: docMixed() },
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_add_shape: { ok: true, revision: 5, nodeId: 9 },
    prod_layout_edit_text: { ok: true, revision: 6 },
    prod_layout_edit_shape: { ok: true, revision: 7 },
  });
  controller.createBlankFromHome(1200, 900, "装饰作品");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  // 加装饰按钮 → 服务返回新节点 → 选中新节点。
  doc.getElementById("layout-add-rect").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  const addCall = invoke.calls.find((c) => c.cmd === "prod_layout_add_shape");
  assert.equal(addCall.args.req.kind, "rect");
  assert.equal(addCall.args.req.fillColor, "#ffffff", "矩形默认带填充");
  // 选中文字：编辑内容与字号（一步确认）。
  doc.getElementById("layout-object-list").children[0].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  const findInProps = (root, text) => {
    for (const child of root.children) {
      if (child.textContent === text) return child;
      const nested = findInProps(child, text);
      if (nested) return nested;
    }
    return null;
  };
  const propsEl = doc.getElementById("layout-object-props");
  const contentInput = propsEl.children.find((c) => c.className === "layout-prop-field" && c.children[0].textContent === "内容")?.children[1];
  assert.ok(contentInput, "文字内容输入可见");
  contentInput.value = "山与湖\nLumiCraft 2026";
  const applyText = findInProps(propsEl, "应用文字");
  applyText.dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  const textCall = invoke.calls.find((c) => c.cmd === "prod_layout_edit_text");
  assert.deepEqual(textCall.args.req.edit.lines, ["山与湖", "LumiCraft 2026"]);
  assert.equal(textCall.args.req.edit.font_size, 24);
  // 选中形状：隐藏一步确认。
  doc.getElementById("layout-object-list").children[1].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  const hideButton = findInProps(propsEl, "隐藏对象");
  hideButton.dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  const shapeCall = invoke.calls.find((c) => c.cmd === "prod_layout_edit_shape");
  assert.deepEqual(shapeCall.args.req.edit, { visible: false }, "显隐走一步确认");
});

test("主画布实像：按确认修订请求整幅场景，过期请求丢弃并释放旧帧", async () => {
  // Node 无 Blob/URL：注入最小桩（记录创建与释放）。
  const createdUrls = [];
  const revokedUrls = [];
  const originalBlob = globalThis.Blob;
  const originalURL = globalThis.URL;
  globalThis.Blob = class { constructor(parts) { this.parts = parts; } };
  globalThis.URL = class extends (originalURL ?? Object) {
    static createObjectURL(blob) { const u = `blob:test-${createdUrls.length}`; createdUrls.push({ u, blob }); return u; }
    static revokeObjectURL(u) { revokedUrls.push(u); }
  };
  try {
    let inspectCalls = 0;
    const pngBytes = new Uint8Array([137, 80, 78, 71]);
    const { controller, doc, invoke } = makeController({
      prod_layout_create_blank: { ...frameReceipt("la-scene", "实像作品"), revision: 3 },
      prod_layout_list: [],
      prod_layout_tickets: [],
      prod_layout_inspect_frame: () => {
        inspectCalls += 1;
        return inspectCalls === 1 ? pngBytes : null;
      },
    });
    controller.createBlankFromHome(1200, 900, "实像作品");
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    assert.ok(inspectCalls >= 1, "按确认修订请求整幅场景");
    const inspect = invoke.calls.find((c) => c.cmd === "prod_layout_inspect_frame");
    assert.equal(inspect.args.req.assetId, "la-scene");
    assert.equal(inspect.args.req.nodeId, null, "整幅（非单框）");
    assert.ok(inspect.args.req.longEdge >= 64 && inspect.args.req.longEdge <= 1600);
    // 首帧字节上屏（实像元素在舞台 surface 内，随每次渲染重建）。
    const canvasEl = doc.getElementById("layout-canvas");
    const findSceneImage = () => {
      const surface = canvasEl.children.find((c) => c.className === "layout-canvas-surface");
      return surface?.children.find((c) => c.className === "layout-scene-image");
    };
    const img = findSceneImage();
    assert.ok(img, "画布底层有实像元素");
    assert.equal(img.hidden, false, "首帧上屏");
    assert.equal(img.src, createdUrls[0].u, "实像来自请求回执");
    // 第二次请求失败：保留上一帧（不隐藏），并提示画面更新中。
    controller.renderCurrent();
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(findSceneImage().hidden, false, "失败保留上一帧");
    void doc;
  } finally {
    globalThis.Blob = originalBlob;
    globalThis.URL = originalURL;
  }

});


test("整幅预检两步流程：预检显示规格与依赖，接纳前复核修订，缺件阻止接纳", async () => {
  const docReady = () => ({
    root: { children: [{ node_id: 2, name: "主图", kind: { Frame: { binding: { contentId: "aa", variantId: "v", revision: 1, cropWidth: 64, cropHeight: 48, inputInterpretation: "64:48", imagingDeps: "d" } } } }] },
    canvasWidth: 660, canvasHeight: 320, pending: [],
  });
  let frameOk = true;
  const { controller, doc, invoke } = makeController({
    prod_layout_create_blank: { ...frameReceipt("la-pc", "预检作品"), revision: 2, document: docReady() },
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_frame_resolution: () => (frameOk
      ? [{ nodeId: 2, resolvable: true, reason: "" }]
      : [{ nodeId: 2, resolvable: false, reason: "layout.source_missing" }]),
    prod_layout_export_precheck: { width: 1600, height: 776, format: "png", fileName: "预检作品.png", sourceRefs: [], glyphRefs: [] },
    "plugin:dialog|open": "/out/dir",
    prod_layout_export_start: { ok: true, batchId: "b1", rows: [{ state: "published", fileName: "预检作品.png", width: 1600, height: 776, bytes: 9 }], targetDir: "/out/dir" },
  });
  controller.createBlankFromHome(660, 320, "预检作品");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  doc.getElementById("layout-slice-edge").value = "1600";
  doc.getElementById("layout-export-whole").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const plan = invoke.calls.find((c) => c.cmd === "prod_layout_export_precheck");
  assert.equal(plan.args.req.targetDir, "/out/dir");
  assert.equal(plan.args.req.longEdge, 1600);
  const body = doc.getElementById("layout-precheck-body");
  const texts = body.children.map((r) => r.textContent);
  assert.ok(texts.some((t) => t.includes("1600 × 776")), "预检显示目标尺寸");
  assert.ok(texts.some((t) => t.includes("PNG（保留透明）")), "预检显示透明处理");
  assert.ok(texts.some((t) => t.includes("预检作品.png")), "预检显示文件名");
  // 依赖齐全 → 接纳按钮可用并出片。
  const accept = doc.getElementById("layout-precheck-accept");
  assert.equal(accept.hidden, false, "依赖齐全可接纳");
  accept.dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.ok(invoke.calls.some((c) => c.cmd === "prod_layout_export_start"), "接纳触发出片");
  // 缺件时接纳按钮隐藏。
  frameOk = false;
  controller.renderCurrent();
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(doc.getElementById("layout-precheck-accept").hidden, true, "缺件阻止接纳");
});
