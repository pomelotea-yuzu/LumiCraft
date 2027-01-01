// V4-22/任务 3 · 选择性恢复目录与按需预览：列出/查找/分页、空库、预览缺件降级、
// 迟到帧丢弃与代表性大列表稳定渲染。

import test from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import {
  catalogItemLabel,
  createSelectiveRestore,
  parseCatalogPage,
  previewFailureMessage,
} from "../../src/shell/selective_restore.js";

function makeElement(tag = "div") {
  const listeners = [];
  const el = {
    tagName: tag.toUpperCase(),
    className: "",
    hidden: false,
    disabled: false,
    value: "",
    type: "",
    src: "",
    alt: "",
    dataset: {},
    attrs: new Map(),
    children: [],
    textContent: "",
    scrolled: false,
    scrollIntoView() {
      el.scrolled = true;
    },
    append(...nodes) {
      for (const node of nodes) {
        node.parent = el;
        el.children.push(node);
      }
    },
    replaceChildren(...nodes) {
      el.children = [];
      el.append(...nodes);
    },
    setAttribute(name, value) {
      el.attrs.set(name, String(value));
    },
    getAttribute(name) {
      return el.attrs.get(name) ?? null;
    },
    removeAttribute(name) {
      el.attrs.delete(name);
    },
    addEventListener(type, fn, opts) {
      listeners.push({ type, fn, signal: opts?.signal ?? null });
    },
    dispatch(type, event = {}) {
      for (const { type: t, fn, signal } of [...listeners]) {
        if (t !== type) continue;
        if (signal?.aborted) continue;
        fn({ preventDefault() {}, stopPropagation() {}, ...event });
      }
    },
    querySelectorAll(selector) {
      if (selector === "[role='option']") return el.children.filter((c) => c.getAttribute("role") === "option");
      return [];
    },
  };
  return el;
}

const ID_TAGS = [
  ["selective-restore-dialog", "div"],
  ["selective-restore-recents", "div"],
  ["selective-restore-status", "p"],
  ["selective-restore-meta", "p"],
  ["selective-restore-choose", "button"],
  ["selective-restore-open", "button"],
  ["selective-restore-close", "button"],
  ["selective-restore-catalog", "div"],
  ["selective-restore-search", "input"],
  ["selective-restore-catalog-note", "p"],
  ["selective-restore-items", "div"],
  ["selective-restore-more", "button"],
  ["selective-restore-preview", "div"],
  ["selective-restore-preview-img", "img"],
  ["selective-restore-preview-note", "p"],
];

function makeDoc() {
  const ids = new Map();
  for (const [id, tag] of ID_TAGS) {
    const el = makeElement(tag);
    el.id = id;
    ids.set(id, el);
  }
  const doc = {
    getElementById: (id) => ids.get(id) ?? null,
    createElement: (tag) => makeElement(tag),
  };
  return { doc, ids };
}

const RECENTS = [{ fileName: "auto-300", path: "/data/auto-backups/auto-300", createdAt: 300, kind: "bundle" }];

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function catalogItem(overrides = {}) {
  return {
    itemId: "photo:1",
    itemKind: "photo",
    displayName: "默认方案",
    sourceName: "photo.png",
    variantId: "",
    revision: 1,
    revisionToken: "tok-1",
    savedAt: 1700,
    sourceSha256: "a".repeat(64),
    ...overrides,
  };
}

function catalogPage(items, overrides = {}) {
  return {
    candidateId: "cand:1",
    kind: "bundle",
    createdAt: 1700,
    photoCount: 1,
    workCount: 0,
    variantCount: 1,
    totalItems: items.length,
    matchedItems: items.length,
    offset: 0,
    limit: 80,
    hasMore: false,
    query: "",
    items,
    ...overrides,
  };
}

function previewBinary(meta, png = new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10])) {
  const json = new TextEncoder().encode(JSON.stringify(meta));
  const reply = new Uint8Array(4 + json.length + png.length);
  new DataView(reply.buffer).setUint32(0, json.length, true);
  reply.set(json, 4);
  reply.set(png, 4 + json.length);
  return reply.buffer;
}

