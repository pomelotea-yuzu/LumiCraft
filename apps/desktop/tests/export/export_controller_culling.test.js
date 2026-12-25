// V4-11 T02 · 选片入口进入同一导出控制器：清单、隐藏勾选、关闭恢复与提交请求。
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createExportController } from "../../src/export/export_controller.js";

const html = readFileSync(new URL("../../src/production.html", import.meta.url), "utf8");
const RADIO_NAMES = ["export-scope", "export-format", "export-size"];

function radioGroups() {
  const groups = new Map(RADIO_NAMES.map((name) => [name, []]));
  for (const match of html.matchAll(/<input\b[^>]*>/g)) {
    const tag = match[0];
    const name = tag.match(/name="([^"]+)"/)?.[1];
    if (!groups.has(name)) continue;
    const label = { hidden: false };
    const node = {
      name,
      value: tag.match(/value="([^"]+)"/)?.[1] ?? "",
      checked: /\bchecked\b/.test(tag),
      disabled: false,
      hidden: false,
      handlers: {},
      addEventListener(type, handler) { this.handlers[type] = handler; },
      change() { this.handlers.change?.(); },
      closest(selector) { return selector === "label" ? label : null; },
      label,
    };
    groups.get(name).push(node);
  }
  return groups;
}

function makeContext() {
  return {
    sessionToken: "7",
    activationId: 7,
    editContext: 9,
    revision: 3,
    sourceSha256: "a".repeat(64),
    sourceDir: "/photos",
    variant: null,
    workspaceState: {
      workspaceId: "w1",
      currentId: "p3",
      bindingGeneration: 4,
      selected: [],
      stars: [],
      entries: [
        { photoId: "p4", name: "A.jpg" },
        { photoId: "raw-1", name: "B.NEF" },
        { photoId: "p3", name: "C.jpg" },
      ],
    },
  };
}

function cullingInput(overrides = {}) {
  const workspace = {
    workspaceId: "w1",
    currentPhotoId: "p3",
    bindingGeneration: 4,
    entries: makeContext().workspaceState.entries,
    selected: [],
    starIds: [],
    stars: [],
  };
  return {
    workspace,
    entries: workspace.entries.map((entry) => ({
      photoId: entry.photoId,
      name: entry.name,
      flag: 0,
      explicitSide: false,
      members: [{
        photoId: entry.photoId, name: entry.name, format: "jpeg", device: null,
        edited: null, time: null, starred: false, primary: true,
      }],
      format: "jpeg",
      device: null,
      edited: null,
      time: null,
      pair: null,
      suggestedPair: null,
      revision: 1,
      failed: false,
    })),
    query: { search: "", flags: [], formats: [], devices: [], edited: [], sort: "name", reverse: false, starredOnly: false },
    selectedFiles: ["p4", "p3"],
    selectedPairCards: [],
    flags: {},
    confirmedPairs: [],
    meta: { times: {}, edited: {} },
    ...overrides,
  };
}

