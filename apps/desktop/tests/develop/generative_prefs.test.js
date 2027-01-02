import test from "node:test";
import assert from "node:assert/strict";

import {
  GENERATIVE_REASON_TEXT,
  keyInputError,
  keyStateText,
  operationLabel,
  operationRows,
  pricingLines,
  reasonText,
  statusSummary,
} from "../../src/develop/generative_prefs.js";

const view = {
  service: "openai",
  provider: "OpenAI GPT Image API",
  enabled: true,
  configured: true,
  model: "gpt-image-2.5-sunburst",
  credentialReason: null,
  operations: [
    { operation: "erase", available: true, reason: null },
    { operation: "replace", available: true, reason: null },
    { operation: "background", available: true, reason: null },
    { operation: "outpaint", available: true, reason: null },
  ],
  pricing: {
    currency: "USD",
    imageInputUsdPerMillion: 8,
    imageOutputUsdPerMillion: 30,
    textInputUsdPerMillion: 5,
    note: "可能计费",
  },
  billingSubject: "用户账户",
  dataUse: "不用于训练",
  retention: "不超过 30 天",
  provenance: "C2PA",
};

test("operation labels cover four operations", () => {
  assert.equal(operationLabel("erase"), "生成式消除");
  assert.equal(operationLabel("replace"), "局部替换");
  assert.equal(operationLabel("background"), "生成背景");
  assert.equal(operationLabel("outpaint"), "生成式扩图");
  assert.equal(operationLabel("unknown"), "unknown");
});

test("reason text falls back for unknown codes", () => {
  assert.equal(reasonText("disabled"), GENERATIVE_REASON_TEXT.disabled);
  assert.equal(reasonText("credential_missing"), "未配置 API 密钥");
  assert.equal(reasonText("something_new"), "不可用");
  assert.equal(reasonText(null), "可用");
});

test("status summary reflects disabled, missing credential and ready states", () => {
  assert.equal(statusSummary(null), "正在读取生成式处理状态…");
  const disabled = { ...view, enabled: false, configured: false, credentialReason: "credential_missing" };
  assert.match(statusSummary(disabled), /已停用/);
  assert.match(statusSummary(disabled), /未配置/);
  const missing = {
    ...view,
    operations: view.operations.map((op) => ({ ...op, available: false, reason: "credential_missing" })),
    configured: false,
    credentialReason: "credential_missing",
  };
  assert.match(statusSummary(missing), /已启用 · 未配置 API 密钥/);
  assert.match(statusSummary(view), /已启用 · 4\/4 项操作可用/);
});

test("key state text explains source of missing credential", () => {
  assert.match(keyStateText(view), /系统钥匙串/);
  assert.equal(keyStateText({ configured: false, credentialReason: "credential_store_unavailable" }), "系统钥匙串不可用");
  assert.equal(keyStateText({ configured: false }), "未配置 API 密钥");
});

test("operation rows mark availability per operation", () => {
  const rows = operationRows({
    ...view,
    operations: view.operations.map((op) => ({ ...op, available: op.operation === "erase", reason: op.operation === "erase" ? null : "disabled" })),
  });
  assert.equal(rows.length, 4);
  assert.equal(rows[0].state, "可用");
  assert.equal(rows[1].state, "服务已停用");
  assert.equal(rows[3].label, "生成式扩图");
});

test("pricing lines include provider, billing, rates and data rules", () => {
  const lines = pricingLines(view);
  assert.ok(lines.some((line) => line.includes("OpenAI GPT Image API")));
  assert.ok(lines.some((line) => line.includes("用户账户")));
  assert.ok(lines.some((line) => line.includes("$8") && line.includes("$30")));
  assert.ok(lines.some((line) => line.includes("不用于训练")));
  assert.ok(lines.some((line) => line.includes("C2PA")));
  assert.ok(lines.some((line) => line.includes("可能计费")));
  assert.deepEqual(pricingLines({}), []);
});

test("key input validation matches backend constraints", () => {
  assert.equal(keyInputError("  sk-proj-" + "a".repeat(24) + " "), null);
  assert.equal(keyInputError(""), "请输入 API 密钥");
  assert.equal(keyInputError("short"), "密钥长度应在 20 到 512 个字符之间");
  assert.match(keyInputError("sk-proj-" + "a".repeat(20) + " bad!"), /只能包含/);
});

test("V4-24/1.1 offline and invalid credential reasons are surfaced", () => {
  assert.equal(reasonText("offline"), "当前离线，联网后可重试");
  assert.equal(reasonText("credential_invalid"), "API 密钥无效或已失效");
  const offline = {
    ...view,
    offline: true,
    operations: view.operations.map((op) => ({ ...op, available: false, reason: "offline" })),
  };
  assert.match(statusSummary(offline), /离线/);
  assert.deepEqual(
    operationRows(offline).map((row) => row.state),
    ["当前离线，联网后可重试", "当前离线，联网后可重试", "当前离线，联网后可重试", "当前离线，联网后可重试"],
  );
  const invalid = {
    ...view,
    credentialInvalid: true,
    operations: view.operations.map((op) => ({ ...op, available: false, reason: "credential_invalid" })),
  };
  assert.match(statusSummary(invalid), /密钥无效或已失效/);
  assert.match(keyStateText(invalid), /失效/);
  // 停用仍优先于离线与失效提示。
  assert.match(statusSummary({ ...offline, enabled: false }), /^已停用/);
});