function previewMetaFor(item, overrides = {}) {
  return {
    itemId: item.itemId,
    itemKind: item.itemKind,
    displayName: item.displayName,
    sourceName: item.sourceName,
    revision: item.revision,
    revisionToken: item.revisionToken,
    savedAt: item.savedAt,
    previewSource: item.itemKind === "layout" ? "layout_render" : "backup_payload",
    outputWidth: 64,
    outputHeight: 48,
    ...overrides,
  };
}

function setup(handler = {}) {
  const { doc, ids } = makeDoc();
  const calls = [];
  const urls = { created: [], revoked: [] };
  let nextUrl = 0;
  const ctrl = createSelectiveRestore({
    document: doc,
    invoke: async (cmd, args) => {
      calls.push([cmd, args]);
      if (handler.invoke) {
        const handled = await handler.invoke(cmd, args, calls);
        if (handled !== undefined) return handled;
      }
      if (cmd === "prod_auto_backup_status") return { entries: RECENTS };
      if (cmd === "prod_selective_restore_open") {
        return { candidateId: "cand:1", kind: args?.kind ?? "bundle", createdAt: 1700, photoCount: 1, workCount: 0 };
      }
      if (cmd === "prod_selective_restore_close") return { closed: true };
      if (cmd === "prod_selective_restore_catalog") return catalogPage([], { matchedItems: 0 });
      if (cmd === "prod_selective_restore_preview") {
        const req = args?.req ?? {};
        const probe = catalogItem({
          itemId: req.itemId ?? "photo:1",
          revision: req.expectedRevision ?? 1,
          revisionToken: req.expectedRevisionToken ?? "tok-1",
        });
        return previewBinary(previewMetaFor(probe));
      }
      return null;
    },
    createObjectUrl: (bytes) => {
      const url = `blob:test/${nextUrl++}`;
      urls.created.push({ url, bytes });
      return url;
    },
    revokeObjectUrl: (url) => urls.revoked.push(url),
  });
  return { ctrl, ids, calls, urls, doc };
}

const tick = () => new Promise((res) => setImmediate(res));
async function flush() {
  await tick();
  await tick();
}

async function openCatalog(harness) {
  harness.ctrl.open();
  await tick();
  await harness.ctrl.openCandidateAt(0);
  await flush();
}

test("parseCatalogPage filters malformed entries and labels items with type and revision", () => {
  assert.equal(parseCatalogPage(null), null);
  assert.equal(parseCatalogPage({ items: [] }), null);
  const page = parseCatalogPage({
    candidateId: "cand:1",
    kind: "legacy",
    createdAt: 10,
    totalItems: 3,
    matchedItems: 2,
    hasMore: true,
    items: [null, { itemId: "" }, catalogItem(), catalogItem({ itemId: "layout:w1", itemKind: "layout", displayName: "画框作品", sourceName: "", revision: 2 })],
  });
  assert.equal(page.candidateId, "cand:1");
  assert.equal(page.items.length, 2);
  assert.equal(page.hasMore, true);
  assert.match(catalogItemLabel(page.items[0]), /照片方案 · 默认方案 · 原片 photo\.png · 修订 1/);
  assert.match(catalogItemLabel(page.items[1]), /排版作品 · 画框作品 · 修订 2/);
  assert.match(previewFailureMessage(new Error("service.fault.selective.preview_source_missing")), /预览不可用/);
  assert.match(previewFailureMessage(new Error("service.stale.selective.preview_stale")), /已变化/);
});

