import test from "node:test";
import assert from "node:assert/strict";
import {
  allProjectItems,
  defaultCollapsedGroups,
  defaultProjectKeys,
  hasRequestableProject,
  hiddenSelectionNote,
  projectItemNote,
  projectRequestParts,
  syncProjectReason,
  syncProjectView,
  toggleProjectGroup,
} from "../../src/shared/sync_projects.js";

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
    modified: false,
    available: true,
    reason: null,
    defaultSelected: false,
    combo: true,
    photoScoped: false,
    ...patch,
  };
}

function group(id, label, items) {
  return { id, label, items };
}

function catalog(groups) {
  return { formatVersion: 1, groups };
}

const mixedCatalog = () => catalog([
  group("tone", "明暗", [
    item("exposure.ev", { group: "tone", value: 0.8, modified: true, defaultSelected: true }),
    item("tone.brightness", { group: "tone" }),
  ]),
  group("curves", "曲线", [
    item("light.luma_curve", { group: "curves", kind: "light", modified: true, defaultSelected: true }),
    item("light.group.curves", { group: "curves", kind: "light", enabled: true }),
  ]),
  group("style", "风格", [
    item("style.local_lut", { group: "style", kind: "lut" }),
    item("style.film_grain", { group: "style", kind: "film", enabled: true, value: 60, modified: true, defaultSelected: true }),
    item("style.color.gradient", { group: "style", kind: "creative", modified: true, defaultSelected: true }),
    item("style.fx.spot", { group: "style", kind: "creative", modified: true, reason: "style.positioned", available: false }),
    item("style.color.match", { group: "style", kind: "creative", modified: true, defaultSelected: true, reason: "style.protected", available: false }),
  ]),
  group("rawDevelop", "RAW 显影", [
    item("segment.raw_develop", { group: "rawDevelop", kind: "segment", modified: true }),
  ]),
  group("geometry", "构图", [
    item("segment.geometry", { group: "geometry", kind: "segment", modified: true }),
  ]),
  group("local", "局部", [
    item("local.mask.7", { group: "local", kind: "mask", sourceId: "7", modified: true, combo: false, photoScoped: true }),
  ]),
  group("portrait", "人像", [
    item("portrait.p1.texture", {
      group: "portrait", kind: "portrait", sourceId: "p1", strength: "texture",
      enabled: true, modified: true, combo: false, photoScoped: true,
    }),
  ]),
]);

test("默认仅选相对基线已调且可复用的全局光色与风格；显影构图局部人像不默认选", () => {
  const keys = defaultProjectKeys(mixedCatalog());
  assert.deepEqual(keys, [
    "exposure.ev",
    "light.luma_curve",
    "style.film_grain",
    "style.color.gradient",
  ]);
  assert.equal(keys.includes("style.color.match"), false, "不可用项即使标记默认选中也不纳入");
  assert.equal(keys.includes("style.local_lut"), false, "未设置的 LUT 不在默认勾选内");
  assert.equal(keys.includes("light.group.curves"), false, "未改动的开关不默认勾选");
  assert.equal(keys.includes("segment.raw_develop"), false, "显影需主动选择");
  assert.equal(keys.includes("segment.geometry"), false, "构图需主动选择");
  assert.equal(keys.includes("local.mask.7"), false, "局部蒙版需主动选择");
  assert.equal(keys.includes("portrait.p1.texture"), false, "人像需主动选择");
  assert.equal(allProjectItems(mixedCatalog()).length, 13);
});

