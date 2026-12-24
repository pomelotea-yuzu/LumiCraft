import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createPhotoSetView } from "../../src/culling/photo_set_view.js";
import { createSetState, focusMember, setPreviewCenter } from "../../src/culling/photo_set_state.js";

const HTML = readFileSync(new URL("../../src/production.html", import.meta.url), "utf8");

class FakeClassList {
  constructor() { this.set = new Set(); }
  add(...names) { for (const n of names) if (n) this.set.add(n); }
  remove(...names) { for (const n of names) this.set.delete(n); }
  contains(name) { return this.set.has(name); }
}

class FakeEl {
  constructor(doc, tag = "div", id = "") {
    this.doc = doc;
    this.tagName = String(tag).toUpperCase();
    this.id = id;
    this.children = [];
    this.parent = null;
    this.attributes = {};
    this.dataset = {};
    this.style = {};
    this.listeners = {};
    this.classList = new FakeClassList();
    this.textContent = "";
    this.title = "";
    this.type = "";
    this.name = "";
    this.value = "";
    this.checked = false;
    this.disabled = false;
    this.hidden = false;
    this.tabIndex = -1;
    this.draggable = false;
    this.src = "";
    this.alt = "";
    this.isConnected = true;
    this.className = "";
  }
  append(...items) {
    for (const item of items) {
      if (item instanceof FakeEl) {
        item.parent = this;
        this.children.push(item);
      }
    }
  }
  replaceChildren(...items) {
    const detach = (node) => {
      node.isConnected = false;
      node.parent = null;
      for (const child of node.children) detach(child);
    };
    for (const old of this.children) detach(old);
    this.children = [];
    this.append(...items);
  }
  setAttribute(name, value) {
    this.attributes[name] = String(value);
    if (name === "class") this.className = String(value);
    if (name === "id") { this.id = String(value); this.doc.byId.set(this.id, this); }
  }
  getAttribute(name) { return this.attributes[name] ?? null; }
  removeAttribute(name) {
    delete this.attributes[name];
    if (name === "src") this.src = "";
  }
  addEventListener(type, handler) { (this.listeners[type] ??= []).push(handler); }
  removeEventListener(type, handler) {
    const list = this.listeners[type];
    if (!list) return;
    this.listeners[type] = list.filter((h) => h !== handler);
  }
  dispatch(type, event = {}) {
    const ev = {
      target: this,
      currentTarget: this,
      preventDefault() {},
      stopPropagation() {},
      ...event,
    };
    for (const handler of [...(this.listeners[type] ?? [])]) handler(ev);
    return ev;
  }
  focus() { this.doc.activeElement = this; }
  isDisabled() { return Boolean(this.disabled); }
  remove() {
    if (this.parent) this.parent.children = this.parent.children.filter((c) => c !== this);
    this.parent = null;
    this.isConnected = false;
  }
  getBoundingClientRect() {
    const index = this.parent?.children.indexOf(this) ?? 0;
    return { left: index * 120, top: 0, width: 100, height: 100, right: index * 120 + 100, bottom: 100 };
  }
  matches(sel) {
    if (sel.startsWith(".")) return this.classList.contains(sel.slice(1)) || String(this.className).split(/\s+/).includes(sel.slice(1));
    if (sel === "img") return this.tagName === "IMG";
    if (sel === "button") return this.tagName === "BUTTON";
    const dm = /^\[data-member-id="(.+)"\]$/.exec(sel);
    if (dm) return this.dataset.memberId === dm[1].replace(/\\/g, "");
    return false;
  }
  descendants() {
    const out = [];
    const walk = (node) => {
      for (const child of node.children) {
        out.push(child);
        walk(child);
      }
    };
    walk(this);
    return out;
  }
  querySelector(sel) {
    return this.descendants().find((child) => child.matches(sel)) ?? null;
  }
  querySelectorAll(sel) {
    return this.descendants().filter((child) => child.matches(sel));
  }
  closest(sel) {
    let cur = this;
    while (cur) {
      if (cur.matches(sel)) return cur;
      cur = cur.parent;
    }
    return null;
  }
}

