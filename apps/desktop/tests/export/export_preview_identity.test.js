// V4-11 T06 · 成片预览身份、晚回包、失败重试/适窗、取消与资源退出。
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createExportController } from "../../src/export/export_controller.js";

const html = readFileSync(new URL("../../src/production.html", import.meta.url), "utf8");

function radioGroups() {
  const groups = new Map(["export-scope", "export-format", "export-size"].map((name) => [name, []]));
  for (const match of html.matchAll(/<input\b[^>]*>/g)) {
    const tag = match[0];
    const name = tag.match(/name="([^"]+)"/)?.[1];
    if (!groups.has(name)) continue;
    const label = { hidden: false };
    groups.get(name).push({
      name,
      value: tag.match(/value="([^"]+)"/)?.[1] ?? "",
      checked: /\bchecked\b/.test(tag),
      disabled: false,
      handlers: {},
      addEventListener(type, handler) { this.handlers[type] = handler; },
      change() { this.handlers.change?.(); },
      closest(selector) { return selector === "label" ? label : null; },
      label,
    });
  }
  return groups;
}

function makeNode(tag) {
  const node = {
    tag, type: "", className: "", value: "", checked: false, hidden: false, disabled: false,
    textContent: "", dataset: {}, style: {}, children: [], handlers: {}, focused: false,
    width: 0, height: 0,
    setAttribute() {},
    addEventListener(type, handler) { this.handlers[type] = handler; },
    appendChild(child) { this.children.push(child); return child; },
    replaceChildren() { this.children = []; },
    focus() { this.focused = true; },
    fire(type, event) { this.handlers[type]?.(event); },
    getBoundingClientRect() { return { left: 0, top: 0, width: 100, height: 80 }; },
    getContext() { return { drawImage: () => { node.draws = (node.draws ?? 0) + 1; } }; },
  };
  Object.defineProperty(node, "innerHTML", {
    get() { return ""; },
    set(value) { if (value === "") node.children = []; },
  });
  return node;
}

function packetFor(identity, png = [1, 2, 3, 4]) {
  const meta = new TextEncoder().encode(JSON.stringify(identity));
  const out = new Uint8Array(4 + meta.length + 8 + png.length);
  const dv = new DataView(out.buffer);
  dv.setUint32(0, meta.length, true);
  out.set(meta, 4);
  const dims = identity.dimensions ?? [10, 8];
  dv.setUint32(4 + meta.length, dims[0], true);
  dv.setUint32(8 + meta.length, dims[1], true);
  out.set(png, 12 + meta.length);
  return out;
}

