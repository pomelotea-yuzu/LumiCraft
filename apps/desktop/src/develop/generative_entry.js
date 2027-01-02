// V4-24/1.1 · 三处工具（修复 / 图层 / 构图）的生成式入口可用性与导向。
// 只读服务返回的偏好投影，不含密钥、不联网；不可用时给出前往设置或改用本机工具的导向。

import { operationLabel, reasonText } from "./generative_prefs.js";

export const GENERATIVE_OPERATION_TOOL = {
  erase: "repair",
  replace: "repair",
  background: "layer",
  outpaint: "crop",
};

export const GENERATIVE_MANUAL_GUIDE = {
  repair: {
    label: "改用本机修复",
    detail: "可继续用本机修复画笔、仿制图章或区域修补，不影响已有编辑。",
  },
  layer: {
    label: "改用本机换背景",
    detail: "可用「换背景…」选择纯色底、本机图片或已保存版本。",
  },
  crop: {
    label: "改用本机裁剪",
    detail: "可用裁剪、旋转、翻转与比例调整画幅。",
  },
};

export const GENERATIVE_SETTING_HINTS = {
  disabled: "前往设置 → 生成式处理启用外部服务。",
  credential_missing: "前往设置 → 生成式处理配置 OpenAI API 密钥。",
  credential_unavailable: "前往设置 → 生成式处理检查系统钥匙串中的密钥。",
  credential_store_unavailable: "前往设置 → 生成式处理确认系统钥匙串可用。",
  credential_invalid: "前往设置 → 生成式处理重新保存 API 密钥。",
};

export function toolOfOperation(operation) {
  return GENERATIVE_OPERATION_TOOL[operation] ?? "";
}

export function manualGuide(tool) {
  return GENERATIVE_MANUAL_GUIDE[tool] ?? { label: "改用本机工具", detail: "" };
}

export function settingHint(reason) {
  return GENERATIVE_SETTING_HINTS[reason] ?? "";
}

/**
 * 单条生成操作的入口状态。
 * 可用时 `guide === "none"`；不可用时 `guide` 指向 `settings`（前往设置）或 `manual`（改用本机工具）。
 */
export function entryState(view, operation) {
  const label = operationLabel(operation);
  const tool = toolOfOperation(operation);
  if (!view) {
    return {
      operation,
      tool,
      label,
      pending: true,
      available: false,
      reason: null,
      reasonText: "正在读取生成式处理状态…",
      guide: "none",
      guideText: "",
      settingHint: "",
      manualHint: "",
    };
  }
  const operations = Array.isArray(view.operations) ? view.operations : [];
  const row = operations.find((item) => item?.operation === operation);
  if (row?.available) {
    return {
      operation,
      tool,
      label,
      pending: false,
      available: true,
      reason: null,
      reasonText: "可用",
      guide: "none",
      guideText: "",
      settingHint: "",
      manualHint: "",
    };
  }
  const reason = row?.reason ?? (view.enabled ? "unavailable" : "disabled");
  const hint = settingHint(reason);
  const manual = manualGuide(tool);
  return {
    operation,
    tool,
    label,
    pending: false,
    available: false,
    reason,
    reasonText: reasonText(reason),
    guide: hint ? "settings" : "manual",
    guideText: hint ? "前往生成式设置…" : manual.label,
    settingHint: hint,
    manualHint: manual.detail,
  };
}

/** 同一入口组（修复两项、图层一项、构图一项）的聚合状态。 */
export function groupState(view, operations) {
  const entries = operations.map((operation) => entryState(view, operation));
  const pending = entries.some((entry) => entry.pending);
  const available = !pending && entries.length > 0 && entries.every((entry) => entry.available);
  const unavailable = entries.find((entry) => !entry.available) ?? null;
  const guided = entries.find((entry) => entry.guide === "settings")
    ?? entries.find((entry) => entry.guide !== "none")
    ?? null;
  return {
    entries,
    pending,
    available,
    status: pending
      ? "正在读取生成式处理状态…"
      : available
        ? "外部服务已就绪：每次发送前仍需确认范围、费用与数据规则。"
        : unavailable?.reasonText ?? "不可用",
    guide: available || pending ? "none" : guided?.guide ?? "none",
    guideText: available || pending ? "" : guided?.guideText ?? "",
    settingHint: available || pending ? "" : guided?.settingHint ?? "",
    manualHint: available || pending ? "" : guided?.manualHint ?? "",
  };
}
