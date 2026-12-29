// V3-07 构图草稿的纯逻辑：进工具取基线，所有操作更新同一份候选，
// 完成＝一次提交，取消＝恢复基线。异步手势/预览仍走 production.js 既有机制，
// 这里只管"当前候选是什么、有没有实际变化、控件回显、操作请求怎么拼"。

/** 从文档抽一份构图基线（framing + crop + frameExtras），全部转成 camelCase。 */
export function compositionOf(doc) {
  const framing = doc?.framing ?? {};
  const legacy = doc?.frame_extras ?? doc?.frameExtras ?? null;
  return {
    framing: {
      quarterTurns: framing.quarterTurns ?? framing.quarter_turns ?? 0,
      angleTenths: framing.angleTenths ?? framing.angle_tenths ?? 0,
    },
    crop: doc?.crop ? { ...doc.crop } : null,
    frameExtras: legacy ? normalizeExtras(legacy) : null,
  };
}

/** 存档里 blank 是 snake_case 枚举值 crop_blank/keep_blank；wire 用 crop/keep。统一到 wire 口径。 */
export function normalizeBlank(value) {
  if (value === "keep" || value === "keep_blank") return "keep";
  return "crop";
}

function normalizeExtras(e) {
  return {
    version: e.version ?? 1,
    flipH: Boolean(e.flipH ?? e.flip_h),
    flipV: Boolean(e.flipV ?? e.flip_v),
    perspectivePMilli: e.perspectivePMilli ?? e.perspective_p_milli ?? 0,
    perspectiveQMilli: e.perspectiveQMilli ?? e.perspective_q_milli ?? 0,
    aspectMilli: e.aspectMilli ?? e.aspect_milli ?? 1000,
    zoomMilli: e.zoomMilli ?? e.zoom_milli ?? 1000,
    offsetXMilli: e.offsetXMilli ?? e.offset_x_milli ?? 0,
    offsetYMilli: e.offsetYMilli ?? e.offset_y_milli ?? 0,
    blank: normalizeBlank(e.blank),
  };
}

export function isNeutralExtras(e) {
  if (!e) return true;
  return (
    !e.flipH && !e.flipV &&
    e.perspectivePMilli === 0 && e.perspectiveQMilli === 0 &&
    e.aspectMilli === 1000 && e.zoomMilli === 1000 &&
    e.offsetXMilli === 0 && e.offsetYMilli === 0 &&
    e.blank === "crop"
  );
}

/** 两份构图是否等价（决定是否记一步历史）。 */
export function sameComposition(a, b) {
  if (a.framing.quarterTurns % 4 !== b.framing.quarterTurns % 4) return false;
  if (a.framing.angleTenths !== b.framing.angleTenths) return false;
  if (!sameCrop(a.crop, b.crop)) return false;
  return sameExtras(a.frameExtras, b.frameExtras);
}

function sameCrop(a, b) {
  if (!a || !b) return a === b;
  return a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height;
}

function sameExtras(a, b) {
  const na = isNeutralExtras(a) ? null : a;
  const nb = isNeutralExtras(b) ? null : b;
  if (!na || !nb) return na === nb;
  return (
    na.flipH === nb.flipH && na.flipV === nb.flipV &&
    na.perspectivePMilli === nb.perspectivePMilli && na.perspectiveQMilli === nb.perspectiveQMilli &&
    na.aspectMilli === nb.aspectMilli && na.zoomMilli === nb.zoomMilli &&
    na.offsetXMilli === nb.offsetXMilli && na.offsetYMilli === nb.offsetYMilli &&
    na.blank === nb.blank
  );
}

/** 建一个构图草稿。baseline 与 candidate 互不共享引用。 */
export function createCropDraft(doc) {
  const baseline = compositionOf(doc);
  return {
    baseline,
    candidate: compositionOf(doc),
    active: true,
  };
}

/** 用 prod_compose 的回执更新候选。回执字段是 camelCase。 */
export function applyComposeResult(draft, out) {
  if (!draft?.active || !out) return draft;
  const framing = out.framing ?? {};
  const crop = out.crop ? { ...out.crop } : null;
  const frameExtras = out.frameExtras ? normalizeExtras(out.frameExtras) : null;
  return {
    ...draft,
    candidate: {
      framing: {
        quarterTurns: framing.quarterTurns ?? 0,
        angleTenths: framing.angleTenths ?? 0,
      },
      crop,
      frameExtras,
    },
  };
}

/** 草稿相对基线是否有实际变化。 */
export function draftChanged(draft) {
  return Boolean(draft?.active) && !sameComposition(draft.baseline, draft.candidate);
}

// 线上请求字段为 camelCase；内部操作映射仍保持 snake_case 以便与 core 单位同名。
const WIRE_OP_FIELDS = {
  p_milli: "pMilli",
  q_milli: "qMilli",
  zoom_milli: "zoomMilli",
  aspect_milli: "aspectMilli",
  offset_x_milli: "offsetXMilli",
  offset_y_milli: "offsetYMilli",
};

/** 把一次构图操作转成 prod_compose 请求体（当前候选 + 操作）。 */
export function composeRequest(draft, op, extra = {}) {
  const c = draft.candidate;
  const wireExtra = {};
  for (const [key, value] of Object.entries(extra)) {
    wireExtra[WIRE_OP_FIELDS[key] ?? key] = value;
  }
  return {
    op,
    framing: c.framing,
    crop: c.crop,
    frameExtras: isNeutralExtras(c.frameExtras) ? null : {
      flipH: c.frameExtras.flipH,
      flipV: c.frameExtras.flipV,
      perspectivePMilli: c.frameExtras.perspectivePMilli,
      perspectiveQMilli: c.frameExtras.perspectiveQMilli,
      aspectMilli: c.frameExtras.aspectMilli,
      zoomMilli: c.frameExtras.zoomMilli,
      offsetXMilli: c.frameExtras.offsetXMilli,
      offsetYMilli: c.frameExtras.offsetYMilli,
      blank: c.frameExtras.blank,
    },
    ...wireExtra,
  };
}

/**
 * 完成时的一批补丁：构图角、裁框、扩展段同批落地（账本硬约束）。
 * 无变化时返回空数组，调用方据此跳过提交（不记多余历史）。
 */
export function commitPatches(draft) {
  if (!draftChanged(draft)) return [];
  const c = draft.candidate;
  const patches = [
    {
      kind: "framing",
      quarterTurns: c.framing.quarterTurns,
      angleTenths: c.framing.angleTenths,
    },
    c.crop
      ? { kind: "crop", x: c.crop.x, y: c.crop.y, width: c.crop.width, height: c.crop.height }
      : { kind: "crop", clear: true },
  ];
  if (isNeutralExtras(c.frameExtras)) {
    patches.push({ kind: "frameExtras", clear: true });
  } else {
    patches.push({
      kind: "frameExtras",
      frameExtras: {
        flipH: c.frameExtras.flipH,
        flipV: c.frameExtras.flipV,
        perspectivePMilli: c.frameExtras.perspectivePMilli,
        perspectiveQMilli: c.frameExtras.perspectiveQMilli,
        aspectMilli: c.frameExtras.aspectMilli,
        zoomMilli: c.frameExtras.zoomMilli,
        offsetXMilli: c.frameExtras.offsetXMilli,
        offsetYMilli: c.frameExtras.offsetYMilli,
        blank: c.frameExtras.blank,
      },
    });
  }
  return patches;
}