test("catalog lists entries, supports name search, selection and on-demand preview with revision", async () => {
  const photo = catalogItem();
  const work = catalogItem({
    itemId: "layout:w1",
    itemKind: "layout",
    displayName: "画框作品",
    sourceName: "",
    revision: 2,
    revisionToken: "tok-w",
  });
  const all = [photo, work];
  const { ctrl, ids, calls, urls } = setup({
    invoke: async (cmd, args) => {
      if (cmd !== "prod_selective_restore_catalog") return undefined;
      const needle = (args.query || "").trim().toLowerCase();
      const filtered = all.filter(
        (it) =>
          !needle ||
          it.displayName.toLowerCase().includes(needle) ||
          it.sourceName.toLowerCase().includes(needle),
      );
      const items = filtered.slice(args.offset, args.offset + args.limit);
      return catalogPage(items, {
        query: args.query || "",
        totalItems: all.length,
        matchedItems: filtered.length,
        offset: args.offset,
        limit: args.limit,
        hasMore: args.offset + items.length < filtered.length,
      });
    },
  });
  // 预览按条目回二进制帧（默认预览接线在 setup 中）。
  ctrl.open();
  await tick();
  await ctrl.openCandidateAt(0);
  await flush();

  const state = ctrl.state();
  assert.equal(state.phase, "catalog");
  assert.equal(state.catalog.items.length, 2);
  assert.equal(state.catalog.totalItems, 2);
  assert.equal(state.catalog.matchedItems, 2);
  assert.equal(state.catalog.hasMore, false);
  assert.equal(state.catalog.loading, false);
  assert.equal(state.catalog.selectedItemId, null);
  assert.equal(state.preview.phase, "idle");
  assert.equal(ids.get("selective-restore-catalog").hidden, false);
  assert.match(ids.get("selective-restore-catalog-note").textContent, /共 2 项/);
  const options = () => ids.get("selective-restore-items").children;
  assert.equal(options().length, 2);
  assert.equal(options()[0].dataset.itemId, "photo:1");
  assert.equal(options()[0].getAttribute("aria-selected"), "false");
  assert.equal(ids.get("selective-restore-preview-img").hidden, true);
  assert.equal(ids.get("selective-restore-more").hidden, true);

  // 选中照片 → 按需预览请求带候选、条目、确切修订与令牌。
  await ctrl.selectItem("photo:1");
  const previewCalls = calls.filter(([cmd]) => cmd === "prod_selective_restore_preview");
  assert.equal(previewCalls.length, 1);
  assert.deepEqual(previewCalls[0][1], {
    req: {
      candidateId: "cand:1",
      itemId: "photo:1",
      expectedRevision: 1,
      expectedRevisionToken: "tok-1",
      maxEdge: 320,
    },
  });
  assert.equal(ctrl.state().preview.phase, "ready");
  assert.equal(ctrl.state().preview.itemId, "photo:1");
  assert.equal(ctrl.state().preview.url, "blob:test/0");
  assert.equal(ctrl.state().preview.meta.revision, 1);
  assert.match(ctrl.state().preview.message, /预览：默认方案 · 修订 1 · 64×48/);
  assert.equal(ctrl.state().catalog.selectedItemId, "photo:1");
  assert.equal(options()[0].getAttribute("aria-selected"), "true");
  assert.equal(ids.get("selective-restore-preview-img").hidden, false);
  assert.equal(ids.get("selective-restore-preview-img").src, "blob:test/0");
  assert.equal(urls.created.length, 1);

  // 改选排版作品：释放旧预览 URL，请求新修订。
  await ctrl.selectItem("layout:w1");
  const secondPreview = calls.filter(([cmd]) => cmd === "prod_selective_restore_preview")[1];
  assert.equal(secondPreview[1].req.itemId, "layout:w1");
  assert.equal(secondPreview[1].req.expectedRevision, 2);
  assert.equal(secondPreview[1].req.expectedRevisionToken, "tok-w");
  assert.deepEqual(urls.revoked, ["blob:test/0"]);
  assert.equal(ctrl.state().preview.url, "blob:test/1");
  assert.equal(options()[1].getAttribute("aria-selected"), "true");
  assert.equal(options()[0].getAttribute("aria-selected"), "false");

  // 按名称查找：匹配列表更新、清空旧选中与预览，并释放对象 URL。
  await ctrl.search("画框");
  assert.deepEqual(urls.revoked, ["blob:test/0", "blob:test/1"]);
  assert.equal(ctrl.state().catalog.query, "画框");
  assert.equal(ctrl.state().catalog.items.length, 1);
  assert.equal(ctrl.state().catalog.items[0].itemId, "layout:w1");
  assert.equal(ctrl.state().catalog.matchedItems, 1);
  assert.equal(ctrl.state().catalog.selectedItemId, null);
  assert.equal(ctrl.state().preview.phase, "idle");
  assert.match(ids.get("selective-restore-catalog-note").textContent, /匹配 1 项 \/ 共 2 项/);
  assert.equal(ids.get("selective-restore-search").value, "画框");
  assert.equal(options().length, 1);

  await ctrl.search("不存在");
  assert.equal(ctrl.state().catalog.items.length, 0);
  assert.equal(ctrl.state().catalog.matchedItems, 0);
  assert.match(ids.get("selective-restore-catalog-note").textContent, /没有匹配/);
  assert.equal(options().length, 1);
  assert.equal(options()[0].getAttribute("role"), "listitem");

  // 查找框输入事件同样触发按名称刷新。
  ids.get("selective-restore-search").value = "";
  ids.get("selective-restore-search").dispatch("input");
  await flush();
  assert.equal(ctrl.state().catalog.items.length, 2);
  assert.equal(ctrl.state().catalog.query, "");
});

