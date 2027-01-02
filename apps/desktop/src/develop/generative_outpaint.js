// V4-24/1.4 · 构图「生成式扩图」草稿纯逻辑：四侧增量、新尺寸与原画面位置、非法尺寸提示、
// 已有扩图替换说明，以及扩图请求组装。只做本机计算，不含外发动作。

export const MAX_OUTPAINT_EXTEND = 16_384;
export const MAX_OUTPAINT_FINAL_PIXELS = 64_000_000;
export const MAX_OUTPAINT_INNER_SEAM = 512;

export const OUTPAINT_ERROR_HINTS = {
  expand_empty: "请至少在一侧填写大于 0 的扩展像素。",
  expand_overflow: "扩展尺寸溢出：请减小四侧扩展像素。",
  expand_too_large: "扩展后的新画幅超过像素上限：请减小扩展像素后重试。",
  expand_range: `单侧扩展不能超过 ${MAX_OUTPAINT_EXTEND} 像素。`,
  inner_seam_range: `内侧接缝需在 0 到 ${MAX_OUTPAINT_INNER_SEAM} 像素之间。`,
  measure_pending: "画面尺寸尚未就绪：请等待画面显示后再填写扩展尺寸。",
  description_too_long: "描述过长，请精简文字后再试。",
  description_characters: "描述包含不支持的字符，请改用普通文字。",
  disabled: "外部服务已停用：请前往设置 → 生成式处理启用后再试。",
  credential_missing: "未配置 API 密钥：请前往设置 → 生成式处理配置。",
  credential_unavailable: "无法读取系统钥匙串中的密钥：请前往设置检查。",
  credential_store_unavailable: "系统钥匙串不可用：请前往设置检查。",
  work_missing: "画面预览尚未就绪：请等待画面显示后再准备。",
};

export function normalizeExtend(value) {
  const n = Math.round(Number(value));
  if (!Number.isFinite(n) || n < 0) return 0;
  return Math.min(MAX_OUTPAINT_EXTEND, n);
}

export function normalizeInnerSeam(value) {
  const n = Math.round(Number(value));
  if (!Number.isFinite(n) || n < 0) return 0;
  return Math.min(MAX_OUTPAINT_INNER_SEAM, n);
}

/**
 * 计算四侧扩图后的新画幅与原画面位置。
 * `base` 为扩展前画幅尺寸（O）；返回 `ok` 或稳定错误码与提示。
 */
export function outpaintPlan({ base, expansion = {}, innerSeam = 0 } = {}) {
  const empty = {
    ok: false,
    code: "measure_pending",
    hint: OUTPAINT_ERROR_HINTS.measure_pending,
    finalWidth: 0,
    finalHeight: 0,
    offsetX: 0,
    offsetY: 0,
    summary: "",
  };
  if (!base?.width || !base?.height) return empty;
  const left = Math.max(0, Math.round(Number(expansion.left) || 0));
  const top = Math.max(0, Math.round(Number(expansion.top) || 0));
  const right = Math.max(0, Math.round(Number(expansion.right) || 0));
  const bottom = Math.max(0, Math.round(Number(expansion.bottom) || 0));
  if ([left, top, right, bottom].some((v) => v > MAX_OUTPAINT_EXTEND)) {
    return { ...empty, ok: false, code: "expand_range", hint: OUTPAINT_ERROR_HINTS.expand_range };
  }
  if (left + top + right + bottom <= 0) {
    return { ...empty, ok: false, code: "expand_empty", hint: OUTPAINT_ERROR_HINTS.expand_empty };
  }
  const seam = Math.round(Number(innerSeam) || 0);
  if (!Number.isFinite(seam) || seam < 0 || seam > MAX_OUTPAINT_INNER_SEAM) {
    return {
      ...empty,
      ok: false,
      code: "inner_seam_range",
      hint: OUTPAINT_ERROR_HINTS.inner_seam_range,
    };
  }
  const finalWidth = base.width + left + right;
  const finalHeight = base.height + top + bottom;
  if (!Number.isSafeInteger(finalWidth) || !Number.isSafeInteger(finalHeight)
    || finalWidth > 0xffff_ffff || finalHeight > 0xffff_ffff) {
    return { ...empty, ok: false, code: "expand_overflow", hint: OUTPAINT_ERROR_HINTS.expand_overflow };
  }
  if (finalWidth * finalHeight > MAX_OUTPAINT_FINAL_PIXELS) {
    return { ...empty, ok: false, code: "expand_too_large", hint: OUTPAINT_ERROR_HINTS.expand_too_large };
  }
  const summary = `新画幅 ${finalWidth}×${finalHeight}（原画面 ${base.width}×${base.height} 位于偏移 (${left}, ${top})；四侧新增 左${left} 上${top} 右${right} 下${bottom}）`;
  return {
    ok: true,
    code: "ready",
    hint: summary,
    finalWidth,
    finalHeight,
    offsetX: left,
    offsetY: top,
    summary,
  };
}

/** 当前文档生效扩图 → 替换说明（无扩图返回空串）。 */
export function existingExpansionNotice(expansion) {
  if (!expansion || expansion.enabled === false) return "";
  const left = Math.max(0, Math.round(Number(expansion.left) || 0));
  const top = Math.max(0, Math.round(Number(expansion.top) || 0));
  const right = Math.max(0, Math.round(Number(expansion.right) || 0));
  const bottom = Math.max(0, Math.round(Number(expansion.bottom) || 0));
  if (left + top + right + bottom <= 0) return "";
  return `已有扩图（左${left} 上${top} 右${right} 下${bottom}）将被本次扩展替换；取消则保留现有扩图，原画面保持原尺度和比例。`;
}

export function buildOutpaintRequest({ description = "", expansion = {}, innerSeam = 0 } = {}) {
  const req = {
    operation: "outpaint",
    description: String(description ?? "").trim(),
    expand: {
      left: normalizeExtend(expansion.left),
      top: normalizeExtend(expansion.top),
      right: normalizeExtend(expansion.right),
      bottom: normalizeExtend(expansion.bottom),
    },
    innerSeam: normalizeInnerSeam(innerSeam),
  };
  return { req };
}

export function outpaintErrorHint(error) {
  const text = String(error?.message ?? error ?? "").trim();
  if (!text) return "准备扩图发送包失败，请重试。";
  const tagged = /service\.generative\.([a-z_]+)/.exec(text);
  if (tagged && OUTPAINT_ERROR_HINTS[tagged[1]]) return OUTPAINT_ERROR_HINTS[tagged[1]];
  const plain = /^[a-z_]+$/.test(text) ? text : "";
  if (plain && OUTPAINT_ERROR_HINTS[plain]) return OUTPAINT_ERROR_HINTS[plain];
  return text;
}

export function outpaintDraftSummary(view) {
  if (!view) return "";
  const send = view.send ?? {};
  const position = send.originalOffsetX != null && send.originalOffsetY != null
    ? `，原画面位于偏移 (${send.originalOffsetX}, ${send.originalOffsetY})`
    : "";
  return `新画幅 ${send.finalWidth ?? "—"}×${send.finalHeight ?? "—"}，原画面 ${send.originalWidth ?? "—"}×${send.originalHeight ?? "—"}${position} · 输出 ${send.size ?? "—"}`;
}
