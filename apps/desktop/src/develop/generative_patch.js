// V4-24/1.2 · 修复面板的生成式草稿纯逻辑：把目标／保护形状、已确认蒙版选区与文字
// 组装成草稿准备请求，并把服务稳定原因码转成可执行的调整提示。不含密钥、不联网。

export const MAX_GENERATIVE_BLEND = 64;
export const DEFAULT_GENERATIVE_BLEND = 8;
export const GENERATIVE_PATCH_OPERATIONS = Object.freeze(["erase", "replace"]);

export const GENERATIVE_PATCH_ERROR_HINTS = {
  mask_required: "请先用套索或画笔圈定要处理的范围，或选用已确认的蒙版选区。",
  mask_empty: "目标范围为空：请重新圈定要处理的范围。",
  mask_empty_protected: "目标范围已全部被保护覆盖：请缩小保护范围，或调整目标选区后重试。",
  mask_empty_scaled: "选区缩放到发送尺寸后没有可编辑像素：请稍微放大选区后重试。",
  expand_out_of_bounds: "选区落在扩图新增区域内，补片只能作用于扩展前的原画幅：请在原画面范围内圈定目标。",
  description_required: "局部替换需要填写替换描述。",
  description_too_long: "描述过长，请精简文字后再试。",
  description_characters: "描述包含不支持的字符，请改用普通文字。",
  blend_radius_range: "融合边需在 0 到 64 像素之间。",
  shape_frame_invalid: "画面映射尚未就绪：请等待画面稳定后重新圈定。",
  shape_unsupported: "当前操作不支持形状选区。",
  mask_selection_missing: "选中的蒙版已不可用：请重新选择蒙版，或直接用套索／画笔圈定。",
  disabled: "外部服务已停用：请前往设置 → 生成式处理启用后再试。",
  credential_missing: "未配置 API 密钥：请前往设置 → 生成式处理配置。",
  credential_unavailable: "无法读取系统钥匙串中的密钥：请前往设置检查。",
  credential_store_unavailable: "系统钥匙串不可用：请前往设置检查。",
  work_missing: "画面预览尚未就绪：请等待画面显示后再准备。",
  mask_size: "选区尺寸与当前画幅不一致：请重新圈定。",
  mask_decode: "选区数据无效：请重新圈定。",
  mask_encode: "选区数据无效：请重新圈定。",
};

export function normalizeBlend(value) {
  const n = Math.round(Number(value));
  if (!Number.isFinite(n)) return DEFAULT_GENERATIVE_BLEND;
  return Math.min(MAX_GENERATIVE_BLEND, Math.max(0, n));
}

/** 把服务错误文本（含 `service.generative.<code>`）转成调整提示。 */
export function patchErrorHint(error) {
  const text = String(error?.message ?? error ?? "").trim();
  if (!text) return "准备发送包失败，请重试。";
  const tagged = /service\.generative\.([a-z_]+)/.exec(text);
  if (tagged && GENERATIVE_PATCH_ERROR_HINTS[tagged[1]]) {
    return GENERATIVE_PATCH_ERROR_HINTS[tagged[1]];
  }
  const plain = /^[a-z_]+$/.test(text) ? text : "";
  if (plain && GENERATIVE_PATCH_ERROR_HINTS[plain]) return GENERATIVE_PATCH_ERROR_HINTS[plain];
  return text;
}

/** 从面板状态构建 `prod_generative_draft_prepare` 的 `req`；不满足时返回 `{ error }`。 */
export function buildPatchRequest(patch) {
  const operation = patch?.operation;
  if (!GENERATIVE_PATCH_OPERATIONS.includes(operation)) {
    return { error: "请先选择生成式消除或局部替换。" };
  }
  const description = String(patch?.description ?? "").trim();
  if (operation === "replace" && !description) {
    return { error: GENERATIVE_PATCH_ERROR_HINTS.description_required };
  }
  const targetShape = patch?.targetShape ?? null;
  const protectShape = patch?.protectShape ?? null;
  const targetMaskId = patch?.targetMaskId ?? null;
  if (!targetShape && !targetMaskId) {
    return { error: GENERATIVE_PATCH_ERROR_HINTS.mask_required };
  }
  const req = {
    operation,
    description,
    blendRadius: normalizeBlend(patch?.blendRadius),
  };
  if (targetShape) req.targetShape = targetShape;
  if (protectShape) req.protectShape = protectShape;
  if (targetMaskId != null) req.targetMaskId = targetMaskId;
  if ((targetShape || protectShape) && patch?.shapeFrame) {
    req.shapeFrame = {
      width: patch.shapeFrame.width,
      height: patch.shapeFrame.height,
      rotationDegrees: Number(patch.shapeFrame.rotationDegrees) || 0,
      includesExpansion: Boolean(patch.shapeFrame.includesExpansion),
    };
  }
  return { req };
}

/** 面板提示：当前范围／保护与选区来源。 */
export function patchRangeSummary(patch) {
  const parts = [];
  if (patch?.targetShape) parts.push("已圈定目标范围");
  else if (patch?.targetMaskId != null) parts.push(`目标使用已确认蒙版 #${patch.targetMaskId}`);
  else parts.push("尚未圈定目标范围");
  if (patch?.protectShape) parts.push("已绘制保护");
  if (patch?.shapeFrame?.includesExpansion) parts.push("范围画在含扩图新增区的画面上");
  return parts.join(" · ");
}

/** 已准备草稿的展示：范围说明与实际发送文字（消除也显示服务实际收到的提示词）。 */
export function preparedDraftText(view) {
  if (!view) return "";
  const note = view.send?.scopeNote ?? "";
  const purpose = view.send?.purpose ?? "";
  return [purpose, note].filter(Boolean).join("；");
}

export function draftPromptText(view) {
  if (!view) return "";
  return `实际发送文字：${view.prompt ?? ""}`;
}