test("显影和构图各为独立段，局部蒙版只传稳定 ID，LUT/创意风格与人像走正式请求", () => {
  const picked = [
    "exposure.ev",
    "style.film_grain",
    "light.luma_curve",
    "segment.raw_develop",
    "local.mask.7",
    "style.local_lut",
    "style.color.gradient",
    "portrait.p1.texture",
  ];
  const parts = projectRequestParts(mixedCatalog(), picked);
  assert.deepEqual(parts.keys, ["exposure.ev", "light.luma_curve", "style.film_grain"]);
  assert.deepEqual(parts.segments, { rawDevelop: true, geometry: false });
  assert.deepEqual(parts.autoMaskIds, [7]);
  assert.deepEqual(parts.creativeKeys, ["style.color.gradient"]);
  assert.deepEqual(parts.portraitKeys, ["portrait.p1.texture"]);
  assert.equal(parts.lutFromSource, true);
  assert.deepEqual(parts.pending, []);
  assert.equal(hasRequestableProject(parts), true);

  const geometryOnly = projectRequestParts(mixedCatalog(), ["segment.geometry"]);
  assert.deepEqual(geometryOnly.segments, { rawDevelop: false, geometry: true });
  assert.deepEqual(geometryOnly.keys, []);
  assert.equal(hasRequestableProject(geometryOnly), true);
  assert.equal(
    hasRequestableProject(projectRequestParts(mixedCatalog(), ["style.fx.spot"])),
    false,
    "不可用项不会被投影进请求",
  );

  const maskOnly = projectRequestParts(mixedCatalog(), ["local.mask.7"]);
  assert.deepEqual(maskOnly.autoMaskIds, [7]);
  assert.equal(hasRequestableProject(maskOnly), true, "只选蒙版也能提交");

  const lutOnly = projectRequestParts(mixedCatalog(), ["style.local_lut"]);
  assert.equal(lutOnly.lutFromSource, true);
  assert.equal(hasRequestableProject(lutOnly), true, "LUT 走显式选择");

  const creativeOnly = projectRequestParts(mixedCatalog(), ["style.color.gradient"]);
  assert.deepEqual(creativeOnly.creativeKeys, ["style.color.gradient"]);
  assert.equal(hasRequestableProject(creativeOnly), true, "可复用创意项走独立键");

  const portraitOnly = projectRequestParts(mixedCatalog(), ["portrait.p1.texture"]);
  assert.deepEqual(portraitOnly.portraitKeys, ["portrait.p1.texture"]);
  assert.deepEqual(portraitOnly.pending, []);
  assert.equal(hasRequestableProject(portraitOnly), true, "人像强度走独立键");
});

const filterCatalog = () => catalog([
  group("tone", "明暗", [
    item("exposure.ev", { group: "tone", modified: true, defaultSelected: true }),
    item("tone.brightness", { group: "tone" }),
    item("tone.shadows", { group: "tone", modified: true }),
    item("tone.contrast", { group: "tone", modified: true, available: false, reason: "light.group_paused" }),
  ]),
  group("detail", "质感与锐化", [
    item("detail.clarity", { group: "detail" }),
    item("detail.texture", { group: "detail", modified: true }),
  ]),
]);

test("只看已调保留已有选择并标出隐藏数量；整组操作限定可见且可选项目", () => {
  const selected = ["exposure.ev", "tone.brightness", "detail.clarity"];
  const view = syncProjectView(filterCatalog(), selected, true);
  assert.equal(view.selectedCount, 3);
  assert.equal(view.hiddenSelectedCount, 2);
  assert.equal(
    hiddenSelectionNote(view),
    "已选 3 项，其中 2 项被「只看已调」隐藏",
  );

  const tone = view.groups.find((entry) => entry.id === "tone");
  assert.deepEqual(tone.items.map((entry) => entry.key), ["exposure.ev", "tone.shadows", "tone.contrast"]);
  assert.deepEqual(tone.selectableKeys, ["exposure.ev", "tone.shadows"]);
  assert.equal(tone.visibleSelectedCount, 1);
  assert.equal(tone.hiddenSelectedCount, 1);
  assert.equal(tone.allSelected, false);
  assert.equal(tone.partiallySelected, true);

  const detail = view.groups.find((entry) => entry.id === "detail");
  assert.deepEqual(detail.items.map((entry) => entry.key), ["detail.texture"]);
  assert.equal(detail.hiddenSelectedCount, 1, "已选手动复位项被过滤隐藏但仍计入");
  assert.equal(detail.visibleSelectedCount, 0);
  assert.deepEqual(detail.selectableKeys, ["detail.texture"]);

  // 过滤时整组勾选只补上可见可用的 shadows，不动隐藏的 brightness/clarity，也不含不可用的 contrast。
  const added = toggleProjectGroup(filterCatalog(), selected, "tone", true);
  assert.deepEqual(added, ["exposure.ev", "tone.brightness", "tone.shadows", "detail.clarity"]);
  assert.equal(added.includes("tone.contrast"), false);
  assert.equal(added.includes("detail.clarity"), true, "过滤外的已选项保留");

  // 再按组清除：只去掉可见可用的三项，隐藏已选保留。
  const cleared = toggleProjectGroup(filterCatalog(), added, "tone", true);
  assert.deepEqual(cleared, ["tone.brightness", "detail.clarity"]);
});