function fakeDoc() {
  const doc = {
    byId: new Map(),
    created: [],
    activeElement: null,
    listeners: {},
    createElement(tag) { const el = new FakeEl(doc, tag); doc.created.push(el); return el; },
    getElementById(id) {
      for (let i = doc.created.length - 1; i >= 0; i -= 1) {
        const el = doc.created[i];
        if (el.id === id && el.isConnected) return el;
      }
      for (const el of doc.byId.values()) {
        if (!el.isConnected) continue;
        if (el.id === id) return el;
        const hit = el.descendants().find((child) => child.id === id && child.isConnected);
        if (hit) return hit;
      }
      return null;
    },
    querySelectorAll(sel) {
      if (sel === ".set-per-page") return doc.perPageButtons;
      return [];
    },
    addEventListener(type, handler) { (doc.listeners[type] ??= []).push(handler); },
  };
  for (const match of HTML.matchAll(/id="([^"]+)"/g)) {
    const el = new FakeEl(doc, "div", match[1]);
    doc.byId.set(match[1], el);
  }
  doc.perPageButtons = [1, 4, 9, 16].map((count) => {
    const btn = new FakeEl(doc, "button");
    btn.dataset.count = String(count);
    return btn;
  });
  return doc;
}

function deferred() {
  let resolve; let reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

function setup(overrides = {}) {
  const doc = fakeDoc();
  const calls = [];
  const view = createPhotoSetView({
    document: doc,
    window: {
      CSS: { escape: (v) => v.replace(/["\\]/g, "\\$&") },
      addEventListener: () => {},
      setTimeout: (fn) => { fn(); return 0; },
    },
    invoke: async () => new Uint8Array([1, 2, 3]),
    openTopLayer: () => {},
    closeTopLayer: () => {},
    onCreateScope: (scope) => calls.push(["scope", scope]),
    onCreateChooseSide: (key, photoId) => calls.push(["side", key, photoId]),
    onCreate: (name) => calls.push(["create", name]),
    onOpenSet: (setId) => calls.push(["openSet", setId]),
    onCloseList: () => {},
    onNameChange: (name) => calls.push(["name", name]),
    onPreviewMode: (mode) => calls.push(["mode", mode]),
    onPageStep: (delta) => calls.push(["pageStep", delta]),
    onPageLayout: (op) => calls.push(["layout", op]),
    onSelectMember: (id) => calls.push(["select", id]),
    onOpenInspect: (id) => calls.push(["inspect", id]),
    onInspectOriginal: (v) => calls.push(["inspectOriginal", v]),
    onInspectCenter: (center) => calls.push(["center", center]),
    onInspectReset: () => calls.push(["resetCenter"]),
    onInspectCancel: () => calls.push(["inspectCancel"]),
    onInspectClose: () => calls.push(["inspectClose"]),
    onMoveMember: (from, to) => calls.push(["move", from, to]),
    onMoveBy: (id, delta) => calls.push(["moveBy", id, delta]),
    onMovePage: (id, dir) => calls.push(["movePage", id, dir]),
    onMoveEdge: (id, edge) => calls.push(["moveEdge", id, edge]),
    onRemoveMember: (id) => calls.push(["remove", id]),
    onOpenVersions: (id) => calls.push(["versions", id]),
    onChooseVariant: (id, variantId, meta) => calls.push(["chooseVariant", id, variantId, meta]),
    onCloseVersions: () => calls.push(["closeVersions"]),
    onOpenCandidate: (mode, id) => calls.push(["openCandidate", mode, id]),
    onCandidateCancel: () => calls.push(["candidateCancel"]),
    onCandidateConfirm: (selected, context) => calls.push(["candidateConfirm", selected, context]),
    onPickExternalFiles: () => calls.push(["pickExternal"]),
    onSave: () => calls.push(["save"]),
    onSync: () => calls.push(["sync"]),
    onExport: () => calls.push(["export"]),
    onLayout: () => calls.push(["layoutHandoff"]),
    onEditMember: (id) => calls.push(["editMember", id]),
    onRelinkMember: (id) => calls.push(["relink", id]),
    onDeleteRequest: () => calls.push(["deleteRequest"]),
    onDeleteConfirm: () => calls.push(["deleteConfirm"]),
    onDeleteCancel: () => calls.push(["deleteCancel"]),
    onCloseEdit: () => calls.push(["closeEdit"]),
    onLeaveChoice: (choice) => calls.push(["leave", choice]),
    onRetryPreview: (key) => calls.push(["retry", key]),
    onLayoutConfirm: (rows) => calls.push(["layoutConfirm", rows]),
    onLayoutCancel: () => calls.push(["layoutCancel"]),
    onReloadConflict: () => calls.push(["reloadConflict"]),
    onOriginalChoice: (choice) => calls.push(["originalChoice", choice]),
    ...overrides,
  });
  return { doc, view, calls };
}

const member = (id, name, extra = {}) => ({
  memberId: id, path: `/tmp/${name}`, sha256: `sha-${id}`, displayName: name,
  variantId: "", variantName: "原片", variantToken: "", relPath: null,
  previewCenter: null, candidateRef: null, replaced: false, origin: "saved",
  originalPath: `/tmp/${name}`, originalSha256: `sha-${id}`, originalDisplayName: name,
  originalVariantId: "", originalPreviewCenter: null,
  ...extra,
});

const meta = (over = {}) => ({
  source: "saved_version", variantId: "", variantName: "暖调", revision: 2, revisionToken: "t2",
  displayName: "a.jpg", sha256: "sha-a", effectiveWidth: 2000, effectiveHeight: 1000,
  outputWidth: 384, outputHeight: 192, previewCenter: null, rawEmbedded: false, limitedReason: null,
  ...over,
});

function editModel(state, extra = {}) {
  return {
    state,
    previewStates: {},
    inspect: null,
    inspectState: null,
    inspectMeta: null,
    versions: null,
    deleteOpen: false,
    leaveOpen: false,
    originalChoice: false,
    conflict: false,
    dirty: false,
    busy: false,
    note: "",
    ...extra,
  };
}

test("创建确认：显示范围计数、小图占位、取用侧与空范围提示", () => {
  const { doc, view, calls } = setup();
  view.openList();
  view.renderCreate({
    scope: "selected",
    items: [{
      key: "raw-1", photoId: "raw-1", name: "B.NEF", side: "RAW",
      sides: [
        { photoId: "raw-1", name: "B.NEF", side: "RAW" },
        { photoId: "jpg-1", name: "B.JPG", side: "JPEG" },
      ],
      hidden: true, failed: false, reason: null,
    }],
    count: 1,
    hiddenCount: 1,
    hiddenNote: "1 张已勾选照片被当前筛选隐藏",
    emptyReason: null,
    selectedCount: 1,
    starredCount: 2,
    choices: {},
    workspaceId: "w1",
    note: "",
  });
  const preview = doc.getElementById("photo-set-create-preview");
  assert.equal(preview.children.length, 1);
  const row = preview.children[0];
  assert.equal(row.dataset.photoId, "raw-1");
  assert.equal(row.querySelector(".ps-name").textContent, "B.NEF");
  assert.match(doc.getElementById("photo-set-create-count").textContent, /1 张/);
  assert.match(doc.getElementById("photo-set-create-count").textContent, /隐藏/);
  const sideButtons = row.querySelectorAll("button");
  assert.equal(sideButtons.length, 2);
  sideButtons[1].dispatch("click");
  assert.deepEqual(calls.at(-1), ["side", "raw-1", "jpg-1"]);
  doc.getElementById("photo-set-scope-starred").dispatch("click");
  assert.deepEqual(calls.at(-1), ["scope", "starred"]);
  doc.getElementById("photo-set-name").value = "小屏组";
  doc.getElementById("photo-set-create").dispatch("click");
  assert.deepEqual(calls.at(-1), ["create", "小屏组"]);
  // 空范围提示
  view.renderCreate({
    scope: "starred", items: [], count: 0, hiddenCount: 0, hiddenNote: "",
    emptyReason: "还没有精选照片。先给照片标记精选（2），或切换到「勾选」范围。",
    selectedCount: 0, starredCount: 0, choices: {}, workspaceId: "w1",
  });
  assert.match(doc.getElementById("photo-set-create-count").textContent, /还没有精选/);
  assert.equal(doc.getElementById("photo-set-create").disabled, true);
});

test("编排视图：小屏排列、卡片信息、预览状态与取景取消", () => {
  const { doc, view, calls } = setup();
  const members = Array.from({ length: 10 }, (_, i) => member(`m${i + 1}`, `${i + 1}.jpg`));
  let state = createSetState({
    setId: "s1", displayName: "组", revision: 2, previewMode: "small_square", members,
  });
  state = focusMember(state, "m1");
  view.openEdit();
  view.renderEdit(editModel(state, {
    previewStates: {
      m1: { status: "ready", url: "blob:1", meta: meta({ sha256: "sha-m1" }), requestKey: "k1" },
      m2: { status: "temporary", label: "预览暂时不可用 · 点击重试", retry: true, code: "service.budget.x" },
    },
    dirty: true,
    note: "有未保存的修改",
  }));
  const grid = doc.getElementById("photo-set-grid");
  assert.equal(grid.children.length, 9, "第一页九张");
  assert.equal(grid.style.gridTemplateColumns, "repeat(3, minmax(0, 1fr))");
  assert.match(doc.getElementById("photo-set-page").textContent, /第 1\/2 页/);
  const firstCard = grid.children[0];
  assert.equal(firstCard.dataset.ordinal, "1");
  assert.equal(firstCard.querySelector(".ps-card-name").textContent, "1.jpg");
  assert.equal(firstCard.querySelector(".ps-card-version").textContent, "原片");
  const firstImg = firstCard.querySelector("img");
  assert.equal(firstImg.src, "blob:1");
  assert.equal(firstImg.style.objectFit, "cover");
  assert.equal(grid.children[1].querySelector(".ps-card-status").textContent, "预览暂时不可用 · 点击重试");
  assert.equal(doc.getElementById("photo-set-draft-state").textContent, "有未保存的修改");
  // 点击卡片：选中并打开取景
  firstCard.dispatch("click");
  assert.deepEqual(calls.at(-2), ["select", "m1"]);
  assert.deepEqual(calls.at(-1), ["inspect", "m1"]);
  // 换页与模式
  doc.getElementById("photo-set-edit-next").dispatch("click");
  assert.deepEqual(calls.at(-1), ["pageStep", 1]);
  doc.getElementById("set-preview-original").dispatch("click");
  assert.deepEqual(calls.at(-1), ["mode", "small_original"]);
  // 取景检查：原比例开关、滑块与取消
  state = focusMember(state, "m1");
  view.renderEdit(editModel(state, {
    inspect: {
      memberId: "m1", memberName: "1.jpg", variantLabel: "原片", originalMode: false,
      center: null, note: "",
    },
    inspectState: { status: "ready", url: "blob:inspect", meta: meta({ sha256: "sha-m1" }), requestKey: "ki" },
    inspectMeta: meta({ sha256: "sha-m1" }),
  }));
  const panel = doc.getElementById("photo-set-inspect");
  assert.equal(panel.hidden, false);
  assert.equal(doc.getElementById("photo-set-inspect-img").hidden, false);
  assert.equal(doc.getElementById("photo-set-inspect-x").disabled, false, "横图可水平取景");
  assert.equal(doc.getElementById("photo-set-inspect-y").disabled, true);
  const xSlider = doc.getElementById("photo-set-inspect-x");
  xSlider.value = "0.75";
  doc.getElementById("photo-set-inspect-y").value = "0.5";
  xSlider.dispatch("input");
  assert.equal(calls.at(-1)[0], "center");
  assert.equal(calls.at(-1)[1][0], 0.75);
  doc.getElementById("photo-set-inspect-original").dispatch("click");
  assert.deepEqual(calls.at(-1), ["inspectOriginal", true]);
  doc.getElementById("photo-set-inspect-reset").dispatch("click");
  assert.deepEqual(calls.at(-1), ["resetCenter"]);
  doc.getElementById("photo-set-inspect-close").dispatch("click");
  assert.deepEqual(calls.at(-1), ["inspectCancel"]);
  // RAW 内嵌参考不可调整取景
  view.renderEdit(editModel(state, {
    inspect: {
      memberId: "m1", memberName: "1.jpg", variantLabel: "原片", originalMode: false,
      center: null, note: "",
    },
    inspectState: {
      status: "ready", url: "blob:raw", requestKey: "kr",
      meta: meta({ sha256: "sha-m1", source: "embedded_preview", rawEmbedded: true, limitedReason: "内嵌" }),
    },
    inspectMeta: meta({ sha256: "sha-m1", source: "embedded_preview", rawEmbedded: true }),
  }));
  assert.match(doc.getElementById("photo-set-inspect-note").textContent, /内嵌/);
  assert.equal(doc.getElementById("photo-set-inspect-x").disabled, true);
  assert.equal(doc.getElementById("photo-set-inspect-reset").disabled, true);
});

test("动作栏边界禁用、拖动插入与取消释放保留原序", () => {
  const { doc, view, calls } = setup();
  const members = Array.from({ length: 10 }, (_, i) => member(`m${i + 1}`, `${i + 1}.jpg`));
  let state = createSetState({ setId: "s1", displayName: "组", revision: 1, previewMode: "small_square", members });
  state = focusMember(state, "m2");
  view.renderEdit(editModel(state));
  assert.equal(doc.getElementById("ps-act-up").disabled, false);
  assert.equal(doc.getElementById("ps-act-down").disabled, false);
  assert.equal(doc.getElementById("ps-act-start").disabled, false);
  assert.equal(doc.getElementById("ps-act-end").disabled, false);
  assert.equal(doc.getElementById("ps-act-prev-page").disabled, true, "第一页不能再移到上页");
  assert.equal(doc.getElementById("ps-act-next-page").disabled, false);
  doc.getElementById("ps-act-next-page").dispatch("click");
  assert.deepEqual(calls.at(-1), ["movePage", "m2", 1]);
  doc.getElementById("ps-act-end").dispatch("click");
  assert.deepEqual(calls.at(-1), ["moveEdge", "m2", "end"]);
  // 选中首项时上移/组首禁用
  state = focusMember(state, "m1");
  view.renderEdit(editModel(state));
  assert.equal(doc.getElementById("ps-act-up").disabled, true);
  assert.equal(doc.getElementById("ps-act-start").disabled, true);
  // 末项下移/组尾禁用（第 2 页的 m10）
  state = focusMember(state, "m10");
  view.renderEdit(editModel(state));
  assert.equal(doc.getElementById("ps-act-down").disabled, true);
  assert.equal(doc.getElementById("ps-act-end").disabled, true);
  assert.equal(doc.getElementById("ps-act-prev-page").disabled, false);
  // 回到第一页拖拽：m1(0) 拖到 m3(2) 之后（槽 3）→ 最终下标 2
  state = focusMember(state, "m1");
  view.renderEdit(editModel(state));
  const grid = doc.getElementById("photo-set-grid");
  const cards = grid.children;
  assert.equal(cards.length, 9);
  cards[0].dispatch("dragstart", { dataTransfer: { setData() {}, effectAllowed: "" } });
  const rect2 = cards[2].getBoundingClientRect();
  const afterX = rect2.left + rect2.width - 5;
  cards[2].dispatch("dragover", { clientX: afterX, clientY: 50 });
  assert.equal(cards[2].classList.contains("drop-after"), true);
  cards[2].dispatch("drop", { clientX: afterX, clientY: 50 });
  assert.deepEqual(calls.at(-1), ["move", 0, 2]);
  // 越界释放/取消不改序
  const before = calls.length;
  cards[0].dispatch("dragstart", { dataTransfer: { setData() {} } });
  cards[0].dispatch("dragend", {});
  assert.equal(calls.length, before);
});

test("版本清单、候选选择、删除确认、离场与排版核对清单", () => {
  const { doc, view, calls } = setup();
  const members = Array.from({ length: 10 }, (_, i) => member(`m${i + 1}`, `${i + 1}.jpg`, {
    variantId: i === 0 ? "v1" : "",
    variantName: i === 0 ? "暖调" : "原片",
    variantToken: i === 0 ? "tok" : "",
  }));
  let state = createSetState({ setId: "s1", displayName: "组名", revision: 2, previewMode: "small_square", members });
  state = focusMember(state, "m1");
  view.renderEdit(editModel(state));
  assert.equal(doc.getElementById("photo-set-edit-name").value, "组名");
  // 版本清单：原片 + 已保存版本，选非当前版
  view.openVersions({
    memberId: "m1", memberName: "1.jpg", variantId: "v1", verified: true, reason: null,
    variants: [
      { variantId: "v1", name: "暖调", revision: 2, revisionToken: "tok", current: true },
      { variantId: "v2", name: "冷调", revision: 1, revisionToken: "tok2", current: false },
    ],
    loading: false, note: "",
  });
  const versionRows = doc.getElementById("photo-set-versions-list").children;
  assert.equal(versionRows.length, 3);
  assert.match(versionRows[1].children[0].textContent, /暖调/);
  assert.match(versionRows[2].children[0].textContent, /非当前版/);
  versionRows[2].children[1].dispatch("click");
  assert.deepEqual(calls.at(-1), ["chooseVariant", "m1", "v2", { name: "冷调", token: "tok2" }]);
  doc.getElementById("photo-set-versions-close").dispatch("click");
  assert.deepEqual(calls.at(-1), ["closeVersions"]);
  // 候选选择：追加可多选，替换为单选
  view.openCandidate("add", null, [
    { key: "ws:p1", source: "workspace", photoId: "p1", name: "x.jpg", side: "JPEG" },
  ]);
  view.addCandidateOptions([
    { key: "ext:ref1", source: "external", refId: "ref1", path: "/x/y.png", sha256: "s", name: "y.png", side: "PNG" },
  ]);
  const candidateList = doc.getElementById("photo-set-candidate-list");
  assert.equal(candidateList.children.length, 2);
  // 系统选文件加入的新候选自动勾选；再勾选工作区候选
  const checkboxes = candidateList.children.map((row) => row.children[0]);
  assert.equal(checkboxes[1].checked, true);
  checkboxes[0].checked = true;
  checkboxes[0].dispatch("change");
  doc.getElementById("photo-set-candidate-confirm").dispatch("click");
  const confirmCall = calls.at(-1);
  assert.equal(confirmCall[0], "candidateConfirm");
  assert.deepEqual(confirmCall[1].map((o) => o.key), ["ws:p1", "ext:ref1"]);
  assert.deepEqual(confirmCall[2], { mode: "add", memberId: null });
  view.openCandidate("replace", "m2", [
    { key: "ws:p1", source: "workspace", photoId: "p1", name: "x.jpg", side: "JPEG" },
  ]);
  assert.equal(doc.getElementById("photo-set-candidate-list").children[0].children[0].type, "radio");
  doc.getElementById("photo-set-candidate-cancel").dispatch("click");
  assert.deepEqual(calls.at(-1), ["candidateCancel"]);
  // 删除确认与未保存离场
  view.renderEdit(editModel(state, { deleteOpen: true, leaveOpen: true, originalChoice: true, conflict: true, note: "冲突" }));
  assert.equal(doc.getElementById("photo-set-delete-panel").hidden, false);
  assert.match(doc.getElementById("photo-set-delete-text").textContent, /组名/);
  assert.match(doc.getElementById("photo-set-delete-text").textContent, /原片、标记、编辑版本和其他组图会保留/);
  assert.equal(doc.getElementById("photo-set-leave-panel").hidden, false);
  assert.equal(doc.getElementById("photo-set-original-panel").hidden, false);
  assert.equal(doc.getElementById("photo-set-reload").hidden, false);
  doc.getElementById("photo-set-leave-save").dispatch("click");
  assert.deepEqual(calls.at(-1), ["leave", "save"]);
  doc.getElementById("photo-set-leave-discard").dispatch("click");
  assert.deepEqual(calls.at(-1), ["leave", "discard"]);
  doc.getElementById("photo-set-leave-stay").dispatch("click");
  assert.deepEqual(calls.at(-1), ["leave", "stay"]);
  doc.getElementById("photo-set-delete-confirm").dispatch("click");
  assert.deepEqual(calls.at(-1), ["deleteConfirm"]);
  doc.getElementById("photo-set-delete-cancel").dispatch("click");
  assert.deepEqual(calls.at(-1), ["deleteCancel"]);
  // 排版核对清单：无身份旧成员保留在清单不可选，容量不足提示并阻止超量确认
  view.openLayoutPanel({
    setId: "s1", revision: 2, assetId: "a1", assetRevision: 3, pendingCount: 255, remaining: 1,
    capacity: 256, importableCount: 2,
    rows: [
      { ordinal: 1, memberId: "m1", displayName: "1.jpg", variantId: "v1", variantName: "暖调", variantToken: "tok", revision: 2, contentId: "sha-m1", importable: true, usable: true, reason: null },
      { ordinal: 2, memberId: "m2", displayName: "2.jpg", variantId: "", variantName: "原片", variantToken: "", revision: 0, contentId: "sha-m2", importable: true, usable: true, reason: null },
      { ordinal: 3, memberId: "m3", displayName: "3.jpg", variantId: "", variantName: "原片", variantToken: "", revision: 0, contentId: "", importable: false, usable: false, reason: "photo_set.member_unverified" },
    ],
  });
  const layoutRows = doc.getElementById("photo-set-layout-list").children;
  assert.equal(layoutRows.length, 3);
  assert.equal(layoutRows[0].children[0].checked, true, "默认按组序选余量内前一项");
  assert.equal(layoutRows[1].children[0].checked, false);
  assert.equal(layoutRows[2].children[0].disabled, true, "无可信身份旧成员不可带入");
  assert.match(doc.getElementById("photo-set-layout-note").textContent, /余量 1 张/);
  // 选中两项超出余量 → 确认禁用并提示
  layoutRows[1].children[0].checked = true;
  layoutRows[1].children[0].dispatch("change");
  assert.equal(doc.getElementById("photo-set-layout-confirm").disabled, true);
  assert.match(doc.getElementById("photo-set-layout-note").textContent, /超过余量/);
  layoutRows[1].children[0].checked = false;
  layoutRows[1].children[0].dispatch("change");
  doc.getElementById("photo-set-layout-confirm").dispatch("click");
  const layoutCall = calls.at(-1);
  assert.equal(layoutCall[0], "layoutConfirm");
  assert.deepEqual(layoutCall[1].map((row) => row.memberId), ["m1"]);
  doc.getElementById("photo-set-layout-cancel").dispatch("click");
  assert.deepEqual(calls.at(-1), ["layoutCancel"]);
});

test("预览状态更新只改对应卡片，临时失败可重试，过时版本显示刷新入口", () => {
  const { doc, view, calls } = setup();
  const state = createSetState({
    setId: "s1", displayName: "组", revision: 1, previewMode: "small_square",
    members: [member("m1", "1.jpg"), member("m2", "2.jpg")],
  });
  view.renderEdit(editModel(state));
  const grid = doc.getElementById("photo-set-grid");
  const card1 = grid.children[0];
  view.applyPreviewState("m1", { status: "ready", url: "blob:1", meta: meta({ sha256: "sha-m1" }), requestKey: "k" });
  assert.equal(card1.querySelector("img").src, "blob:1");
  assert.equal(card1.querySelector("img").hidden, false);
  assert.equal(card1.querySelector(".ps-card-status").textContent, "已保存版本 r2");
  view.applyPreviewState("m1", { status: "temporary", label: "预览暂时不可用 · 点击重试", retry: true, code: "service.budget.x" });
  assert.equal(card1.querySelector("img").hidden, true);
  assert.equal(card1.querySelector(".ps-retry").textContent, "重试");
  card1.querySelector(".ps-retry").dispatch("click", { stopPropagation() {} });
  assert.deepEqual(calls.at(-1), ["retry", "m1"]);
  view.applyPreviewState("m2", { status: "stale", label: "版本已更新 · 刷新后重看", code: "service.stale.photo_set.variant_updated" });
  const refresh = grid.children[1].querySelector(".ps-retry");
  assert.equal(refresh.textContent, "刷新版本");
  refresh.dispatch("click", { stopPropagation() {} });
  assert.deepEqual(calls.at(-1), ["versions", "m2"]);
  view.applyPreviewState("m1", {
    status: "ready", url: "blob:raw", requestKey: "kraw",
    meta: meta({ sha256: "sha-m1", source: "embedded_preview", rawEmbedded: true }),
  });
  assert.equal(card1.querySelector(".ps-card-status").textContent, "RAW 内嵌参考 · 非指定版本");
});

test("翻页、换取景和关闭时释放旧预览图像引用", () => {
  const { doc, view } = setup();
  const state = createSetState({
    setId: "s1", displayName: "组", revision: 2, previewMode: "small_square",
    members: [member("m1", "1.jpg"), member("m2", "2.jpg")],
  });
  view.openEdit();
  view.renderEdit(editModel(state, {
    previewStates: {
      m1: { status: "ready", url: "blob:m1", meta: meta({ sha256: "sha-m1" }), requestKey: "k1" },
      m2: { status: "ready", url: "blob:m2", meta: meta({ sha256: "sha-m2" }), requestKey: "k2" },
    },
    inspect: {
      memberId: "m1", memberName: "1.jpg", variantLabel: "原片", originalMode: false,
      center: null, note: "",
    },
    inspectState: { status: "ready", url: "blob:inspect", meta: meta({ sha256: "sha-m1" }), requestKey: "ki" },
    inspectMeta: meta({ sha256: "sha-m1" }),
  }));
  const grid = doc.getElementById("photo-set-grid");
  const oldFirst = grid.children[0].querySelector("img");
  const inspectImg = doc.getElementById("photo-set-inspect-img");
  assert.equal(oldFirst.src, "blob:m1");
  assert.equal(inspectImg.src, "blob:inspect");
  // 重新渲染网格：旧卡片 img 的源先被摘除，不保留已撤销的 blob 引用
  view.renderEdit(editModel(state, {
    previewStates: {
      m1: { status: "ready", url: "blob:m1b", meta: meta({ sha256: "sha-m1" }), requestKey: "k1" },
    },
    inspect: null,
  }));
  assert.equal(oldFirst.src, "");
  assert.equal(inspectImg.src, "");
  const newFirst = doc.getElementById("photo-set-grid").children[0].querySelector("img");
  assert.equal(newFirst.src, "blob:m1b");
  // 关闭编排：清空网格与所有图像源
  view.closeEdit();
  assert.equal(newFirst.src, "");
  assert.equal(doc.getElementById("photo-set-grid").children.length, 0);
  assert.equal(doc.getElementById("photo-set-inspect-img").src, "");
});

test("取景草稿轻量更新保存状态文案", () => {
  const { doc, view } = setup();
  const state = createSetState({
    setId: "s1", displayName: "组", revision: 2, previewMode: "small_square",
    members: [member("m1", "1.jpg")],
  });
  view.openEdit();
  view.renderEdit(editModel(state, { dirty: false }));
  assert.equal(doc.getElementById("photo-set-draft-state").textContent, "已保存 · 修订 2");
  view.setDraftState(true);
  assert.equal(doc.getElementById("photo-set-draft-state").textContent, "有未保存的修改");
  view.setDraftState(false);
  assert.equal(doc.getElementById("photo-set-draft-state").textContent, "已保存 · 修订 2");
});
