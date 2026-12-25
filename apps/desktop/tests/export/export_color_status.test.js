// V4-12/9 · 导出面板三类色彩状态、HDR 原生/模拟、显示代次与迟到回执、原生层所有权参数。
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createExportController } from "../../src/export/export_controller.js";

const html = readFileSync(new URL("../../src/production.html", import.meta.url), "utf8");

function makeNode(tag) {
  const node = {
    tag, type: "", className: "", value: "", checked: false, hidden: false, disabled: false,
    textContent: "", dataset: {}, style: {}, children: [], handlers: {}, focused: false,
    width: 0, height: 0, id: "",
    setAttribute() {},
    addEventListener(type, handler) { this.handlers[type] = handler; },
    appendChild(child) { this.children.push(child); return child; },
    replaceChildren() { this.children = []; },
    focus() { this.focused = true; },
    fire(type, event = {}) { this.handlers[type]?.(event); },
    getBoundingClientRect() { return { left: 0, top: 0, width: 320, height: 240 }; },
    getContext() { return { clearRect() {}, drawImage: () => { node.draws = (node.draws ?? 0) + 1; } }; },
  };
  Object.defineProperty(node, "innerHTML", {
    get() { return ""; },
    set(value) { if (value === "") node.children = []; },
  });
  return node;
}

function packetFor(identity) {
  const meta = new TextEncoder().encode(JSON.stringify(identity));
  const out = new Uint8Array(4 + meta.length + 8 + 4);
  const dv = new DataView(out.buffer);
  dv.setUint32(0, meta.length, true);
  out.set(meta, 4);
  dv.setUint32(4 + meta.length, identity.dimensions[0], true);
  dv.setUint32(8 + meta.length, identity.dimensions[1], true);
  out.set([1, 2, 3, 4], 12 + meta.length);
  return out;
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

async function flush(n = 24) {
  for (let i = 0; i < n; i += 1) await Promise.resolve();
}

function harness({ hdrDoc = null, edrPresent = true, display = null } = {}) {
  const edr = { ok: edrPresent };
  const displayState = {
    target: "srgb", generation: 0, fallbackReason: null, ...(display ?? {}),
  };
  const context = {
    sessionToken: "7", activationId: 7, editContext: 9, revision: 5,
    sourceSha256: "a".repeat(64), sourceDir: "/photos",
    variant: { variantId: "v1", revisionToken: "r1" },
    doc: hdrDoc ?? {},
    currentPhotoId: "p1",
    workspaceState: {
      workspaceId: "w1", currentId: "p1", selected: [], stars: [],
      entries: [{ photoId: "p1", name: "一.png" }],
    },
  };
  const calls = [];
  const previews = [];
  const elements = new Map();
  const element = (id) => {
    if (!elements.has(id)) {
      const node = makeNode("div");
      node.id = id;
      elements.set(id, node);
    }
    return elements.get(id);
  };
  for (const match of html.matchAll(/id="([^"]+)"/g)) element(match[1]);
  element("export-preview-canvas").parentElement = element("export-canvas-host");
  element("export-canvas-host").getBoundingClientRect = () => ({ left: 0, top: 0, width: 320, height: 240 });
  const radios = [];
  for (const match of html.matchAll(/<input\b[^>]*>/g)) {
    const tag = match[0];
    const name = tag.match(/name="([^"]+)"/)?.[1];
    if (name !== "export-format") continue;
    radios.push({
      name, value: tag.match(/value="([^"]+)"/)?.[1] ?? "",
      checked: /\bchecked\b/.test(tag), disabled: false, handlers: {},
      addEventListener(type, handler) { this.handlers[type] = handler; },
      change() { this.handlers.change?.(); },
      closest() { return null; },
    });
  }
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
      if (selector.includes("export-format")) {
        return selector.includes(":checked")
          ? radios.find((node) => node.checked) ?? null
          : radios[0] ?? null;
      }
      return null;
    },
    querySelectorAll(selector) {
      return selector.includes("export-format") ? radios : [];
    },
  };
  const controller = createExportController({
    document: doc,
    invoke: async (command, args) => {
      calls.push({ command, args });
      if (command === "prod_export_capabilities") return [];
      if (command === "prod_publish_reconcile") return { available: true, items: [] };
      if (command === "prod_export_row_preview") {
        if (String(args?.tag ?? "").startsWith("minimap:")) return packetFor({
          rowKey: "p1", photoId: "p1", bindingSha256: "a".repeat(64), revision: 5,
          revisionToken: "r1", format: args.output.encode.format, view: "fit",
          dimensions: [1600, 1200], cropDimensions: [1600, 1200], compositionId: "c1",
          clip: false, tag: args.tag,
        });
        return new Promise((resolve, reject) => previews.push({ resolve, reject, args }));
      }
      if (command === "prod_edr_capabilities") return { currentHeadroom: 1.4, edrAvailable: true };
      if (command === "prod_edr_present") return edr.ok;
      if (command === "prod_edr_hide") return true;
      return null;
    },
    listen: () => {},
    readExportContext: () => context,
    readDisplayState: () => displayState,
    status: () => {},
    clearError: () => {},
    fail: () => {},
  });
  return { controller, calls, previews, elements, radios, displayState, edr, context };
}