test("不过滤时整组操作覆盖组内全部可用项（含手动复位项）", () => {
  const all = syncProjectView(filterCatalog(), ["exposure.ev", "tone.brightness"], false);
  const tone = all.groups.find((entry) => entry.id === "tone");
  assert.deepEqual(tone.selectableKeys, ["exposure.ev", "tone.brightness", "tone.shadows"]);
  assert.equal(tone.visibleSelectedCount, 2);
  assert.equal(tone.partiallySelected, true);
  assert.equal(tone.allSelected, false);
  assert.equal(all.hiddenSelectedCount, 0);
  assert.equal(hiddenSelectionNote(all), null);

  const filled = toggleProjectGroup(filterCatalog(), ["exposure.ev", "tone.brightness"], "tone", false);
  assert.deepEqual(filled, ["exposure.ev", "tone.brightness", "tone.shadows"]);
  const cleared = toggleProjectGroup(filterCatalog(), filled, "tone", false);
  assert.deepEqual(cleared, []);
});

test("默认折叠没有已选可用项的分组，保留已选分组展开", () => {
  const collapsed = defaultCollapsedGroups(mixedCatalog(), defaultProjectKeys(mixedCatalog()), false);
  assert.deepEqual(collapsed, ["rawDevelop", "geometry", "local", "portrait"]);
  assert.equal(collapsed.includes("tone"), false);
  assert.equal(collapsed.includes("style"), false);

  const filterCollapsed = defaultCollapsedGroups(
    filterCatalog(),
    ["exposure.ev", "tone.brightness", "detail.clarity"],
    true,
  );
  assert.deepEqual(filterCollapsed, ["detail"], "仅隐藏已选的组默认折叠但可再展开");
});

test("手动复位与开关沿单张语义给出说明", () => {
  assert.equal(projectItemNote(item("tone.brightness")), "复位项");
  assert.equal(
    projectItemNote(item("light.group.curves", { kind: "light", enabled: false, modified: true })),
    "开关：关",
  );
  assert.equal(
    projectItemNote(item("light.group.curves", { kind: "light", enabled: true })),
    "开关：开",
  );
  assert.equal(
    projectItemNote(item("style.film_grain", { kind: "film", enabled: true, value: 40, modified: true })),
    "强度 40%",
  );
  assert.equal(
    projectItemNote(item("style.film_grain", { kind: "film", enabled: false, value: 35 })),
    "强度 35% · 已关闭",
  );
  assert.equal(
    projectItemNote(item("style.local_lut", { kind: "lut" })),
    "未设置（选中可清除目标 LUT）",
  );
  assert.equal(
    projectItemNote(item("style.local_lut", { kind: "lut", value: 80, modified: true })),
    "强度 80%",
  );
  assert.equal(
    projectItemNote(item("tone.contrast", { modified: true, available: false, reason: "light.group_paused" })),
    "来源分组已关闭，组内取值不可用",
  );
  assert.equal(projectItemNote(item("exposure.ev", { modified: true })), null);
  assert.equal(
    projectItemNote(item("segment.geometry", { kind: "segment", available: false, reason: "geometry.neutral" })),
    "来源未改变构图",
  );
  assert.equal(syncProjectReason("unknown.code"), "unknown.code");
  assert.equal(syncProjectReason(null), "该项当前不可用");
});