function harness(cullingOverrides = {}) {
  const context = makeContext();
  const calls = [];
  const dialogs = [];
  const elements = new Map();
  const radios = radioGroups();
  const element = (id) => {
    if (!elements.has(id)) {
      elements.set(id, {
        id,
        disabled: false,
        hidden: false,
        textContent: "",
        scrollTop: 120,
        dataset: {},
        handlers: {},
        addEventListener(type, handler) { this.handlers[type] = handler; },
        replaceChildren() {}, appendChild() {},
        focus() { element(id).focused = true; },
        isConnected: true,
        innerHTML: "",
        value: "",
        fire(type) { this.handlers[type]?.(); },
      });
    }
    return elements.get(id);
  };
  for (const match of html.matchAll(/id="([^"]+)"/g)) element(match[1]);
  const focusedElement = element("grid-export-open");
  const doc = {
    getElementById: element,
    createElement(tag) { return { tag, value: "", textContent: "", checked: false, appendChild() {} }; },
    get activeElement() { return focusedElement; },
    defaultView: {
      keydownHandlers: [],
      addEventListener(type, handler) { if (type === "keydown") this.keydownHandlers.push(handler); },
      localStorage: { _map: new Map(), getItem(k) { return this._map.get(k) ?? null; }, setItem(k, v) { this._map.set(k, v); } },
    },
    querySelector(selector) {
      const name = selector.match(/name="([^"]+)"/)?.[1];
      const group = radios.get(name);
      if (!group) return null;
      if (selector.includes(":checked")) return group.find((node) => node.checked) ?? null;
      return group[0] ?? null;
    },
    querySelectorAll(selector) {
      const name = selector.match(/name="([^"]+)"/)?.[1];
      return radios.get(name) ?? [];
    },
  };
  const input = cullingInput(cullingOverrides);
  let manifestSeq = 0;
  let preflightRows = null;
  const controller = createExportController({
    document: doc,
    invoke: async (command, args) => {
      calls.push({ command, args });
      if (command === "prod_export_capabilities") return [];
      if (command === "prod_publish_reconcile") return { available: true, items: [] };
      if (command === "prod_export_manifest") {
        manifestSeq += 1;
        const scope = args.req.scope;
        return {
          manifestId: 50 + manifestSeq,
          source: "culling",
          workspaceId: args.req.workspaceId,
          bindingGeneration: scope.binding_generation,
          scope,
          rows: scope.ordered_ids.map((id, index) => ({
            photoId: id,
            name: id,
            kind: "archiveConfirmed",
            variantId: `v-${id}`,
            variantName: "已存方案",
            revision: index + 1,
            revisionToken: `t-${id}`,
          })),
        };
      }
      if (command === "prod_export_manifest_cancel") return "ok";
      if (command === "prod_export_preflight") {
        preflightRows = args.req;
        return {
          id: 77,
          rows: args.req.scope.ordered_ids.map((id) => ({
            photoId: id, name: id, fileName: `${id}.png`, dimensions: [10, 8],
          })),
        };
      }
      if (command === "plugin:dialog|open") return new Promise((resolve) => dialogs.push({ resolve }));
      if (command === "prod_export_row_preview") return new Uint8Array(8);
      if (command === "prod_export_begin") {
        return { batchId: 99, done: false, items: args.req.scope.ordered_ids.map((id) => ({ photoId: id, status: "running" })) };
      }
      if (command === "prod_export_status") return { batchId: 99, done: true, items: [] };
      if (command === "prod_publish_reconcile") return { available: true, items: [] };
      return null;
    },
    listen: () => {},
    readExportContext: () => context,
    status: () => {},
    clearError: () => {},
    fail: (message) => { throw new Error(message); },
  });
  return { controller, calls, dialogs, elements, radios, input, context, doc, preflight: () => preflightRows };
}

const dispatched = async () => {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
};

test("选片入口默认勾选范围，按网格排序向服务核对工作区绑定代次与有序文件", async () => {
  const h = harness();
  h.controller.openCullingExport(h.input);
  await dispatched();
  const manifestCall = h.calls.find((call) => call.command === "prod_export_manifest");
  assert.ok(manifestCall, "选片范围必须向服务准备清单");
  assert.deepEqual(manifestCall.args.req.scope, {
    scope: "culling",
    ordered_ids: ["p4", "p3"],
    binding_generation: 4,
  });
  assert.equal(h.controller.manifest.manifestId, 51);
  assert.match(h.elements.get("export-scope-selected-count").textContent, /所选 2 张/);
  assert.match(h.elements.get("export-note").textContent, /将导出 2 张（按网格顺序）/);
});

