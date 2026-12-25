// V4-11 T07 · 编码能力驱动格式与高级设置、编码器缺失、单张 HDR 与组内 HDR 受阻。
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createExportController } from "../../src/export/export_controller.js";

const html = readFileSync(new URL("../../src/production.html", import.meta.url), "utf8");

const CAPABILITIES = [
  { format: "png", depths: ["eight", "sixteen"], colors: ["srgb", "displayP3"], backgrounds: ["keepAlpha", "linearWhite"], quality: false, compression: true, available: true, note: "无损压缩" },
  { format: "jpeg", depths: ["eight"], colors: ["srgb", "displayP3"], backgrounds: ["linearWhite"], quality: true, compression: false, available: true, note: "" },
  { format: "tiff", depths: ["eight", "sixteen"], colors: ["srgb", "displayP3"], backgrounds: ["keepAlpha", "linearWhite"], quality: false, compression: true, available: true, note: "" },
  { format: "heic", depths: ["eight"], colors: ["srgb", "displayP3"], backgrounds: ["linearWhite"], quality: true, compression: false, available: true, note: "" },
  { format: "webp", depths: ["eight"], colors: ["srgb", "displayP3"], backgrounds: ["keepAlpha", "linearWhite"], quality: true, compression: false, available: true, note: "" },
  { format: "avif", depths: ["eight"], colors: ["srgb", "displayP3"], backgrounds: ["linearWhite"], quality: true, compression: false, available: false, note: "" },
  { format: "heif10", depths: ["eight"], colors: ["srgb"], backgrounds: ["linearWhite"], quality: true, compression: false, available: true, note: "", hdr: true },
];

function radioGroups() {
  const groups = new Map(["export-scope", "export-format", "export-size"].map((name) => [name, []]));
  for (const match of html.matchAll(/<input\b[^>]*>/g)) {
    const tag = match[0];
    const name = tag.match(/name="([^"]+)"/)?.[1];
    if (!groups.has(name)) continue;
    const label = { hidden: false, title: "", dataset: {} };
    groups.get(name).push({
      name,
      value: tag.match(/value="([^"]+)"/)?.[1] ?? "",
      checked: /\bchecked\b/.test(tag),
      disabled: false,
      handlers: {},
      addEventListener(type, handler) { this.handlers[type] = handler; },
      change(arg) { this.handlers.change?.(arg); },
      closest(selector) { return selector === "label" ? label : null; },
      label,
    });
  }
  return groups;
}

function makeNode(tag) {
  const node = {
    tag, type: "", className: "", value: "", checked: false, hidden: false, disabled: false,
    textContent: "", dataset: {}, children: [], handlers: {}, focused: false,
    setAttribute() {},
    addEventListener(type, handler) { this.handlers[type] = handler; },
    appendChild(child) { this.children.push(child); return child; },
    replaceChildren() { this.children = []; },
    focus() { this.focused = true; },
    fire(type, event) { this.handlers[type]?.(event); },
    getBoundingClientRect() { return { left: 0, top: 0, width: 100, height: 80 }; },
  };
  Object.defineProperty(node, "innerHTML", {
    get() { return ""; },
    set(value) { if (value === "") node.children = []; },
  });
  return node;
}

function harness({ capabilities = CAPABILITIES, preflight = null, hdrDoc = null, manifestRows = null } = {}) {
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
      ],
    },
  };
  const calls = [];
  const manifests = [];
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
  // 建立 export-depth/color/background/quality/compression 的 select 选项以便检查可选项与禁用状态。
  const putOptions = (id, values) => {
    const host = element(id);
    host.options = values.map((value) => ({ value, disabled: false }));
    if (!host.value) host.value = values[0];
  };
  putOptions("export-depth", ["eight", "sixteen"]);
  putOptions("export-color", ["srgb", "displayP3"]);
  putOptions("export-background", ["keepAlpha", "linearWhite"]);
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
  const failures = [];
  const controller = createExportController({
    document: doc,
    invoke: async (command, args) => {
      calls.push({ command, args });
      if (command === "prod_export_capabilities") return capabilities;
      if (command === "prod_publish_reconcile") return { available: true, items: [] };
      if (command === "prod_boot_hint") return { c23ExportDir: "/out" };
      if (command === "prod_export_manifest") {
        return new Promise((resolve) => manifests.push({ resolve, args }));
      }
      if (command === "prod_export_manifest_cancel") return "ok";
      if (command === "prod_export_preflight") {
        if (typeof preflight === "function") return preflight(args);
        return {
          id: 91,
          rows: (manifestRows ?? [{ photoId: "p1", name: "一.jpg" }, { photoId: "p2", name: "二.jpg" }]).map((row) => ({
            ...row, fileName: `${row.photoId}.png`, dimensions: row.reason ? null : [32, 18],
          })),
        };
      }
      if (command === "prod_export_row_preview") return new Uint8Array(8);
      if (command === "prod_export_begin") return { batchId: 140, done: false, items: [] };
      if (command === "prod_export_status") return { batchId: 140, done: true, items: [] };
      return null;
    },
    listen: () => {},
    readExportContext: () => context,
    status: () => {},
    clearError: () => {},
    fail: (message) => { failures.push(String(message)); },
  });
  const choose = (name, value) => {
    for (const node of radios.get(name)) node.checked = node.value === value;
    radios.get(name).find((node) => node.value === value)?.change(true);
  };
  return { controller, calls, manifests, elements, radios, choose, failures };
}