test("late catalog and preview responses are discarded on search, reselect and close", async () => {
  const itemA = catalogItem({ itemId: "photo:1", displayName: "条目甲" });
  const itemB = catalogItem({ itemId: "photo:2", displayName: "条目乙", revision: 3, revisionToken: "tok-2" });
  const slowCatalog = deferred();
  const slowPreview = deferred();
  const { ctrl, urls, calls } = setup({
    invoke: async (cmd, args) => {
      if (cmd === "prod_selective_restore_catalog") {
        if (args.query === "慢") return slowCatalog.promise;
        if (args.query === "快") {
          return catalogPage([itemB], { query: "快", totalItems: 2, matchedItems: 1 });
        }
        return catalogPage([itemA, itemB], { totalItems: 2 });
      }
      if (cmd === "prod_selective_restore_preview") {
        if (args.req.itemId === "photo:1") return slowPreview.promise;
        return previewBinary(previewMetaFor(itemB));
      }
      return undefined;
    },
  });
  await openCatalog({ ctrl });
  assert.equal(ctrl.state().catalog.items.length, 2);

  // 目录迟到回执：后发起的查找先返回，先发起的旧结果到达后不覆盖。
  const slowSearch = ctrl.search("慢");
  await ctrl.search("快");
  assert.equal(ctrl.state().catalog.items.length, 1);
  assert.equal(ctrl.state().catalog.items[0].itemId, "photo:2");
  assert.equal(ctrl.state().catalog.query, "快");
  slowCatalog.resolve(catalogPage([itemA], { query: "慢", totalItems: 2, matchedItems: 1 }));
  await slowSearch;
  assert.equal(ctrl.state().catalog.items[0].itemId, "photo:2");
  assert.equal(ctrl.state().catalog.query, "快");

  // 回到全量，发起慢预览后改选另一条：慢帧到达时丢弃，不创建对象 URL。
  await ctrl.search("");
  const slowSelect = ctrl.selectItem("photo:1");
  await ctrl.selectItem("photo:2");
  assert.equal(ctrl.state().preview.phase, "ready");
  assert.equal(ctrl.state().preview.itemId, "photo:2");
  assert.equal(ctrl.state().preview.url, "blob:test/0");
  slowPreview.resolve(previewBinary(previewMetaFor(itemA)));
  await slowSelect;
  assert.equal(ctrl.state().preview.itemId, "photo:2");
  assert.equal(ctrl.state().preview.url, "blob:test/0");
  assert.equal(urls.created.length, 1, "迟到帧不创建对象 URL");

  // 关闭后到达的预览帧同样丢弃，且不产生新 URL。
  const lateGate = deferred();
  const harness2 = setup({
    invoke: async (cmd, args) => {
      if (cmd === "prod_selective_restore_catalog") return catalogPage([itemA], { totalItems: 1 });
      if (cmd === "prod_selective_restore_preview") return lateGate.promise;
      return undefined;
    },
  });
  await openCatalog(harness2);
  const lateSelect = harness2.ctrl.selectItem("photo:1");
  harness2.ctrl.close();
  lateGate.resolve(previewBinary(previewMetaFor(itemA)));
  await lateSelect;
  assert.equal(harness2.urls.created.length, 0);
  assert.equal(harness2.ctrl.state().preview.phase, "idle");
  assert.equal(harness2.calls.filter(([cmd]) => cmd === "prod_selective_restore_preview").length, 1);
  void calls;
});

