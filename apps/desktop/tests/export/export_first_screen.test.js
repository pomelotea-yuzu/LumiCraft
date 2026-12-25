// V4-11 T04 · 导出首屏：照片优先布局、逐行定位、受阻说明与预设应用/修改/重开。
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createExportController } from "../../src/export/export_controller.js";

const html = readFileSync(new URL("../../src/production.html", import.meta.url), "utf8");
const css = readFileSync(new URL("../../src/production.css", import.meta.url), "utf8");

test("首屏把范围、格式、位置与计数放在主区，尺寸与预设收进高级设置，文件名对照可展开", () => {
  const dialog = html.slice(html.indexOf('id="export-dialog"'), html.indexOf('id="task-panel"'));
  const pane = dialog.slice(dialog.indexOf('id="export-preview-pane"'), dialog.indexOf('id="export-check-options"'));
  const side = dialog.slice(dialog.indexOf('class="export-side"'), dialog.indexOf('id="export-advanced"'));
  assert.match(pane, /id="export-preview-pane"[^>]*tabindex="0"/);
  assert.match(pane, /id="export-position"/);
  assert.match(pane, /id="export-prev"/);
  assert.match(pane, /id="export-next"/);
  assert.match(side, /name="export-format"/);
  assert.match(side, /id="export-pick-dir"/);
  assert.match(side, /id="export-note"/);
  assert.doesNotMatch(pane, /name="export-size"/, "尺寸默认不占首屏");
  assert.doesNotMatch(dialog.slice(0, dialog.indexOf('id="export-advanced"')), /name="export-size"/, "尺寸默认不占首屏");
  assert.doesNotMatch(pane, /export-preset-list/, "预设默认不占首屏");
  assert.doesNotMatch(pane, /export-preview-clip/, "通道检查收在检查操作里");
  const advanced = dialog.slice(dialog.indexOf('id="export-advanced"'), dialog.indexOf('id="export-filename-compare"'));
  assert.match(advanced, /name="export-size"/);
  assert.match(advanced, /id="export-preset-list"/);
  assert.match(advanced, /id="export-preset-note"/);
  assert.match(advanced, /id="export-watermark"/);
  assert.match(advanced, /id="export-naming-prefix"/);
  assert.match(advanced, /export-privacy-shutter/);
  const compare = dialog.slice(dialog.indexOf('id="export-filename-compare"'));
  assert.match(compare, /id="export-file-rows"/);
  const check = dialog.slice(dialog.indexOf('id="export-check-options"'), dialog.indexOf("</details>", dialog.indexOf('id="export-check-options"')));
  assert.match(check, /id="export-preview-actual"/);
  assert.match(check, /id="export-preview-clip"/);
  assert.match(css, /@media \(max-width: 780px\)/, "窄窗给预览与操作区各自空间");
  assert.match(css, /\.export-stage\s*\{[\s\S]*?grid-template-columns/);
});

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
    tag,
    type: "",
    className: "",
    value: "",
    checked: false,
    hidden: false,
    disabled: false,
    textContent: "",
    dataset: {},
    children: [],
    handlers: {},
    focused: false,
    setAttribute() {},
    addEventListener(type, handler) { this.handlers[type] = handler; },
    appendChild(child) { this.children.push(child); return child; },
    replaceChildren() { this.children = []; },
    focus() { this.focused = true; },
    fire(type, event) { this.handlers[type]?.(event); },
    click() { this.handlers.click?.(); },
  };
  Object.defineProperty(node, "innerHTML", {
    get() { return ""; },
    set(value) { if (value === "") node.children = []; },
  });
  return node;
}

function harness({ sharedStorage = null, bootHint = {} } = {}) {
  const context = {
    sessionToken: "7", activationId: 7, editContext: 9, revision: 5,
    sourceSha256: "a".repeat(64), sourceDir: "/photos",
    variant: { variantId: "v1", revisionToken: "r1" },
    workspaceState: {
      workspaceId: "w1", currentId: "p1", selected: ["p2"], stars: [],
      entries: [
        { photoId: "p1", name: "一.jpg" },
        { photoId: "p2", name: "二.jpg" },
        { photoId: "p3", name: "三.jpg" },
      ],
    },
  };
  const calls = [];
  const manifests = [];
  const elements = new Map();
  const radios = radioGroups();
  const storage = sharedStorage ?? { map: new Map(), getItem(k) { return this.map.get(k) ?? null; }, setItem(k, v) { this.map.set(k, v); } };
  const element = (id) => {
    if (!elements.has(id)) {
      const node = makeNode("div");
      node.id = id;
      elements.set(id, node);
    }
    return elements.get(id);
  };
  for (const match of html.matchAll(/id="([^"]+)"/g)) element(match[1]);
  const doc = {
    getElementById: element,
    createElement: (tag) => makeNode(tag),
    activeElement: null,
    defaultView: {
      addEventListener() {},
      localStorage: storage,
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
      if (command === "prod_boot_hint") return bootHint;
      if (command === "prod_export_directory_default") return null;
      if (command === "prod_export_manifest") {
        return new Promise((resolve, reject) => manifests.push({ resolve, reject, args }));
      }
      if (command === "prod_export_manifest_cancel") return "ok";
      if (command === "prod_export_preflight") {
        return {
          id: 71,
          rows: [
            { photoId: "p1", name: "一.jpg", fileName: "一.jpg", dimensions: [60, 40], reason: null },
            { photoId: "p2", name: "二.jpg", fileName: "二.jpg", dimensions: [80, 50], reason: null },
            { photoId: "p3", name: "三.jpg", fileName: "三.jpg", dimensions: null, reason: "service.fault.source.unavailable" },
          ],
        };
      }
      if (command === "prod_export_row_preview") return new Uint8Array(8);
      return null;
    },
    listen: () => {},
    readExportContext: () => context,
    status: () => {},
    clearError: () => {},
    fail: (message) => { throw new Error(message); },
  });
  const choose = (name, value) => {
    for (const node of radios.get(name)) node.checked = node.value === value;
    radios.get(name).find((node) => node.value === value)?.change();
  };
  return { controller, calls, manifests, elements, radios, storage, context, choose, doc };
}

