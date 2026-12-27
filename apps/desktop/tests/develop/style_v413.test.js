// V4-13 · 风格纯逻辑契约测试：报告默认选择、缺值提示、栈载荷与编辑操作、导入原因。
import test from "node:test";
import assert from "node:assert/strict";
import {
  appendStackEntry,
  importReasonText,
  importStatusLabel,
  moveStackEntry,
  removeStackEntry,
  replaceStackEntryTable,
  reportChoices,
  reportSelectedByDefault,
  setEntryEnabled,
  setEntryInterpretation,
  setEntryMask,
  setEntryStrength,
  stackSegmentPayload,
  stackViewEntries,
} from "../../src/develop/style_contracts.js";

function reports() {
  return [
    { sourceKey: "Exposure2012", compatibility: "direct", targetKey: "exposure.ev", reason: null, selectedByDefault: true, value: 0.5 },
    { sourceKey: "Contrast2012", compatibility: "approximate", targetKey: "tone.contrast", reason: "convert.approximate_response", selectedByDefault: false, value: 0.25 },
    { sourceKey: "CameraProfile", compatibility: "unsupported", targetKey: null, reason: "convert.camera_profile", selectedByDefault: false, value: null },
  ];
}

test("预设报告区分为默认直接项、近似需选用与不支持项", () => {
  const choices = reportChoices(reports());
  assert.equal(choices.length, 2, "不支持项不进入可选列表");
  assert.deepEqual(reportSelectedByDefault(reports()), ["exposure.ev"]);
  const [exposure, contrast] = choices;
  assert.equal(exposure.defaultSelected, true);
  assert.equal(exposure.disabled, false);
  assert.equal(contrast.defaultSelected, false);
  assert.equal(contrast.value, 0.25);
  assert.match(contrast.hint, /近似/);
});

test("旧导入缺失近似值给出重导提示并禁用选择", () => {
  const legacy = reports().map((row) =>
    row.targetKey === "tone.contrast" ? { ...row, value: null } : row,
  );
  const choices = reportChoices(legacy);
  const contrast = choices.find((row) => row.key === "tone.contrast");
  assert.equal(contrast.disabled, true);
  assert.match(contrast.hint, /重导原文件/);
});

test("有序栈段载荷使用 snake_case 与稳定条目身份，空段返回 null", () => {
  let entries = stackViewEntries({
    entries: [
      {
        id: 2,
        contentSha256: "a".repeat(64),
        shortDigest: "aaaaaaaa",
        displayName: "A",
        interpretation: "style.lut.srgb.v1",
        strengthPercent: 80,
        enabled: true,
        maskId: 5,
        effective: true,
        available: true,
      },
    ],
    legacy: false,
    recovery: false,
    colorAnchor: 0,
    colorOrder: [],
  });
  const payload = stackSegmentPayload(entries);
  assert.equal(payload.version, 1);
  assert.deepEqual(payload.entries[0], {
    id: 2,
    content_sha256: "a".repeat(64),
    interpretation: "style.lut.srgb.v1",
    strength_percent: 80,
    enabled: true,
    mask_id: 5,
  });
  assert.equal(stackSegmentPayload([]), null);

  entries = appendStackEntry(entries, {
    digest: "b".repeat(64),
    shortDigest: "bbbbbbbb",
    displayName: "B",
    interpretation: "style.lut.srgb_linear.v1",
    strengthPercent: 100,
  });
  assert.equal(entries[1].id, 3, "追加使用下一个稳定 ID");
  entries = setEntryStrength(entries, 3, 140);
  assert.equal(entries[1].strengthPercent, 100, "强度上限钳到 100");
  entries = setEntryStrength(entries, 3, -5);
  assert.equal(entries[1].strengthPercent, 0);
  assert.equal(entries[1].effective, false, "零强度不生效");
  entries = setEntryEnabled(entries, 3, false);
  assert.equal(entries[1].enabled, false);
  entries = setEntryStrength(entries, 3, 50);
  assert.equal(entries[1].effective, false, "停用条目即使非零也不生效");
  entries = setEntryEnabled(entries, 3, true);
  assert.equal(entries[1].effective, true);
  entries = setEntryInterpretation(entries, 3, "style.lut.unknown.v1");
  assert.equal(entries[1].interpretation, "style.lut.srgb_linear.v1", "未知解释不改");
  entries = setEntryMask(entries, 3, 9);
  assert.equal(entries[1].maskId, 9);

  const moved = moveStackEntry(entries, 3, -1);
  assert.deepEqual(moved.map((entry) => entry.id), [3, 2], "上移交换顺序");
  assert.deepEqual(moveStackEntry(entries, 3, 1).map((e) => e.id), [2, 3], "越界移动保持不变");
  const replaced = replaceStackEntryTable(entries, 2, {
    digest: "c".repeat(64),
    shortDigest: "cccccccc",
    displayName: "C",
    interpretation: "style.lut.p3_srgb.v1",
    strengthPercent: 70,
  });
  assert.equal(replaced[0].id, 2, "换表保留条目 ID");
  assert.equal(replaced[0].contentSha256, "c".repeat(64));
  assert.equal(replaced[0].maskId, 5, "换表保留范围");
  assert.deepEqual(removeStackEntry(entries, 2).map((e) => e.id), [3]);
});

test("导入原因与状态提供可执行中文提示", () => {
  assert.match(importReasonText("cube.binary_content"), /标准 \.cube/);
  assert.match(importReasonText("cube.invalid_encoding"), /UTF-8/);
  assert.match(importReasonText("preset.per_photo"), /逐片/);
  assert.match(importReasonText("preset.no_usable_items"), /可转换/);
  assert.match(importReasonText("service.cube.cube.invalid_encoding"), /UTF-8/);
  assert.match(importReasonText("service.budget.work"), /预算不足/);
  assert.equal(importStatusLabel("partial"), "部分兼容");
  assert.equal(importStatusLabel("duplicate"), "重复");
});
