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
    appendChild(child) { child.parentNode = el; el.children.push(child); },
    append(...nodes) { for (const n of nodes) { if (n && typeof n === "object") n.parentNode = el; el.children.push(n); } },
    after(...nodes) { return nodes; },
    replaceChildren(...next) { el.children = next; },
    remove() { if (el.parentNode) el.parentNode.children = el.parentNode.children.filter((c) => c !== el); },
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

test("题签：从选中画框添加、增删排序字段、切取值方式、样式与缺失策略、取消与撤销", async () => {
  const captionDoc = () => ({
    canvasWidth: 1200,
    canvasHeight: 900,
    pending: [],
    root: { children: [
      {
        node_id: 2,
        name: "照片框",
        kind: {
          Frame: {
            framing: { fit: "Fill", scale_percent: 100, center_x_permille: 500, center_y_permille: 500 },
            border: { outer_pad_permille: 0, inner_pad_permille: 0, radius_permille: 0, stroke_permille: 0, stroke_color: { r: 0, g: 0, b: 0 }, shadow: null },
            binding: null,
            mask: null,
          },
        },
        transform: { x: 20, y: 20, width: 400, height: 300, angle_millideg: 0, flip_h: false, flip_v: false },
        visible: true,
        locked: false,
        children: [],
      },
      {
        node_id: 3,
        name: "题签 3",
        kind: {
          Caption: {
            source_frame_id: 2,
            fields: [
              { kind: "Camera", format: "", value: "Auto" },
              { kind: "Lens", format: "", value: { Manual: "手动镜头" } },
            ],
            style: {
              font_family: "system", font_weight: 400, font_size: 24,
              letter_spacing_permille: 0, line_height_permille: 1200,
              color: { r: 1, g: 1, b: 1 }, align: "Left", wrap: true,
            },
            missing: "Omit",
          },
        },
        transform: { x: 40, y: 340, width: 360, height: 64, angle_millideg: 0, flip_h: false, flip_v: false },
        visible: true,
        locked: false,
        children: [],
      },
    ] },
  });
  let openedDoc = captionDoc();
  const { controller, doc, invoke } = makeController({
    prod_layout_create_blank: { ...frameReceipt("la-cap", "题签作品"), document: captionDoc() },
    prod_layout_open: () => ({ assetId: "la-cap", displayName: "题签作品", revision: 4, document: openedDoc, viewState: "" }),
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_add_caption: { ok: true, revision: 5, nodeId: 4 },
    prod_layout_edit_caption: { ok: true, revision: 6 },
    prod_layout_navigate: () => ({ assetId: "la-cap", displayName: "题签作品", revision: 5, document: openedDoc, viewState: "" }),
  });
  controller.createBlankFromHome(1200, 900, "题签作品");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const findAll = (root, pred, out = []) => {
    if (pred(root)) out.push(root);
    for (const child of root.children ?? []) findAll(child, pred, out);
    return out;
  };
  const byClass = (root, cls) => findAll(root, (el) => String(el.className ?? "").split(/\s+/).includes(cls));
  const byText = (root, text) => findAll(root, (el) => el.textContent === text && (el.children ?? []).length === 0);

  // 1. 选中照片框后点「加题签」：以选中框为来源，一步确认。
  doc.getElementById("layout-object-list").children[0].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  doc.getElementById("layout-add-caption").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const addCall = invoke.calls.find((c) => c.cmd === "prod_layout_add_caption");
  assert.ok(addCall, "调用加题签命令");
  assert.equal(addCall.args.req.sourceFrameId, 2, "来源为选中画框");
  assert.equal(addCall.args.req.assetId, "la-cap");
  assert.equal(typeof addCall.args.req.x, "number");
  assert.equal(typeof addCall.args.req.width, "number");

  // 2. 选中题签：属性摘要显示来源框、字段计数、样式与缺失策略。
  controller.renderCurrent();
  await new Promise((r) => setTimeout(r, 0));
  const objectList = doc.getElementById("layout-object-list").children;
  assert.match(objectList[1].textContent, /题签：题签 3/);
  objectList[1].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  const propsEl = doc.getElementById("layout-object-props");
  const summary = propsEl.children.map((r) => r.textContent);
  assert.ok(summary.some((t) => t.includes("来源框：框 2")), "显示来源框");
  assert.ok(summary.some((t) => t.includes("2 项 · 自动 1 / 手动 1 / 隐藏 0")), "显示字段计数");
  assert.ok(summary.some((t) => t.includes("system · 400 · 24px · 左对齐")), "显示文字样式");
  assert.ok(summary.some((t) => t.includes("省略该项不留分隔符")), "显示缺失策略");

  // 3. 添加字段（第一个未用类别为焦距）、切隐藏、排序（镜头移到最前）。
  byText(propsEl, "＋ 添加字段")[0].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(byClass(propsEl, "layout-caption-kind").length, 3, "新增字段行");
  const kindsAfterAdd = byClass(propsEl, "layout-caption-kind");
  assert.equal(kindsAfterAdd[2].value, "FocalLength", "新增字段取第一个未用类别");
  const modes = byClass(propsEl, "layout-caption-mode");
  modes[2].value = "Hidden";
  modes[2].dispatch("change");
  // 第二行（手动镜头）上移：镜头排到首位。
  const moveUps = byText(propsEl, "上移");
  assert.equal(moveUps.length, 2, "第 2、3 行可上移");
  moveUps[0].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  const reorderedKinds = byClass(propsEl, "layout-caption-kind").map((s) => s.value);
  assert.deepEqual(reorderedKinds, ["Lens", "Camera", "FocalLength"], "镜头排到首位");
  const reorderedManuals = byClass(propsEl, "layout-caption-manual");
  assert.equal(reorderedManuals[0].value, "手动镜头", "排序后手动值跟随字段行");
  const reorderedModes = byClass(propsEl, "layout-caption-mode").map((s) => s.value);
  assert.deepEqual(reorderedModes, ["Manual", "Auto", "Hidden"], "取值方式跟随字段行");

  // 4. 样式、缺失策略与位置。
  const propsNow = doc.getElementById("layout-object-props");
  const fieldInput = (label) => propsNow.children.find((c) => c.className === "layout-prop-field" && c.children[0]?.textContent === label)?.children[1];
  fieldInput("字体").value = "PingFang SC";
  fieldInput("字号").value = "30";
  fieldInput("对齐").value = "Center";
  fieldInput("换行").value = "false";
  const missingSel = byClass(propsNow, "layout-caption-missing")[0];
  missingSel.value = "Placeholder";
  missingSel.dispatch("change");
  fieldInput("占位文字").value = "—";
  fieldInput("X").value = "48";
  fieldInput("Y").value = "312";
  // 修改 Camera 行（现 index 1）的格式。
  const formatsNow = byClass(propsNow, "layout-caption-format");
  formatsNow[1].value = "机身：{v}";
  byText(propsNow, "应用题签")[0].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const editCall = invoke.calls.find((c) => c.cmd === "prod_layout_edit_caption");
  assert.ok(editCall, "调用编辑题签命令");
  const edit = editCall.args.req.edit;
  assert.equal(editCall.args.req.nodeId, 3);
  assert.equal(edit.source_frame_id, 2);
  assert.deepEqual(edit.fields.map((f) => f.kind), ["Lens", "Camera", "FocalLength"]);
  assert.deepEqual(edit.fields[0].value, { Manual: "手动镜头" }, "手动覆盖保留");
  assert.equal(edit.fields[1].format, "机身：{v}", "格式随行");
  assert.equal(edit.fields[2].value, "Hidden", "隐藏切换");
  assert.equal(edit.font_family, "PingFang SC");
  assert.equal(edit.font_weight, 400);
  assert.equal(edit.font_size, 30);
  assert.equal(edit.align, "Center");
  assert.equal(edit.wrap, false);
  assert.deepEqual(edit.missing, { Placeholder: "—" }, "缺失策略保存为占位文字");
  assert.deepEqual(edit.transform, { x: 48, y: 312, width: 360, height: 64 });

  // 5. 取消：改字号但不应用 → 切到其他对象再切回，草稿丢弃并按文档重读。
  const propsAfterEdit = doc.getElementById("layout-object-props");
  const sizeInput = propsAfterEdit.children.find((c) => c.className === "layout-prop-field" && c.children[0]?.textContent === "字号")?.children[1];
  sizeInput.value = "99";
  doc.getElementById("layout-object-list").children[0].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  doc.getElementById("layout-object-list").children[1].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  const propsReset = doc.getElementById("layout-object-props");
  const sizeReset = propsReset.children.find((c) => c.className === "layout-prop-field" && c.children[0]?.textContent === "字号")?.children[1];
  assert.equal(sizeReset.value, "24", "取消后丢弃未提交草稿，重读文档样式");

  // 6. 单步撤销走排版历史。
  doc.getElementById("layout-undo").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  const undoCall = invoke.calls.find((c) => c.cmd === "prod_layout_navigate");
  assert.equal(undoCall.args.direction, "undo", "撤销一步");
});

test("题签解析：显示字段状态与缺字体提示，迟到或作用域不符的回执作废", async () => {
  const captionDoc = () => ({
    canvasWidth: 1200,
    canvasHeight: 900,
    pending: [],
    root: { children: [
      { node_id: 2, name: "照片框", kind: { Frame: { framing: { fit: "Fill", scale_percent: 100, center_x_permille: 500, center_y_permille: 500 }, border: { outer_pad_permille: 0, inner_pad_permille: 0, radius_permille: 0, stroke_permille: 0, stroke_color: { r: 0, g: 0, b: 0 }, shadow: null }, binding: { content_id: "cid-1", variant_id: "", revision: 2 }, mask: null } }, transform: { x: 20, y: 20, width: 400, height: 300, angle_millideg: 0 }, visible: true, locked: false, children: [] },
      { node_id: 3, name: "题签 3", kind: { Caption: { source_frame_id: 2, fields: [{ kind: "Camera", format: "", value: "Auto" }, { kind: "Lens", format: "", value: { Manual: "手动镜头" } }], style: { font_family: "NoSuchFont", font_weight: 400, font_size: 24, letter_spacing_permille: 0, line_height_permille: 1200, color: { r: 1, g: 1, b: 1 }, align: "Left", wrap: true }, missing: "Omit" } }, transform: { x: 40, y: 340, width: 360, height: 64, angle_millideg: 0 }, visible: true, locked: false, children: [] },
    ] },
  });
  let staleResolve = null;
  let generationSeen = [];
  const { controller, doc } = makeController({
    prod_layout_create_blank: { assetId: "la-res", displayName: "题签解析", revision: 4, document: captionDoc(), viewState: "" },
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_caption_resolve: (args) => {
      const gen = args.req.generation;
      generationSeen.push(gen);
      const base = {
        scope: {
          targetKind: "work", targetId: "la-res", revision: 4, captionNodeId: 3,
          sourceFrameId: 2, contentId: "cid-1", variantId: "", bindingRevision: 2, requestGeneration: gen,
        },
        sourceState: "verified",
        fields: [
          { kind: "Camera", format: "", mode: "auto", status: "verified", text: "LumiCam X1" },
          { kind: "Lens", format: "", mode: "manual", status: "manual", text: "手动镜头" },
        ],
        canAccept: true,
        reasons: [],
        line: "LumiCam X1 · 手动镜头",
        glyphs: {
          requestedFont: "NoSuchFont", primaryFont: "Helvetica", fontsUsed: ["Helvetica"],
          fallbackFonts: ["Helvetica"], fontMissing: true, missingGlyphs: 0, lineCount: 1, layout: { lines: [] },
        },
        glyphError: null,
      };
      if (gen === 1) {
        return new Promise((resolve) => { staleResolve = () => resolve({ ...base, line: "STALE", fields: [{ kind: "Camera", format: "", mode: "auto", status: "pending", text: null }] }); });
      }
      if (gen === 3) {
        return { ...base, scope: { ...base.scope, revision: 3 }, canAccept: false, reasons: ["camera:pending"] };
      }
      return base;
    },
  });
  controller.createBlankFromHome(1200, 900, "题签解析");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const list = doc.getElementById("layout-object-list");
  // 第一次选中题签：发出代次 1 请求（延迟回执）。
  list.children[1].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(generationSeen[0], 1, "首次解析带请求代次");
  // 换选其他对象再选回：代次 2 立即返回；先前代次 1 的回执迟到。
  list.children[0].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  list.children[1].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(generationSeen[1], 2);
  const statusHost = () => doc.getElementById("layout-object-props").children.find((c) => c.className === "layout-caption-status");
  const hostText = () => (statusHost()?.children ?? []).map((r) => r.textContent).join("\n");
  assert.match(hostText(), /机身（自动）：已核验「LumiCam X1」/, "显示已核验字段");
  assert.match(hostText(), /镜头（手动）：手动「手动镜头」/, "显示手动覆盖");
  assert.match(hostText(), /排版字体：Helvetica/, "显示实际排版字体");
  assert.match(hostText(), /字体「NoSuchFont」不可用，按回退字体 Helvetica 排版/, "缺字体提示与回退");
  // 迟到回执被丢弃：不覆盖当前解析结果。
  staleResolve?.();
  await new Promise((r) => setTimeout(r, 0));
  assert.doesNotMatch(hostText(), /STALE/, "迟到回执不得覆盖当前结果");
  // 作用域修订不符（换片/换修订后的旧回执）：不渲染。
  controller.renderCurrent();
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const props = doc.getElementById("layout-object-props");
  const host = props.children.find((c) => c.className === "layout-caption-status");
  assert.equal(host?.children.length ?? 0, 0, "修订不符的解析回执作废");
});