const dispatched = async () => {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
};

function allManifest(args, id = 31) {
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
      { photoId: "p2", name: "二.jpg", kind: "archiveConfirmed", variantId: "a", variantName: "方案 A", revision: 4, revisionToken: "t-a" },
      { photoId: "p3", name: "三.jpg", kind: "unavailable", reason: "source.unavailable" },
    ],
  };
}

test("逐张定位：前后箭头停在首尾，缺件行占序位并说明原因，文件名对照可点选定位", async () => {
  const h = harness();
  h.controller.bindButtons();
  h.controller.openExportDialog();
  h.choose("export-scope", "all");
  await dispatched();
  h.manifests[0].resolve(allManifest(h.manifests[0].args));
  await dispatched();
  assert.equal(h.elements.get("export-position").textContent, "第 1 / 3 张");
  assert.equal(h.elements.get("export-prev").disabled, true, "首行停住");
  assert.equal(h.elements.get("export-next").disabled, false);
  const previews = () => h.calls.filter((call) => call.command === "prod_export_row_preview");
  assert.equal(previews().at(-1).args.photoId, "p1");

  // 下一张：只移动查看位置，换片请求带该行身份。
  h.elements.get("export-next").fire("click");
  await dispatched();
  assert.equal(h.elements.get("export-position").textContent, "第 2 / 3 张");
  assert.equal(h.elements.get("export-row-name").textContent, "二.jpg");
  assert.match(h.elements.get("export-row-version").textContent, /方案 A/);
  assert.equal(previews().at(-1).args.photoId, "p2");

  // 第三张缺件：占原序位，画面位说明原因与下一步，尾行停住。
  h.elements.get("export-next").fire("click");
  await dispatched();
  assert.equal(h.elements.get("export-position").textContent, "第 3 / 3 张");
  assert.equal(h.elements.get("export-next").disabled, true, "末行停住");
  assert.equal(h.elements.get("export-preview").hidden, true);
  assert.equal(h.elements.get("export-preview-blocked").hidden, false);
  assert.match(h.elements.get("export-preview-blocked").textContent, /暂不可导出/);
  assert.match(h.elements.get("export-preview-blocked").textContent, /其他行/);
  assert.equal(previews().at(-1).args.photoId, "p2", "缺件行不发成片预览");

  // 文件名对照点选可定位当前照片。
  const rowsHost = h.elements.get("export-file-rows");
  assert.equal(rowsHost.children.length, 3, "每行对照含原名/输出名/尺寸/原因");
  rowsHost.children[0].fire("click");
  await dispatched();
  assert.equal(h.elements.get("export-position").textContent, "第 1 / 3 张");
  assert.equal(previews().at(-1).args.photoId, "p1");
  assert.equal(h.elements.get("export-preview-pane").focused, true, "定位后焦点回到预览区");
});

test("核对中与就绪后的文案使用实际可写数量并列出范围与待处理", async () => {
  const h = harness({ bootHint: { c23ExportDir: "/out" } });
  h.controller.bindButtons();
  h.controller.openExportDialog();
  h.choose("export-scope", "all");
  await dispatched();
  h.manifests[0].resolve(allManifest(h.manifests[0].args));
  await dispatched();
  await h.controller.pickDirectory();
  await dispatched();
  assert.equal(h.elements.get("export-start").textContent, "正在核对…", "预检未完成时显示正在核对");
  assert.equal(h.elements.get("export-start").disabled, true);
  assert.equal(h.elements.get("export-location-text").textContent, "/out");
  await new Promise((resolve) => setTimeout(resolve, 90));
  assert.equal(h.elements.get("export-start").textContent, "导出 2 张", "使用服务预检后实际可写数量");
  assert.match(h.elements.get("export-note").textContent, /范围 3 张，待处理 1 张/);
  assert.equal(h.elements.get("export-file-count").textContent, "共 3 张");
});

