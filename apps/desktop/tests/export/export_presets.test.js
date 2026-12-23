// V3-18/2.6 · 导出预设 CRUD 与持久化边界。
import test from "node:test";
import assert from "node:assert/strict";
import {
  DEFAULT_EXPORT_PRESET,
  findExportPreset,
  loadExportPresets,
  presetToForm,
  removeExportPreset,
  renameExportPreset,
  saveExportPresets,
  upsertExportPreset,
} from "../../src/export/export_presets.js";

function storage() {
  const map = new Map();
  return {
    getItem: (k) => map.get(k) ?? null,
    setItem: (k, v) => map.set(k, v),
    raw: map,
  };
}

test("预设 CRUD 与持久化往返", () => {
  const store = storage();
  let list = loadExportPresets(store);
  assert.deepEqual(list, []);

  list = upsertExportPreset(list, "网页缩图", { format: "webp", quality: 75, size: "fit2048" });
  list = upsertExportPreset(list, "客户交付", { format: "tiff", depth: "sixteen", color: "displayP3" });
  assert.equal(list.length, 2);
  saveExportPresets(list, store);

  const reloaded = loadExportPresets(store);
  assert.deepEqual(reloaded, list);
  assert.equal(findExportPreset(reloaded, "网页缩图").format, "webp");
  assert.equal(findExportPreset(reloaded, "客户交付").depth, "sixteen");
});

test("同名覆盖更新而非重复", () => {
  let list = upsertExportPreset([], "常用", { format: "png" });
  list = upsertExportPreset(list, "常用", { format: "jpeg", quality: 80 });
  assert.equal(list.length, 1);
  assert.equal(findExportPreset(list, "常用").format, "jpeg");
  assert.equal(findExportPreset(list, "常用").quality, 80);
  assert.equal(findExportPreset(list, "常用").compression, DEFAULT_EXPORT_PRESET.compression);
});

test("重命名拒绝撞名与空名", () => {
  let list = upsertExportPreset([], "A", { format: "png" });
  list = upsertExportPreset(list, "B", { format: "jpeg" });
  assert.equal(renameExportPreset(list, "A", "B"), list, "撞名不改");
  assert.equal(renameExportPreset(list, "A", "  "), list, "空名不改");
  const renamed = renameExportPreset(list, "A", "C");
  assert.equal(findExportPreset(renamed, "C").format, "png");
  assert.equal(findExportPreset(renamed, "A"), null);
});

test("删除与不存在项", () => {
  let list = upsertExportPreset([], "A", {});
  list = upsertExportPreset(list, "B", {});
  assert.equal(removeExportPreset(list, "不存在").length, 2);
  assert.equal(removeExportPreset(list, "A").length, 1);
});

test("坏数据与无存储安全降级", () => {
  const store = storage();
  store.setItem("lumicraft.export.presets.v1", "{not json");
  assert.deepEqual(loadExportPresets(store), []);
  store.setItem("lumicraft.export.presets.v1", JSON.stringify([{ name: "ok", settings: {} }, { bad: 1 }]));
  assert.equal(loadExportPresets(store).length, 1);
  assert.deepEqual(loadExportPresets(null), []);
});

test("预设不含目录与来源清单", () => {
  const list = upsertExportPreset([], "X", { format: "png", targetDir: "/private", sourceIds: ["a"] });
  const form = presetToForm(list[0].settings);
  assert.equal("targetDir" in form, false);
  assert.equal("sourceIds" in form, false);
  assert.equal("manifestId" in form, false);
});

test("presetToForm 返回可独立修改的副本", () => {
  let list = upsertExportPreset([], "X", { privacyKeep: ["iso"] });
  const form = presetToForm(list[0].settings);
  form.privacyKeep.push("shutter");
  form.naming.prefix = "changed";
  const again = presetToForm(findExportPreset(list, "X"));
  assert.deepEqual(again.privacyKeep, ["iso"]);
  assert.equal(again.naming.prefix, "");
});
