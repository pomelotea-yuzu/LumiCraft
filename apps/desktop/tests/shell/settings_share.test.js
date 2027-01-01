// V4-21/任务4-5 · 资源分享对话框接线回归：
// 授权项逐项勾选、预检确认渲染、按预检身份发布（目标已存在与过期分支）。

import test from "node:test";
import assert from "node:assert/strict";
import { createResourceShareDialog } from "../../src/shell/settings_share.js";

function makeElement(doc, { tag = "div", cls = "", text = "" } = {}) {
  const listeners = [];
  const el = {
    tagName: tag.toUpperCase(),
    className: cls,
    hidden: false,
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
    querySelectorAll(selector) {
      if (selector === "#resource-share-items input[data-share-item]:checked") {
        const items = registry.get("resource-share-items") ?? { children: [] };
        const out = [];
        const walk = (node) => {
          for (const child of node.children ?? []) {
            if (child.checked && child.dataset?.shareItem) out.push(child);
            walk(child);
          }
        };
        walk(items);
        return out;
      }
      return [];
    },
  };
  const add = (id, opts = {}) => {
    const el = makeElement(doc, { ...opts, tag: opts.tag ?? "div" });
    registry.set(id, el);
    return el;
  };
  const layers = [];
  return {
    doc,
    add,
    registry,
    openTopLayer: (el) => layers.push(el),
    closeTopLayer: (el) => {
      const index = layers.indexOf(el);
      if (index >= 0) layers.splice(index, 1);
    },
    layers,
  };
}

/** 受控 invoke + 调用记录。 */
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

const ENTRY = {
  id: "template:tpl-1",
  category: "template",
  contentId: "tpl-1",
  displayName: "画框",
  favorite: false,
  hidden: false,
  availability: "ready",
  sourceNote: "排版模板",
  summary: "修订 2",
  revision: 2,
};

const ITEMS = {
  entryId: "template:tpl-1",
  revision: 2,
  textNodes: [{ nodeId: 3, name: "标题", preview: "私人文字" }],
  badgeNodes: [{ nodeId: 4, name: "署名", assetPrefix: "aa11bb22cc33" }],
  manualOverrides: [{ nodeId: 5, fieldIndex: 1, kind: "Lens", value: "私人备注" }],
};

const DERIVED = {
  previewKey: "key-1",
  rows: [
    {
      entryId: "template:tpl-1",
      category: "template",
      shareName: "画框分享",
      decision: "carry",
      reason: "",
      contentId: "tpl-1",
      derivedContentId: "derived-1",
      revision: 2,
    },
  ],
  templates: [
    {
      entryId: "template:tpl-1",
      shareName: "画框分享",
      cleanup: {
        emptiedFrames: 1,
        removedNodes: 2,
        clearedAutoFields: 1,
        clearedPending: 0,
        clearedForegrounds: 0,
        clearedExtendSource: false,
      },
    },
  ],
  dependencies: ["Songti SC"],
  thumbnails: { "template:tpl-1": "cG5n" },
};

async function setup() {
  const dom = buildDom();
  dom.add("resource-share-dialog");
  dom.add("resource-share-authorize");
  dom.add("resource-share-confirm");
  dom.add("resource-share-name", { tag: "input" });
  dom.add("resource-share-items");
  dom.add("resource-share-rows");
  dom.add("resource-share-thumb");
  dom.add("resource-share-summary");
  dom.add("resource-share-deps");
  dom.add("resource-share-note");
  dom.add("resource-share-cancel", { tag: "button" });
  dom.add("resource-share-derive", { tag: "button" });
  dom.add("resource-share-back", { tag: "button" });
  dom.add("resource-share-publish", { tag: "button" });
  const backend = controlledInvoke();
  let picked = "/tmp/dest-parent";
  const dialog = createResourceShareDialog({
    document: dom.doc,
    invoke: backend.invoke,
    openTopLayer: dom.openTopLayer,
    closeTopLayer: dom.closeTopLayer,
    pickDirectory: () => Promise.resolve(picked),
  });
  return { dom, backend, dialog, setPicked: (p) => { picked = p; } };
}