function identityFor(args, overrides = {}) {
  const focusView = Boolean(args.view.focus && args.view.viewport);
  return {
    rowKey: args.photoId,
    photoId: args.photoId,
    bindingSha256: "a".repeat(64),
    revision: 5,
    revisionToken: "r1",
    variantId: "v1",
    format: args.output.encode.format,
    size: "original",
    dimensions: [1600, 1200],
    cropDimensions: [1600, 1200],
    compositionId: "c1",
    view: args.view.region || focusView ? "region" : "fit",
    displayGeneration: args.view.displayGeneration,
    clip: Boolean(args.view.clip),
    tag: args.tag,
    ...overrides,
  };
}

test("导出 SDR 面板分开显示观看画面、实际呈现与计划文件目标", async (t) => {
  stubImage(t);
  const h = harness({
    display: { target: "srgb", generation: 2, fallbackReason: "当前画布不支持 Display P3，已回退 sRGB SDR" },
  });
  h.controller.bindButtons();
  h.controller.openExportDialog();
  await flush(6);
  const claim = h.calls.find((call) => call.command === "prod_edr_claim");
  assert.match(claim.args.owner, /^export:/);
  assert.equal(claim.args.displayGeneration, 2);
  assert.equal(h.previews.length, 1);
  assert.equal(h.previews[0].args.view.displayGeneration, 2);
  h.previews[0].resolve(packetFor(identityFor(h.previews[0].args)));
  await flush();
  assert.equal(
    h.elements.get("export-color-viewing").textContent,
    "正在看的画面：适窗预览 · sRGB 成片 · SDR",
  );
  assert.equal(
    h.elements.get("export-color-presentation").textContent,
    "实际呈现：sRGB SDR（当前画布不支持 Display P3，已回退 sRGB SDR）",
  );
  assert.equal(
    h.elements.get("export-color-target").textContent,
    "计划文件目标：PNG · sRGB · SDR · 8 位 · 保留透明 · 1600 × 1200",
  );
  // 切到 Display P3 成片但屏幕仍 sRGB：目标与呈现分开，目标不被观看条件改写。
  const color = h.elements.get("export-color");
  color.value = "displayP3";
  color.fire("change");
  await flush(6);
  assert.match(h.elements.get("export-color-target").textContent, /Display P3/);
  assert.equal(h.previews.at(-1).args.output.encode.color, "displayP3");
  h.previews.at(-1).resolve(packetFor(identityFor(h.previews.at(-1).args)));
  await flush();
  assert.match(h.elements.get("export-color-presentation").textContent, /回退 sRGB SDR/);
  h.controller.closeDialog();
  const hide = h.calls.filter((call) => call.command === "prod_edr_hide").at(-1);
  assert.equal(hide.args.owner, claim.args.owner);
  assert.equal(hide.args.displayGeneration, 2);
});

test("HDR 导出目标区分原生 EDR 与 SDR 模拟并绑定所有权/显示代次", async (t) => {
  stubImage(t);
  const nativeHarness = harness({ hdrDoc: { hdr: { blocked: false } }, edrPresent: true });
  nativeHarness.controller.bindButtons();
  nativeHarness.controller.openExportDialog();
  const initial = nativeHarness.previews[0];
  for (const node of nativeHarness.radios) node.checked = node.value === "heif10";
  nativeHarness.radios.find((node) => node.value === "heif10").change();
  await flush(6);
  initial.resolve(new Uint8Array(8));
  await flush(24);
  let req = nativeHarness.previews.at(-1);
  assert.equal(req.args.output.encode.format, "heif10");
  req.resolve(packetFor(identityFor(req.args, { format: "heif10" })));
  await flush(24);
  const present = nativeHarness.calls.filter((call) => call.command === "prod_edr_present").at(-1);
  assert.match(present.args.owner, /^export:/);
  assert.equal(present.args.displayGeneration, 0);
  assert.equal(
    nativeHarness.elements.get("export-color-target").textContent,
    "计划文件目标：HEIF · BT.2020 · PQ · 10 位 · 1600 × 1200",
  );
  assert.equal(
    nativeHarness.elements.get("export-color-viewing").textContent,
    "正在看的画面：适窗预览 · HDR 成片 · 原生 EDR",
  );
  assert.match(nativeHarness.elements.get("export-color-presentation").textContent, /实际呈现：原生 EDR（headroom 1\.40×）/);
  nativeHarness.controller.closeDialog();

  const simHarness = harness({ hdrDoc: { hdr: { blocked: false } }, edrPresent: false });
  simHarness.controller.bindButtons();
  simHarness.controller.openExportDialog();
  const simInitial = simHarness.previews[0];
  for (const node of simHarness.radios) node.checked = node.value === "heif10";
  simHarness.radios.find((node) => node.value === "heif10").change();
  await flush(6);
  simInitial.resolve(new Uint8Array(8));
  await flush(24);
  req = simHarness.previews.at(-1);
  req.resolve(packetFor(identityFor(req.args, { format: "heif10" })));
  await flush(24);
  assert.equal(
    simHarness.elements.get("export-color-viewing").textContent,
    "正在看的画面：适窗预览 · HDR 成片 · SDR 模拟",
  );
  assert.match(simHarness.elements.get("export-color-presentation").textContent, /实际呈现：SDR 模拟/);
  assert.ok(simHarness.calls.some((call) => call.command === "prod_edr_hide" && call.args.keepProbe === true));
  simHarness.controller.closeDialog();
});