test("preview failure degrades to text list while other items remain selectable", async () => {
  const broken = catalogItem({ itemId: "photo:1", displayName: "缺原件方案" });
  const healthy = catalogItem({ itemId: "photo:2", displayName: "完整方案", revision: 2, revisionToken: "tok-2" });
  const { ctrl, ids, calls } = setup({
    invoke: async (cmd, args) => {
      if (cmd === "prod_selective_restore_catalog") return catalogPage([broken, healthy], { totalItems: 2 });
      if (cmd === "prod_selective_restore_preview") {
        if (args.req.itemId === "photo:1") throw new Error("service.fault.selective.preview_source_missing");
        return previewBinary(previewMetaFor(healthy));
      }
      return undefined;
    },
  });
  await openCatalog({ ctrl });
  await ctrl.selectItem("photo:1");
  const failed = ctrl.state();
  assert.equal(failed.preview.phase, "failed");
  assert.equal(failed.preview.url, null);
  assert.match(failed.preview.message, /预览不可用/);
  assert.match(failed.preview.message, /文字列表/);
  assert.equal(ids.get("selective-restore-preview-img").hidden, true);
  assert.equal(ids.get("selective-restore-preview").dataset.state, "failed");
  assert.match(ids.get("selective-restore-preview-note").textContent, /预览不可用/);
  // 文字目录完整保留，选中项仍可辨认，其他条目可继续核验。
  assert.equal(failed.catalog.items.length, 2);
  assert.equal(ids.get("selective-restore-items").children.length, 2);
  assert.equal(failed.catalog.selectedItemId, "photo:1");

  await ctrl.selectItem("photo:2");
  const recovered = ctrl.state();
  assert.equal(recovered.preview.phase, "ready");
  assert.equal(recovered.preview.itemId, "photo:2");
  assert.equal(ids.get("selective-restore-preview-img").hidden, false);

  // 过期预览回执：给出修订变化提示，不采用旧帧。
  const staleHarness = setup({
    invoke: async (cmd) => {
      if (cmd === "prod_selective_restore_catalog") return catalogPage([broken], { totalItems: 1 });
      if (cmd === "prod_selective_restore_preview") throw new Error("service.stale.selective.preview_stale");
      return undefined;
    },
  });
  await openCatalog(staleHarness);
  await staleHarness.ctrl.selectItem("photo:1");
  assert.equal(staleHarness.ctrl.state().preview.phase, "failed");
  assert.match(staleHarness.ctrl.state().preview.message, /已变化|重新选择/);
  assert.ok(calls.some(([cmd]) => cmd === "prod_selective_restore_preview"));
});

test("empty library is reported without error", async () => {
  const { ctrl, ids, calls } = setup({
    invoke: async (cmd) => {
      if (cmd === "prod_selective_restore_catalog") {
        return catalogPage([], { totalItems: 0, matchedItems: 0, photoCount: 0, workCount: 0, variantCount: 0 });
      }
      return undefined;
    },
  });
  await openCatalog({ ctrl });
  const state = ctrl.state();
  assert.equal(state.phase, "catalog");
  assert.equal(state.catalog.totalItems, 0);
  assert.equal(state.catalog.matchedItems, 0);
  assert.equal(state.catalog.items.length, 0);
  assert.equal(state.catalog.error, "");
  assert.match(ids.get("selective-restore-catalog-note").textContent, /没有已保存的照片方案或排版作品/);
  assert.equal(ids.get("selective-restore-items").children.length, 1);
  assert.equal(ids.get("selective-restore-items").children[0].getAttribute("role"), "listitem");
  assert.equal(ids.get("selective-restore-more").hidden, true);
  assert.equal(state.preview.phase, "idle");
  assert.equal(calls.filter(([cmd]) => cmd === "prod_selective_restore_preview").length, 0);
});