const dispatched = async () => {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
};

test("编码能力驱动格式与高级设置，规格不兼容时就近调整并重新预检", async () => {
  const h = harness();
  h.controller.bindButtons();
  h.controller.openExportDialog();
  await dispatched();
  const formatNodes = h.radios.get("export-format");
  const avif = formatNodes.find((node) => node.value === "avif");
  assert.equal(avif.disabled, true, "不可用编码器禁用格式");
  assert.match(avif.label.title, /无法编码/);
  const note = () => h.elements.get("export-format-note").textContent;
  assert.match(note(), /支持：8 位\/16 位 · sRGB\/Display P3 · 保留透明\/白底 · 压缩/);
  assert.match(note(), /不可用：AVIF/);
  assert.equal(h.elements.get("export-quality").disabled, true, "PNG 不使用质量");
  assert.equal(h.elements.get("export-compression").disabled, false);

  // 选 16 位后再切到 JPEG：不支持 16 位，按默认规格调整并提示。
  h.elements.get("export-depth").value = "sixteen";
  h.choose("export-format", "jpeg");
  await dispatched();
  assert.equal(h.elements.get("export-depth").value, "eight");
  assert.match(note(), /已按 JPEG 默认规格调整位深/);
  assert.equal(h.elements.get("export-quality").disabled, false);
  assert.equal(h.elements.get("export-compression").disabled, true);
  assert.equal(h.radios.get("export-format").find((n) => n.checked)?.value, "jpeg");
  // 选目录后预检请求使用调整后的规格。
  await h.controller.pickDirectory();
  await new Promise((resolve) => setTimeout(resolve, 90));
  const preflight = h.calls.find((call) => call.command === "prod_export_preflight");
  assert.equal(preflight.args.req.format, "jpeg");
  assert.equal(preflight.args.output.encode.depth, "eight");
});

test("编码器缺失时显示原因与下一步，服务最终校验阻止提交", async () => {
  const h = harness({
    preflight: (args) => {
      if (args.req.format === "avif") throw new Error("service.fault.export.codec.unavailable");
      return { id: 92, rows: [{ photoId: "p1", name: "一.jpg", fileName: "一.jpg", dimensions: [32, 18], reason: null }] };
    },
  });
  h.controller.bindButtons();
  h.controller.openExportDialog();
  await dispatched();
  // 预设可能带不可用格式：显式强制执行一次切换（界面中禁用项不可点击，预设可带入）。
  const avif = h.radios.get("export-format").find((node) => node.value === "avif");
  for (const node of h.radios.get("export-format")) node.checked = node.value === "avif";
  avif.change(true);
  await dispatched();
  assert.match(h.elements.get("export-format-note").textContent, /无法编码该格式/);
  assert.match(h.elements.get("export-format-note").textContent, /请选择其它格式/);
  await h.controller.pickDirectory();
  await new Promise((resolve) => setTimeout(resolve, 90));
  assert.equal(h.elements.get("export-note").textContent.includes("无法编码"), true);
  assert.equal(h.elements.get("export-start").disabled, true);
});

