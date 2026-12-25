// V4-12/10–11 · 导出目标诊断开关、图例、只读取样、迟到的统计/叠层拒收与 SDR 检查视图。
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createExportController } from "../../src/export/export_controller.js";

const html = readFileSync(new URL("../../src/production.html", import.meta.url), "utf8");
const BINDING = "b".repeat(64);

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
    width: 0, height: 0, id: "", attrs: {},
    setAttribute(name, value) { node.attrs[name] = String(value); },
    addEventListener(type, handler) { node.handlers[type] = handler; },
    appendChild(child) { node.children.push(child); return child; },
    append(...children) { node.children.push(...children); },
    replaceChildren(...children) { node.children = children; },
    focus() { node.focused = true; },
    fire(type, event = {}) { node.handlers[type]?.(event); },
    getBoundingClientRect() { return node.rect ?? { left: 0, top: 0, width: 100, height: 80 }; },
    getContext() {
      if (!node._ctx) {
        const ops = node.ctxOps = { createImageData: 0, putImageData: [], draws: [] };
        node._ctx = {
          clearRect() {},
          drawImage(...args) {
            ops.draws.push(args);
            node.draws = (node.draws ?? 0) + 1;
          },
          createImageData(width, height) {
            ops.createImageData += 1;
            return { width, height, data: new Uint8ClampedArray(width * height * 4) };
          },
          putImageData(imageData, x, y) {
            ops.putImageData.push({
              width: imageData.width, height: imageData.height, x, y,
              first: Array.from(imageData.data.slice(0, 4)),
              data: imageData.data,
            });
          },
          getImageData() { return { data: new Uint8ClampedArray([1, 2, 3, 255]) }; },
        };
      }
      return node._ctx;
    },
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
  const dims = identity.dimensions ?? [400, 300];
  dv.setUint32(4 + meta.length, dims[0], true);
  dv.setUint32(8 + meta.length, dims[1], true);
  out.set(png, 12 + meta.length);
  return out;
}

function diagnosticsPacket(meta, mask) {
  const metaBytes = new TextEncoder().encode(JSON.stringify(meta));
  const out = new Uint8Array(4 + metaBytes.length + mask.length);
  new DataView(out.buffer).setUint32(0, metaBytes.length, true);
  out.set(metaBytes, 4);
  out.set(mask, 4 + metaBytes.length);
  return out;
}