test("已有输出预设能应用、修改并重开，应用前后可见生效规格且不改变范围与目录", async () => {
  const shared = { map: new Map(), getItem(k) { return this.map.get(k) ?? null; }, setItem(k, v) { this.map.set(k, v); } };
  const h = harness({ sharedStorage: shared });
  h.controller.bindButtons();
  h.controller.openExportDialog();
  h.choose("export-format", "webp");
  h.choose("export-size", "fit2048");
  h.elements.get("export-preset-name").value = "网页交付";
  h.elements.get("export-preset-save").fire("click");
  // 切到别的规格后再应用预设恢复。
  h.choose("export-format", "jpeg");
  h.choose("export-size", "original");
  h.elements.get("export-preset-list").value = "网页交付";
  h.elements.get("export-preset-apply").fire("click");
  assert.equal(h.radios.get("export-format").find((n) => n.checked)?.value, "webp");
  assert.equal(h.radios.get("export-size").find((n) => n.checked)?.value, "fit2048");
  assert.match(h.elements.get("export-preset-note").textContent, /已应用预设「网页交付」/);
  assert.match(h.elements.get("export-preset-note").textContent, /WEBP/);
  assert.match(h.elements.get("export-preset-note").textContent, /长边 2048/);
  assert.match(h.elements.get("export-preset-note").textContent, /范围与导出目录仍由本面板确认/);
  // 修改预设后重开（新控制器共享本机存储）仍可应用修改后的规格。
  h.choose("export-format", "heic");
  h.elements.get("export-preset-list").value = "网页交付";
  h.elements.get("export-preset-save").fire("click");
  const reopened = harness({ sharedStorage: shared });
  reopened.controller.bindButtons();
  reopened.controller.openExportDialog();
  reopened.elements.get("export-preset-list").value = "网页交付";
  reopened.elements.get("export-preset-apply").fire("click");
  assert.equal(reopened.radios.get("export-format").find((n) => n.checked)?.value, "heic");
  assert.match(reopened.elements.get("export-preset-note").textContent, /HEIC/);
});

test("预览区方向键按序换片并停在首尾，输入与输入法组合用控件自己的按键", async () => {
  const h = harness({ bootHint: { c23ExportDir: "/out" } });
  h.controller.bindButtons();
  h.controller.openExportDialog();
  h.choose("export-scope", "all");
  await dispatched();
  h.manifests[0].resolve(allManifest(h.manifests[0].args));
  await dispatched();
  await h.controller.pickDirectory();
  await new Promise((resolve) => setTimeout(resolve, 90));
  const pane = h.elements.get("export-preview-pane");
  const key = (init) => {
    const event = {
      key: "", target: pane, isComposing: false, keyCode: 0,
      metaKey: false, ctrlKey: false, altKey: false,
      prevented: false, stopped: false,
      preventDefault() { this.prevented = true; },
      stopPropagation() { this.stopped = true; },
      ...init,
    };
    pane.fire("keydown", event);
    return event;
  };
  const position = () => h.elements.get("export-position").textContent;
  const preflights = () => h.calls.filter((call) => call.command === "prod_export_preflight").length;
  const reviewText = h.elements.get("export-start").textContent;
  const manifestCount = h.manifests.length;
  const preflightCount = preflights();

  // 首行按左/上停在原处。
  assert.equal(key({ key: "ArrowLeft" }).prevented, true);
  assert.equal(position(), "第 1 / 3 张");
  assert.equal(key({ key: "ArrowUp" }).prevented, true);
  assert.equal(position(), "第 1 / 3 张");

  // ←/↑ 上一张，→/↓ 下一张；换片保持范围、设置、编号与预检。
  key({ key: "ArrowRight" });
  assert.equal(position(), "第 2 / 3 张");
  key({ key: "ArrowDown" });
  assert.equal(position(), "第 3 / 3 张");
  key({ key: "ArrowDown" });
  assert.equal(position(), "第 3 / 3 张", "末行停住不循环");
  key({ key: "ArrowUp" });
  assert.equal(position(), "第 2 / 3 张");
  key({ key: "ArrowLeft" });
  assert.equal(position(), "第 1 / 3 张");
  assert.equal(h.manifests.length, manifestCount, "换片不重取清单");
  assert.equal(preflights(), preflightCount, "换片不重跑预检");
  assert.equal(h.elements.get("export-start").textContent, reviewText, "预检结果与张数保持不变");
  assert.equal(h.radios.get("export-format").find((node) => node.checked)?.value, "png", "格式设置保持不变");

  // 输入框、下拉菜单与中文输入法组合期间使用控件自己的按键。
  const ignored = [
    { key: "ArrowRight", target: { tagName: "INPUT" } },
    { key: "ArrowRight", target: { tagName: "SELECT" } },
    { key: "ArrowRight", target: { tagName: "TEXTAREA" } },
    { key: "ArrowRight", target: { tagName: "DIV", isContentEditable: true } },
    { key: "ArrowRight", isComposing: true },
    { key: "ArrowRight", keyCode: 229 },
    { key: "ArrowRight", metaKey: true },
  ];
  for (const init of ignored) {
    const event = key(init);
    assert.equal(event.prevented, false, `不应接管：${JSON.stringify({ key: init.key, target: init.target?.tagName, composing: init.isComposing })}`);
    assert.equal(position(), "第 1 / 3 张");
  }
});