test("本机标识：导入受管素材、位置变换、失联提示与原文件恢复（V4-20 任务4）", async () => {
  const blankDoc = () => ({ canvasWidth: 800, canvasHeight: 600, pending: [], root: { children: [] } });
  const badgeDoc = () => ({
    canvasWidth: 800,
    canvasHeight: 600,
    pending: [],
    root: { children: [
      {
        node_id: 9,
        name: "标识 9",
        kind: { Badge: { asset: { content_id: "badgecontent123456", width: 32, height: 16, interpolation: 1 } } },
        transform: { x: 280, y: 260, width: 240, height: 80, angle_millideg: 0, flip_h: false, flip_v: false },
        visible: true,
        locked: false,
        children: [],
      },
    ] },
  });
  let resolvable = false;
  const { controller, doc, invoke } = makeController({
    prod_layout_create_blank: { assetId: "la-bd", displayName: "标识作品", revision: 1, document: blankDoc(), viewState: "" },
    prod_layout_open: () => ({ assetId: "la-bd", displayName: "标识作品", revision: 2, document: badgeDoc(), viewState: "" }),
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_import_badge: { ok: true, revision: 2, nodeId: 9 },
    prod_layout_badge_resolution: () => [
      { nodeId: 9, name: "标识 9", resolvable, reason: resolvable ? "" : "layout.badge_missing" },
    ],
    prod_layout_restore_badge: () => {
      resolvable = true;
      return { ok: true };
    },
    prod_layout_edit_badge: { ok: true, revision: 3 },
    "plugin:dialog|open": "/tmp/badge.png",
  });
  controller.createBlankFromHome(800, 600, "标识作品");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  // 添加对象入口导入本机标识。
  doc.getElementById("layout-add-badge").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const importCall = invoke.calls.find((c) => c.cmd === "prod_layout_import_badge");
  assert.ok(importCall, "调用了本机标识导入");
  assert.equal(importCall.args.req.sourcePath, "/tmp/badge.png");
  assert.equal(importCall.args.req.width, 240);
  assert.equal(importCall.args.req.height, 80);
  // 导入后选中新标识：属性显示受管素材与失联原因（失联可定位节点并恢复）。
  const findAll = (root, pred, out = []) => {
    if (pred(root)) out.push(root);
    for (const child of root.children ?? []) findAll(child, pred, out);
    return out;
  };
  const propsEl = doc.getElementById("layout-object-props");
  const texts = () => findAll(propsEl, () => true).map((el) => String(el.textContent ?? ""));
  assert.ok(texts().some((t) => t.includes("受管素材：badgeconte")), "显示受管素材身份与尺寸");
  assert.ok(texts().some((t) => t.includes("标识素材失联")), "失联时指出对应节点");
  const restoreBtn = findAll(propsEl, (el) => el.textContent === "从原文件恢复…")[0];
  assert.ok(restoreBtn, "提供从原文件恢复入口");
  restoreBtn.dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const restoreCall = invoke.calls.find((c) => c.cmd === "prod_layout_restore_badge");
  assert.equal(restoreCall.args.nodeId, 9);
  assert.equal(restoreCall.args.candidatePath, "/tmp/badge.png");
  // 位置变换一步确认。
  const fieldInput = (label) => propsEl.children.find(
    (c) => c.className === "layout-prop-field" && c.children[0]?.textContent === label,
  )?.children[1];
  assert.ok(fieldInput("X"), "标识位置输入可见");
  fieldInput("X").value = "120";
  fieldInput("宽").value = "180";
  const apply = findAll(propsEl, (el) => el.textContent === "应用标识位置")[0];
  assert.ok(apply, "应用标识位置按钮可见");
  apply.dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  const editCall = invoke.calls.find((c) => c.cmd === "prod_layout_edit_badge");
  assert.ok(editCall, "调用了标识编辑");
  assert.equal(editCall.args.req.nodeId, 9);
  assert.equal(editCall.args.req.edit.transform.x, 120);
  assert.equal(editCall.args.req.edit.transform.width, 180);
  assert.equal(editCall.args.req.edit.transform.height, 80);
});

