// V4-12/8 · 导出成片预览观察点交接、100% 实际区域、定位图/拖框/键盘/坐标、改尺寸与 HDR 目标。
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createExportController } from "../../src/export/export_controller.js";

const html = readFileSync(new URL("../../src/production.html", import.meta.url), "utf8");
const BINDING = "a".repeat(64);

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
    width: 0, height: 0, id: "",
    setAttribute() {},
    addEventListener(type, handler) { this.handlers[type] = handler; },
    appendChild(child) { this.children.push(child); return child; },
    replaceChildren() { this.children = []; },
    focus() { this.focused = true; },
    fire(type, event = {}) { this.handlers[type]?.(event); },
    getBoundingClientRect() { return { left: 0, top: 0, width: 100, height: 80 }; },
    getContext() {
      return {
        clearRect() {},
        drawImage: () => { node.draws = (node.draws ?? 0) + 1; },
      };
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
  const dims = identity.dimensions ?? [10, 8];
  dv.setUint32(4 + meta.length, dims[0], true);
  dv.setUint32(8 + meta.length, dims[1], true);
  out.set(png, 12 + meta.length);
  return out;
}

const PHOTO_DIMS = {
  p1: [1600, 1200],
  p2: [2000, 1000],
  p3: [1200, 800],
};

function identityFor(args, overrides = {}) {
  const dims = overrides.dimensions ?? PHOTO_DIMS[args.photoId] ?? [1600, 1200];
  const focusView = Boolean(args.view.focus && args.view.viewport);
  const view = overrides.view ?? (args.view.region || focusView ? "region" : "fit");
  const revision = args.photoId === "p2" ? 1 : 5;
  return {
    rowKey: args.photoId,
    photoId: args.photoId,
    bindingSha256: BINDING,
    revision,
    revisionToken: args.photoId === "p2" ? "t1" : "r1",
    variantId: args.photoId === "p2" ? "a" : "v1",
    format: args.output.encode.format,
    size: typeof args.size === "string" ? args.size : "custom",
    dimensions: dims,
    cropDimensions: [1600, 1200],
    compositionId: "c1",
    view,
    clip: Boolean(args.view.clip),
    tag: args.tag,
    ...overrides,
  };
}