test("组内 HDR 行提示去修图单独出片，SDR 余项仍可提交", async () => {
  const h = harness({
    manifestRows: [
      { photoId: "p1", name: "一.jpg" },
      { photoId: "p2", name: "二.jpg", reason: "service.fault.export.hdr.single_only" },
    ],
    preflight: () => ({
      id: 93,
      rows: [
        { photoId: "p1", name: "一.jpg", fileName: "一.jpg", dimensions: [32, 18], reason: null },
        { photoId: "p2", name: "二.jpg", fileName: "二.jpg", dimensions: null, reason: "service.fault.export.hdr.single_only" },
      ],
    }),
  });
  h.controller.bindButtons();
  h.controller.openExportDialog();
  h.choose("export-scope", "selected");
  await dispatched();
  h.manifests[0].resolve({
    manifestId: 55, workspaceId: "w1", currentPhotoId: "p1", activationId: 7,
    baseRevision: 5, variantId: "v1", revisionToken: "r1",
    scope: { scope: "selected", selected_ids: ["p1", "p2"] },
    rows: [
      { photoId: "p1", name: "一.jpg", kind: "currentConfirmed", revision: 5, variantId: "v1", revisionToken: "r1" },
      { photoId: "p2", name: "二.jpg", kind: "archiveConfirmed", variantId: "a", variantName: "HDR", revision: 1, revisionToken: "t" },
    ],
  });
  await dispatched();
  await h.controller.pickDirectory();
  await new Promise((resolve) => setTimeout(resolve, 90));
  assert.equal(h.elements.get("export-start").textContent, "导出 1 张");
  assert.match(h.elements.get("export-note").textContent, /范围 2 张，待处理 1 张/);
  // HDR 行在画面位提示去修图单独出片，仍可按余项提交。
  h.elements.get("export-next").fire("click");
  await dispatched();
  assert.equal(h.elements.get("export-preview-blocked").hidden, false);
  assert.match(h.elements.get("export-preview-blocked").textContent, /单独导出此 HDR 版本/);
  assert.equal(h.elements.get("export-start").disabled, false);
  await h.controller.submitExport();
  const begin = h.calls.find((call) => call.command === "prod_export_begin");
  assert.ok(begin, "SDR 余项可提交");
  assert.equal(begin.args.preflightId, 93);
});

test("HDR HEIC 编码不可用时给出原因与下一步并阻止提交", async () => {
  const caps = CAPABILITIES.map((item) => item.format === "heif10"
    ? { ...item, available: false }
    : item);
  const h = harness({
    capabilities: caps,
    hdrDoc: { hdr: { blocked: false } },
    preflight: () => { throw new Error("service.fault.export.hdr.unavailable"); },
  });
  h.controller.bindButtons();
  h.controller.openExportDialog();
  await dispatched();
  assert.equal(h.elements.get("export-format-hdr").hidden, false);
  h.choose("export-format", "heif10");
  await dispatched();
  assert.match(h.elements.get("export-format-note").textContent, /此主机无法编码该格式/);
  assert.match(h.elements.get("export-format-note").textContent, /请选择其它格式/);
  assert.match(
    h.elements.get("export-color-presentation").textContent,
    /此主机无法编码 HDR HEIC，请选择其它格式/,
  );
  await h.controller.pickDirectory();
  await new Promise((resolve) => setTimeout(resolve, 90));
  assert.match(h.elements.get("export-note").textContent, /此主机无法编码 HDR HEIC，请选择其它格式/);
  assert.equal(h.elements.get("export-start").disabled, true);
});

test("单张 HDR 保留既有入口与格式，组图与选片隐藏 HDR HEIC", async () => {  const h = harness({ hdrDoc: { hdr: { blocked: false } } });
  h.controller.bindButtons();
  h.controller.openExportDialog();
  await dispatched();
  assert.equal(h.elements.get("export-format-hdr").hidden, false, "单张 HDR 显示 HDR HEIC");
  h.choose("export-format", "heif10");
  await dispatched();
  assert.match(h.elements.get("export-format-note").textContent, /HDR HEIC|sRGB/);
  await h.controller.pickDirectory();
  await new Promise((resolve) => setTimeout(resolve, 90));
  const preflight = h.calls.find((call) => call.command === "prod_export_preflight");
  assert.equal(preflight.args.req.format, "heif10");
  assert.equal(preflight.args.output.encode.format, "heif10");
  // 切换到批量范围后 HDR 选项收起并回到 PNG。
  h.choose("export-scope", "selected");
  await dispatched();
  assert.equal(h.elements.get("export-format-hdr").hidden, true);
  assert.equal(h.radios.get("export-format").find((n) => n.checked)?.value, "png");
  assert.match(h.elements.get("export-format-note").textContent, /已改回 PNG/);
});
