// V3-25 · 生成式处理偏好的纯逻辑（可单测）：逐操作可用性、原因文案与费用说明。
// 只处理服务返回的偏好投影，不含密钥本身，不联网、不改编辑状态。

export const GENERATIVE_OPERATION_LABELS = {
  erase: "生成式消除",
  replace: "局部替换",
  background: "生成背景",
  outpaint: "生成式扩图",
};

export const GENERATIVE_REASON_TEXT = {
  disabled: "服务已停用",
  credential_missing: "未配置 API 密钥",
  credential_store_unavailable: "系统钥匙串不可用",
  credential_unavailable: "无法读取已保存的密钥",
  credential_invalid: "API 密钥无效或已失效",
  offline: "当前离线，联网后可重试",
};

export function operationLabel(operation) {
  return GENERATIVE_OPERATION_LABELS[operation] ?? String(operation ?? "");
}

export function reasonText(reason) {
  if (!reason) return "可用";
  return GENERATIVE_REASON_TEXT[reason] ?? "不可用";
}

export function keyStateText(view) {
  if (view?.configured && view?.credentialInvalid) return "已保存的密钥已失效，请重新保存";
  if (view?.configured) return "密钥已配置（保存在系统钥匙串）";
  return reasonText(view?.credentialReason ?? "credential_missing");
}

export function statusSummary(view) {
  if (!view) return "正在读取生成式处理状态…";
  const operations = Array.isArray(view.operations) ? view.operations : [];
  const ready = operations.filter((op) => op.available).length;
  if (!view.enabled) return `已停用 · ${keyStateText(view)}`;
  if (view.credentialInvalid) return `已启用 · ${reasonText("credential_invalid")}`;
  if (view.offline) return `已启用 · ${reasonText("offline")}`;
  if (ready === 0) {
    const reason = view.credentialReason ?? operations[0]?.reason ?? "credential_missing";
    return `已启用 · ${reasonText(reason)}`;
  }
  return `已启用 · ${ready}/${operations.length} 项操作可用`;
}

export function operationRows(view) {
  const operations = Array.isArray(view?.operations) ? view.operations : [];
  return operations.map((op) => ({
    id: op.operation,
    label: operationLabel(op.operation),
    available: Boolean(op.available),
    state: op.available ? "可用" : reasonText(op.reason),
  }));
}

export function pricingLines(view) {
  if (!view?.pricing) return [];
  const p = view.pricing;
  const lines = [
    `服务方：${view.provider ?? "未指定"}（${view.model ?? "未指定模型"}）`,
    `计费主体：${view.billingSubject ?? "未披露"}`,
    `费率：图像输入 $${p.imageInputUsdPerMillion}/百万 token，图像输出 $${p.imageOutputUsdPerMillion}/百万 token，文本输入 $${p.textInputUsdPerMillion}/百万 token（${p.currency}）`,
    `数据用途：${view.dataUse ?? "未披露"}`,
    `留存：${view.retention ?? "未披露"}`,
    `来源标记：${view.provenance ?? "未披露"}`,
    p.note,
  ];
  return lines.filter(Boolean);
}

export function keyInputError(value) {
  const trimmed = String(value ?? "").trim();
  if (!trimmed) return "请输入 API 密钥";
  if (trimmed.length < 20 || trimmed.length > 512) return "密钥长度应在 20 到 512 个字符之间";
  if (!/^[A-Za-z0-9._-]+$/.test(trimmed)) return "密钥只能包含字母、数字、点、下划线和连字符";
  return null;
}
