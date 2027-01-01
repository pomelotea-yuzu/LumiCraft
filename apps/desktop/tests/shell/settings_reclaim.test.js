// V4-21/任务11 · 永久回收确认对话框接线：逐类引用核对、确认门控、退休结果与释放量提示。

import test from "node:test";
import assert from "node:assert/strict";
import {
  createResourceReclaimDialog,
  formatFreed,
  reclaimAllowed,
  RECLAIMABLE_CATEGORIES,
} from "../../src/shell/settings_reclaim.js";

function makeElement(doc, { tag = "div", text = "" } = {}) {
  const listeners = [];
  const el = {
    tagName: tag.toUpperCase(),
    className: "",
    hidden: false,
    disabled: false,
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
    createElement: (tag) => makeElement(doc, { tag }),
    getElementById: (id) => registry.get(id) ?? null,
    querySelector: () => null,
    querySelectorAll: () => [],
  };
  const add = (id, opts) => {
    const el = makeElement(doc, opts);
    registry.set(id, el);
    return el;
  };
  return { doc, add, registry };
}

const ENTRY = {
  id: "material:aa11bb22cc33dd44ee11ff00",
  category: "material",
  contentId: "aa11bb22cc33dd44ee11ff00",
  displayName: "旧背景",
  favorite: false,
  hidden: false,
  availability: "ready",
  sourceNote: "",
  summary: "",
  revision: 0,
};

const CLEAR = {
  entryId: ENTRY.id,
  scanComplete: true,
  catalogKeys: [ENTRY.id],
  sources: [
    { source: "current", checked: true, reason: "", hits: [] },
    { source: "active_protection", checked: true, reason: "", hits: [] },
    { source: "active_backup", checked: true, reason: "resource.backup_self_contained", hits: [] },
  ],
};

const BLOCKED = {
  ...CLEAR,
  sources: [
    { source: "current", checked: true, reason: "", hits: ["v1:1"] },
    { source: "legacy_backup", checked: false, reason: "resource.backup_offline", hits: [] },
  ],
};

function setup() {
  const dom = buildDom();
  dom.add("resource-reclaim-dialog");
  dom.add("resource-reclaim-title");
  dom.add("resource-reclaim-sources");
  dom.add("resource-reclaim-note");
  dom.add("resource-reclaim-cancel", { tag: "button" });
  dom.add("resource-reclaim-confirm", { tag: "button" });
  const calls = [];
  let resolver = null;
  const invoke = (cmd, args) => {
    calls.push({ cmd, args });
    return new Promise((resolve) => {
      resolver = resolve;
    });
  };
  const topLayer = [];
  const dialog = createResourceReclaimDialog({
    document: dom.doc,
    invoke,
    openTopLayer: (el) => topLayer.push(el),
    closeTopLayer: (el) => {
      el.hidden = true;
    },
  });
  return { ...dom, calls, release: (value) => resolver?.(value), topLayer, dialog };
}

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

test("纯逻辑：受管类别与确认门控", async () => {
  assert.equal(RECLAIMABLE_CATEGORIES.has("material"), true);
  assert.equal(RECLAIMABLE_CATEGORIES.has("font"), false);
  assert.equal(formatFreed(0), "0 B");
  assert.equal(formatFreed(2048), "2.0 KiB");
  assert.equal(reclaimAllowed(CLEAR), true);
  assert.equal(reclaimAllowed(BLOCKED), false);
  assert.equal(reclaimAllowed(null), false);
});

test("逐类引用核对：有引用或未核清时禁用确认按钮", async () => {
  const ctx = setup();
  ctx.dialog.open(ENTRY);
  assert.equal(ctx.topLayer.length, 1);
  assert.equal(ctx.calls[0].cmd, "prod_resource_references");
  ctx.release(BLOCKED);
  await tick();
  assert.equal(ctx.registry.get("resource-reclaim-confirm").disabled, true);
  assert.match(ctx.registry.get("resource-reclaim-note").textContent, /继续可用/);
  ctx.dialog.dispose();
});

test("核清无引用后按条目提交回收并显示实际释放量", async () => {
  const ctx = setup();
  ctx.dialog.open(ENTRY);
  ctx.release(CLEAR);
  await tick();
  const confirm = ctx.registry.get("resource-reclaim-confirm");
  assert.equal(confirm.disabled, false);
  assert.match(ctx.registry.get("resource-reclaim-sources").textContent, /备份已自带载荷/);
  confirm.dispatch("click");
  assert.equal(ctx.calls[1].cmd, "prod_resource_reclaim");
  assert.deepEqual(ctx.calls[1].args.req.entryIds, [ENTRY.id]);
  ctx.release({ opId: "op-1", reclaimed: [[ENTRY.id, 4096]], skipped: [], freedBytes: 4096, status: "reclaimed" });
  await tick();
  assert.equal(ctx.registry.get("resource-reclaim-dialog").hidden, true);
  assert.match(ctx.registry.get("resource-reclaim-note").textContent, /4\.0 KiB/);
  ctx.dialog.dispose();
});