test("模板分享：授权项勾选进入派生请求；预检确认渲染行、摘要与小图", async () => {
  const { dom, backend, dialog } = await setup();
  dialog.open(ENTRY);
  assert.equal(dom.layers.length, 1, "分享对话框入顶层");
  await tick();
  // 授权项渲染。
  backend.of("prod_share_items").resolve(ITEMS);
  await tick();
  const items = dom.registry.get("resource-share-items");
  assert.ok(items.textContent.includes("私人文字"));
  assert.ok(items.textContent.includes("署名"));
  // 勾选文字留用 + 署名徽标（含素材）。
  const walk = (node, fn) => {
    for (const child of node.children ?? []) {
      fn(child);
      walk(child, fn);
    }
  };
  const checkboxes = [];
  walk(items, (node) => {
    if (node.dataset?.shareItem) checkboxes.push(node);
  });
  assert.equal(checkboxes.length, 5, "授权项逐项渲染（文字内容、两项名称、徽标、题签覆盖）");
  checkboxes[0].checked = true; // text:3 留用
  checkboxes[3].checked = true; // badge:4 留用（含素材）
  // 生成预检。
  dom.registry.get("resource-share-derive").dispatch("click");
  await tick();
  const deriveCall = backend.of("prod_share_derive_v2");
  assert.ok(deriveCall, "派生请求已发出");
  const auth = deriveCall.args.req.authorizations[0];
  assert.equal(auth.entryId, "template:tpl-1");
  assert.deepEqual(auth.keepTextNodes, [3]);
  assert.deepEqual(auth.keepBadgeNodes, [4]);
  assert.deepEqual(auth.keepAssetIds, ["aa11bb22cc33"]);
  assert.equal(deriveCall.args.req.shareNames["template:tpl-1"], "画框");
  deriveCall.resolve(DERIVED);
  await tick();
  assert.equal(dom.registry.get("resource-share-authorize").hidden, true);
  assert.equal(dom.registry.get("resource-share-confirm").hidden, false);
  assert.match(dom.registry.get("resource-share-rows").textContent, /携带/);
  assert.match(dom.registry.get("resource-share-summary").textContent, /照片占位 1 框/);
  assert.match(dom.registry.get("resource-share-deps").textContent, /Songti SC/);
  dialog.dispose();
});

test("发布按预检身份上送目标路径；目标已存在给出换名提示", async () => {
  const { dom, backend, dialog } = await setup();
  dialog.open(ENTRY);
  await tick();
  backend.of("prod_share_items").resolve(ITEMS);
  await tick();
  dom.registry.get("resource-share-derive").dispatch("click");
  const deriveCall = backend.of("prod_share_derive_v2");
  deriveCall.resolve(DERIVED);
  await tick();
  dom.registry.get("resource-share-publish").dispatch("click");
  await tick();
  const publishCall = backend.of("prod_share_publish_v2");
  assert.ok(publishCall, "发布请求已发出");
  assert.equal(publishCall.args.previewKey, "key-1");
  assert.equal(publishCall.args.path, "/tmp/dest-parent/画框");
  publishCall.resolve({ path: publishCall.args.path, itemCount: 1 });
  await tick();
  assert.equal(dom.layers.length, 0, "发布成功关闭对话框");
  dialog.dispose();
});

test("发布失败分支：目标已存在与预检过期都不关闭对话框", async () => {
  const { dom, backend, dialog, setPicked } = await setup();
  dialog.open(ENTRY);
  await tick();
  backend.of("prod_share_items").resolve(ITEMS);
  await tick();
  dom.registry.get("resource-share-derive").dispatch("click");
  backend.of("prod_share_derive_v2").resolve(DERIVED);
  await tick();
  // 目标已存在。
  dom.registry.get("resource-share-publish").dispatch("click");
  await tick();
  backend.of("prod_share_publish_v2").resolve(Promise.reject("share.target_exists"));
  await tick();
  await tick();
  assert.equal(dom.layers.length, 1, "失败不关闭");
  assert.match(dom.registry.get("resource-share-note").textContent, /已存在/);
  // 预检过期。
  setPicked("/tmp/other");
  dom.registry.get("resource-share-publish").dispatch("click");
  await tick();
  backend.of("prod_share_publish_v2").resolve(Promise.reject("share.prepared_missing"));
  await tick();
  await tick();
  assert.equal(dom.layers.length, 1);
  assert.match(dom.registry.get("resource-share-note").textContent, /过期/);
  dialog.dispose();
});