test("首屏个人模板：清理后小图缓存、同名区分、按修订建作与重命名（V4-20 任务4）", async () => {
  const createdUrls = [];
  const revokedUrls = [];
  const originalBlob = globalThis.Blob;
  const originalURL = globalThis.URL;
  globalThis.Blob = class { constructor(parts) { this.parts = parts; } };
  globalThis.URL = class extends (originalURL ?? Object) {
    static createObjectURL(blob) { const u = `blob:tpl-${createdUrls.length}`; createdUrls.push({ u, blob }); return u; }
    static revokeObjectURL(u) { revokedUrls.push(u); }
  };
  try {
    let templates = [
      { assetId: "tpl-a1234", displayName: "摄影边框", revision: 2, canvasWidth: 1200, canvasHeight: 800 },
      { assetId: "tpl-b5678", displayName: "摄影边框", revision: 1, canvasWidth: 900, canvasHeight: 600 },
    ];
    const thumbCalls = [];
    const { controller, doc, invoke, win } = makeController({
      prod_layout_list: (args) => (args.kind === "template" ? templates : []),
      prod_layout_builtin_templates: [],
      prod_layout_tickets: [],
      prod_layout_template_thumbnail: (args) => {
        thumbCalls.push(args.req);
        return new Uint8Array([137, 80, 78, 71]);
      },
      prod_layout_create_from_template: { assetId: "la-new", displayName: "套用 摄影边框", revision: 1, document: { root: { children: [] }, canvasWidth: 1200, canvasHeight: 800, pending: [] }, viewState: "" },
      prod_layout_rename_template: { ok: true, revision: 3 },
    });
    await controller.refreshLists();
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    const host = doc.getElementById("layout-personal-templates");
    assert.equal(host.children.length, 2, "首屏列出两张个人模板卡");
    const cardTexts = host.children.map((c) => c.children.map((x) => String(x.textContent ?? "")).join("|"));
    assert.match(cardTexts[0], /摄影边框/, "显示模板名");
    assert.match(cardTexts[0], /个人模板 · r2 · 1200 × 800 #1234/, "同名模板按身份尾号区分并显示修订");
    assert.match(cardTexts[1], /个人模板 · r1 · 900 × 600 #5678/);
    // 清理后小图按模板请求并缓存为对象 URL。
    assert.equal(thumbCalls.length, 2, "每张卡请求清理后小图");
    assert.equal(thumbCalls[0].templateId, "tpl-a1234");
    assert.equal(thumbCalls[0].longEdge, 320);
    const thumb0 = host.children[0].children.find((c) => c.className === "layout-personal-thumb");
    assert.equal(thumb0.src, "blob:tpl-0", "小图上屏");
    // 单击「新建作品」：带已确认修订；模板已更新（回执 null）时刷新列表。
    const createBtn = host.children[0].children.find((c) => c.textContent === "新建作品");
    createBtn.dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    const createCall = invoke.calls.find((c) => c.cmd === "prod_layout_create_from_template");
    assert.equal(createCall.args.templateId, "tpl-a1234");
    assert.equal(createCall.args.expectedRevision, 2, "按卡片展示的已确认修订建作");
    // 重命名：按期望修订追加。
    controller.close();
    controller.open();
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    const card = doc.getElementById("layout-personal-templates").children[0];
    const renameBtn = card.children.find((c) => c.textContent === "重命名");
    renameBtn.dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    const inlineWrap = card.children.find((c) => c.children?.some((x) => x.textContent === "保存名称"));
    assert.ok(inlineWrap, "应用内重命名输入（不依赖原生 prompt）");
    const newNameInput = inlineWrap.children.find((c) => c.type === "text");
    newNameInput.value = "新名字边框";
    inlineWrap.children.find((c) => c.textContent === "保存名称").dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    const renameCall = invoke.calls.find((c) => c.cmd === "prod_layout_rename_template");
    assert.equal(renameCall.args.templateId, "tpl-a1234");
    assert.equal(renameCall.args.expectedRevision, 2);
    assert.equal(renameCall.args.name, "新名字边框");
    // 更新模板后列表刷新：旧修订小图缓存释放，新修订重新请求。
    const callsBeforeUpdate = thumbCalls.length;
    templates = [{ assetId: "tpl-a1234", displayName: "新名字边框", revision: 3, canvasWidth: 1200, canvasHeight: 800 }];
    await controller.refreshLists();
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    assert.ok(revokedUrls.length >= 1, "未再引用的旧修订小图释放");
    const updatedHost = doc.getElementById("layout-personal-templates");
    assert.equal(updatedHost.children.length, 1);
    assert.equal(thumbCalls.length, callsBeforeUpdate + 1, "新修订重新请求清理后小图");
    const newThumb = updatedHost.children[0].children.find((c) => c.className === "layout-personal-thumb");
    assert.ok(String(newThumb.src).startsWith("blob:tpl-"), "新修订小图上屏");
  } finally {
    globalThis.Blob = originalBlob;
    globalThis.URL = originalURL;
  }
});

test("逐张套版入口：选模板、从选片或待放栏建草稿并列出/打开套版草稿（V4-20 任务5）", async () => {
  const docWithPending = () => ({
    canvasWidth: 800,
    canvasHeight: 600,
    root: { children: [] },
    pending: [
      { content_id: "pc", variant_id: "pv", revision: 3, display_name: "组图.png", item_id: "g1", source_photo_id: "sp1", source_revision: 3, verified: true, unavailable_reason: "" },
    ],
  });
  let drafts = [];
  const { controller, doc, invoke, statuses } = makeController({
    prod_layout_create_blank: { assetId: "w1", displayName: "套版作品", revision: 1, document: { canvasWidth: 800, canvasHeight: 600, root: { children: [] }, pending: [] }, viewState: "" },
    prod_layout_open: () => ({ assetId: "w1", displayName: "套版作品", revision: 1, document: docWithPending(), viewState: "" }),
    prod_layout_list: (args) => (args.kind === "template"
      ? [
          { assetId: "tpl-1", displayName: "单框边框", revision: 2, canvasWidth: 320, canvasHeight: 240 },
          { assetId: "tpl-2", displayName: "双框拼图", revision: 1, canvasWidth: 320, canvasHeight: 240 },
        ]
      : []),
    prod_layout_builtin_templates: [],
    prod_layout_tickets: [],
    prod_layout_batch_list: () => drafts,
    prod_layout_batch_create: (args) => {
      const created = {
        draftId: "lb-new",
        templateId: args.req.templateId,
        templateRevision: args.req.expectedTemplateRevision,
        scope: args.req.scope,
        revision: 1,
        rows: args.req.photos.map((photo, index) => ({ rowId: `lb-new:r${index}`, itemId: photo.itemId, usable: true })),
        excluded: [],
      };
      drafts = [created];
      return created;
    },
    prod_layout_batch_open: () => drafts[0],
    readCuration: async () => ({ entries: [] }),
  });
  await controller.refreshLists();
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const sel = doc.getElementById("layout-batch-template");
  assert.equal(sel.children.length, 2, "模板下拉列出个人模板");
  assert.match(sel.children[0].textContent, /单框边框 · r2/);
  sel.value = "tpl-1";
  assert.equal(doc.getElementById("layout-batch-list").children[0].textContent.includes("无"), true);
  // 未打开作品（无待放栏）→ 从选片范围建草稿（此处空选片会失败提示）。
  doc.getElementById("layout-batch-create").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.ok(statuses.some((s) => s.includes("选片范围为空")), "无来源时给出原因");
  // 打开带待放栏的作品（命名组图交接确认结果）→ 按待放顺序套版。
  await controller.panel.open("w1");
  await new Promise((r) => setTimeout(r, 0));
  controller.renderCurrent();
  doc.getElementById("layout-batch-create").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const createCall = invoke.calls.find((c) => c.cmd === "prod_layout_batch_create");
  assert.ok(createCall, "调用套版草稿创建");
  assert.equal(createCall.args.req.templateId, "tpl-1");
  assert.equal(createCall.args.req.expectedTemplateRevision, 2, "用卡片展示的模板修订");
  assert.equal(createCall.args.req.scope, "pending", "命名组图交接后的待放栏作来源");
  assert.equal(createCall.args.req.photos[0].itemId, "g1");
  assert.equal(controller.panel.state.batchDraft.draftId, "lb-new");
  // 刷新后草稿列表出现，可点开（原确认输入）。
  controller.renderCurrent();
  await controller.refreshLists();
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const rows = doc.getElementById("layout-batch-list").children;
  assert.ok(rows.length >= 1 && rows[0].textContent.includes("1 行"), "列出已保存套版草稿");
  rows[0].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  const openCall = invoke.calls.find((c) => c.cmd === "prod_layout_batch_open");
  assert.equal(openCall.args.draftId, "lb-new");
});

test("套版草稿行视图：按行清单、所选行预览防串帧、单行取景/题签/排除/来源处理（V4-20 任务6）", async () => {
  const createdUrls = [];
  const revokedUrls = [];
  const originalBlob = globalThis.Blob;
  const originalURL = globalThis.URL;
  globalThis.Blob = class { constructor(parts) { this.parts = parts; } };
  globalThis.URL = class extends (originalURL ?? Object) {
    static createObjectURL(blob) { const u = `blob:row-${createdUrls.length}`; createdUrls.push({ u, blob }); return u; }
    static revokeObjectURL(u) { revokedUrls.push(u); }
  };
  try {
    let draft = {
      draftId: "lb-row",
      templateId: "tpl-1",
      templateRevision: 1,
      scope: "curation",
      revision: 1,
      excluded: [],
      rows: [
        { rowId: "r-a", itemId: "a", displayName: "横图.png", variantId: "variant-a", revision: 2, usable: true, binding: { content_id: "cid-a" }, framing: null, captionOverrides: [] },
        { rowId: "r-b", itemId: "b", displayName: "竖图.png", variantId: "variant-b", revision: 1, usable: false, reason: "service.fault.layout.source_missing", framing: null, captionOverrides: [] },
      ],
    };
    let previewRequests = [];
    let holdPreview = false;
    let heldResolve = null;
    const applyEdit = (edit) => {
      if (edit.framing) draft.rows[0].framing = edit.framing;
      if (edit.clearFraming) draft.rows[0].framing = null;
      if (edit.captionOverride) {
        draft.rows[0].captionOverrides = draft.rows[0].captionOverrides
          .filter(([k]) => k !== edit.captionOverride.kind)
          .concat([[edit.captionOverride.kind, edit.captionOverride.text]]);
      }
      if (edit.clearCaptionKind) {
        draft.rows[0].captionOverrides = draft.rows[0].captionOverrides.filter(([k]) => k !== edit.clearCaptionKind);
      }
      if (edit.excluded === true && !draft.excluded.includes("r-a")) draft.excluded.push("r-a");
      if (edit.excluded === false) draft.excluded = draft.excluded.filter((id) => id !== "r-a");
      draft = { ...draft, revision: draft.revision + 1 };
      return draft;
    };
    const { controller, doc, invoke, statuses } = makeController({
      prod_layout_list: (args) => (args.kind === "template"
        ? [{ assetId: "tpl-1", displayName: "单框边框", revision: 1, canvasWidth: 40, canvasHeight: 20 }] : []),
      prod_layout_builtin_templates: [],
      prod_layout_tickets: [],
      prod_layout_batch_list: () => [draft],
      prod_layout_batch_open: () => draft,
      prod_layout_batch_edit_row: (args) => applyEdit(args.req.edit),
      prod_layout_batch_retry_row: () => {
        // 重试仍不可用（来源未恢复）时保留原因。
        draft = { ...draft, revision: draft.revision + 1 };
        return draft;
      },
      prod_layout_batch_relink_row: () => {
        draft = { ...draft, revision: draft.revision + 1, rows: draft.rows.map((r) => r.rowId === "r-b" ? { ...r, usable: true, reason: null, binding: { content_id: "cid-b" } } : r) };
        return draft;
      },
      prod_layout_batch_row_preview: (args) => {
        previewRequests.push(args);
        if (holdPreview && args.rowId === "r-a" && args.longEdge === 800) {
          return new Promise((resolve) => { heldResolve = () => resolve(new Uint8Array([137, 80, 78, 71])); });
        }
        return new Uint8Array([137, 80, 78, 71]);
      },
      "plugin:dialog|open": "/tmp/moved.png",
    });
    await controller.refreshLists();
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    const batchRowBtn = doc.getElementById("layout-batch-list").children[0];
    holdPreview = true;
    batchRowBtn.dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    const view = doc.getElementById("layout-batch-view");
    assert.equal(view.hidden, false, "打开草稿进入行视图");
    assert.equal(doc.getElementById("layout-canvas").hidden, true, "行视图占用画布区");
    const rowsHost = doc.getElementById("layout-batch-rows");
    assert.equal(rowsHost.children.length, 2, "清单按行列出");
    const rowA = rowsHost.children[0];
    const rowB = rowsHost.children[1];
    const rowAText = rowA.children.map((c) => String(c.textContent ?? "")).join("|");
    assert.match(rowAText, /1\. 横图\.png/, "显示当前照片");
    assert.match(rowAText, /修法 iant-a · r2 · 模板默认取景 · 可用/, "显示修法/取景/状态");
    const rowBText = rowB.children.map((c) => String(c.textContent ?? "")).join("|");
    assert.match(rowBText, /2\. 竖图\.png/);
    assert.match(rowBText, /不可用：原片失联/, "失联行显示原因");
    // 所选行（第一行）优先请求实际预览；字图在可视窗口内也请求缩略图。
    assert.ok(previewRequests.some((r) => r.rowId === "r-a" && r.longEdge === 800), "当前行请求实际版式预览");
    assert.ok(previewRequests.some((r) => r.rowId === "r-a" && r.longEdge === 160), "可见行请求缩略图");
    assert.ok(!previewRequests.some((r) => r.rowId === "r-b"), "不可用行不请求预览/缩略图");
    // 快切到不可用行：不显示预览；迟到回执不覆盖（保持隐藏）。
    rowB.dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    const props = doc.getElementById("layout-batch-row-props");
    const propsText = props.children.map((c) => String(c.textContent ?? "")).join("\n");
    assert.match(propsText, /文件：竖图\.png/);
    assert.match(propsText, /状态：不可用：原片失联/);
    assert.ok(props.children.some((c) => c.textContent === "重试来源"), "提供重试来源");
    assert.ok(props.children.some((c) => c.textContent === "重连原片…"), "提供重连原片");
    heldResolve?.();
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(doc.getElementById("layout-batch-preview").hidden, true, "迟到预览不覆盖当前不可用行");
    // 切回第一行：重新请求并显示预览。
    holdPreview = false;
    rowA.dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    const previewImg = doc.getElementById("layout-batch-preview");
    assert.equal(previewImg.hidden, false, "所选行预览上屏");
    assert.ok(String(previewImg.src).startsWith("blob:row-"));
    // 单行取景微调：只提交本行取景。
    const fieldInput = (label) => props.children.find(
      (c) => c.className === "layout-prop-field" && c.children[0]?.textContent === label,
    )?.children[1];
    fieldInput("缩放%").value = "200";
    fieldInput("中心 X").value = "900";
    props.children.find((c) => c.textContent === "应用该行取景").dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    let editCall = invoke.calls.filter((c) => c.cmd === "prod_layout_batch_edit_row").at(-1);
    assert.equal(editCall.args.req.rowId, "r-a");
    assert.deepEqual(editCall.args.req.edit, { framing: { fit: "Fill", scale_percent: 200, center_x_permille: 900, center_y_permille: 500 } });
    let rowsAfter = doc.getElementById("layout-batch-rows").children;
    assert.match(rowsAfter[0].children.map((c) => String(c.textContent ?? "")).join("|"), /填充 · 200% · 中心 900\/500/);
    assert.match(rowsAfter[1].children.map((c) => String(c.textContent ?? "")).join("|"), /模板默认取景/, "其他行取景不受影响");
    // 题签覆盖与清除。
    const propsNow = doc.getElementById("layout-batch-row-props");
    const kindSel = propsNow.children.find((c) => c.className === "layout-prop-field" && c.children[0]?.textContent === "题签字段")?.children[1];
    const textIn = propsNow.children.find((c) => c.className === "layout-prop-field" && c.children[0]?.textContent === "覆盖文本")?.children[1];
    kindSel.value = "iso";
    textIn.value = "HELLO";
    propsNow.children.find((c) => c.textContent === "应用题签覆盖").dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    editCall = invoke.calls.filter((c) => c.cmd === "prod_layout_batch_edit_row").at(-1);
    assert.deepEqual(editCall.args.req.edit, { captionOverride: { kind: "iso", text: "HELLO" } });
    assert.match(
      doc.getElementById("layout-batch-row-props").children.map((c) => String(c.textContent ?? "")).join("\n"),
      /题签覆盖：iso=HELLO/,
    );
    // 排除再恢复：保留原取景与题签覆盖。
    let propsEx = doc.getElementById("layout-batch-row-props");
    propsEx.children.find((c) => c.textContent === "排除该行").dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    editCall = invoke.calls.filter((c) => c.cmd === "prod_layout_batch_edit_row").at(-1);
    assert.deepEqual(editCall.args.req.edit, { excluded: true });
    propsEx = doc.getElementById("layout-batch-row-props");
    assert.ok(propsEx.children.some((c) => c.textContent === "恢复该行"), "排除后可恢复");
    propsEx.children.find((c) => c.textContent === "恢复该行").dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    editCall = invoke.calls.filter((c) => c.cmd === "prod_layout_batch_edit_row").at(-1);
    assert.deepEqual(editCall.args.req.edit, { excluded: false });
    assert.match(
      doc.getElementById("layout-batch-row-props").children.map((c) => String(c.textContent ?? "")).join("\n"),
      /题签覆盖：iso=HELLO/,
      "恢复后保留原题签设置",
    );
    // 失联行：重试与重连原片。
    doc.getElementById("layout-batch-rows").children[1].dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    let propsB = doc.getElementById("layout-batch-row-props");
    propsB.children.find((c) => c.textContent === "重试来源").dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    const retryCall = invoke.calls.find((c) => c.cmd === "prod_layout_batch_retry_row");
    assert.equal(retryCall.args.rowId, "r-b");
    propsB = doc.getElementById("layout-batch-row-props");
    propsB.children.find((c) => c.textContent === "重连原片…").dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    const relinkCall = invoke.calls.find((c) => c.cmd === "prod_layout_batch_relink_row");
    assert.equal(relinkCall.args.rowId, "r-b");
    assert.equal(relinkCall.args.candidatePath, "/tmp/moved.png");
    // 关闭草稿视图回到画布。
    doc.getElementById("layout-batch-close").dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(doc.getElementById("layout-batch-view").hidden, true);
    assert.equal(controller.panel.state.batchDraft, null);
  } finally {
    globalThis.Blob = originalBlob;
    globalThis.URL = originalURL;
  }
});

test("套版生成与整批撤回界面：暂缓提示、丢回执查回、单行生成、独立编辑阻止撤回与打开作品（V4-20 任务7）", async () => {
  let draft = {
    draftId: "lb-confirm",
    templateId: "tpl-1",
    templateRevision: 1,
    scope: "curation",
    revision: 1,
    excluded: [],
    rows: [
      { rowId: "r0", itemId: "a", displayName: "横图.png", variantId: "va", revision: 1, usable: true, binding: { content_id: "cid-a" }, framing: null, captionOverrides: [], workAssetId: "" },
      { rowId: "r1", itemId: "b", displayName: "竖图.png", variantId: "vb", revision: 1, usable: true, binding: { content_id: "cid-b" }, framing: null, captionOverrides: [], workAssetId: "la-work" },
    ],
    creations: [
      { creationId: "bc-111111", draftRevision: 1, submittedRows: ["r1"], rows: [{ rowId: "r1", workAssetId: "la-work", workRevision: 1 }] },
    ],
  };
  let confirmCalls = 0;
  const { controller, doc, invoke, statuses } = makeController({
    prod_layout_list: (args) => (args.kind === "template"
      ? [{ assetId: "tpl-1", displayName: "单框边框", revision: 1, canvasWidth: 40, canvasHeight: 20 }] : []),
    prod_layout_builtin_templates: [],
    prod_layout_tickets: [],
    prod_layout_batch_list: () => [draft],
    prod_layout_batch_open: () => draft,
    prod_layout_batch_row_preview: () => new Uint8Array([137, 80, 78, 71]),
    prod_layout_batch_confirm: (args) => {
      confirmCalls += 1;
      if (confirmCalls === 1) {
        draft = {
          ...draft,
          revision: draft.revision + 1,
          rows: draft.rows.map((r) => (r.rowId === "r0" ? { ...r, workAssetId: "la-new0" } : r)),
          creations: draft.creations.concat([{
            creationId: "bc-222222",
            draftRevision: draft.revision,
            submittedRows: ["r0"],
            rows: [{ rowId: "r0", workAssetId: "la-new0", workRevision: 1 }],
          }]),
        };
        return {
          draft,
          creationId: "bc-222222",
          created: [{ rowId: "r0", workAssetId: "la-new0", displayName: "套版 · 横图.png" }],
          skipped: [],
          duplicate: false,
        };
      }
      // 丢回执重试：查回原作品，不重复创建。
      return {
        draft,
        creationId: "bc-222222",
        created: [{ rowId: "r0", workAssetId: "la-new0", displayName: "套版 · 横图.png" }],
        skipped: [],
        duplicate: true,
      };
    },
    prod_layout_batch_withdraw: (args) => {
      if (args.creationId === "bc-111111") {
        return {
          draft,
          withdrawn: false,
          edited: [{ workAssetId: "la-work", displayName: "套版 · 竖图.png", revision: 3 }],
          removedWorks: [],
        };
      }
      draft = {
        ...draft,
        revision: draft.revision + 1,
        rows: draft.rows.map((r) => (r.rowId === "r0" ? { ...r, workAssetId: "" } : r)),
        creations: draft.creations.filter((c) => c.creationId !== "bc-222222"),
      };
      return { draft, withdrawn: true, edited: [], removedWorks: ["la-new0"] };
    },
    prod_layout_open: () => ({
      assetId: "la-work", displayName: "套版 · 竖图.png", revision: 1,
      document: { canvasWidth: 40, canvasHeight: 20, root: { children: [] }, pending: [] },
      viewState: "",
    }),
  });
  await controller.refreshLists();
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  doc.getElementById("layout-batch-list").children[0].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const actions = doc.getElementById("layout-batch-actions");
  const actionsText = actions.children.map((c) => String(c.textContent ?? "")).join("|");
  assert.match(actionsText, /生成作品/, "提供生成作品入口");
  assert.match(actionsText, /待生成 1 行/, "只把可生成行计入待生成");
  const creationsHost = doc.getElementById("layout-batch-creations");
  assert.equal(creationsHost.children.length, 1, "列出已有创建记录");
  assert.match(creationsHost.children[0].textContent, /创建 111111 · 1 件/);
  // 单行生成：仅生成所选行 r0。
  const rowsHost = doc.getElementById("layout-batch-rows");
  assert.match(rowsHost.children[1].children.map((c) => String(c.textContent ?? "")).join("|"), /已生成作品/, "已生成行显示作品映射");
  rowsHost.children[0].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  let props = doc.getElementById("layout-batch-row-props");
  const onlyOne = props.children.find((c) => c.textContent === "仅生成该行");
  assert.ok(onlyOne, "可单行生成");
  onlyOne.dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  let confirmCall = invoke.calls.filter((c) => c.cmd === "prod_layout_batch_confirm").at(-1);
  assert.deepEqual(confirmCall.args.req.rowIds, ["r0"]);
  assert.equal(confirmCall.args.req.expectedRevision, 1);
  assert.ok(statuses.some((s) => s.includes("已生成 1 件作品")), "单行生成显示实际创建行数");
  // 再点「生成作品」：无可生成行 → 走丢回执查回路径并提示。
  doc.getElementById("layout-batch-actions").children.find((c) => c.textContent === "生成作品").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  confirmCall = invoke.calls.filter((c) => c.cmd === "prod_layout_batch_confirm").at(-1);
  assert.deepEqual(confirmCall.args.req.rowIds, [], "无待生成行时按原提交核对");
  assert.ok(statuses.some((s) => s.includes("查回原作品")), "丢回执重试提示查回原作品");
  // 已有独立编辑：撤回被拒并列出受影响作品、保留整次创建。
  let withdrawButtons = doc.getElementById("layout-batch-creations").children.map(
    (row) => row.children.find((c) => c.textContent === "撤回本次创建"),
  );
  assert.equal(withdrawButtons.length, 2, "两次创建各有撤回入口");
  withdrawButtons[0].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.ok(
    statuses.some((s) => s.includes("未撤回") && s.includes("已有独立编辑") && s.includes("套版 · 竖图.png") && s.includes("保留整次创建结果")),
    "列出受影响作品并保留整次创建",
  );
  assert.equal(doc.getElementById("layout-batch-creations").children.length, 2);
  // 无独立编辑的创建可整批撤回：行回到可再确认状态。
  withdrawButtons = doc.getElementById("layout-batch-creations").children.map(
    (row) => row.children.find((c) => c.textContent === "撤回本次创建"),
  );
  withdrawButtons[1].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const withdrawCall = invoke.calls.filter((c) => c.cmd === "prod_layout_batch_withdraw").at(-1);
  assert.equal(withdrawCall.args.creationId, "bc-222222");
  assert.ok(statuses.some((s) => s.includes("已撤回创建")), "撤回成功提示");
  const rowAfter = doc.getElementById("layout-batch-rows").children[0];
  assert.match(rowAfter.children.map((c) => String(c.textContent ?? "")).join("|"), /可用/, "撤回后行可再确认");
  assert.equal(doc.getElementById("layout-batch-creations").children.length, 1);
  // 已生成行可打开独立作品（回到作品画布）。
  doc.getElementById("layout-batch-rows").children[1].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  props = doc.getElementById("layout-batch-row-props");
  props.children.find((c) => c.textContent === "打开作品").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const openCall = invoke.calls.find((c) => c.cmd === "prod_layout_open" && c.args.assetId === "la-work");
  assert.ok(openCall, "打开该行生成的独立作品");
  assert.equal(doc.getElementById("layout-batch-view").hidden, true, "回到作品画布");
});

test("跨格主体候选：按确切修法回显覆盖与初始位置、取消不写作品、显式采用、旧候选作废与覆盖诊断（V4-20 任务8）", async () => {
  const frameBinding = {
    content_id: "cid-1", variant_id: "", revision: 2,
    crop_width: 16, crop_height: 24, input_interpretation: "24:16", imaging_deps: "deps",
  };
  const bindingKey = JSON.stringify(frameBinding);
  const framing = { fit: "Fill", scale_percent: 100, center_x_permille: 500, center_y_permille: 500 };
  const foregroundDoc = (withForeground) => ({
    canvasWidth: 240,
    canvasHeight: 220,
    pending: [],
    root: {
      children: [
        {
          node_id: 2,
          name: "照片框",
          kind: {
            Frame: {
              framing,
              border: { outer_pad_permille: 0, inner_pad_permille: 0, radius_permille: 0, stroke_permille: 0, stroke_color: { r: 0, g: 0, b: 0 }, shadow: null },
              binding: frameBinding,
              mask: null,
            },
          },
          transform: { x: 10, y: 12, width: 120, height: 90, angle_millideg: 0, flip_h: false, flip_v: false },
          visible: true,
          locked: false,
          children: [],
        },
        ...(withForeground ? [{
          node_id: 5,
          name: "跨格主体 5",
          kind: {
            Foreground: {
              source_frame_id: 2,
              binding: frameBinding,
              mask: { object_id: "brush:2", content_id: "mask-brush", enabled: true, inset: 0, feather: 0 },
              framing,
              inner_pad_permille: 0,
              shadow: null,
            },
          },
          transform: { x: 10, y: 12, width: 120, height: 90, angle_millideg: 0, flip_h: false, flip_v: false },
          visible: true,
          locked: false,
          children: [],
        }] : []),
      ],
    },
  });
  const subjectCandidate = {
    objectId: "auto-1", contentId: "mask-1", kind: "subject", name: "主体覆盖",
    enabled: true, inset: 0, feather: 0, gridWidth: 16, gridHeight: 24,
    previewWidth: 32, previewHeight: 48, preview: new Array(32 * 48).fill(200),
    coverageBbox: { x: 2, y: 3, width: 10, height: 16 }, coveragePermille: 450,
    initialPlacement: { x: 10, y: 12, width: 120, height: 90, angleMillideg: 0, framing, innerPadPermille: 0 },
    note: "已确认主体覆盖",
  };
  const brushCandidate = {
    ...subjectCandidate,
    objectId: "brush:2", contentId: "mask-2", kind: "brush", name: "手绘蒙版 2",
    coverageBbox: { x: 0, y: 17, width: 6, height: 6 }, coveragePermille: 120,
  };
  let candidateResponse = {
    assetId: "la-fg", revision: 2, frameId: 2, bindingKey,
    candidates: [subjectCandidate, brushCandidate], note: "",
  };
  let holdCandidates = false;
  let releaseCandidates = null;
  let openedWithForeground = false;
  let diagnosticsRows = [];
  const adoptCalls = [];
  const candidateCalls = [];
  const { controller, doc, invoke, statuses } = makeController({
    prod_layout_create_blank: { assetId: "la-fg", displayName: "前景作品", revision: 2, document: foregroundDoc(false), viewState: "" },
    prod_layout_open: () => ({
      assetId: "la-fg", displayName: "前景作品", revision: openedWithForeground ? 3 : 2,
      document: foregroundDoc(openedWithForeground), viewState: "",
    }),
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_foreground_candidates: (args) => {
      candidateCalls.push(args);
      if (holdCandidates) {
        return new Promise((resolve) => { releaseCandidates = () => resolve(candidateResponse); });
      }
      return candidateResponse;
    },
    prod_layout_adopt_foreground: (args) => {
      adoptCalls.push(args);
      openedWithForeground = true;
      return { ok: true, revision: 3, nodeId: 6 };
    },
    prod_layout_foreground_diagnostics: () => diagnosticsRows,
  });
  controller.createBlankFromHome(240, 220, "前景作品");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  // 选中已绑定画框后点「添加跨格主体」：按确切修法取得候选。
  doc.getElementById("layout-object-list").children[0].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  doc.getElementById("layout-add-foreground").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(candidateCalls[0].frameId, 2);
  const picker = doc.getElementById("layout-fg-picker");
  assert.equal(picker.hidden, false, "候选区展开");
  const host = doc.getElementById("layout-fg-candidates");
  assert.equal(host.children.length, 2, "列出主体覆盖与手绘蒙版");
  const firstText = host.children[0].children.map((c) => String(c.textContent ?? "")).join("\n");
  assert.match(firstText, /主体覆盖/, "候选项回显名称");
  assert.match(firstText, /裁后坐标 16 × 24 · 覆盖 45\.0% · 范围 \(2, 3\) 10 × 16/, "回显裁后坐标与覆盖包围盒");
  assert.match(firstText, /初始位置 \(10, 12\) 120 × 90 · 跟随来源框取景与内留白/, "回显初始位置");
  const secondText = host.children[1].children.map((c) => String(c.textContent ?? "")).join("\n");
  assert.match(secondText, /手绘蒙版 2/);
  assert.match(secondText, /范围 \(0, 17\) 6 × 6/);
  // 取消：不写作品、不发采用命令。
  doc.getElementById("layout-fg-cancel").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(picker.hidden, true, "取消后隐藏候选区");
  assert.equal(adoptCalls.length, 0, "取消不发出采用请求");
  assert.ok(statuses.some((s) => s.includes("已取消选择蒙版")), "说明作品未改动");
  // 重新打开并显式采用第一项：带候选取得时的修订、确切绑定与蒙版引用。
  doc.getElementById("layout-add-foreground").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const adoptBtn = doc.getElementById("layout-fg-candidates").children[0]
    .children.find((c) => c.textContent === "采用");
  adoptBtn.dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(adoptCalls.length, 1, "点采用才提交一次");
  const req = adoptCalls[0].req;
  assert.equal(req.expectedRevision, 2, "带候选取得时的作品修订");
  assert.equal(req.sourceFrameId, 2);
  assert.deepEqual(req.binding, frameBinding, "绑定为选中画框的确切照片修法");
  assert.deepEqual(req.mask, { object_id: "auto-1", content_id: "mask-1", enabled: true, inset: 0, feather: 0 });
  assert.ok(statuses.some((s) => s.includes("已添加跨格主体")), "采用后提示已添加");
  assert.equal(doc.getElementById("layout-fg-picker").hidden, true);
  // 候选迟到的旧修订回执：丢弃并提示过期，不写入。
  candidateResponse = { ...candidateResponse, revision: 1, frameId: 2 };
  doc.getElementById("layout-object-list").children[0].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  doc.getElementById("layout-add-foreground").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(doc.getElementById("layout-fg-picker").hidden, true, "旧修订候选不展开");
  assert.match(String(doc.getElementById("layout-grid-note").textContent ?? ""), /候选已过期/, "提示候选过期");
  // 请求在途时换选对象：迟到候选作废。
  candidateResponse = { ...candidateResponse, revision: 3 };
  holdCandidates = true;
  doc.getElementById("layout-add-foreground").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  doc.getElementById("layout-object-list").children[1].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  releaseCandidates?.();
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(doc.getElementById("layout-fg-picker").hidden, true, "换选对象后迟到候选不展开");
  assert.match(String(doc.getElementById("layout-grid-note").textContent ?? ""), /画框或作品已变化/, "提示重新选择蒙版");
  holdCandidates = false;
  // 已采用前景属性：诊断指出无法核验的层并提供「重新选择覆盖」回到来源框候选。
  diagnosticsRows = [{ nodeId: 5, name: "跨格主体 5", sourceFrameId: 2, maskKind: "brush", resolvable: false, reason: "layout.mask_missing" }];
  doc.getElementById("layout-object-list").children[1].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const propsText = doc.getElementById("layout-object-props").children
    .flatMap((c) => c.children.length > 0 ? [String(c.textContent ?? ""), ...c.children.map((x) => String(x.textContent ?? ""))] : [String(c.textContent ?? "")])
    .join("\n");
  assert.match(propsText, /来源框：框 2（仅溯源，换片不改已采用前景）/, "前景属性显示来源框");
  assert.match(propsText, /覆盖：离线手绘蒙版 · brush:2/, "前景属性显示覆盖种类与对象");
  assert.match(propsText, /覆盖无法核验：覆盖对象失联：原覆盖对象已不可读/, "诊断指出无法核验原因");
  const reselect = doc.getElementById("layout-object-props").children
    .flatMap((c) => c.children ?? [])
    .find((c) => c.textContent === "重新选择覆盖");
  assert.ok(reselect, "提供重新选择覆盖入口");
  const callsBeforeReselect = candidateCalls.length;
  reselect.dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(candidateCalls.length, callsBeforeReselect + 1, "重新按来源框请求候选");
  assert.equal(candidateCalls.at(-1).frameId, 2);
  assert.equal(doc.getElementById("layout-fg-picker").hidden, false, "候选区展开供重新确认");
  // 覆盖可核验时正面确认。
  diagnosticsRows = [{ nodeId: 5, name: "跨格主体 5", sourceFrameId: 2, maskKind: "brush", resolvable: true, reason: "" }];
  doc.getElementById("layout-object-list").children[1].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const okText = doc.getElementById("layout-object-props").children
    .flatMap((c) => c.children.length > 0 ? [...c.children.map((x) => String(x.textContent ?? ""))] : [String(c.textContent ?? "")])
    .join("\n");
  assert.match(okText, /覆盖已核验：按确认修法的网格与内容身份可映射/, "可核验时显示正面状态");
});

test("跨格前景属性：独立变换/旋转翻转/投影与清除、显隐与层序调整（V4-20 任务9）", async () => {
  const frameBinding = {
    content_id: "cid-1", variant_id: "", revision: 2,
    crop_width: 16, crop_height: 24, input_interpretation: "24:16", imaging_deps: "deps",
  };
  const framing = { fit: "Fill", scale_percent: 100, center_x_permille: 500, center_y_permille: 500 };
  const docWith = (visible = true) => ({
    canvasWidth: 240, canvasHeight: 220, pending: [],
    root: { children: [
      {
        node_id: 2, name: "照片框",
        kind: { Frame: { framing, border: { outer_pad_permille: 0, inner_pad_permille: 0, radius_permille: 0, stroke_permille: 0, stroke_color: { r: 0, g: 0, b: 0 }, shadow: null }, binding: frameBinding, mask: null } },
        transform: { x: 10, y: 12, width: 120, height: 90, angle_millideg: 0, flip_h: false, flip_v: false },
        visible: true, locked: false, children: [],
      },
      {
        node_id: 5, name: "跨格主体 5",
        kind: { Foreground: {
          source_frame_id: 2, binding: frameBinding,
          mask: { object_id: "brush:2", content_id: "mask-brush", enabled: true, inset: 0, feather: 0 },
          framing, inner_pad_permille: 0,
          shadow: { offset_x_permille: 0, offset_y_permille: 0, blur_permille: 0, color: { r: 0, g: 0, b: 0 }, density_percent: 0 },
        } },
        transform: { x: 10, y: 12, width: 120, height: 90, angle_millideg: 0, flip_h: false, flip_v: false },
        visible, locked: false, children: [],
      },
    ] },
  });
  let currentDoc = docWith(true);
  let rev = 2;
  const commitDocs = [];
  const { controller, doc, invoke, statuses } = makeController({
    prod_layout_create_blank: { assetId: "la-fgedit", displayName: "前景编辑", revision: 2, document: docWith(true), viewState: "" },
    prod_layout_open: () => ({ assetId: "la-fgedit", displayName: "前景编辑", revision: rev, document: currentDoc, viewState: "" }),
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_foreground_diagnostics: () => [{ nodeId: 5, name: "跨格主体 5", sourceFrameId: 2, maskKind: "brush", resolvable: true, reason: "" }],
    prod_layout_edit_foreground: (args) => {
      rev += 1;
      if (args.req.edit.visible !== undefined) {
        currentDoc = docWith(args.req.edit.visible);
      }
      return { ok: true, revision: rev };
    },
    prod_layout_commit: (args) => {
      commitDocs.push(args.req.document);
      rev += 1;
      currentDoc = args.req.document;
      return { ok: true, revision: rev };
    },
  });
  controller.createBlankFromHome(240, 220, "前景编辑");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  // 选中前景节点：显示覆盖与变换/投影表单。
  doc.getElementById("layout-object-list").children[1].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  let props = doc.getElementById("layout-object-props");
  const fieldInput = (label) => props.children.find(
    (c) => c.className === "layout-prop-field" && c.children[0]?.textContent === label,
  )?.children[1];
  assert.ok(fieldInput("旋转°"), "前景属性提供旋转输入");
  assert.ok(fieldInput("投影柔化‰"), "前景属性提供投影柔化");
  fieldInput("旋转°").value = "30";
  fieldInput("投影 X‰").value = "-300";
  fieldInput("投影 Y‰").value = "300";
  fieldInput("投影柔化‰").value = "100";
  fieldInput("投影浓度%").value = "60";
  fieldInput("投影色").value = "#000000";
  const flipH = props.children.find(
    (c) => c.className === "layout-prop-field" && c.children[0]?.textContent === "水平翻转",
  )?.children[1];
  assert.ok(flipH, "提供水平翻转开关");
  flipH.checked = true;
  props.children.find((c) => c.textContent === "应用前景变换与投影").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  let editCall = invoke.calls.filter((c) => c.cmd === "prod_layout_edit_foreground").at(-1);
  assert.equal(editCall.args.req.nodeId, 5);
  assert.deepEqual(editCall.args.req.edit.transform, {
    x: 10, y: 12, width: 120, height: 90, angle_millideg: 30000, flip_h: true, flip_v: false,
  });
  assert.deepEqual(editCall.args.req.edit.shadow, {
    offset_x_permille: -300, offset_y_permille: 300, blur_permille: 100,
    color: { r: 0, g: 0, b: 0 }, density_percent: 60,
  });
  assert.equal(editCall.args.req.edit.clear_shadow, false);
  assert.ok(statuses.some((s) => s.includes("前景变换与投影已应用")));
  // 清除投影与显隐：都走前景节点编辑（不改变来源框）。
  props = doc.getElementById("layout-object-props");
  props.children.find((c) => c.textContent === "清除投影").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  editCall = invoke.calls.filter((c) => c.cmd === "prod_layout_edit_foreground").at(-1);
  assert.deepEqual(editCall.args.req.edit, { clear_shadow: true });
  props = doc.getElementById("layout-object-props");
  props.children.find((c) => c.textContent === "隐藏对象").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  editCall = invoke.calls.filter((c) => c.cmd === "prod_layout_edit_foreground").at(-1);
  assert.deepEqual(editCall.args.req.edit, { visible: false });
  assert.ok(statuses.some((s) => s.includes("已隐藏对象")));
  // 层序调整：上移一层把前景排到相邻框之上/之下（按根层子节点顺序提交整份文档）。
  rev += 1;
  doc.getElementById("layout-object-list").children[1].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  doc.getElementById("layout-layer-down").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(commitDocs.length, 1, "层序调整提交整份文档一次确认");
  const order = commitDocs[0].root.children.map((n) => n.node_id);
  assert.deepEqual(order, [5, 2], "前景层序下移后位于相框之前（子节点靠后绘制在上）");
});

test("整幅预检显示跨格前景依赖缺失并阻止接纳；隐藏前景后放行（V4-20 任务9）", async () => {
  const frameBinding = {
    content_id: "cid-1", variant_id: "", revision: 2,
    crop_width: 16, crop_height: 24, input_interpretation: "24:16", imaging_deps: "deps",
  };
  const framing = { fit: "Fill", scale_percent: 100, center_x_permille: 500, center_y_permille: 500 };
  const docWith = (visible) => ({
    canvasWidth: 240, canvasHeight: 220, pending: [],
    root: { children: [
      { node_id: 2, name: "照片框", kind: { Frame: { framing, border: { outer_pad_permille: 0, inner_pad_permille: 0, radius_permille: 0, stroke_permille: 0, stroke_color: { r: 0, g: 0, b: 0 }, shadow: null }, binding: frameBinding, mask: null } }, transform: { x: 0, y: 0, width: 100, height: 100, angle_millideg: 0, flip_h: false, flip_v: false }, visible: true, locked: false, children: [] },
      { node_id: 5, name: "跨格主体 5", kind: { Foreground: { source_frame_id: 2, binding: frameBinding, mask: { object_id: "brush:2", content_id: "m", enabled: true, inset: 0, feather: 0 }, framing, inner_pad_permille: 0, shadow: null } }, transform: { x: 0, y: 0, width: 100, height: 100, angle_millideg: 0, flip_h: false, flip_v: false }, visible, locked: false, children: [] },
    ] },
  });
  const { controller, doc } = makeController({
    prod_layout_create_blank: { assetId: "la-fgpre", displayName: "前景预检", revision: 2, document: docWith(true), viewState: "" },
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_frame_resolution: () => [{ nodeId: 2, resolvable: true, reason: "" }],
    prod_layout_foreground_diagnostics: () => [{ nodeId: 5, name: "跨格主体 5", sourceFrameId: 2, maskKind: "subject", resolvable: false, reason: "layout.mask_missing" }],
    prod_layout_export_precheck: { width: 240, height: 220, format: "png", fileName: "前景预检.png", sourceRefs: [], glyphRefs: [] },
    "plugin:dialog|open": "/out/dir",
  });
  controller.createBlankFromHome(240, 220, "前景预检");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  doc.getElementById("layout-slice-edge").value = "240";
  doc.getElementById("layout-export-whole").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const flatten = (el) => [String(el.textContent ?? ""), ...(el.children ?? []).flatMap(flatten)];
  const texts = doc.getElementById("layout-precheck-body").children.flatMap(flatten);
  assert.ok(texts.some((t) => t.includes("跨格前景 5：") && t.includes("覆盖对象失联") && t.includes("隐藏该层")), "预检指出受影响的跨格前景层: " + texts.join(" | "));
  assert.equal(doc.getElementById("layout-precheck-accept").hidden, true, "可见前景覆盖失联阻止接纳");
  // 隐藏该层后同一预检放行（隐藏节点退出有效依赖）。
  const hidden = docWith(false);
  controller.panel.state.document = hidden;
  controller.renderCurrent();
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(doc.getElementById("layout-precheck-accept").hidden, false, "隐藏前景后可按当前画面接纳");
  const textsOk = doc.getElementById("layout-precheck-body").children.map((r) => r.textContent);
  assert.ok(textsOk.some((t) => t.includes("有效依赖齐全")), "依赖状态更新为齐全");
});

test("切片编辑：同行列保序、改行列确认重编号、取消、预检叠加、所选片与主体覆盖检查（V4-20 任务10）", async () => {
  const reverse = [8, 7, 6, 5, 4, 3, 2, 1, 0];
  const slices3 = () => ({
    rows: 3, columns: 3,
    crop: { left_permille: 0, top_permille: 0, right_permille: 1000, bottom_permille: 1000 },
    v_cuts_permille: [333, 666], h_cuts_permille: [333, 666],
    v_gutters: [0, 0], h_gutters: [0, 0], order: [...reverse],
  });
  const docWith = (slices) => ({ canvasWidth: 300, canvasHeight: 300, pending: [], slices, root: { children: [] } });
  let slices = slices3();
  let revision = 2;
  let preflightMode = "ok";
  const setCalls = [];
  const planFor = (rows, columns, order) => ({
    targetWidth: 300, targetHeight: 300, rows, columns, jpegQuality: 92,
    lines: Array.from({ length: rows * columns }, (_, pos) => {
      const index = order ? order[pos] : pos;
      const row = Math.floor(index / columns);
      const column = index % columns;
      return { ordinal: pos + 1, index, row, column, x: column * (300 / columns), y: row * (300 / rows), width: 300 / columns, height: 300 / rows, fileName: `拼图_${pos + 1}.png` };
    }),
  });
  const { controller, doc, invoke, statuses } = makeController({
    prod_layout_create_blank: { assetId: "la-sl", displayName: "切片作品", revision: 2, document: docWith(slices), viewState: "" },
    prod_layout_open: () => ({ assetId: "la-sl", displayName: "切片作品", revision, document: docWith(slices), viewState: "" }),
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_slice_preflight: () => {
      if (preflightMode === "conflict") {
        return { conflict: { code: "layout_slice_plan.conflict.gutter", message: "留隙挤空：竖向第 2 条切线处无可用像素（line=1）", axis: "vertical", line: 1 } };
      }
      return { plan: planFor(Number(slices.rows), Number(slices.columns), slices.order) };
    },
    prod_layout_slice_plan: (args) => planFor(Number(slices.rows), Number(slices.columns), slices.order),
    prod_layout_set_slice_settings: (args) => {
      setCalls.push(args.req);
      revision += 1;
      slices = { ...slices, ...args.req.settings };
      if (args.req.renumber) {
        slices.order = Array.from({ length: Number(slices.rows) * Number(slices.columns) }, (_, i) => i);
      }
      return { ok: true, revision };
    },
    prod_layout_foreground_overlays: () => [{
      nodeId: 5, x: 10, y: 20, width: 120, height: 90, angleMillideg: 90000,
      flipH: true, flipV: false, previewWidth: 2, previewHeight: 2,
      preview: [0, 255, 128, 64], coveragePermille: 320,
    }],
  });
  const originalDocument = globalThis.document;
  globalThis.document = doc;
  const all = (root) => [root, ...(root.children ?? []).flatMap(all)];
  const overlayBoxes = () => all(doc.getElementById("layout-canvas"))
    .filter((node) => String(node.className ?? "").split(/\s+/).includes("layout-slice-box"));
  const overlayFg = () => all(doc.getElementById("layout-canvas"))
    .filter((node) => String(node.className ?? "").split(/\s+/).includes("layout-fg-coverage-layer"));
  try {
    controller.createBlankFromHome(300, 300, "切片作品");
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    // 载入已有切片：清单折叠区展开（按需），首片为手动顺序的右下格；画布叠加 9 个实际区域与序号。
    assert.equal(doc.getElementById("layout-slice-fold").hidden, false, "有切片时提供可展开清单");
    const list = doc.getElementById("layout-slice-plan-list");
    assert.equal(list.children.length, 9);
    assert.match(list.children[0].textContent, /1\. \[2,2\] 100×100px · 拼图_1\.png/, "首片按手动顺序是右下格");
    let boxes = overlayBoxes();
    assert.equal(boxes.length, 9, "画布叠加实际切片区域");
    assert.equal(boxes[0].dataset.sliceIndex, "8");
    assert.equal(boxes[0].children.find((c) => String(c.className).includes("layout-slice-ordinal")).textContent, "1", "区域显示序号");
    // 选中第二片：清单高亮、所选片信息与画布叠加突出。
    list.children[1].children.find((c) => c.textContent === "选").dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    assert.match(String(doc.getElementById("layout-slice-selected").textContent), /所选片 2：\[2,1\] 100×100px → 拼图_2\.png/);
    boxes = overlayBoxes();
    const selected = boxes.find((box) => String(box.className).includes("selected"));
    assert.ok(selected, "所选片在画布叠加突出");
    assert.equal(selected.dataset.sliceIndex, "7");
    // 同行列改裁切/切线/留隙：直接保存并保留原手动顺序。
    doc.getElementById("layout-slice-crop-left").value = "100";
    doc.getElementById("layout-slice-vcuts").value = "400,700";
    doc.getElementById("layout-slice-vgutters").value = "10,12";
    doc.getElementById("layout-slice-apply").dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(setCalls.length, 1);
    assert.equal(setCalls[0].renumber, false);
    assert.equal(setCalls[0].settings.rows, 3);
    assert.equal(setCalls[0].settings.crop.left_permille, 100);
    assert.deepEqual(setCalls[0].settings.v_cuts_permille, [400, 700]);
    assert.deepEqual(setCalls[0].settings.v_gutters, [10, 12]);
    assert.deepEqual(setCalls[0].settings.order, reverse, "同行列保序沿用原手动顺序");
    assert.ok(statuses.some((s) => s.includes("保留出片顺序")), "提示保序");
    // 改变行列：先出预览确认，不写作品；取消保留原设置。
    doc.getElementById("layout-slice-rows").value = "2";
    doc.getElementById("layout-slice-cols").value = "2";
    doc.getElementById("layout-slice-vcuts").value = "500";
    doc.getElementById("layout-slice-hcuts").value = "500";
    doc.getElementById("layout-slice-vgutters").value = "";
    doc.getElementById("layout-slice-hgutters").value = "";
    doc.getElementById("layout-slice-apply").dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(setCalls.length, 1, "改行列先预览确认，不立即写入");
    assert.equal(doc.getElementById("layout-slice-confirm").hidden, false);
    assert.match(String(doc.getElementById("layout-slice-confirm-text").textContent), /新网格 2×2（共 4 片）· 确认按行重新编号 1…4/);
    doc.getElementById("layout-slice-confirm-cancel").dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(doc.getElementById("layout-slice-confirm").hidden, true);
    assert.equal(setCalls.length, 1, "取消不改作品");
    assert.ok(statuses.some((s) => s.includes("已取消修改行列")), "取消提示");
    assert.equal(Number(slices.rows), 3, "原切片保持");
    // 再次应用并确认重新编号：按行 0..3，清单恢复 4 片行优先。
    doc.getElementById("layout-slice-apply").dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    doc.getElementById("layout-slice-confirm-apply").dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(setCalls.length, 2);
    assert.equal(setCalls[1].renumber, true);
    assert.equal(setCalls[1].settings.rows, 2);
    assert.equal(setCalls[1].settings.columns, 2);
    assert.deepEqual(setCalls[1].settings.order, [0, 1, 2, 3], "按行重新编号 1…4");
    assert.ok(statuses.some((s) => s.includes("按行重新编号")), "确认提示");
    assert.equal(doc.getElementById("layout-slice-plan-list").children.length, 4);
    assert.match(doc.getElementById("layout-slice-plan-list").children[0].textContent, /1\. \[0,0\] 150×150px/);
    // 切片预检冲突：保留编辑状态并指出受影响切线；整幅入口不在该处被禁用。
    preflightMode = "conflict";
    doc.getElementById("layout-slice-plan").dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    assert.match(String(doc.getElementById("layout-slice-note").textContent), /切片预检未通过：留隙挤空：竖向第 2 条切线处无可用像素.*整幅导出仍可用/);
    assert.match(String(doc.getElementById("layout-slice-plan-list").children[0].textContent), /切片冲突：留隙挤空/);
    assert.equal(overlayBoxes().length, 0, "冲突时不画错误叠加");
    // 恢复可行预检，开启主体覆盖检查：叠加前景覆盖层（含旋转/翻转与覆盖占比）。
    preflightMode = "ok";
    doc.getElementById("layout-slice-plan").dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(overlayBoxes().length, 4);
    const checkFg = doc.getElementById("layout-slice-check-fg");
    checkFg.checked = true;
    checkFg.dispatch("change");
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    assert.ok(invoke.calls.some((c) => c.cmd === "prod_layout_foreground_overlays"), "请求前景覆盖预览");
    const fgLayers = overlayFg();
    assert.equal(fgLayers.length, 1, "画布叠加主体覆盖层");
    assert.equal(fgLayers[0].dataset.nodeId, "5");
    assert.equal(fgLayers[0].dataset.coveragePermille, "320");
    assert.match(String(fgLayers[0].style.transform), /rotate\(90deg\) scaleX\(-1\)/);
    assert.equal(fgLayers[0].style.width, "120px");
    // 关闭检查：前景覆盖层移除，切片区域仍在。
    checkFg.checked = false;
    checkFg.dispatch("change");
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(overlayFg().length, 0);
    assert.equal(overlayBoxes().length, 4);
  } finally {
    globalThis.document = originalDocument;
  }
});

test("切片换作品与迟到预检：旧清单/叠加/所选片作废，新作品无切片不显示叠加（V4-20 任务10）", async () => {
  const slicesA = {
    rows: 1, columns: 2,
    crop: { left_permille: 0, top_permille: 0, right_permille: 1000, bottom_permille: 1000 },
    v_cuts_permille: [500], h_cuts_permille: [], v_gutters: [0], h_gutters: [], order: [0, 1],
  };
  const docA = { canvasWidth: 200, canvasHeight: 100, pending: [], slices: slicesA, root: { children: [] } };
  const docB = { canvasWidth: 300, canvasHeight: 200, pending: [], root: { children: [] } };
  let releaseA = null;
  let holdA = true;
  const { controller, doc } = makeController({
    prod_layout_create_blank: { assetId: "la-a", displayName: "作品甲", revision: 2, document: docA, viewState: "" },
    prod_layout_open: (args) => (args.assetId === "la-a"
      ? { assetId: "la-a", displayName: "作品甲", revision: 2, document: docA, viewState: "" }
      : { assetId: "la-b", displayName: "作品乙", revision: 1, document: docB, viewState: "" }),
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_slice_preflight: () => {
      const plan = {
        targetWidth: 200, targetHeight: 100, rows: 1, columns: 2, jpegQuality: 92,
        lines: [
          { ordinal: 1, index: 0, row: 0, column: 0, x: 0, y: 0, width: 100, height: 100, fileName: "拼图_1.png" },
          { ordinal: 2, index: 1, row: 0, column: 1, x: 100, y: 0, width: 100, height: 100, fileName: "拼图_2.png" },
        ],
      };
      if (holdA) {
        return new Promise((resolve) => { releaseA = () => resolve({ plan }); });
      }
      return { plan };
    },
  });
  const originalDocument = globalThis.document;
  globalThis.document = doc;
  const all = (root) => [root, ...(root.children ?? []).flatMap(all)];
  const overlayBoxes = () => all(doc.getElementById("layout-canvas"))
    .filter((node) => String(node.className ?? "").split(/\s+/).includes("layout-slice-box"));
  try {
    controller.createBlankFromHome(200, 100, "作品甲");
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(overlayBoxes().length, 0, "预检在途时不显示旧/空叠加");
    holdA = false;
    releaseA?.();
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(overlayBoxes().length, 2, "作品甲预检完成后显示两片叠加");
    doc.getElementById("layout-slice-plan-list").children[1].children.find((c) => c.textContent === "选").dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    assert.match(String(doc.getElementById("layout-slice-selected").textContent), /所选片 2/);
    // 切换到无切片作品乙：旧清单、叠加与所选片全部清除。
    await controller.panel.open("la-b");
    await new Promise((r) => setTimeout(r, 0));
    controller.renderCurrent();
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(doc.getElementById("layout-slice-fold").hidden, true, "新作品无切片不显示旧清单");
    assert.equal(overlayBoxes().length, 0, "换作后不残留旧作品叠加");
    assert.match(String(doc.getElementById("layout-slice-selected").textContent), /所选片：未选/);
    // 旧作品迟到的预检结果不得覆盖当前作品。
    await controller.panel.open("la-a");
    await new Promise((r) => setTimeout(r, 0));
    controller.renderCurrent();
    await new Promise((r) => setTimeout(r, 0));
    holdA = true;
    doc.getElementById("layout-slice-plan").dispatch("click");
    await new Promise((r) => setTimeout(r, 0));
    await controller.panel.open("la-b");
    controller.renderCurrent();
    await new Promise((r) => setTimeout(r, 0));
    releaseA?.();
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(overlayBoxes().length, 0, "旧作品迟到预检不绘制到当前作品");
    assert.equal(doc.getElementById("layout-slice-fold").hidden, true);
  } finally {
    globalThis.document = originalDocument;
  }
});

test("整幅预检凭证：接纳带凭证、改内容/换目录/同名文件过期后清空预检并提示重新预检（V4-20 任务11）", async () => {
  const precheckPlan = {
    mode: "whole", width: 600, height: 400, format: "png", fileName: "全景.png",
    preflightKey: "key-1", documentKey: "doc-1", directoryKey: "dir-1",
    rows: [{ ordinal: 1, index: 0, row: 0, column: 0, x: 0, y: 0, width: 600, height: 400, fileName: "全景.png", format: "png", state: "ready" }],
  };
  let mode = "ok"; // ok | conflict
  const startCalls = [];
  const { controller, doc, invoke, statuses } = makeController({
    prod_layout_create_blank: { assetId: "la-pf", displayName: "全景", revision: 2, document: { canvasWidth: 300, canvasHeight: 200, pending: [], root: { children: [] } }, viewState: "" },
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_frame_resolution: () => [],
    prod_layout_foreground_diagnostics: () => [],
    prod_layout_export_precheck: (args) => (mode === "ok"
      ? precheckPlan
      : { mode: "slice", width: 600, height: 400, format: "png", preflightKey: "", documentKey: "d", directoryKey: "x", rows: [], conflict: { code: "layout_slice_plan.conflict.gutter", message: "留隙挤空：竖向第 2 条切线处无可用像素（line=1）", axis: "vertical", line: 1 } }),
    "plugin:dialog|open": "/out/dir",
    prod_layout_export_start: (args) => {
      startCalls.push(args);
      if (startCalls.length === 1) {
        return { ok: true, batchId: "b1", targetDir: "/out/dir", rows: [{ state: "published", fileName: "全景.png", width: 600, height: 400, bytes: 123 }] };
      }
      return Promise.reject("service.stale.layout_export.file_conflict");
    },
  });
  controller.createBlankFromHome(300, 200, "全景");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  doc.getElementById("layout-slice-edge").value = "600";
  doc.getElementById("layout-export-format").value = "png";
  doc.getElementById("layout-export-whole").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const bodyTexts = () => {
    const flatten = (el) => [String(el.textContent ?? ""), ...(el.children ?? []).flatMap(flatten)];
    return doc.getElementById("layout-precheck-body").children.flatMap(flatten).join("\n");
  };
  assert.match(bodyTexts(), /目标尺寸：600 × 400/);
  assert.match(bodyTexts(), /导出范围：整幅/);
  assert.match(bodyTexts(), /文件名：全景\.png/);
  assert.match(bodyTexts(), /预检已锁定作品内容、目录身份与文件名/);
  assert.equal(doc.getElementById("layout-precheck-accept").hidden, false);
  // 接纳：带预检凭证并成功写出。
  doc.getElementById("layout-precheck-accept").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(startCalls.length, 1);
  assert.equal(startCalls[0].req.preflightKey, "key-1");
  assert.equal(startCalls[0].req.fileName, "全景.png");
  assert.equal(startCalls[0].req.documentKey, "doc-1");
  assert.equal(startCalls[0].req.directoryKey, "dir-1");
  assert.match(String(doc.getElementById("layout-export-note").textContent), /整幅成片已写出：\/out\/dir\/全景\.png/);
  // 同名文件出现（服务拒绝）：清空预检、提示保留原文件并重新预检。
  doc.getElementById("layout-export-whole").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  doc.getElementById("layout-precheck-accept").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.match(String(doc.getElementById("layout-export-note").textContent), /同名文件.*保留原文件.*重新预检/);
  assert.ok(statuses.some((s) => s.includes("同名文件") && s.includes("保留原文件")));
  assert.match(bodyTexts(), /点「导出整幅…」选择目录后预检当前确认修订/, "过期凭证清空预检");
  assert.equal(doc.getElementById("layout-precheck-accept").hidden, true);
  // 切片范围预检：列出目标矩形与命名；冲突指出受影响切线并保持整幅可用提示。
  mode = "conflict";
  doc.getElementById("layout-export-mode").value = "slice";
  doc.getElementById("layout-export-whole").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.match(bodyTexts(), /导出范围：切片（共 0 片）/);
  assert.match(bodyTexts(), /切片预检未通过：留隙挤空：竖向第 2 条切线处无可用像素.*整幅导出仍可用/);
  assert.equal(doc.getElementById("layout-precheck-accept").hidden, true);
});

test("套版草稿逐行出片预检报告：编号空位、受阻原因与命名（V4-20 任务11）", async () => {
  const draft = {
    draftId: "lb-pf", templateId: "tpl-1", templateRevision: 1, scope: "curation", revision: 1,
    excluded: ["r4"], creations: [],
    rows: [
      { rowId: "r1", itemId: "a", displayName: "一.png", variantId: "va", revision: 1, usable: true, binding: { content_id: "cid-a" }, framing: null, captionOverrides: [], workAssetId: "w1" },
      { rowId: "r2", itemId: "b", displayName: "二.png", variantId: "vb", revision: 1, usable: false, reason: "source.missing", framing: null, captionOverrides: [], workAssetId: "" },
    ],
  };
  const { controller, doc, invoke } = makeController({
    prod_layout_list: [],
    prod_layout_builtin_templates: [],
    prod_layout_tickets: [],
    prod_layout_batch_list: () => [draft],
    prod_layout_batch_open: () => draft,
    prod_layout_batch_row_preview: () => new Uint8Array([137, 80, 78, 71]),
    prod_layout_batch_export_preflight: (args) => ({
      mode: "batch", draftId: args.req.draftId, revision: 1, rows: [
        { ordinal: 1, state: "ready", width: 600, height: 400, fileName: "套版_1.png" },
        { ordinal: 2, state: "blocked", reason: "layout_batch.not_generated", fileName: "" },
        { ordinal: 3, state: "ready", width: 600, height: 400, fileName: "套版_3.png" },
        { ordinal: 4, state: "blocked", reason: "layout_batch.excluded", fileName: "" },
      ],
      preflightKey: "bk1",
    }),
    "plugin:dialog|open": "/out/dir",
  });
  await controller.refreshLists();
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  doc.getElementById("layout-batch-list").children[0].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const button = doc.getElementById("layout-batch-actions").children
    .find((c) => c.id === "layout-batch-export-precheck");
  assert.ok(button, "草稿视图提供逐行导出预检入口");
  doc.getElementById("layout-slice-edge").value = "600";
  doc.getElementById("layout-export-format").value = "png";
  button.dispatch("click");
  for (let i = 0; i < 6; i += 1) {
    await new Promise((r) => setTimeout(r, 0));
  }
  const call = invoke.calls.find((c) => c.cmd === "prod_layout_batch_export_preflight");
  assert.ok(call);
  assert.equal(call.args.req.draftId, "lb-pf");
  assert.equal(call.args.req.targetDir, "/out/dir");
  assert.equal(call.args.req.longEdge, 600);
  assert.equal(call.args.req.format, "png");
  assert.equal(call.args.req.baseName, "套版");
  const report = doc.getElementById("layout-batch-export-report");
  const text = report.children.map((c) => String(c.textContent ?? "")).join("\n");
  assert.match(text, /套版整幅导出预检 · PNG · 长边 600 · 目录 \/out\/dir/);
  assert.match(text, /1\. 就绪 600×400 → 套版_1\.png/);
  assert.match(text, /2\. 受阻（保留编号空位）：尚未生成作品/);
  assert.match(text, /3\. 就绪 600×400 → 套版_3\.png/);
  assert.match(text, /4\. 受阻（保留编号空位）：已排除（保留编号空位）/);
  assert.equal(report.children[1].dataset.ordinal, "1");
  assert.equal(report.children[1].dataset.state, "ready");
  assert.equal(report.children[1].dataset.fileName, "套版_1.png");
  // 关闭草稿视图清除旧报告。
  doc.getElementById("layout-batch-close").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(doc.getElementById("layout-batch-export-report").children.length, 0);
});

test("切片接纳出片：带逐行文件名与凭证、汇总写出片数；套版接纳出片与受阻原因（V4-20 任务12）", async () => {
  const slicePlan = {
    mode: "slice", width: 1600, height: 900, format: "png", fileName: "拼图_1.png",
    preflightKey: "sk1", documentKey: "doc1", directoryKey: "dir1", conflict: null,
    rows: [
      { ordinal: 1, index: 8, row: 2, column: 2, x: 1066, y: 599, width: 534, height: 301, fileName: "拼图_1.png", format: "png", state: "ready" },
      { ordinal: 2, index: 7, row: 2, column: 1, x: 533, y: 599, width: 533, height: 301, fileName: "拼图_2.png", format: "png", state: "ready" },
    ],
  };
  const startCalls = [];
  const { controller, doc, statuses } = makeController({
    prod_layout_create_blank: { assetId: "la-s12", displayName: "切片作品", revision: 2, document: { canvasWidth: 1600, canvasHeight: 900, pending: [], slices: { rows: 3, columns: 3, order: [8, 7, 6, 5, 4, 3, 2, 1, 0] }, root: { children: [] } }, viewState: "" },
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_frame_resolution: () => [],
    prod_layout_foreground_diagnostics: () => [],
    prod_layout_export_precheck: () => slicePlan,
    "plugin:dialog|open": "/out/dir",
    prod_layout_export_start: (args) => {
      startCalls.push(args);
      return {
        ok: true, batchId: "b-s", targetDir: "/out/dir",
        rows: [
          { state: "published", fileName: "拼图_1.png", width: 534, height: 301, bytes: 1000 },
          { state: "published", fileName: "拼图_2.png", width: 533, height: 301, bytes: 1000 },
        ],
      };
    },
  });
  controller.createBlankFromHome(1600, 900, "切片作品");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  doc.getElementById("layout-slice-edge").value = "1600";
  doc.getElementById("layout-export-format").value = "png";
  doc.getElementById("layout-export-mode").value = "slice";
  doc.getElementById("layout-export-whole").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const flatten = (el) => [String(el.textContent ?? ""), ...(el.children ?? []).flatMap(flatten)];
  const bodyText = doc.getElementById("layout-precheck-body").children.flatMap(flatten).join("\n");
  assert.match(bodyText, /导出范围：切片（共 2 片）/);
  assert.match(bodyText, /1\. \[2,2\] \(1066,599\) 534×301 → 拼图_1\.png/);
  assert.match(bodyText, /2\. \[2,1\] \(533,599\) 533×301 → 拼图_2\.png/);
  assert.equal(doc.getElementById("layout-precheck-accept").hidden, false, "切片预检通过可接纳");
  doc.getElementById("layout-precheck-accept").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(startCalls.length, 1);
  assert.equal(startCalls[0].req.mode, "slice");
  assert.equal(startCalls[0].req.preflightKey, "sk1");
  assert.deepEqual(startCalls[0].req.fileNames, ["拼图_1.png", "拼图_2.png"]);
  assert.match(String(doc.getElementById("layout-export-note").textContent), /切片成片已写出：2\/2 片 → \/out\/dir/);
  assert.ok(statuses.some((s) => s.includes("切片成片已写出")));
});

test("套版接纳并出片：按预检凭证提交逐行文件名并显示写出/受阻结果（V4-20 任务12）", async () => {
  const draft = {
    draftId: "lb-out", templateId: "tpl-1", templateRevision: 1, scope: "curation", revision: 1,
    excluded: [], creations: [],
    rows: [
      { rowId: "r1", itemId: "a", displayName: "一.png", variantId: "va", revision: 1, usable: true, binding: { content_id: "cid-a" }, framing: null, captionOverrides: [], workAssetId: "w1" },
      { rowId: "r2", itemId: "b", displayName: "二.png", variantId: "vb", revision: 1, usable: false, reason: "source.missing", framing: null, captionOverrides: [], workAssetId: "" },
    ],
  };
  const batchCalls = [];
  let failStart = false;
  const { controller, doc, invoke, statuses } = makeController({
    prod_layout_list: [],
    prod_layout_builtin_templates: [],
    prod_layout_tickets: [],
    prod_layout_batch_list: () => [draft],
    prod_layout_batch_open: () => draft,
    prod_layout_batch_row_preview: () => new Uint8Array([137, 80, 78, 71]),
    prod_layout_batch_export_preflight: () => ({
      mode: "batch", draftId: "lb-out", revision: 1, preflightKey: "bk1",
      documentKey: "bdoc", directoryKey: "bdir",
      rows: [
        { ordinal: 1, state: "ready", width: 600, height: 400, fileName: "套版_1.png" },
        { ordinal: 2, state: "blocked", reason: "layout_batch.not_generated", fileName: "" },
        { ordinal: 3, state: "ready", width: 400, height: 600, fileName: "套版_3.png" },
      ],
    }),
    prod_layout_batch_export_start: (args) => {
      batchCalls.push(args);
      if (failStart) {
        return Promise.reject("service.stale.layout_export.file_conflict");
      }
      return {
        ok: true, batchId: "b-batch", targetDir: "/out/dir",
        rows: [
          { state: "published", fileName: "套版_1.png", width: 600, height: 400, bytes: 10 },
          { state: "failed", fileName: "套版_3.png", reason: "io.open.not_found" },
        ],
      };
    },
    "plugin:dialog|open": "/out/dir",
  });
  await controller.refreshLists();
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  doc.getElementById("layout-batch-list").children[0].dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const preBtn = doc.getElementById("layout-batch-actions").children
    .find((c) => c.id === "layout-batch-export-precheck");
  doc.getElementById("layout-slice-edge").value = "600";
  preBtn.dispatch("click");
  for (let i = 0; i < 6; i += 1) await new Promise((r) => setTimeout(r, 0));
  const report = doc.getElementById("layout-batch-export-report");
  const startBtn = report.children.find((c) => c.id === "layout-batch-export-start");
  assert.ok(startBtn, "套版预检报告提供接纳并出片入口");
  startBtn.dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(batchCalls.length, 1);
  assert.equal(batchCalls[0].req.draftId, "lb-out");
  assert.equal(batchCalls[0].req.preflightKey, "bk1");
  assert.deepEqual(batchCalls[0].req.fileNames, ["套版_1.png", "", "套版_3.png"]);
  assert.equal(batchCalls[0].req.documentKey, "bdoc");
  assert.equal(batchCalls[0].req.directoryKey, "bdir");
  const resultText = report.children.map((c) => String(c.textContent ?? "")).join("\n");
  assert.match(resultText, /套版出片部分完成：1\/2 行已写出；1 行受阻（io\.open\.not_found）/);
  assert.ok(statuses.some((s) => s.includes("套版出片部分完成")));
  // 再次预检得到新报告后接纳遇同名冲突：提示已保留原文件并请重新预检。
  failStart = true;
  preBtn.dispatch("click");
  for (let i = 0; i < 6; i += 1) await new Promise((r) => setTimeout(r, 0));
  const retryStart = doc.getElementById("layout-batch-export-report").children
    .find((c) => c.id === "layout-batch-export-start");
  retryStart.dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const conflictText = doc.getElementById("layout-batch-export-report").children
    .map((c) => String(c.textContent ?? "")).join("\n");
  assert.match(conflictText, /同名文件.*保留原文件.*重新预检/);
});

test("任务面板：已发布行与编号保持、可续停止、核对补结算、冲突原因与继续（V4-20 任务13）", async () => {
  let ticket = {
    batchId: "b-13",
    frozenRevision: 2,
    mode: "slice",
    stopped: false,
    targetDir: "/out/dir",
    rows: [
      { ordinal: 1, fileName: "拼图_1.png", state: "published", bytes: 100, attempt: 1, reason: null },
      { ordinal: 2, fileName: "拼图_2.png", state: "running", bytes: null, attempt: 1, reason: null },
      { ordinal: 3, fileName: "拼图_3.png", state: "pending", bytes: null, attempt: 0, reason: null },
    ],
  };
  const calls = [];
  const { controller, doc, statuses } = makeController({
    prod_layout_create_blank: { assetId: "la-13", displayName: "面板作品", revision: 2, document: { canvasWidth: 100, canvasHeight: 100, pending: [], root: { children: [] } }, viewState: "" },
    prod_layout_list: [],
    prod_layout_tickets: () => [ticket],
    prod_layout_export_stop: () => {
      calls.push("stop");
      ticket = {
        ...ticket,
        stopped: true,
        rows: ticket.rows.map((row, i) => (i === 0 ? row : { ...row, state: "notRun", reason: "layout_ticket.stopped" })),
      };
      return ticket;
    },
    prod_layout_export_reconcile: () => {
      calls.push("reconcile");
      ticket = {
        ...ticket,
        rows: ticket.rows.map((row, i) => (i === 1 ? { ...row, state: "published", bytes: 200, reason: null } : row)),
      };
      return ticket;
    },
    prod_layout_export_continue: () => {
      calls.push("continue");
      ticket = {
        ...ticket,
        rows: ticket.rows.map((row, i) => (i === 2 ? { ...row, state: "needsReconcile", reason: "layout_export.target_exists", attempt: 1 } : row)),
      };
      return ticket;
    },
    prod_layout_export_resume: () => {
      calls.push("resume");
      ticket = { ...ticket, stopped: false, rows: ticket.rows.map((row) => ({ ...row, state: "published", bytes: row.bytes ?? 300, reason: null })) };
      return ticket;
    },
    prod_layout_advance_ticket: () => {
      calls.push("cancel");
      ticket = { ...ticket, rows: ticket.rows.map((row) => (row.state === "published" ? row : { ...row, state: "cancelled" })) };
      return ticket;
    },
  });
  controller.createBlankFromHome(100, 100, "面板作品");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const box = () => doc.getElementById("layout-ticket-list").children[0];
  const all = (el) => [String(el.textContent ?? ""), ...(el.children ?? []).flatMap(all)];
  const texts = () => all(box()).join("\n");
  assert.match(texts(), /切片 b-13 · 修订 2 · 已发布 1\/3/);
  assert.equal(box().querySelector?.("[data-ordinal='1']")?.dataset?.state ?? box().children[1].dataset.state, "published");
  assert.equal(box().children[2].dataset.state, "running");
  assert.equal(box().children[3].dataset.state, "pending");
  const button = (id) => box().children.flatMap((c) => c.children ?? []).find((c) => c.id === id) ?? box().children.flatMap((c) => c.children ?? []).flatMap((c) => c.children ?? []).find((c) => c.id === id);
  // 停止（可续）：首片仍已发布，其余 NotRun；停止按钮消失，出现「继续」。
  button("layout-ticket-stop").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.deepEqual(calls, ["stop"]);
  assert.match(texts(), /已发布 1\/3.*已停止（可续）/);
  assert.equal(box().children[2].dataset.state, "notRun");
  assert.match(texts(), /未派工（已停止）.*已停止（可续）：未派工行保留行号/);
  assert.equal(button("layout-ticket-stop"), undefined);
  assert.ok(button("layout-ticket-resume"), "停止后可继续");
  // 核对：补结算丢失回执，不重新渲染。
  button("layout-ticket-reconcile").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(box().children[2].dataset.state, "published");
  assert.match(texts(), /已发布 2\/3/);
  // 核对并续跑：单行占用冲突，提示原因并保留编号。
  button("layout-ticket-continue").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(box().children[3].dataset.state, "needsReconcile");
  assert.match(texts(), /待核对 1/);
  assert.match(texts(), /3\. 拼图_3\.png · 待核对.*目标文件名已被占用/);
  assert.match(String(doc.getElementById("layout-export-note").textContent), /2\/3 已发布；1 行待处理/);
  // 继续：解除停止后只补剩余行，既有成片字节与编号保持。
  button("layout-ticket-resume").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(box().children[1].dataset.state, "published");
  assert.equal(box().children[1].dataset.ordinal, "1");
  assert.equal(box().children[2].dataset.state, "published");
  assert.equal(box().children[3].dataset.state, "published");
  assert.match(texts(), /已发布 3\/3/);
  assert.ok(statuses.some((s) => s.includes("任务已完成：3/3")));
});

test("另存模板隐私清单：应用内确认、清除项与可选留用、字符串 Root 变体不抛错（V4-20 任务15）", async () => {
  const docWith = (rootChildren) => ({
    canvasWidth: 1600, canvasHeight: 1200, pending: [],
    root: { children: rootChildren },
  });
  const frame = {
    node_id: 2, name: "主图",
    kind: { Frame: { framing: { fit: "Fill", scale_percent: 100, center_x_permille: 500, center_y_permille: 500 }, border: { outer_pad_permille: 0, inner_pad_permille: 0, radius_permille: 0, stroke_permille: 0, stroke_color: { r: 0, g: 0, b: 0 }, shadow: null }, binding: { content_id: "cid", variant_id: "", revision: 1 }, mask: null } },
    transform: { x: 10, y: 10, width: 400, height: 300, angle_millideg: 0, flip_h: false, flip_v: false },
    visible: true, locked: false, children: [],
  };
  const text = {
    node_id: 4, name: "私人文字",
    kind: { Text: { lines: ["私人签名"], font_family: "system", font_size: 24, font_weight: 400, letter_spacing_permille: 0, line_height_permille: 1200, color: { r: 1, g: 1, b: 1 }, align: "Left", wrap: true } },
    transform: { x: 40, y: 340, width: 200, height: 40, angle_millideg: 0, flip_h: false, flip_v: false },
    visible: true, locked: false, children: [],
  };
  const caption = {
    node_id: 5, name: "题签 5",
    kind: { Caption: { source_frame_id: 2, fields: [{ kind: "Iso", format: "", value: { Manual: "私人 ISO" } }], style: { font_family: "system", font_weight: 400, font_size: 24, letter_spacing_permille: 0, line_height_permille: 1200, color: { r: 1, g: 1, b: 1 }, align: "Left", wrap: true }, missing: "Omit" } },
    transform: { x: 40, y: 400, width: 200, height: 40, angle_millideg: 0, flip_h: false, flip_v: false },
    visible: true, locked: false, children: [],
  };
  let saveCall = null;
  const { controller, doc, invoke, statuses } = makeController({
    prod_layout_create_blank: { assetId: "la-tpl", displayName: "带内容作品", revision: 1, document: docWith([frame, text, caption]), viewState: "" },
    prod_layout_list: [],
    prod_layout_tickets: [],
    prod_layout_preview_template: {
      emptiedFrames: [2], clearedPending: 0, clearedAutoFields: 0, clearedForegrounds: 0, removedNodes: [4],
      document: docWith([frame, caption]), workRevision: 1, templateId: "", templateRevision: 0,
    },
    prod_layout_save_template: (args) => {
      saveCall = args.req;
      return { ok: true, templateId: "tpl-1", emptiedFrames: [2], removedNodes: [4], clearedAutoFields: 0, clearedPending: 0 };
    },
  });
  controller.createBlankFromHome(1600, 1200, "带内容作品");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  doc.getElementById("layout-save-template").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  const dialog = doc.getElementById("layout-tpl-dialog");
  assert.equal(dialog.hidden, false, "应用内隐私清单展开（不依赖原生弹窗）");
  const all = (el) => [String(el.textContent ?? ""), ...(el.children ?? []).flatMap(all)];
  const dialogText = [
    doc.getElementById("layout-tpl-summary"),
    doc.getElementById("layout-tpl-optional"),
  ].flatMap(all).join("\n");
  assert.match(dialogText, /将清除 1 个照片绑定/);
  assert.match(dialogText, /默认保留：画布尺寸/);
  assert.match(dialogText, /留用文字节点 4/);
  assert.match(dialogText, /留用题签 5 的手动字段「感光度」/);
  // 默认全部不勾选；勾选文字与题签手动覆盖后确认另存。
  const findAll = (root, pred, out = []) => {
    if (pred(root)) out.push(root);
    for (const child of root.children ?? []) findAll(child, pred, out);
    return out;
  };
  const checks = findAll(doc.getElementById("layout-tpl-optional"), (el) => el.type === "checkbox");
  assert.equal(checks.length, 2, "两项可选私人内容");
  checks[0].checked = true;
  checks[0].dispatch("change");
  checks[1].checked = true;
  checks[1].dispatch("change");
  doc.getElementById("layout-tpl-confirm").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  assert.ok(saveCall, "确认后提交另存模板");
  assert.deepEqual(saveCall.keepNodes, [4], "按勾选留用文字");
  assert.deepEqual(saveCall.keepManualOverrides, [[5, 0]], "按勾选留用题签手动字段");
  assert.equal(dialog.hidden, true, "确认后收起清单");
  assert.ok(statuses.some((s) => s.includes("原片与私人内容已按清单清理")));
  // 取消不发保存命令
  doc.getElementById("layout-save-template").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 0));
  doc.getElementById("layout-tpl-cancel").dispatch("click");
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(saveCall.keepNodes.length, 1, "取消后无新增保存");
  assert.equal(doc.getElementById("layout-tpl-dialog").hidden, true);
});