function harness({ hdrDoc = null } = {}) {
  const context = {
    sessionToken: "7", activationId: 7, editContext: 9, revision: 5,
    sourceSha256: "a".repeat(64), sourceDir: "/photos",
    variant: { variantId: "v1", revisionToken: "r1" },
    doc: hdrDoc ?? {},
    workspaceState: {
      workspaceId: "w1", currentId: "p1", selected: ["p1", "p2"], stars: [],
      entries: [
        { photoId: "p1", name: "一.jpg" },
        { photoId: "p2", name: "二.jpg" },
        { photoId: "p3", name: "三.jpg" },
      ],
    },
  };
  const calls = [];
  const manifests = [];
  const previews = [];
  const elements = new Map();
  const radios = radioGroups();
  const element = (id) => {
    if (!elements.has(id)) {
      const node = makeNode("div");
      node.id = id;
      elements.set(id, node);
    }
    return elements.get(id);
  };
  for (const match of html.matchAll(/id="([^"]+)"/g)) element(match[1]);
  // 画布需要父元素取视口尺寸。
  element("export-preview-canvas").parentElement = element("export-canvas-host");
  element("export-canvas-host").getBoundingClientRect = () => ({ left: 0, top: 0, width: 320, height: 240 });
  const doc = {
    getElementById: element,
    createElement: (tag) => makeNode(tag),
    activeElement: null,
    defaultView: {
      devicePixelRatio: 1,
      addEventListener() {},
      matchMedia: () => ({ matches: false }),
      localStorage: { getItem: () => null, setItem() {} },
    },
    querySelector(selector) {
      const name = selector.match(/name="([^"]+)"/)?.[1];
      const group = radios.get(name);
      if (!group) return null;
      if (selector.includes(":checked")) return group.find((node) => node.checked) ?? null;
      return group[0] ?? null;
    },
    querySelectorAll(selector) {
      return radios.get(selector.match(/name="([^"]+)"/)?.[1]) ?? [];
    },
  };
  const failMessages = [];
  const controller = createExportController({
    document: doc,
    invoke: async (command, args) => {
      calls.push({ command, args });
      if (command === "prod_export_capabilities") return [];
      if (command === "prod_publish_reconcile") return { available: true, items: [] };
      if (command === "prod_export_manifest") {
        return new Promise((resolve, reject) => manifests.push({ resolve, reject, args }));
      }
      if (command === "prod_export_manifest_cancel") return "ok";
      if (command === "prod_export_row_preview") {
        return new Promise((resolve, reject) => previews.push({ resolve, reject, args }));
      }
      if (command === "prod_edr_capabilities") return { currentHeadroom: 1.4 };
      if (command === "prod_edr_present") return true;
      if (command === "prod_edr_hide") return true;
      return null;
    },
    listen: () => {},
    readExportContext: () => context,
    status: () => {},
    clearError: () => {},
    fail: (message) => { failMessages.push(String(message)); },
  });
  const choose = (name, value) => {
    for (const node of radios.get(name)) node.checked = node.value === value;
    radios.get(name).find((node) => node.value === value)?.change();
  };
  return { controller, calls, manifests, previews, elements, radios, choose, context, doc, failMessages };
}

function manifestFor(args, id = 31, rev = 1) {
  return {
    manifestId: id,
    workspaceId: args.req.workspaceId,
    currentPhotoId: args.req.currentPhotoId,
    activationId: args.req.activationId,
    baseRevision: 5,
    variantId: "v1",
    revisionToken: "r1",
    scope: args.req.scope,
    rows: [
      { photoId: "p1", name: "一.jpg", kind: "currentConfirmed", revision: 5, variantId: "v1", revisionToken: "r1" },
      { photoId: "p2", name: "二.jpg", kind: "archiveConfirmed", variantId: "a", variantName: "方案 A", revision: rev, revisionToken: `t${rev}` },
    ],
  };
}

function identityFor(args, overrides = {}) {
  return {
    rowKey: args.photoId,
    photoId: args.photoId,
    bindingSha256: "b".repeat(64),
    revision: args.photoId === "p2" ? 1 : 5,
    revisionToken: args.photoId === "p2" ? "t1" : "r1",
    format: "png",
    size: "original",
    dimensions: [32, 18],
    view: args.view.region ? "region" : "fit",
    clip: Boolean(args.view.clip),
    tag: args.tag,
    ...overrides,
  };
}

async function tick() {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
}

function stubImage(t) {
  const prevImage = globalThis.Image;
  const prevCreate = URL.createObjectURL;
  const prevRevoke = URL.revokeObjectURL;
  globalThis.Image = class {
    constructor() { this.naturalWidth = 32; this.naturalHeight = 18; }
    set src(value) { this._src = value; }
    async decode() {}
  };
  URL.createObjectURL = () => "blob:preview";
  URL.revokeObjectURL = () => {};
  t.after(() => {
    globalThis.Image = prevImage;
    URL.createObjectURL = prevCreate;
    URL.revokeObjectURL = prevRevoke;
  });
}

async function flush(n = 12) {
  for (let i = 0; i < n; i += 1) await Promise.resolve();
}