test("显示代次推进（同目标同 headroom）重领所有权并拒收旧代次晚到回执", async (t) => {
  stubImage(t);
  const h = harness({ display: { target: "srgb", generation: 0 } });
  h.controller.bindButtons();
  h.controller.openExportDialog();
  await flush(6);
  const first = h.previews[0];
  assert.equal(first.args.view.displayGeneration, 0);
  // 受控配置切换：同目标、同 DPR/headroom，仅显示配置变化推进代次。
  h.displayState.generation = 1;
  h.controller.handleDisplayEnvironmentChanged();
  await flush(6);
  const claims = h.calls.filter((call) => call.command === "prod_edr_claim");
  assert.equal(claims.at(-1).args.displayGeneration, 1);
  // 旧代次请求仍在途：即使先返回也不得绘制，且随后应按新代次重新请求。
  first.resolve(packetFor(identityFor(first.args, { displayGeneration: 0 })));
  await flush();
  assert.equal(h.elements.get("export-preview-canvas").draws ?? 0, 0, "旧代次回执不得绘制");
  assert.ok(h.previews.length >= 2);
  const second = h.previews.at(-1);
  assert.equal(second.args.view.displayGeneration, 1);
  second.resolve(packetFor(identityFor(second.args, { displayGeneration: 1 })));
  await flush();
  assert.equal(h.elements.get("export-preview-canvas").draws, 1);
  assert.equal(h.controller.previewState, "ready");
  // 身份带来的显示代次与请求不符时同样拒收。
  const color = h.elements.get("export-color");
  color.value = "displayP3";
  color.fire("change");
  await flush(6);
  const third = h.previews.at(-1);
  third.resolve(packetFor(identityFor(third.args, { displayGeneration: 999 })));
  await flush(12);
  assert.equal(h.elements.get("export-preview-canvas").draws, 1, "身份代次不符的回执被拒");
  h.controller.closeDialog();
});

test("原生 EDR 接纳失败退到 SDR 模拟，恢复后按原 HDR 目标重新申请且编辑不变", async (t) => {
  stubImage(t);
  const h = harness({ hdrDoc: { hdr: { blocked: false } }, edrPresent: false });
  const beforeDoc = JSON.stringify(h.context.doc);
  h.controller.bindButtons();
  h.controller.openExportDialog();
  const initial = h.previews[0];
  for (const node of h.radios) node.checked = node.value === "heif10";
  h.radios.find((node) => node.value === "heif10").change();
  await flush(6);
  initial.resolve(new Uint8Array(8));
  await flush(24);
  let req = h.previews.at(-1);
  assert.equal(req.args.output.encode.format, "heif10");
  req.resolve(packetFor(identityFor(req.args, { format: "heif10" })));
  await flush(24);
  assert.match(h.elements.get("export-color-presentation").textContent, /实际呈现：SDR 模拟/);
  assert.equal(
    h.elements.get("export-color-target").textContent,
    "计划文件目标：HEIF · BT.2020 · PQ · 10 位 · 1600 × 1200",
    "原生失败不改写 HDR 文件目标",
  );
  // 再次显示环境变化后原生接纳恢复：仍按用户所选 HDR 目标重新申请。
  h.edr.ok = true;
  h.displayState.generation = 2;
  h.controller.handleDisplayEnvironmentChanged();
  await flush(6);
  req = h.previews.at(-1);
  assert.equal(req.args.output.encode.format, "heif10");
  assert.equal(req.args.view.displayGeneration, 2);
  req.resolve(packetFor(identityFor(req.args, { format: "heif10" })));
  await flush(24);
  assert.match(h.elements.get("export-color-presentation").textContent, /实际呈现：原生 EDR/);
  assert.equal(h.elements.get("export-color-target").textContent, "计划文件目标：HEIF · BT.2020 · PQ · 10 位 · 1600 × 1200");
  assert.equal(JSON.stringify(h.context.doc), beforeDoc, "观看条件变化不改编辑");
  h.controller.closeDialog();
});