function harness({ hdrDoc = null, observation = null } = {}) {
  const context = {
    sessionToken: "7", activationId: 7, editContext: 9, revision: 5,
    sourceSha256: BINDING, sourceDir: "/photos",
    variant: { variantId: "v1", revisionToken: "r1" },
    doc: hdrDoc ?? {},
    currentPhotoId: "p1",
    observation,
    workspaceState: {
      workspaceId: "w1", currentId: "p1", selected: ["p1", "p2"], stars: [],
      entries: [
        { photoId: "p1", name: "一.png" },
        { photoId: "p2", name: "二.png" },
        { photoId: "p3", name: "三.png" },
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
  element("export-preview-canvas").parentElement = element("export-canvas-host");
  element("export-canvas-host").getBoundingClientRect = () => ({ left: 0, top: 0, width: 320, height: 240 });
  element("export-preview-minimap-canvas").getBoundingClientRect = () => ({ left: 0, top: 0, width: 100, height: 80 });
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
        if (String(args?.tag ?? "").startsWith("minimap:")) {
          const identity = identityFor(args, { view: "fit" });
          return packetFor(identity);
        }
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
    fail: () => {},
  });
  const choose = (name, value) => {
    for (const node of radios.get(name)) node.checked = node.value === value;
    radios.get(name).find((node) => node.value === value)?.change();
  };
  return { controller, calls, manifests, previews, elements, radios, choose, context };
}

function manifestFor(args, p2Revision = 1, p2Token = "t1") {
  return {
    manifestId: 30 + p2Revision,
    workspaceId: args.req.workspaceId,
    currentPhotoId: args.req.currentPhotoId,
    activationId: args.req.activationId,
    baseRevision: 5,
    variantId: "v1",
    revisionToken: "r1",
    scope: args.req.scope,
    rows: [
      { photoId: "p1", name: "一.png", kind: "currentConfirmed", revision: 5, variantId: "v1", revisionToken: "r1" },
      { photoId: "p2", name: "二.png", kind: "archiveConfirmed", variantId: "a", variantName: "方案 A", revision: p2Revision, revisionToken: p2Token },
    ],
  };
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

async function flush(n = 24) {
  for (let i = 0; i < n; i += 1) await Promise.resolve();
}

async function tick() {
  await flush(6);
}

const HANDOFF = {
  photoId: "p1", bindingSha256: BINDING, variantId: "v1", revision: 5,
  compositionId: "c1", crop: [1600, 1200], anchor: [400, 300],
};

async function openActualP1(h) {
  h.controller.bindButtons();
  h.controller.openExportDialog();
  await tick();
  assert.equal(h.previews.length, 1);
  const fitReq = h.previews[0];
  fitReq.resolve(packetFor(identityFor(fitReq.args, { view: "fit", region: undefined })));
  await flush();
  assert.equal(h.controller.previewState, "ready");
  const actual = h.elements.get("export-preview-actual");
  actual.checked = true;
  actual.fire("change");
  await tick();
  const actualReq = h.previews.at(-1);
  assert.equal(actualReq.args.view.region.length, 4);
  actualReq.resolve(packetFor(identityFor(actualReq.args, { region: [240, 180, 320, 240] })));
  await flush();
  return { fitReq, actualReq };
}

test("交接已结算裁后观察点，居中映射到 100% 区域并显示同一行定位图与取景框", async (t) => {
  stubImage(t);
  const h = harness({ observation: HANDOFF });
  const { actualReq } = await openActualP1(h);
  assert.deepEqual(actualReq.args.view.region, [240, 180, 320, 240]);
  assert.deepEqual(actualReq.args.view.focus, [0.25, 0.25]);
  assert.equal(h.elements.get("export-preview-x").value, "240");
  assert.equal(h.elements.get("export-preview-y").value, "180");
  const note = h.elements.get("export-preview-note").textContent;
  assert.match(note, /100% 局部/);
  assert.match(note, /实际区域 左 240 上 180/);
  assert.match(note, /1 像素 = 1 设备像素/);
  const minimap = h.elements.get("export-preview-minimap");
  assert.equal(minimap.hidden, false);
  assert.equal(h.elements.get("export-preview-minimap-canvas").hidden, false);
  const frame = h.elements.get("export-preview-minimap-frame");
  assert.equal(frame.hidden, false);
  assert.equal(frame.dataset.x, "240");
  assert.equal(frame.dataset.y, "180");
  assert.equal(frame.dataset.width, "320");
  assert.equal(frame.dataset.height, "240");
  assert.equal(frame.dataset.outputWidth, "1600");
  assert.equal(frame.dataset.outputHeight, "1200");
  assert.equal(frame.style.left, "15.0000%");
  assert.equal(frame.style.top, "15.0000%");
  assert.equal(frame.style.width, "20.0000%");
  assert.equal(frame.style.height, "20.0000%");
  // 主画布按 DPR 折算 CSS 尺寸，保持 1 成片像素 = 1 设备像素（不缩放）。
  const surface = h.elements.get("export-preview-canvas");
  assert.equal(surface.style.width, "32px");
  assert.equal(surface.style.transform, "translate(-50%, -50%)");
});

test("构图草稿仍打开时不交接锚点，首次 100% 从画面中心开始", async (t) => {
  stubImage(t);
  const h = harness({ observation: { ...HANDOFF, draftOpen: true } });
  h.controller.bindButtons();
  h.controller.openExportDialog();
  await tick();
  const fitReq = h.previews[0];
  fitReq.resolve(packetFor(identityFor(fitReq.args, { view: "fit", region: undefined })));
  await flush();
  const actual = h.elements.get("export-preview-actual");
  actual.checked = true;
  actual.fire("change");
  await tick();
  const actualReq = h.previews.at(-1);
  assert.deepEqual(actualReq.args.view.focus, [0.5, 0.5]);
  // 已知输出尺寸时前端居中：1600×1200 中心 (800,600)，视口 320×240 → 左 640 / 上 480。
  assert.deepEqual(actualReq.args.view.region, [640, 480, 320, 240]);
});

test("定位图拖框、取景框方向键与精确坐标输入都更新服务实际区域", async (t) => {
  stubImage(t);
  const h = harness({ observation: HANDOFF });
  await openActualP1(h);
  // 拖框到定位图 75% / 50%：输出 (1200,600)，区域 [1040,480,320,240]。
  const stage = h.elements.get("export-preview-minimap-stage");
  stage.fire("pointerdown", { pointerId: 1, button: 0, clientX: 75, clientY: 40, preventDefault() {} });
  stage.fire("pointerup", { pointerId: 1 });
  await tick();
  let req = h.previews.at(-1);
  assert.deepEqual(req.args.view.region, [1040, 480, 320, 240]);
  req.resolve(packetFor(identityFor(req.args, { region: [1040, 480, 320, 240] })));
  await flush();
  assert.equal(h.elements.get("export-preview-x").value, "1040");
  assert.equal(h.elements.get("export-preview-y").value, "480");
  let frame = h.elements.get("export-preview-minimap-frame");
  assert.equal(frame.style.left, "65.0000%");
  assert.equal(frame.style.top, "40.0000%");

  // 聚焦取景框后方向键移动 1 像素；Shift 10 像素；不触发换片。
  frame.fire("keydown", { key: "ArrowRight", shiftKey: false, preventDefault() {}, stopPropagation() {} });
  await tick();
  req = h.previews.at(-1);
  assert.deepEqual(req.args.view.region, [1041, 480, 320, 240]);
  req.resolve(packetFor(identityFor(req.args, { region: [1041, 480, 320, 240] })));
  await flush();
  assert.equal(h.elements.get("export-preview-x").value, "1041");
  frame = h.elements.get("export-preview-minimap-frame");
  frame.fire("keydown", { key: "ArrowDown", shiftKey: true, preventDefault() {}, stopPropagation() {} });
  await tick();
  req = h.previews.at(-1);
  assert.deepEqual(req.args.view.region, [1041, 490, 320, 240]);
  req.resolve(packetFor(identityFor(req.args, { region: [1041, 490, 320, 240] })));
  await flush();
  assert.equal(h.elements.get("export-preview-y").value, "490");

  // 精确坐标输入按服务实际边界更新取景框与输入框。
  h.elements.get("export-preview-x").value = "100";
  h.elements.get("export-preview-y").value = "50";
  h.elements.get("export-preview-x").fire("change");
  await tick();
  req = h.previews.at(-1);
  assert.deepEqual(req.args.view.region, [100, 50, 320, 240]);
  req.resolve(packetFor(identityFor(req.args, { region: [100, 50, 320, 240] })));
  await flush();
  assert.equal(h.elements.get("export-preview-x").value, "100");
  assert.equal(h.elements.get("export-preview-y").value, "50");
  frame = h.elements.get("export-preview-minimap-frame");
  assert.equal(frame.style.left, "6.2500%");
  assert.match(frame.style.top, /^4\.16/);
});

test("改尺寸按新输出像素格重新映射同一观察点，改回原尺寸恢复原区域", async (t) => {
  stubImage(t);
  const h = harness({ observation: HANDOFF });
  await openActualP1(h);
  h.choose("export-size", "fit2048");
  await tick();
  let req = h.previews.at(-1);
  assert.equal(req.args.view.region, null, "尺寸变化交服务按新输出尺寸居中");
  assert.deepEqual(req.args.view.focus, [0.25, 0.25]);
  assert.deepEqual(req.args.view.viewport, [320, 240]);
  req.resolve(packetFor(identityFor(req.args, {
    dimensions: [800, 600], cropDimensions: [1600, 1200], compositionId: "c1",
    region: [40, 30, 320, 240],
  })));
  await flush();
  assert.equal(h.elements.get("export-preview-x").value, "40");
  assert.equal(h.elements.get("export-preview-y").value, "30");
  let frame = h.elements.get("export-preview-minimap-frame");
  assert.equal(frame.style.left, "5.0000%");
  assert.equal(frame.style.top, "5.0000%");
  assert.equal(frame.dataset.outputWidth, "800");

  h.choose("export-size", "original");
  await tick();
  req = h.previews.at(-1);
  assert.equal(req.args.view.region, null);
  assert.deepEqual(req.args.view.focus, [0.25, 0.25], "目标观察点未被临时尺寸覆盖");
  req.resolve(packetFor(identityFor(req.args, {
    dimensions: [1600, 1200], cropDimensions: [1600, 1200], compositionId: "c1",
    region: [240, 180, 320, 240],
  })));
  await flush();
  assert.equal(h.elements.get("export-preview-x").value, "240");
  assert.equal(h.elements.get("export-preview-y").value, "180");
  frame = h.elements.get("export-preview-minimap-frame");
  assert.equal(frame.style.left, "15.0000%");
  assert.equal(frame.style.top, "15.0000%");
});

test("翻行按行恢复观察点：A→B→A 各自保持，B 首次从中心开始", async (t) => {
  stubImage(t);
  const h = harness({ observation: HANDOFF });
  h.controller.bindButtons();
  h.controller.openExportDialog();
  h.choose("export-scope", "selected");
  await tick();
  h.manifests[0].resolve(manifestFor(h.manifests[0].args));
  await tick();
  // 丢弃打开时的旧范围在途预览，让当前行请求发出。
  h.previews[0].resolve(new Uint8Array(8));
  await flush();
  let req = h.previews.at(-1);
  assert.equal(req.args.photoId, "p1");
  req.resolve(packetFor(identityFor(req.args, { view: "fit", region: undefined })));
  await flush();
  assert.equal(h.controller.previewState, "ready");

  const actual = h.elements.get("export-preview-actual");
  actual.checked = true;
  actual.fire("change");
  await tick();
  req = h.previews.at(-1);
  assert.equal(req.args.photoId, "p1");
  assert.deepEqual(req.args.view.region, [240, 180, 320, 240]);
  req.resolve(packetFor(identityFor(req.args, { region: [240, 180, 320, 240] })));
  await flush();

  // 翻到 B：在本次面板首次无交接/无记忆，从中心开始；2000×1000 中心 (1000,500)。
  h.elements.get("export-next").fire("click");
  await tick();
  req = h.previews.at(-1);
  assert.equal(req.args.photoId, "p2");
  assert.equal(req.args.view.region, null);
  assert.deepEqual(req.args.view.focus, [0.5, 0.5]);
  req.resolve(packetFor(identityFor(req.args, { region: [840, 380, 320, 240] })));
  await flush();
  assert.equal(h.elements.get("export-preview-x").value, "840");
  assert.equal(h.elements.get("export-preview-y").value, "380");

  // 翻回 A：找回 A 的观察点 0.25/0.25。
  h.elements.get("export-prev").fire("click");
  await tick();
  req = h.previews.at(-1);
  assert.equal(req.args.photoId, "p1");
  assert.deepEqual(req.args.view.focus, [0.25, 0.25]);
  req.resolve(packetFor(identityFor(req.args, { region: [240, 180, 320, 240] })));
  await flush();
  assert.equal(h.elements.get("export-preview-x").value, "240");
  assert.equal(h.elements.get("export-preview-y").value, "180");
  assert.equal(h.elements.get("export-preview-minimap-frame").style.left, "15.0000%");
});

test("行修订推进后重新核对身份，同几何承接观察点并在新修订上继续", async (t) => {
  stubImage(t);
  const h = harness({ observation: HANDOFF });
  h.controller.bindButtons();
  h.controller.openExportDialog();
  h.choose("export-scope", "selected");
  await tick();
  h.manifests[0].resolve(manifestFor(h.manifests[0].args));
  await tick();
  h.previews[0].resolve(new Uint8Array(8));
  await flush();
  let req = h.previews.at(-1);
  req.resolve(packetFor(identityFor(req.args, { view: "fit", region: undefined })));
  await flush();
  // 切到 p2 并进入 100%：先取中心，再以坐标输入把观察点移到 (500,250) = 0.25/0.25。
  h.elements.get("export-next").fire("click");
  await tick();
  req = h.previews.at(-1);
  assert.equal(req.args.photoId, "p2");
  req.resolve(packetFor(identityFor(req.args, { view: "fit", region: undefined })));
  await flush();
  const actual = h.elements.get("export-preview-actual");
  actual.checked = true;
  actual.fire("change");
  await tick();
  req = h.previews.at(-1);
  assert.equal(req.args.photoId, "p2");
  assert.deepEqual(req.args.view.region, [840, 380, 320, 240]);
  assert.deepEqual(req.args.view.focus, [0.5, 0.5]);
  req.resolve(packetFor(identityFor(req.args, { region: [840, 380, 320, 240] })));
  await flush();
  h.elements.get("export-preview-x").value = "340";
  h.elements.get("export-preview-y").value = "130";
  h.elements.get("export-preview-x").fire("change");
  await tick();
  req = h.previews.at(-1);
  assert.deepEqual(req.args.view.region, [340, 130, 320, 240]);
  req.resolve(packetFor(identityFor(req.args, { region: [340, 130, 320, 240] })));
  await flush();
  assert.equal(h.elements.get("export-preview-x").value, "340");

  // p2 的指定版本推进到修订 2（组修订未变）：回执不符触发重核清单。
  h.choose("export-size", "fit2048");
  await tick();
  req = h.previews.at(-1);
  req.resolve(packetFor(identityFor(req.args, {
    revision: 2, revisionToken: "t2", dimensions: [800, 600], cropDimensions: [1600, 1200],
    compositionId: "c1", region: [40, 30, 320, 240],
  })));
  await flush();
  assert.equal(h.manifests.length, 2, "版本推进触发重新核对清单");
  assert.match(h.elements.get("export-preview-note").textContent, /版本已推进/);
  h.manifests[1].resolve(manifestFor(h.manifests[1].args, 2, "t2"));
  await flush(24);
  req = h.previews.at(-1);
  assert.equal(req.args.photoId, "p2");
  assert.equal(req.args.view.region, null);
  assert.deepEqual(req.args.view.focus, [0.25, 0.25], "同几何重核后承接原观察点");
  req.resolve(packetFor(identityFor(req.args, {
    revision: 2, revisionToken: "t2", dimensions: [800, 600], cropDimensions: [1600, 1200],
    compositionId: "c1", region: [40, 30, 320, 240],
  })));
  await flush();
  assert.equal(h.controller.previewState, "ready");
  assert.equal(h.elements.get("export-preview-x").value, "40");
  assert.equal(h.elements.get("export-preview-y").value, "30");
});

test("重核身份发现构图变化时清回中心并重新申请，不沿用旧区域", async (t) => {
  stubImage(t);
  const h = harness({ observation: HANDOFF });
  await openActualP1(h);
  h.choose("export-size", "fit2048");
  await tick();
  let req = h.previews.at(-1);
  assert.deepEqual(req.args.view.focus, [0.25, 0.25]);
  // 新回执构图/裁后画幅已变化：旧取景不能承接，控制器应清回中心并再次申请。
  req.resolve(packetFor(identityFor(req.args, {
    dimensions: [800, 600], cropDimensions: [1200, 900], compositionId: "c2",
    region: [40, 30, 320, 240],
  })));
  await flush();
  assert.match(h.elements.get("export-preview-note").textContent, /构图已变化/);
  const retry = h.previews.at(-1);
  assert.notEqual(retry, req);
  assert.deepEqual(retry.args.view.focus, [0.5, 0.5]);
  retry.resolve(packetFor(identityFor(retry.args, {
    dimensions: [800, 600], cropDimensions: [1200, 900], compositionId: "c2",
    region: [140, 130, 320, 240],
  })));
  await flush();
  assert.equal(h.controller.previewState, "ready");
  assert.equal(h.elements.get("export-preview-x").value, "140");
  assert.equal(h.elements.get("export-preview-y").value, "130");
});

test("HDR 目标的 100% 预览沿用同一观察点与物理像素映射", async (t) => {
  stubImage(t);
  const h = harness({ hdrDoc: { hdr: { blocked: false } }, observation: HANDOFF });
  h.controller.bindButtons();
  h.controller.openExportDialog();
  const initial = h.previews[0];
  for (const node of h.radios.get("export-format")) node.checked = node.value === "heif10";
  h.radios.get("export-format").find((node) => node.value === "heif10").change(true);
  await tick();
  initial.resolve(new Uint8Array(8));
  await flush(24);
  let req = h.previews.at(-1);
  assert.equal(req.args.output.encode.format, "heif10");
  req.resolve(packetFor(identityFor(req.args, {
    view: "fit", region: undefined, format: "heif10",
  })));
  await flush(24);
  const actual = h.elements.get("export-preview-actual");
  actual.checked = true;
  actual.fire("change");
  await tick();
  req = h.previews.at(-1);
  assert.equal(req.args.output.encode.format, "heif10");
  assert.deepEqual(req.args.view.region, [240, 180, 320, 240]);
  req.resolve(packetFor(identityFor(req.args, {
    format: "heif10", region: [240, 180, 320, 240],
  })));
  await flush(24);
  assert.ok(h.calls.some((call) => call.command === "prod_edr_present"));
  assert.match(h.elements.get("export-preview-note").textContent, /100% 局部/);
  assert.match(h.elements.get("export-preview-note").textContent, /原生 EDR/);
  assert.equal(h.elements.get("export-preview-x").value, "240");
  assert.equal(h.elements.get("export-preview-y").value, "180");
  h.controller.closeDialog();
});