test("未选目录也能按行加载成片预览，回执身份与观看条件显示并记录等待", async (t) => {
  stubImage(t);
  const h = harness();
  h.controller.bindButtons();
  h.controller.openExportDialog();
  h.choose("export-scope", "selected");
  await tick();
  h.manifests[0].resolve(manifestFor(h.manifests[0].args));
  await tick();
  // 丢弃打开时旧范围的在途预览回执，让排队的最新行请求发出。
  h.previews[0].resolve(new Uint8Array(8));
  await flush();
  assert.equal(h.previews.length, 2);
  const req = h.previews.at(-1).args;
  assert.equal(req.photoId, "p1");
  assert.equal(req.revision, 5);
  assert.ok(req.tag, "请求带规格关联标识");
  h.previews.at(-1).resolve(packetFor(identityFor(req)));
  await flush();
  assert.equal(h.controller.previewState, "ready");
  assert.match(h.elements.get("export-preview-meta").textContent, /sRGB · SDR · 32 × 18/);
  assert.match(h.elements.get("export-preview-note").textContent, /适窗预览/);
  assert.equal(h.elements.get("export-preview-canvas").draws, 1);
  const timings = h.controller.timings();
  assert.ok(timings.openedAt > 0);
  assert.equal(typeof timings.lastRowsMs, "number");
  assert.equal(typeof timings.lastPreviewMs, "number");
});

test("换片后旧行与标签不符的晚到回执被丢弃，不覆盖当前行画面", async (t) => {
  stubImage(t);
  const h = harness();
  h.controller.bindButtons();
  h.controller.openExportDialog();
  h.choose("export-scope", "selected");
  await tick();
  h.manifests[0].resolve(manifestFor(h.manifests[0].args));
  await tick();
  h.previews[0].resolve(new Uint8Array(8));
  await flush();
  assert.equal(h.previews.length, 2);
  const first = h.previews[1];
  assert.equal(first.args.photoId, "p1");
  h.elements.get("export-next").fire("click");
  await tick();
  // 换片后先到的是上一行回执：必须丢弃，随后才发出当前行 p2 的请求。
  first.resolve(packetFor(identityFor(first.args)));
  await flush();
  assert.equal(h.elements.get("export-preview-canvas").draws ?? 0, 0, "旧行回执不得绘制");
  assert.equal(h.previews.length, 3);
  const second = h.previews[2];
  assert.equal(second.args.photoId, "p2");
  second.resolve(packetFor(identityFor(second.args, { revision: 1, revisionToken: "t1" })));
  await flush();
  assert.equal(h.elements.get("export-preview-canvas").draws, 1);
  assert.match(h.elements.get("export-preview-meta").textContent, /32 × 18/, "当前画面为第二行");

  // 改格式后到达的旧标签回执同样不得覆盖。
  for (const node of h.radios.get("export-format")) node.checked = node.value === "jpeg";
  h.radios.get("export-format").find((node) => node.value === "jpeg").change(true);
  await tick();
  const jpegReq = h.previews.at(-1);
  jpegReq.resolve(packetFor({ ...identityFor(jpegReq.args, { revision: 1, revisionToken: "t1" }), tag: second.args.tag }));
  await flush();
  assert.equal(h.elements.get("export-preview-canvas").draws, 1, "标签不符的晚到回执被丢弃");
});

test("HDR 单张预览使用原生 EDR 展示，关闭释放画布并隐藏原生层", async (t) => {
  stubImage(t);
  const h = harness({ hdrDoc: { hdr: { blocked: false } } });
  h.controller.bindButtons();
  h.controller.openExportDialog();
  const initial = h.previews[0];
  for (const node of h.radios.get("export-format")) node.checked = node.value === "heif10";
  h.radios.get("export-format").find((node) => node.value === "heif10").change(true);
  await tick();
  initial.resolve(new Uint8Array(8));
  await flush(24);
  const last = h.previews.at(-1);
  assert.equal(last.args.output.encode.format, "heif10");
  last.resolve(packetFor(identityFor(last.args, { format: "heif10" })));
  await flush(24);
  assert.ok(h.calls.some((call) => call.command === "prod_edr_present"), "HDR 走原生 EDR 展示");
  assert.match(h.elements.get("export-preview-note").textContent, /原生 EDR/);
  const hideBefore = h.calls.filter((call) => call.command === "prod_edr_hide").length;
  h.controller.closeDialog();
  const hides = h.calls.filter((call) => call.command === "prod_edr_hide");
  assert.ok(hides.length > hideBefore);
  assert.equal(hides.at(-1).args.keepProbe, false, "关闭释放原生 HDR 层");
  assert.equal(h.elements.get("export-preview-canvas").hidden, true);
});

