import test from "node:test";
import assert from "node:assert/strict";
import {
  SYNC_PROJECT_COMBOS_KEY,
  applyProjectCombo,
  comboApplyText,
  comboDeleteText,
  comboScopeText,
  comboSelectionScope,
  comboSaveText,
  deleteProjectCombo,
  loadProjectCombos,
  normalizeProjectCombos,
  saveProjectCombos,
  syncComboUnmatchedReason,
  upsertProjectCombo,
} from "../../src/shared/sync_project_combos.js";

function memoryStorage(initial = null) {
  const data = new Map();
  if (initial !== null) data.set(SYNC_PROJECT_COMBOS_KEY, initial);
  return {
    getItem(key) { return data.has(key) ? data.get(key) : null; },
    setItem(key, value) { data.set(key, value); },
  };
}

function item(key, patch = {}) {
  return {
    key,
    label: key,
    group: "tone",
    kind: "scalar",
    value: null,
    default: null,
    enabled: null,
    sourceId: null,
    strength: null,
    modified: true,
    available: true,
    reason: null,
    defaultSelected: false,
    combo: true,
    photoScoped: false,
    ...patch,
  };
}

function catalog(items) {
  return { formatVersion: 1, groups: [{ id: "tone", label: "明暗", items }] };
}

test("命名保存、覆盖、删除与重开读取同一组合", () => {
  const storage = memoryStorage();
  const saved = upsertProjectCombo([], " 暖调 " , ["exposure.ev", "style.film_grain"]);
  assert.equal(saved.combo?.name, "暖调");
  assert.equal(saved.combo?.formatVersion, 1);
  assert.deepEqual(saved.combo?.keys, ["exposure.ev", "style.film_grain"]);
  assert.equal(saveProjectCombos(storage, saved.combos), true);
  assert.deepEqual(loadProjectCombos(storage), saved.combos, "重开后读回同一组合");

  const overwritten = upsertProjectCombo(saved.combos, "暖调", ["style.color.gradient"]);
  assert.equal(overwritten.combos.length, 1, "同名覆盖不新增一条");
  assert.deepEqual(overwritten.combo?.keys, ["style.color.gradient"]);
  assert.equal(saveProjectCombos(storage, overwritten.combos), true);
  assert.deepEqual(loadProjectCombos(storage), overwritten.combos);

  const added = upsertProjectCombo(overwritten.combos, "清透", ["tone.contrast"]);
  assert.equal(added.combos.length, 2);
  assert.equal(saveProjectCombos(storage, added.combos), true);
  const removed = deleteProjectCombo(added.combos, "暖调");
  assert.deepEqual(removed.map((combo) => combo.name), ["清透"]);
  assert.equal(saveProjectCombos(storage, removed), true);
  assert.deepEqual(loadProjectCombos(storage), removed);

  assert.equal(upsertProjectCombo(removed, "   ", ["tone.contrast"]).combo, null);
  assert.equal(upsertProjectCombo(removed, "x".repeat(65), ["tone.contrast"]).combo, null);
  assert.equal(upsertProjectCombo(removed, "空", []).combo, null);
});

test("保存范围单列照片专属候选，不写入组合键", () => {
  const scope = comboSelectionScope(
    catalog([
      item("exposure.ev"),
      item("style.film_grain", { kind: "film" }),
      item("local.mask.7", { kind: "mask", sourceId: "7", combo: false, photoScoped: true }),
      item("portrait.p1.tone", { kind: "portrait", combo: false, photoScoped: true }),
      item("tone.brightness", { available: false }),
    ]),
    ["exposure.ev", "style.film_grain", "local.mask.7", "portrait.p1.tone", "tone.brightness"],
  );
  assert.deepEqual(scope.savedKeys, ["exposure.ev", "style.film_grain"]);
  assert.deepEqual(scope.excludedItems.map((entry) => entry.key), ["local.mask.7", "portrait.p1.tone"]);

  const saved = upsertProjectCombo([], "通用", scope.savedKeys);
  const serialized = JSON.stringify(saved.combos);
  assert.equal(serialized.includes("local.mask"), false);
  assert.equal(serialized.includes("value"), false, "组合只保存键，不保存来源数值");
});

