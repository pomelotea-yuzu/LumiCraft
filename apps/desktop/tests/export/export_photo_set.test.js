// V4-11 T03 · 命名组图导出的清单/请求投影与控制器交接。
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createExportController } from "../../src/export/export_controller.js";
import {
  buildPhotoSetExportRequest,
  buildPhotoSetManifestRequest,
  photoSetManifestStale,
} from "../../src/export/export_photo_set.js";

const html = readFileSync(new URL("../../src/production.html", import.meta.url), "utf8");

test("组图清单与接纳请求按组 ID 和组修订定位，不传成员列表或源路径", () => {
  const capture = { setId: "set-1", revision: 3 };
  assert.deepEqual(buildPhotoSetManifestRequest(capture, 9), {
    workspaceId: "",
    currentPhotoId: "",
    activationId: 0,
    scope: { scope: "photoSet", set_id: "set-1", revision: 3 },
    intent: 9,
  });
  const manifest = {
    manifestId: 31,
    source: "photoSet",
    workspaceId: "",
    photoSetId: "set-1",
    photoSetRevision: 3,
  };
  assert.equal(photoSetManifestStale(manifest, capture), false);
  assert.equal(photoSetManifestStale({ ...manifest, photoSetRevision: 4 }, capture), true);
  assert.equal(photoSetManifestStale({ ...manifest, source: "editor" }, capture), true);
  assert.equal(photoSetManifestStale(null, capture), true);
  const req = buildPhotoSetExportRequest(manifest, capture, "jpeg", "original", "/out", {
    naming: { mode: "original", prefix: "", suffix: "" },
  });
  assert.equal(req.manifestId, 31);
  assert.equal(req.baseRevision, 0);
  assert.deepEqual(req.scope, { scope: "photoSet", set_id: "set-1", revision: 3 });
  assert.equal(JSON.stringify(req).includes("members"), false);
  assert.equal(JSON.stringify(req).includes("sourcePath"), false);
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

function harness({ manifestResponse = null, preflightRows = null } = {}) {
  const calls = [];
  const dialogs = [];
  const elements = new Map();
  const radios = radioGroups();
  const element = (id) => {
    if (!elements.has(id)) {
      elements.set(id, {
        id, disabled: false, hidden: false, textContent: "", dataset: {}, handlers: {},
        addEventListener(type, handler) { this.handlers[type] = handler; },
        replaceChildren() {}, appendChild() {}, focus() { element(id).focused = true; },
        innerHTML: "", value: "", fire(type) { this.handlers[type]?.(); },
      });
    }
    return elements.get(id);
  };
  for (const match of html.matchAll(/id="([^"]+)"/g)) element(match[1]);
  const doc = {
    getElementById: element,
    createElement(tag) { return { tag, value: "", textContent: "", checked: false, appendChild() {} }; },
    activeElement: null,
    defaultView: {
      addEventListener() {},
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
      return radios.get(selector.match(/name="([^"]+)"/)?.[1]) ?? [];
    },
  };
  const failures = [];
  const controller = createExportController({
    document: doc,
    invoke: async (command, args) => {
      calls.push({ command, args });
      if (command === "prod_export_capabilities") return [];
      if (command === "prod_publish_reconcile") return { available: true, items: [] };
      if (command === "prod_export_manifest") {
        if (manifestResponse instanceof Error) throw manifestResponse;
        if (typeof manifestResponse === "function") return manifestResponse(args);
        return manifestResponse ?? {
          manifestId: 61,
          source: "photoSet",
          workspaceId: "",
          photoSetId: args.req.scope.set_id,
          photoSetRevision: args.req.scope.revision,
          rows: [
            { photoId: "m9", name: "原片成员", kind: "noRecord" },
            { photoId: "m2", name: "第二", kind: "archiveConfirmed", variantId: "v2", variantName: "暖调", revision: 2, revisionToken: "t2" },
            { photoId: "m1", name: "缺件", kind: "unavailable", reason: "source.unavailable" },
            { photoId: "m10", name: "末位", kind: "archiveConfirmed", variantId: "v10", variantName: "冷调", revision: 1, revisionToken: "t10" },
          ],
        };
      }
      if (command === "prod_export_manifest_cancel") return "ok";
      if (command === "prod_export_preflight") {
        return { id: 88, rows: (preflightRows ?? []).map((id) => ({ photoId: id, name: id, fileName: `${id}.png`, dimensions: [8, 6] })) };
      }
      if (command === "plugin:dialog|open") return new Promise((resolve) => dialogs.push({ resolve }));
      if (command === "prod_export_row_preview") return new Uint8Array(8);
      if (command === "prod_export_begin") return { batchId: 120, done: false, items: [] };
      if (command === "prod_export_status") return { batchId: 120, done: true, items: [] };
      return null;
    },
    listen: () => {},
    readExportContext: () => ({ sessionToken: "none", workspaceState: null }),
    status: () => {},
    clearError: () => {},
    fail: (message) => { failures.push(String(message)); },
  });
  return { controller, calls, dialogs, elements, radios, failures };
}

const dispatched = async () => {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
};

test("从组图进入导出按组修订读取全组清单，缺件成员保留原序位并跳过", async () => {
  const h = harness();
  let returned = 0;
  h.controller.openExportDialog({ setId: "set-1", revision: 3, displayName: "倒序组" }, () => { returned += 1; });
  await dispatched();
  const manifestCall = h.calls.find((call) => call.command === "prod_export_manifest");
  assert.deepEqual(manifestCall.args.req.scope, { scope: "photoSet", set_id: "set-1", revision: 3 });
  assert.equal(h.controller.manifest.manifestId, 61);
  assert.match(h.elements.get("export-note").textContent, /按组图「倒序组」顺序导出 4 张/);
  assert.match(h.elements.get("export-note").textContent, /1 张不可用，已跳过/);
  assert.equal(h.elements.get("export-position").textContent, "第 1 / 4 张", "缺件成员占原有序位");
  assert.equal(h.elements.get("export-row-name").textContent, "原片成员");
  assert.equal(h.elements.get("export-named-set").textContent, "倒序组 · 4 张");
  // 预览与出片走清单行身份，不携带旧版成员快照。
  const preview = h.calls.find((call) => call.command === "prod_export_row_preview");
  assert.ok(preview);
  assert.equal(preview.args.manifestId, 61);
  assert.equal(preview.args.revision, 0);
  assert.equal(preview.args.namedSet, undefined);
  h.controller.closeDialog();
  assert.equal(returned, 1, "关闭导出交还组图返回锚点");
});

test("组图清单或修订变化时收起面板并交还原组，不留下挂起状态", async () => {
  const changed = harness({
    manifestResponse: (args) => ({
      manifestId: 62,
      source: "photoSet",
      workspaceId: "",
      photoSetId: args.req.scope.set_id,
      photoSetRevision: args.req.scope.revision + 1,
      rows: [],
    }),
  });
  let returned = 0;
  changed.controller.openExportDialog({ setId: "set-1", revision: 3, displayName: "变更组" }, () => { returned += 1; });
  await dispatched();
  assert.equal(returned, 1);
  assert.equal(changed.elements.get("export-dialog").hidden, true);
  assert.match(changed.failures.at(-1), /组图已变化/);

  const broken = harness({ manifestResponse: new Error("service.fault.export.photo_set") });
  let brokenReturned = 0;
  broken.controller.openExportDialog({ setId: "set-x", revision: 1, displayName: "坏组" }, () => { brokenReturned += 1; });
  await dispatched();
  assert.equal(brokenReturned, 1, "开窗失败也交还组图");
  assert.equal(broken.elements.get("export-dialog").hidden, true);
  assert.match(broken.failures.at(-1), /export.photo_set/);
});

test("组图导出经预检后接纳，按清单行提交并交还返回锚点", async () => {
  const h = harness({ preflightRows: ["m9", "m2", "m10"] });
  h.controller.bindButtons();
  let returned = 0;
  h.controller.openExportDialog({ setId: "set-1", revision: 3, displayName: "倒序组" }, () => { returned += 1; });
  await dispatched();
  const picking = h.controller.pickDirectory();
  await dispatched();
  h.dialogs[h.dialogs.length - 1].resolve("/out");
  await picking;
  await new Promise((resolve) => setTimeout(resolve, 85));
  const preflight = h.calls.find((call) => call.command === "prod_export_preflight");
  assert.ok(preflight, "选目录后发起预检");
  assert.equal(preflight.args.req.manifestId, 61);
  assert.deepEqual(preflight.args.req.scope, { scope: "photoSet", set_id: "set-1", revision: 3 });
  assert.equal(preflight.args.req.namedSet, undefined);
  assert.equal(h.elements.get("export-start").textContent, "导出 3 张");
  await h.controller.submitExport();
  const begin = h.calls.find((call) => call.command === "prod_export_begin");
  assert.ok(begin, "确认后提交同一份清单");
  assert.equal(begin.args.preflightId, 88);
  assert.equal(begin.args.req.targetDir, "/out");
  assert.equal(begin.args.req.manifestId, 61);
  assert.equal(returned, 1, "已接纳后交还组图返回锚点");
  assert.equal(h.elements.get("export-dialog").hidden, true);
});