test("筛选隐藏的勾选默认不带入，明确勾选后才加入并重新核对", async () => {
  const h = harness({
    selectedFiles: ["p4"],
    query: { search: "C", flags: [], formats: [], devices: [], edited: [], sort: "name", reverse: false, starredOnly: false },
  });
  h.controller.bindButtons();
  h.controller.openCullingExport(h.input);
  await dispatched();
  assert.equal(h.elements.get("export-note").textContent.includes("整组"), false);
  assert.deepEqual(
    h.calls.find((call) => call.command === "prod_export_manifest").args.req.scope.ordered_ids,
    ["p4", "raw-1", "p3"],
    "无可见勾选时默认落到整个来源，由用户再选择范围",
  );
  const selected = h.radios.get("export-scope").find((node) => node.value === "selected");
  for (const node of h.radios.get("export-scope")) node.checked = node.value === "selected";
  selected.change();
  await dispatched();
  assert.equal(h.calls.filter((call) => call.command === "prod_export_manifest").length, 1, "隐藏勾选默认不带入、不发空清单");
  assert.equal(h.elements.get("export-note").textContent.includes("隐藏"), true);
  assert.equal(h.elements.get("export-culling-hidden-row").hidden, false);
  h.elements.get("export-culling-include-hidden").checked = true;
  h.elements.get("export-culling-include-hidden").fire("change");
  await dispatched();
  const manifests = h.calls.filter((call) => call.command === "prod_export_manifest");
  assert.equal(manifests.length, 2);
  assert.deepEqual(manifests[1].args.req.scope.ordered_ids, ["p4"]);
  assert.match(h.elements.get("export-note").textContent, /将导出 1 张/);
});

test("无当前照片时隐藏当前范围；关闭恢复滚动与发起按钮焦点", async () => {
  const h = harness({ workspace: { ...cullingInput().workspace, currentPhotoId: null } });
  h.controller.openCullingExport({ ...h.input, workspace: { ...h.input.workspace, currentPhotoId: null } });
  await dispatched();
  const currentRadio = h.radios.get("export-scope").find((node) => node.value === "current");
  assert.equal(currentRadio.label.hidden, true);
  assert.equal(currentRadio.disabled, true);
  const origin = h.elements.get("grid-export-open");
  h.elements.get("grid-slot").scrollTop = 300;
  h.controller.closeDialog();
  assert.equal(h.elements.get("grid-slot").scrollTop, 120, "关闭恢复原滚动位置");
  assert.equal(origin.focused, true, "关闭把焦点还给发起按钮");
});

test("选片导出经预检后接纳，并恢复发起位置", async () => {
  const h = harness();
  h.controller.bindButtons();
  h.controller.openCullingExport(h.input);
  await dispatched();
  const picking = h.controller.pickDirectory();
  await dispatched();
  h.dialogs[h.dialogs.length - 1].resolve("/out");
  await picking;
  await new Promise((resolve) => setTimeout(resolve, 85));
  const preflight = h.preflight();
  assert.ok(preflight, "选目录后发起预检");
  assert.equal(preflight.manifestId, 51);
  assert.equal(preflight.baseRevision, 0);
  assert.deepEqual(preflight.scope, { scope: "culling", ordered_ids: ["p4", "p3"], binding_generation: 4 });
  assert.equal(preflight.targetDir, "/out");
  await h.controller.submitExport();
  const begin = h.calls.find((call) => call.command === "prod_export_begin");
  assert.ok(begin, "确认后提交同一份清单");
  assert.equal(begin.args.preflightId, 77);
  assert.equal(begin.args.req.targetDir, "/out");
  assert.equal(h.elements.get("export-dialog").hidden, true);
  assert.equal(h.elements.get("grid-export-open").focused, true);
});

test("切换到星标或整组范围时重新按该范围准备清单", async () => {
  const h = harness({
    flags: { p4: 2, p3: 2 },
    workspace: { ...makeContext().workspaceState, starIds: ["p4", "p3"], stars: ["p4", "p3"] },
  });
  h.controller.bindButtons();
  h.controller.openCullingExport(h.input);
  await dispatched();
  const stars = h.radios.get("export-scope").find((node) => node.value === "stars");
  for (const node of h.radios.get("export-scope")) node.checked = node.value === "stars";
  stars.change();
  await dispatched();
  const manifests = h.calls.filter((call) => call.command === "prod_export_manifest");
  assert.equal(manifests.length, 2);
  assert.deepEqual(manifests[1].args.req.scope.ordered_ids, ["p4", "p3"]);
  const all = h.radios.get("export-scope").find((node) => node.value === "all");
  for (const node of h.radios.get("export-scope")) node.checked = node.value === "all";
  all.change();
  await dispatched();
  const third = h.calls.filter((call) => call.command === "prod_export_manifest")[2];
  assert.deepEqual(third.args.req.scope.ordered_ids, ["p4", "raw-1", "p3"]);
});