function stubImage(t, dims = [32, 18]) {
  const prevImage = globalThis.Image;
  const prevCreate = URL.createObjectURL;
  const prevRevoke = URL.revokeObjectURL;
  globalThis.Image = class {
    constructor() { this.naturalWidth = dims[0]; this.naturalHeight = dims[1]; }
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

function maskBytes() {
  const mask = new Uint8Array(Math.ceil((32 * 18) / 2));
  // x0=5（高光+色域重叠），x1=1（高光），x2=4（色域），x3=2（暗部）
  mask[0] = 0x15;
  mask[1] = 0x24;
  return mask;
}

function identityFor(args, overrides = {}) {
  const view = overrides.view ?? (args.view.region || (args.view.focus && args.view.viewport) ? "region" : "fit");
  const region = view === "region"
    ? overrides.region ?? args.view.region ?? [100, 80, 300, 200]
    : null;
  return {
    rowKey: args.photoId,
    photoId: args.photoId,
    bindingSha256: BINDING,
    revision: 5,
    revisionToken: "r1",
    variantId: "v1",
    format: args.output.encode.format,
    size: "original",
    dimensions: [400, 300],
    cropDimensions: [400, 300],
    compositionId: "c1",
    view,
    ...(region ? { region } : {}),
    displayGeneration: args.view.displayGeneration ?? 0,
    clip: Boolean(args.view.clip),
    tag: args.tag,
    ...overrides,
  };
}

function harness(t, { hdrDoc = null, deferPresent = false } = {}) {
  stubImage(t);
  const context = {
    sessionToken: "7", activationId: 7, editContext: 9, revision: 5,
    sourceSha256: BINDING, sourceDir: "/photos",
    variant: { variantId: "v1", revisionToken: "r1" },
    doc: hdrDoc ?? {},
    currentPhotoId: "p1",
    workspaceState: {
      workspaceId: "w1", currentId: "p1", selected: ["p1", "p2"], stars: [],
      entries: [
        { photoId: "p1", name: "一.png" },
        { photoId: "p2", name: "二.png" },
      ],
    },
  };
  const calls = [];
  const previews = [];
  const diagRequests = [];
  const presents = [];
  const manifests = [];
  const sidecars = new Map();
  const elements = new Map();
  const created = [];
  const radios = radioGroups();
  const element = (id) => {
    if (!elements.has(id)) {
      const node = makeNode(id.endsWith("canvas") ? "canvas" : "div");
      node.id = id;
      elements.set(id, node);
    }
    return elements.get(id);
  };
  for (const match of html.matchAll(/id="([^"]+)"/g)) element(match[1]);
  element("export-preview-canvas").rect = { left: 0, top: 0, width: 100, height: 80 };
  element("export-preview-canvas").parentElement = element("export-canvas-host");
  element("export-canvas-host").getBoundingClientRect = () => ({ left: 0, top: 0, width: 320, height: 240 });
  element("export-preview-minimap-canvas").rect = { left: 0, top: 0, width: 100, height: 80 };
  const doc = {
    getElementById: element,
    createElement: (tag) => {
      const node = makeNode(tag);
      created.push(node);
      return node;
    },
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
  const controller = createExportController({
    document: doc,
    invoke: async (command, args) => {
      calls.push({ command, args });
      if (command === "prod_export_capabilities") return [];
      if (command === "prod_publish_reconcile") return { available: true, items: [] };
      if (command === "prod_export_directory_default") return null;
      if (command === "prod_export_manifest") {
        return new Promise((resolve, reject) => manifests.push({ resolve, reject, args }));
      }
      if (command === "prod_export_manifest_cancel") return "ok";
      if (command === "prod_export_row_preview") {
        if (String(args?.tag ?? "").startsWith("minimap:")) {
          const identity = identityFor(args, { view: "fit" });
          return packetFor(identity);
        }
        return new Promise((resolve, reject) => previews.push({ resolve, reject, args }));
      }
      if (command === "prod_export_diagnostics") {
        return new Promise((resolve, reject) => diagRequests.push({ resolve, reject, args }));
      }
      if (command === "prod_edr_capabilities") return { currentHeadroom: 1.4, edrAvailable: true };
      if (command === "prod_edr_present") {
        if (deferPresent) {
          return new Promise((resolve, reject) => presents.push({ resolve, reject, args }));
        }
        return true;
      }
      if (command === "prod_edr_hide") return true;
      return null;
    },
    listen: () => {},
    readExportContext: () => context,
    status: () => {},
    clearError: () => {},
    fail: () => {},
  });
  controller.bindButtons();
  const choose = (name, value) => {
    for (const node of radios.get(name)) node.checked = node.value === value;
    radios.get(name).find((node) => node.value === value)?.change();
  };
  const resolvePreview = (preview, overrides = {}) => {
    const args = preview.args;
    const identity = identityFor(args, overrides);
    const anyDiag = Boolean(args.view.diagnoseExposure || args.view.diagnoseGamut);
    const sampleReq = Array.isArray(args.view.sample) ? args.view.sample : null;
    const stats = anyDiag
      ? {
          width: 32, height: 18, scope: "target", referenceWhite: 1, ceiling: 1,
          tolerance: 0.0005, valid: 576, highlight: 12, shadow: 8, gamut: 20, overlap: 4,
        }
      : null;
    const targetStats = anyDiag || sampleReq
      ? {
          width: 32, height: 18,
          colorSpace: identity.format === "heif10" ? "BT.2020" : "sRGB",
          transfer: identity.format === "heif10" ? "PQ" : "SDR",
          valid: 576, lumaMin: 0, lumaMax: 0.95, lumaMean: 0.4,
          codeMean: [0.5, 0.4, 0.3],
        }
      : null;
    const sample = sampleReq
      ? {
          x: sampleReq[0], y: sampleReq[1], alpha: 1,
          colorSpace: identity.format === "heif10" ? "BT.2020" : "sRGB",
          transfer: identity.format === "heif10" ? "PQ" : "SDR",
          linear: [0.2, 0.3, 0.4], code: [0.5, 0.6, 0.7], inRange: true,
        }
      : null;
    const mask = anyDiag ? maskBytes() : new Uint8Array();
    const meta = {
      key: args.tag, tag: args.tag, photoId: args.photoId, rowKey: args.photoId,
      revision: identity.revision, format: identity.format, size: identity.size,
      view: identity.view, region: identity.region ?? null, clip: Boolean(args.view.clip),
      displayGeneration: identity.displayGeneration ?? null,
      stats, targetStats, sample,
    };
    sidecars.set(args.tag, { meta, mask });
    preview.resolve(packetFor(identity));
    return { identity, meta, mask };
  };
  const resolveDiag = (request, mutate = null) => {
    const side = sidecars.get(request.args.tag);
    assert.ok(side, "诊断请求必须对应已回执预览的 tag");
    const meta = mutate ? mutate(side.meta) : side.meta;
    request.resolve(diagnosticsPacket(meta, side.mask));
    return meta;
  };
  const takePreview = async () => {
    await flush();
    const preview = previews.shift();
    assert.ok(preview, "应当已有预览请求");
    return preview;
  };
  return {
    controller, calls, previews, diagRequests, presents, manifests, sidecars, elements, radios,
    created, choose, resolvePreview, resolveDiag, takePreview, context,
  };
}

async function flush() {
  for (let i = 0; i < 16; i += 1) await Promise.resolve();
  await new Promise((resolve) => setTimeout(resolve, 0));
}

function manifestFor(args) {
  return {
    manifestId: 31,
    workspaceId: args.req.workspaceId,
    currentPhotoId: args.req.currentPhotoId,
    activationId: args.req.activationId,
    baseRevision: 5,
    variantId: "v1",
    revisionToken: "r1",
    scope: args.req.scope,
    rows: [
      { photoId: "p1", name: "一.png", kind: "currentConfirmed", revision: 5, variantId: "v1", revisionToken: "r1" },
      { photoId: "p2", name: "二.png", kind: "archiveConfirmed", revision: 5, variantId: "v1", revisionToken: "r1" },
    ],
  };
}

function previewCommands(calls) {
  return calls.map((c) => c.command).filter((cmd) => cmd.startsWith("prod_export_row_preview")
    || cmd === "prod_export_diagnostics" || cmd === "prod_upload" || cmd === "prod_export_begin"
    || cmd === "prod_export_preflight");
}

test("导出诊断开关独立、目标统计/叠层按回执接纳且不改规格或历史", async (t) => {
  const h = harness(t);
  h.controller.openExportDialog();
  await flush();
  const first = await h.takePreview();
  const initialOutput = JSON.stringify(first.args.output);
  h.resolvePreview(first);
  await flush();
  assert.equal(h.controller.previewState, "ready");
  const initialCommands = previewCommands(h.calls);

  const exposure = h.elements.get("export-diag-exposure");
  exposure.checked = true;
  exposure.fire("change");
  const second = await h.takePreview();
  assert.equal(second.args.view.diagnoseExposure, true);
  assert.equal(second.args.view.diagnoseGamut, undefined);
  assert.equal(second.args.view.sample, undefined);
  assert.equal(JSON.stringify(second.args.output), initialOutput, "开关不改变导出规格");
  assert.equal(h.elements.get("export-diag-stats").textContent, "检查更新中…");
  h.resolvePreview(second);
  await flush();
  assert.equal(h.diagRequests.length, 1);
  h.resolveDiag(h.diagRequests.shift());
  await flush();
  const stats = h.elements.get("export-diag-stats").textContent;
  assert.match(stats, /目标 · sRGB SDR/);
  assert.match(stats, /高光 2\.1%/);
  assert.equal(h.elements.get("export-diag-legend").hidden, false);
  const layers = h.created.filter((node) => node.tag === "canvas" && node.width === 32 && node.height === 18);
  const firstLayer = layers.at(-1);
  assert.ok(firstLayer?.ctxOps?.putImageData?.length, "应生成目标叠层");
  assert.deepEqual(firstLayer.ctxOps.putImageData[0].first, [255, 82, 82, 148], "单开曝光时重叠像素按高光着色");

  const gamut = h.elements.get("export-diag-gamut");
  gamut.checked = true;
  gamut.fire("change");
  const third = await h.takePreview();
  assert.equal(third.args.view.diagnoseExposure, true);
  assert.equal(third.args.view.diagnoseGamut, true);
  h.resolvePreview(third);
  await flush();
  h.resolveDiag(h.diagRequests.shift());
  await flush();
  assert.match(h.elements.get("export-diag-stats").textContent, /色域 3\.5%/);
  assert.match(h.elements.get("export-diag-stats").textContent, /重叠 0\.7%/);
  const legend = h.elements.get("export-diag-legend");
  assert.equal(legend.children.length, 4);
  const labels = legend.children.map((item) => item.children.map((part) => part.textContent).join("|"));
  assert.ok(labels.some((text) => text.includes("重叠")));
  const bothLayers = h.created.filter((node) => node.tag === "canvas" && node.width === 32 && node.height === 18);
  assert.deepEqual(bothLayers.at(-1).ctxOps.putImageData[0].first, [190, 92, 255, 168], "双开重叠用单独图例色");

  exposure.checked = false;
  exposure.fire("change");
  const fourth = await h.takePreview();
  assert.equal(fourth.args.view.diagnoseExposure, undefined);
  assert.equal(fourth.args.view.diagnoseGamut, true);
  h.resolvePreview(fourth);
  await flush();
  h.resolveDiag(h.diagRequests.shift());
  await flush();
  assert.match(h.elements.get("export-diag-stats").textContent, /色域 3\.5%/);
  assert.doesNotMatch(h.elements.get("export-diag-stats").textContent, /高光/);
  assert.equal(JSON.stringify(fourth.args.output), initialOutput);
  const afterCommands = previewCommands(h.calls);
  assert.ok(afterCommands.includes("prod_export_row_preview"));
  assert.ok(!afterCommands.includes("prod_export_begin"));
  assert.ok(!afterCommands.some((cmd) => cmd === "prod_export_preflight"));
  assert.ok(initialCommands.every((cmd) => cmd === "prod_export_row_preview" || cmd === "prod_export_diagnostics"));
});

test("导出目标取色按 contain 留边映射、只发取样请求并读取目标读数，不写规格", async (t) => {
  const h = harness(t);
  h.controller.openExportDialog();
  await flush();
  const first = await h.takePreview();
  const initialOutput = JSON.stringify(first.args.output);
  h.resolvePreview(first);
  await flush();
  assert.equal(h.controller.previewState, "ready");

  const pick = h.elements.get("export-diag-pick");
  pick.fire("click");
  assert.equal(pick.textContent, "取色中…点画面");
  h.elements.get("export-preview").fire("click", {
    clientX: 50, clientY: 40, target: h.elements.get("export-preview-canvas"), preventDefault() {},
  });
  const sampleRequest = await h.takePreview();
  assert.deepEqual(sampleRequest.args.view.sample, [16, 9], "扣除上下留边后落在成片中心像素");
  assert.equal(sampleRequest.args.view.diagnoseExposure, undefined);
  assert.equal(sampleRequest.args.view.diagnoseGamut, undefined);
  assert.equal(JSON.stringify(sampleRequest.args.output), initialOutput);
  h.resolvePreview(sampleRequest);
  await flush();
  h.resolveDiag(h.diagRequests.shift());
  await flush();
  const sample = h.elements.get("export-diag-sample").textContent;
  assert.match(sample, /目标取样 \(16, 9\)/);
  assert.match(sample, /sRGB SDR/);
  assert.match(sample, /在目标范围内/);
  assert.match(sample, /适窗预览/);
  assert.match(h.elements.get("export-diag-stats").textContent, /目标 · sRGB SDR/);
  assert.equal(h.elements.get("export-diag-legend").hidden, true, "未开警示时不显示警示图例");
  const draws = h.elements.get("export-preview-canvas").ctxOps.draws;
  assert.ok(draws.length >= 1);
  assert.ok(draws.every((args) => args[0]?.tag !== "canvas"), "无警示开关时只画成片，不叠层");
  pick.fire("click");
  assert.equal(pick.textContent, "目标取色");
  assert.equal(h.previews.length, 0, "退出取色不重发预览");
});

test("改规格清除旧统计/叠层，迟到或身份不符的诊断包不得落入新预览", async (t) => {
  const h = harness(t);
  h.controller.openExportDialog();
  await flush();
  const first = await h.takePreview();
  h.resolvePreview(first);
  await flush();
  const exposure = h.elements.get("export-diag-exposure");
  exposure.checked = true;
  exposure.fire("change");
  const second = await h.takePreview();
  h.resolvePreview(second);
  await flush();
  assert.equal(h.diagRequests.length, 1);
  const oldDiag = h.diagRequests.shift();
  const oldTag = oldDiag.args.tag;

  h.choose("export-format", "jpeg");
  const third = await h.takePreview();
  assert.notEqual(third.args.tag, oldTag);
  assert.equal(h.elements.get("export-diag-stats").textContent, "检查更新中…");
  h.resolveDiag(oldDiag);
  await flush();
  assert.equal(h.elements.get("export-diag-stats").textContent, "检查更新中…", "迟到的旧规格统计被拒收");
  h.resolvePreview(third);
  await flush();
  assert.equal(h.diagRequests.length, 1);
  const newDiag = h.diagRequests.shift();
  h.resolveDiag(newDiag, (meta) => ({ ...meta, displayGeneration: Number(meta.displayGeneration) + 1 }));
  await flush();
  assert.equal(h.elements.get("export-diag-stats").textContent, "检查失败，可调整视图后重试");
  assert.equal(h.elements.get("export-diag-sample").textContent, "");
});

test("翻行清除旧行统计与取色，旧行迟到诊断不得覆盖新行", async (t) => {
  const h = harness(t);
  h.controller.openExportDialog();
  await flush();
  const initial = await h.takePreview();
  h.resolvePreview(initial);
  await flush();
  h.choose("export-scope", "selected");
  await flush();
  assert.equal(h.manifests.length, 1);
  h.manifests.shift().resolve(manifestFor(h.calls.find((c) => c.command === "prod_export_manifest").args));
  await flush();
  const first = await h.takePreview();
  assert.equal(first.args.photoId, "p1");
  h.resolvePreview(first);
  await flush();
  const exposure = h.elements.get("export-diag-exposure");
  exposure.checked = true;
  exposure.fire("change");
  const p1DiagPreview = await h.takePreview();
  assert.equal(p1DiagPreview.args.photoId, "p1");
  h.resolvePreview(p1DiagPreview);
  await flush();
  const p1Diag = h.diagRequests.shift();
  assert.ok(p1Diag, "旧行诊断请求已发出");

  h.elements.get("export-next").fire("click");
  const p2Preview = await h.takePreview();
  assert.equal(p2Preview.args.photoId, "p2");
  assert.equal(h.elements.get("export-diag-stats").textContent, "检查更新中…");
  assert.equal(h.elements.get("export-diag-sample").textContent, "");
  h.resolveDiag(p1Diag, (meta) => ({
    ...meta,
    targetStats: { ...meta.targetStats, colorSpace: "Display P3" },
  }));
  await flush();
  assert.equal(h.elements.get("export-diag-stats").textContent, "检查更新中…", "旧行迟到诊断不得落入新行");
  h.resolvePreview(p2Preview);
  await flush();
  assert.equal(h.diagRequests.length, 1);
  const p2Diag = h.diagRequests.shift();
  h.resolveDiag(p2Diag);
  await flush();
  assert.match(h.elements.get("export-diag-stats").textContent, /目标 · sRGB SDR/);
});

test("关闭导出释放诊断叠层与开关，迟到诊断和原生隐藏不会作用到新会话", async (t) => {
  const h = harness(t);
  h.controller.openExportDialog();
  await flush();
  const first = await h.takePreview();
  h.resolvePreview(first);
  await flush();
  const exposure = h.elements.get("export-diag-exposure");
  exposure.checked = true;
  exposure.fire("change");
  const second = await h.takePreview();
  h.resolvePreview(second);
  await flush();
  const lateDiag = h.diagRequests.shift();
  h.elements.get("export-diag-pick").fire("click");
  assert.equal(h.elements.get("export-diag-pick").textContent, "取色中…点画面");

  h.controller.closeDialog();
  await flush();
  assert.equal(h.elements.get("export-diag-exposure").checked, false);
  assert.equal(h.elements.get("export-diag-gamut").checked, false);
  assert.equal(h.elements.get("export-diag-pick").textContent, "目标取色");
  assert.equal(h.elements.get("export-diag-stats").textContent, "");
  assert.equal(h.elements.get("export-diag-sample").textContent, "");
  assert.equal(h.elements.get("export-diag-legend").hidden, true);
  const drawsBefore = h.elements.get("export-preview-canvas").ctxOps.draws.length;
  h.resolveDiag(lateDiag);
  await flush();
  assert.equal(h.elements.get("export-diag-stats").textContent, "");
  assert.equal(h.elements.get("export-preview-canvas").ctxOps.draws.length, drawsBefore, "关窗后迟到诊断不画叠层");
});

test("有损格式预览明确标注不含压缩效果，无损格式不误标", async (t) => {
  const h = harness(t);
  h.controller.openExportDialog();
  await flush();
  const first = await h.takePreview();
  h.resolvePreview(first);
  await flush();
  assert.doesNotMatch(h.elements.get("export-preview-note").textContent, /预览不含/);
  for (const [format, label] of [["jpeg", "JPEG"], ["webp", "WEBP"], ["heic", "HEIC"], ["avif", "AVIF"]]) {
    h.choose("export-format", format);
    await flush();
    const preview = await h.takePreview();
    h.resolvePreview(preview);
    await flush();
    assert.match(
      h.elements.get("export-preview-note").textContent,
      new RegExp(`预览不含 ${label} 压缩效果`),
      format,
    );
  }
  h.choose("export-format", "tiff");
  await flush();
  const tiff = await h.takePreview();
  h.resolvePreview(tiff);
  await flush();
  assert.doesNotMatch(h.elements.get("export-preview-note").textContent, /预览不含/);
});

test("HDR 导出开启警示切到标注 SDR 检查并关闭原生 EDR，关闭后恢复原生呈现", async (t) => {  const h = harness(t, { hdrDoc: { hdr: {} } });
  t.after(() => h.controller.closeDialog());
  h.controller.openExportDialog();
  await flush();
  const initial = await h.takePreview();
  h.resolvePreview(initial);
  await flush();
  h.choose("export-format", "heif10");
  await flush();
  const nativePreview = await h.takePreview();
  assert.equal(nativePreview.args.output.encode.format, "heif10");
  assert.equal(nativePreview.args.view.edrHeadroom, 1.4);
  h.resolvePreview(nativePreview);
  await flush();
  assert.ok(h.calls.some((c) => c.command === "prod_edr_present"));
  assert.match(h.elements.get("export-color-presentation").textContent, /实际呈现：原生 EDR/);
  assert.match(h.elements.get("export-preview-note").textContent, /原生 EDR/);
  const presentsBefore = h.calls.filter((c) => c.command === "prod_edr_present").length;

  const exposure = h.elements.get("export-diag-exposure");
  exposure.checked = true;
  exposure.fire("change");
  const checkPreview = await h.takePreview();
  assert.equal(checkPreview.args.view.diagnoseExposure, true);
  assert.equal(checkPreview.args.view.edrHeadroom, null, "SDR 检查视图不申请原生 EDR");
  h.resolvePreview(checkPreview);
  await flush();
  assert.match(h.elements.get("export-color-presentation").textContent, /SDR 检查（原生 EDR 不可叠加警示）/);
  assert.match(h.elements.get("export-preview-note").textContent, /SDR 检查（原生 EDR 不可叠加警示）/);
  assert.equal(h.calls.filter((c) => c.command === "prod_edr_present").length, presentsBefore);
  assert.ok(h.calls.some((c) => c.command === "prod_edr_hide"));
  h.resolveDiag(h.diagRequests.shift());
  await flush();
  assert.match(h.elements.get("export-diag-stats").textContent, /目标 · BT\.2020 PQ/);
  const layer = h.created.filter((node) => node.tag === "canvas" && node.width === 32 && node.height === 18).at(-1);
  assert.ok(layer?.ctxOps?.putImageData?.length, "SDR 检查视图仍可叠加警示");

  exposure.checked = false;
  exposure.fire("change");
  const restoredPreview = await h.takePreview();
  assert.equal(restoredPreview.args.view.diagnoseExposure, undefined);
  assert.equal(restoredPreview.args.view.edrHeadroom, 1.4);
  h.resolvePreview(restoredPreview);
  await flush();
  assert.ok(h.calls.filter((c) => c.command === "prod_edr_present").length > presentsBefore);
  assert.match(h.elements.get("export-color-presentation").textContent, /实际呈现：原生 EDR/);
  assert.match(h.elements.get("export-preview-note").textContent, /原生 EDR/);
  assert.equal(h.elements.get("export-diag-stats").textContent, "");
});

test("HDR 检查视图切换期间迟到的原生展示按发起所有权撤下", async (t) => {
  const h = harness(t, { hdrDoc: { hdr: {} }, deferPresent: true });
  t.after(() => h.controller.closeDialog());
  h.controller.openExportDialog();
  await flush();
  const initial = await h.takePreview();
  h.resolvePreview(initial);
  await flush();
  h.choose("export-format", "heif10");
  await flush();
  const nativePreview = await h.takePreview();
  h.resolvePreview(nativePreview);
  await flush();
  assert.equal(h.presents.length, 1);
  const oldPresent = h.presents.shift();
  const oldOwner = oldPresent.args.owner;

  const exposure = h.elements.get("export-diag-exposure");
  exposure.checked = true;
  exposure.fire("change");
  oldPresent.resolve(true);
  await flush();
  const oldHides = h.calls.filter((c) => c.command === "prod_edr_hide"
    && c.args.owner === oldOwner && c.args.keepProbe === false);
  assert.ok(oldHides.length >= 1, "迟到接纳的原生层须按原所有权撤下");
  const checkPreview = await h.takePreview();
  assert.equal(checkPreview.args.view.diagnoseExposure, true);
  assert.equal(checkPreview.args.view.edrHeadroom, null);
  h.resolvePreview(checkPreview);
  await flush();
  assert.match(h.elements.get("export-color-presentation").textContent, /SDR 检查（原生 EDR 不可叠加警示）/);
});