test("同一组合套用到不同来源时按本次来源匹配，缺键、未调与照片专属不自动替换", () => {
  const combo = {
    name: "常用",
    formatVersion: 1,
    keys: [
      "exposure.ev",
      "tone.brightness",
      "style.color.gradient",
      "tone.contrast",
      "unknown.key",
      "local.mask.7",
    ],
  };
  const first = catalog([
    item("exposure.ev", { value: 0.6 }),
    item("tone.brightness", { value: 0, modified: false }),
    item("style.color.gradient", { kind: "creative", value: 40 }),
    item("tone.contrast", { available: false, reason: "light.group_paused" }),
    item("local.mask.7", { kind: "mask", sourceId: "7", combo: false, photoScoped: true }),
  ]);
  const applied = applyProjectCombo(first, combo);
  assert.deepEqual(applied.selectedKeys, ["exposure.ev", "style.color.gradient"]);
  assert.deepEqual(applied.unmatched, [
    { key: "tone.brightness", label: "tone.brightness", reason: "unmodified" },
    { key: "tone.contrast", label: "tone.contrast", reason: "unavailable" },
    { key: "unknown.key", label: "unknown.key", reason: "unknown" },
    { key: "local.mask.7", label: "local.mask.7", reason: "photoScoped" },
  ]);

  // 第二个来源参数不同：同一份组合仍选同样的键，但取值随本次来源（由候选与请求决定）。
  const second = catalog([
    item("exposure.ev", { value: 1.25 }),
    item("tone.brightness", { value: 12, modified: true }),
    item("style.color.gradient", { kind: "creative", value: 75 }),
    item("tone.contrast", { available: true, modified: true }),
  ]);
  const again = applyProjectCombo(second, combo);
  assert.deepEqual(again.selectedKeys, [
    "exposure.ev",
    "tone.brightness",
    "style.color.gradient",
    "tone.contrast",
  ]);
  assert.deepEqual(again.unmatched.map((entry) => entry.key), ["unknown.key", "local.mask.7"]);
  const selectedValues = again.selectedKeys.map((key) => (
    second.groups[0].items.find((entry) => entry.key === key).value
  ));
  assert.deepEqual(selectedValues, [1.25, 12, 75, null], "取值来自本次来源而非组合");

  assert.equal(syncComboUnmatchedReason("unmodified"), "来源未修改，可手动选择复位");
  assert.equal(syncComboUnmatchedReason("unknown"), "当前来源不再提供");
  assert.equal(syncComboUnmatchedReason("photoScoped"), "照片专属，需在本次操作重新核对");
});

test("读取异常回到空列表，写入失败返回 false 保留调用方内存态", () => {
  assert.deepEqual(loadProjectCombos(memoryStorage("不是 JSON")), []);
  assert.deepEqual(loadProjectCombos(memoryStorage(JSON.stringify({ formatVersion: 9, combos: [] }))), []);
  assert.deepEqual(loadProjectCombos(null), []);
  assert.deepEqual(loadProjectCombos({ getItem() { throw new Error("denied"); }, setItem() {} }), []);

  const broken = { getItem() { return null; }, setItem() { throw new Error("quota"); } };
  const combos = upsertProjectCombo([], "暖调", ["exposure.ev"]).combos;
  assert.equal(saveProjectCombos(broken, combos), false, "存储失败不抛错");
  assert.equal(combos.length, 1, "内存态保留本次组合，同步流程不受影响");
  assert.equal(saveProjectCombos(null, combos), false);

  const normalized = normalizeProjectCombos({
    formatVersion: 1,
    combos: [
      { name: "有效", formatVersion: 1, keys: ["exposure.ev", "exposure.ev", ""] },
      { name: "", formatVersion: 1, keys: ["tone.contrast"] },
      { name: "有效", formatVersion: 1, keys: ["tone.contrast"] },
      { name: "空键", formatVersion: 1, keys: [] },
      { name: "旧版", formatVersion: 0, keys: ["tone.contrast"] },
    ],
  });
  assert.deepEqual(normalized, [
    { name: "有效", formatVersion: 1, keys: ["exposure.ev"] },
  ]);
});

test("保存范围、套用未选入与存储失败说明可读", () => {
  const mask = item("local.mask.7", {
    label: "主体", kind: "mask", sourceId: "7", combo: false, photoScoped: true,
  });
  const scope = comboSelectionScope(
    catalog([item("exposure.ev", { label: "曝光" }), mask]),
    ["exposure.ev", "local.mask.7"],
  );
  assert.equal(
    comboScopeText(scope),
    "将保存 1 个通用项目 · 未收入 1 项（照片专属，需本次重新核对）：主体",
  );
  assert.equal(
    comboScopeText(comboSelectionScope(catalog([item("exposure.ev")]), [])),
    "当前选择没有可保存的通用项目：请先勾选至少一个通用项目",
  );

  const combo = { name: "暖调", formatVersion: 1, keys: ["exposure.ev", "tone.contrast"] };
  assert.equal(
    comboSaveText(combo, scope.excludedItems, { overwritten: false, persisted: true }),
    "已保存组合「暖调」：2 个通用项目；未收入 1 项：主体（照片专属）",
  );
  assert.equal(
    comboSaveText(combo, [], { overwritten: true, persisted: true }),
    "已覆盖组合「暖调」：2 个通用项目",
  );
  assert.equal(
    comboSaveText(combo, [], { overwritten: false, persisted: false }),
    "本机偏好写入失败，已在当前窗口保留组合「暖调」；本次同步不受影响。",
  );
  assert.equal(comboDeleteText("暖调", true), "已删除组合「暖调」。");
  assert.equal(
    comboDeleteText("暖调", false),
    "本机偏好写入失败，已在当前窗口移除组合「暖调」；本次同步不受影响。",
  );

  const apply = applyProjectCombo(
    catalog([
      item("exposure.ev", { label: "曝光" }),
      item("tone.contrast", { label: "对比度", modified: false }),
    ]),
    combo,
  );
  assert.equal(
    comboApplyText("暖调", apply),
    "已套用组合「暖调」：1 项按本次来源取值；未选入 1 项：对比度（来源未修改，可手动选择复位）",
  );
});