test("large list pages stably and keyboard selection moves through loaded page only", async () => {
  const total = 500;
  const all = Array.from({ length: total }, (_, i) =>
    catalogItem({
      itemId: `photo:${i + 1}`,
      displayName: `方案 ${String(i + 1).padStart(3, "0")}`,
      sourceName: `shot-${i + 1}.png`,
      revision: (i % 7) + 1,
      revisionToken: `tok-${i + 1}`,
    }),
  );
  let catalogRequests = 0;
  const { ctrl, ids, calls } = setup({
    invoke: async (cmd, args) => {
      if (cmd === "prod_selective_restore_catalog") {
        catalogRequests += 1;
        const needle = (args.query || "").trim().toLowerCase();
        const filtered = all.filter(
          (it) => !needle || it.displayName.toLowerCase().includes(needle) || it.sourceName.toLowerCase().includes(needle),
        );
        const items = filtered.slice(args.offset, args.offset + args.limit);
        return catalogPage(items, {
          query: args.query || "",
          totalItems: all.length,
          matchedItems: filtered.length,
          offset: args.offset,
          limit: args.limit,
          hasMore: args.offset + items.length < filtered.length,
          photoCount: all.length,
        });
      }
      if (cmd === "prod_selective_restore_preview") {
        const idx = Number(args.req.itemId.replace("photo:", "")) - 1;
        return previewBinary(previewMetaFor(all[idx]));
      }
      return undefined;
    },
  });
  await openCatalog({ ctrl });
  const itemsEl = ids.get("selective-restore-items");
  assert.equal(ctrl.state().catalog.items.length, 80, "首屏只渲染单页");
  assert.equal(itemsEl.children.length, 80);
  assert.equal(ctrl.state().catalog.hasMore, true);
  assert.equal(ids.get("selective-restore-more").hidden, false);
  assert.match(ids.get("selective-restore-more").textContent, /剩余 420 项/);
  assert.match(ids.get("selective-restore-catalog-note").textContent, /共 500 项.*已显示 80 项/);

  await ctrl.loadMore();
  assert.equal(ctrl.state().catalog.items.length, 160);
  assert.equal(itemsEl.children.length, 160);
  assert.equal(catalogRequests, 2);
  assert.match(ids.get("selective-restore-more").textContent, /剩余 340 项/);

  // 键盘在当前已加载条目内移动选择并按需请求预览。
  const before = calls.filter(([cmd]) => cmd === "prod_selective_restore_preview").length;
  itemsEl.dispatch("keydown", { key: "ArrowDown" });
  await tick();
  assert.equal(ctrl.state().catalog.selectedItemId, "photo:1");
  itemsEl.dispatch("keydown", { key: "ArrowDown" });
  await tick();
  assert.equal(ctrl.state().catalog.selectedItemId, "photo:2");
  itemsEl.dispatch("keydown", { key: "End" });
  await flush();
  assert.equal(ctrl.state().catalog.selectedItemId, "photo:160");
  assert.equal(ctrl.state().preview.phase, "ready");
  itemsEl.dispatch("keydown", { key: "Home" });
  await flush();
  assert.equal(ctrl.state().catalog.selectedItemId, "photo:1");
  const previews = calls.filter(([cmd]) => cmd === "prod_selective_restore_preview");
  assert.ok(previews.length >= before + 4);
  assert.equal(previews[before][1].req.expectedRevision, all[0].revision);
  assert.equal(previews[before][1].req.expectedRevisionToken, "tok-1");

  // 查找缩小列表后分页状态与总数同步。
  await ctrl.search("方案 00");
  assert.equal(ctrl.state().catalog.totalItems, 500);
  assert.equal(ctrl.state().catalog.matchedItems, 9);
  assert.equal(ctrl.state().catalog.items.length, 9);
  assert.equal(ctrl.state().catalog.hasMore, false);
  assert.equal(itemsEl.children.length, 9);
  assert.equal(ids.get("selective-restore-more").hidden, true);
});

test("dialogs template exposes catalog search, items and preview regions", () => {
  let dir = process.cwd();
  let html = null;
  for (let i = 0; i < 8 && !html; i += 1) {
    const candidate = join(dir, "apps/desktop/src/templates/dialogs.html");
    if (existsSync(candidate)) html = readFileSync(candidate, "utf8");
    else dir = dirname(dir);
  }
  assert.ok(html, "应能定位正式对话框模板");
  const dialog = html.slice(html.indexOf('id="selective-restore-dialog"'));
  assert.match(dialog, /id="selective-restore-search"/);
  assert.match(dialog, /id="selective-restore-catalog"/);
  assert.match(dialog, /id="selective-restore-items"[^>]*role="listbox"/);
  assert.match(dialog, /id="selective-restore-more"/);
  assert.match(dialog, /id="selective-restore-preview-img"/);
  assert.match(dialog, /id="selective-restore-preview-note"/);
});