test("低预算或渲染失败时提供重试、回到适窗与取消，身份规格仍可信可继续导出", async (t) => {
  stubImage(t);
  const h = harness();
  h.controller.bindButtons();
  h.controller.openExportDialog();
  await tick();
  h.previews[0].reject(new Error("service.budget.preview"));
  await flush();
  assert.equal(h.controller.previewState, "failed");
  assert.equal(h.elements.get("export-preview-actions").hidden, false);
  assert.equal(h.elements.get("export-preview-retry").hidden, false);
  assert.equal(h.elements.get("export-preview-fit").hidden, true, "适窗失败不提供回到适窗");
  assert.match(h.elements.get("export-preview-note").textContent, /资源不足/);
  assert.match(h.elements.get("export-preview-note").textContent, /有效计划/);

  // 100% 局部失败可回到适窗或取消；取消后不保留旧画面。
  const actualInput = h.elements.get("export-preview-actual");
  actualInput.checked = true;
  actualInput.fire("change");
  await tick();
  const actualReq = h.previews.at(-1);
  assert.equal(actualReq.args.view.region.length, 4);
  actualReq.reject(new Error("service.budget.preview.region"));
  await flush();
  assert.equal(h.elements.get("export-preview-fit").hidden, false, "100% 失败提供回到适窗");
  h.elements.get("export-preview-cancel").fire("click");
  assert.match(h.elements.get("export-preview-note").textContent, /已取消成片预览/);
  assert.equal(h.controller.previewState, "idle");
  // 回到适窗：取消 100% 并重新请求成功。
  h.elements.get("export-preview-fit").fire("click");
  await tick();
  assert.equal(actualInput.checked, false);
  const afterFit = h.previews.at(-1);
  assert.equal(afterFit.args.view.region, null);
  afterFit.resolve(packetFor(identityFor(afterFit.args)));
  await flush();
  assert.equal(h.controller.previewState, "ready");
});

test("指定版本推进而组修订未变时清除旧画面并重新核对清单", async (t) => {
  stubImage(t);
  const h = harness();
  h.controller.bindButtons();
  h.controller.openExportDialog();
  h.choose("export-scope", "selected");
  await tick();
  h.manifests[0].resolve(manifestFor(h.manifests[0].args, 31, 1));
  await tick();
  h.previews[0].resolve(new Uint8Array(8));
  await flush();
  assert.equal(h.previews.length, 2);
  const p1Req = h.previews[1];
  p1Req.resolve(packetFor(identityFor(p1Req.args)));
  await flush();
  assert.equal(h.elements.get("export-preview-canvas").draws, 1);

  // 第二行 p2 的指定版本在组修订不变时推进到第 2 修订：回执身份与清单不符。
  h.elements.get("export-next").fire("click");
  await tick();
  const p2Req = h.previews.at(-1);
  assert.equal(p2Req.args.photoId, "p2");
  p2Req.resolve(packetFor(identityFor(p2Req.args, { revision: 2, revisionToken: "t2" })));
  await flush();
  assert.equal(h.manifests.length, 2, "重新向服务准备清单");
  assert.match(h.elements.get("export-preview-note").textContent, /版本已推进/);
  h.manifests[1].resolve(manifestFor(h.manifests[1].args, 32, 2));
  await flush(24);
  const retryReq = h.previews.at(-1);
  assert.equal(retryReq.args.photoId, "p2", "重新核对后保持当前行");
  assert.equal(h.elements.get("export-position").textContent, "第 2 / 2 张");
  retryReq.resolve(packetFor(identityFor(retryReq.args, { revision: 2, revisionToken: "t2" })));
  await flush();
  assert.equal(h.controller.previewState, "ready");
});
