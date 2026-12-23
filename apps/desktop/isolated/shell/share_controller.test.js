import test from "node:test";
import assert from "node:assert/strict";
import { createShareController, SHARE_EXPORT_NOTICE } from "./share_controller.js";

function harness(overrides = {}) {
  const calls = [];
  const ctrl = createShareController({
    derive: async () => ({ format: 1, previewKey: "share-a", items: [{ id: "p1" }], dependencies: [] }),
    pickExportDir: async () => "/Volumes/share/preset-pack",
    export: async (path, key) => { calls.push(["export", path, key]); return { path }; },
    pickImportDir: async () => "/Volumes/share/preset-pack-2",
    precheck: async () => ({
      format: 1,
      previewKey: "import-a",
      rows: [
        { item: { id: "p1" }, decision: "reuse" },
        { item: { id: "l1" }, decision: "add" },
      ],
      pendingDependencies: ["Serif"],
    }),
    confirm: async (key, accepted) => { calls.push(["confirm", key, accepted]); return { written: accepted }; },
    ...overrides,
  });
  return { ctrl, calls };
}

test("导出预览钉住同一派生键", async () => {
  const h = harness();
  const r = await h.ctrl.previewExport({ keepAssetIds: ["badge-1"] });
  assert.equal(r.ok, true);
  assert.equal(r.derivation.previewKey, "share-a");
  assert.equal(h.ctrl.state().phase, "export-preview");
});

test("导出无派生键被拒", async () => {
  const h = harness({ derive: async () => ({ items: [] }) });
  const r = await h.ctrl.previewExport({});
  assert.equal(r.ok, false);
  assert.equal(r.reason, "no_derivation");
});

test("导出只按派生键发布", async () => {
  const h = harness();
  await h.ctrl.previewExport({});
  const r = await h.ctrl.exportPackage();
  assert.equal(r.ok, true);
  assert.deepEqual(h.calls[0], ["export", "/Volumes/share/preset-pack", "share-a"]);
  assert.equal(h.ctrl.state().phase, "menu");
});

test("导入预检列出复用与新增", async () => {
  const h = harness();
  const r = await h.ctrl.previewImport();
  assert.equal(r.ok, true);
  assert.equal(r.preview.previewKey, "import-a");
  assert.equal(r.preview.rows.length, 2);
});

test("确认导入只提交被接受的行", async () => {
  const h = harness();
  await h.ctrl.previewImport();
  const r = await h.ctrl.confirmImport(["l1"]);
  assert.equal(r.ok, true);
  assert.deepEqual(h.calls[0], ["confirm", "import-a", ["l1"]]);
});

test("取消清空派生与预览", async () => {
  const h = harness();
  await h.ctrl.previewExport({});
  h.ctrl.cancel();
  assert.equal(h.ctrl.state().phase, "menu");
  assert.equal(h.ctrl.state().derivation, null);
});
