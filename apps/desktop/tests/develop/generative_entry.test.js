// V4-24/1.1 · 三处工具入口（修复 / 图层 / 构图）可用性与导向纯逻辑回归：
// 默认停用、凭据缺失/失效 → 前往设置；离线 → 改用本机工具；可用 → 显式进入入口。
import test from "node:test";
import assert from "node:assert/strict";

import {
  entryState,
  groupState,
  manualGuide,
  settingHint,
  toolOfOperation,
} from "../../src/develop/generative_entry.js";

const operations = ["erase", "replace", "background", "outpaint"];

function viewWith(reason, extra = {}) {
  return {
    service: "openai",
    enabled: reason !== "disabled",
    configured: reason !== "credential_missing",
    offline: reason === "offline",
    credentialInvalid: reason === "credential_invalid",
    credentialReason: reason === "credential_missing" ? "credential_missing" : null,
    operations: operations.map((operation) => ({
      operation,
      available: reason === null,
      reason,
    })),
    ...extra,
  };
}

test("operation falls into the three tool groups", () => {
  assert.equal(toolOfOperation("erase"), "repair");
  assert.equal(toolOfOperation("replace"), "repair");
  assert.equal(toolOfOperation("background"), "layer");
  assert.equal(toolOfOperation("outpaint"), "crop");
  assert.equal(toolOfOperation("unknown"), "");
  assert.equal(manualGuide("layer").label, "改用本机换背景");
  assert.equal(manualGuide("missing").label, "改用本机工具");
  assert.match(settingHint("disabled"), /启用外部服务/);
});

test("ready view marks entries available with no guide", () => {
  const state = entryState(viewWith(null), "erase");
  assert.equal(state.available, true);
  assert.equal(state.pending, false);
  assert.equal(state.reasonText, "可用");
  assert.equal(state.guide, "none");
  assert.equal(state.settingHint, "");
  assert.equal(state.manualHint, "");
});

test("pending view keeps entries disabled until preferences load", () => {
  const state = entryState(null, "background");
  assert.equal(state.pending, true);
  assert.equal(state.available, false);
  assert.equal(state.reasonText, "正在读取生成式处理状态…");
  assert.equal(state.guide, "none");
  const group = groupState(null, ["background"]);
  assert.equal(group.pending, true);
  assert.match(group.status, /正在读取/);
});

test("disabled, missing and invalid credentials guide to settings", () => {
  const disabled = entryState(viewWith("disabled"), "outpaint");
  assert.equal(disabled.available, false);
  assert.equal(disabled.reason, "disabled");
  assert.equal(disabled.guide, "settings");
  assert.equal(disabled.guideText, "前往生成式设置…");
  assert.match(disabled.settingHint, /启用外部服务/);
  assert.match(disabled.manualHint, /裁剪/);

  const missing = entryState(viewWith("credential_missing"), "erase");
  assert.equal(missing.reason, "credential_missing");
  assert.equal(missing.guide, "settings");
  assert.match(missing.settingHint, /配置 OpenAI API 密钥/);

  const invalid = entryState(viewWith("credential_invalid"), "replace");
  assert.equal(invalid.reason, "credential_invalid");
  assert.equal(invalid.reasonText, "API 密钥无效或已失效");
  assert.equal(invalid.guide, "settings");
  assert.match(invalid.settingHint, /重新保存 API 密钥/);
});

test("offline guides to manual local tools without settings detour", () => {
  const repair = entryState(viewWith("offline"), "erase");
  assert.equal(repair.reason, "offline");
  assert.equal(repair.guide, "manual");
  assert.equal(repair.guideText, "改用本机修复");
  assert.equal(repair.settingHint, "");
  assert.match(repair.manualHint, /本机修复画笔/);

  const layer = entryState(viewWith("offline"), "background");
  assert.equal(layer.guideText, "改用本机换背景");
  assert.match(layer.manualHint, /纯色底/);

  const crop = entryState(viewWith("offline"), "outpaint");
  assert.equal(crop.guideText, "改用本机裁剪");
  assert.match(crop.manualHint, /旋转/);
});

test("group state aggregates availability and picks a single guide", () => {
  const ready = groupState(viewWith(null), ["erase", "replace"]);
  assert.equal(ready.available, true);
  assert.equal(ready.guide, "none");
  assert.match(ready.status, /每次发送前仍需确认/);

  const disabled = groupState(viewWith("disabled"), ["erase", "replace"]);
  assert.equal(disabled.available, false);
  assert.equal(disabled.status, "服务已停用");
  assert.equal(disabled.guide, "settings");
  assert.match(disabled.settingHint, /生成式处理/);
  // 不可用时仍告知本机替代路径。
  assert.match(disabled.manualHint, /本机修复/);

  const offline = groupState(viewWith("offline"), ["background"]);
  assert.equal(offline.guide, "manual");
  assert.equal(offline.guideText, "改用本机换背景");
  assert.equal(offline.settingHint, "");
});
