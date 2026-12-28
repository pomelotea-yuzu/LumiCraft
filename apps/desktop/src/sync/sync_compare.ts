// V4-10/5 · 同步确认窗的对照布局状态：当前行、同步前后、窄窗面板、键盘换行与影响摘要。
// 纯逻辑，不碰 DOM；正式控制器与 node:test 共用。

import type {
  PortraitPreviewWire,
  SyncImpactItemWire,
  SyncVariantWire,
} from "./sync_contracts.js";

export type SyncCompareSide = "before" | "after";
export type SyncComparePane = "image" | "settings";

export interface SyncCompareState {
  index: number;
  side: SyncCompareSide;
  pane: SyncComparePane;
}

export interface SyncPreviewRowLike {
  rowId?: number;
  photoId: string;
  variantId?: string | null;
  changed: boolean;
  newVersion?: boolean;
  reason?: string | null;
  beforePng?: string | null;
  afterPng?: string | null;
  impact?: readonly SyncImpactItemWire[] | null;
  portraits?: readonly PortraitPreviewWire[] | null;
}

export interface SyncCompareTargetLookup {
  photoId: string;
  name?: string;
  variants?: readonly SyncVariantWire[];
}

export interface SyncCompareRow {
  key: string;
  rowId: number | null;
  photoId: string;
  variantId: string | null;
  title: string;
  versionLabel: string;
  impactText: string;
  changed: boolean;
  newVersion: boolean;
  reason: string | null;
  beforePng: string | null;
  afterPng: string | null;
  impact: readonly SyncImpactItemWire[];
}

export interface SyncCompareKeyContext {
  /** 输入、选择或蒙版工具优先处理自己的按键。 */
  editable: boolean;
  inPreview: boolean;
  inTargets: boolean;
  narrow: boolean;
}

export type SyncCompareKeyAction = "prev" | "next" | "before" | "after" | null;

const REASON_LABELS: Record<string, string> = {
  "sync.mask_skipped": "未应用蒙版",
  "sync.mask_excluded": "已排除",
  "sync.mask_conflict": "目标已有同类蒙版，默认跳过",
  "sync.mask_needs_target_selection": "需要在目标照片上选定范围",
  "sync.mask_needs_refine": "参考蒙版有人工修正，需在目标重新确认",
  "sync.mask_mixed_components": "含不可同步的组成区",
  "sync.mask_capacity": "目标蒙版已达上限",
  "sync.target_stale": "目标版本已变化，请重新打开同步",
  "sync.target_changed": "原片已变化，请重新打开同步",
  "sync.target_active_version": "此版本正在编辑。关闭编辑后可重新同步。",
  "sync.mask_no_result": "没有识别到可靠范围",
  "sync.mask_pick_background": "该点没有命中范围，请换一个位置",
  "sync.mask_pick_ambiguous": "该点落在多个人重叠处，请选一处独立可见的位置",
  "depth_range.bad_rule": "两点深度太接近，请换一组远近点",
  "sync.copy_mask_unavailable": "新版本所需范围未能生成，此目标暂不写入",
  "sync.ordinary_conflict": "目标已有修改，默认整行跳过；可替换选定项或另建版本",
  "light.group_paused": "分组已关闭，组内取值未应用",
  "light.inactive_by_mono": "黑白开启时分级不生效",
  "style.lut_masked": "来源 LUT 只作用于蒙版，已跳过",
  "style.lut_missing": "来源全图 LUT 已失联",
  "target.lut_missing": "目标基线 LUT 已失联，待恢复或排除此行",
  "style.protected": "参考匹配带皮肤保护范围，未复用",
  "style.positioned": "带位置的光效不能跨片复用",
  "style.scoped": "只作用于局部范围，不能跨片复用",
  "raw.no_manual": "来源未手调 RAW 显影",
  "segment.raw_target_not_raw": "目标不是 RAW，不能承接 RAW 显影",
  "geometry.neutral": "来源未改变构图",
  "geometry.grid_mismatch": "画幅网格不相容，保留目标构图",
  "sync.item_unavailable": "当前项目不可用",
  "sync.lut_unavailable": "LUT 资源不可用",
  "portrait.needs_person_selection": "需在目标照片上点选人物并核对范围",
  "portrait.needs_target_entry": "需在目标照片上确认人物条目",
  "portrait.needs_person_point": "请在目标照片上点选人物",
  "portrait.conflict": "目标该人物已有精修，默认跳过",
  "portrait.excluded": "已跳过",
  "portrait.entry_missing": "目标人物条目不存在",
  "portrait.entry_disabled": "目标人物条目已停用",
  "portrait.capacity": "目标人像条目已达上限",
  "portrait.pick_invalid": "人物落点无效，请重新点选",
  "portrait.range_empty": "目标上未找到该人物的可用皮肤范围",
  "portrait.coverage": "未能生成皮肤范围",
  "portrait.skipped": "人像项未确认或已跳过",
  "skin.no_face": "目标上未找到可用皮肤部位",
};

const PORTRAIT_ACTION_LABELS: Record<string, string> = {
  add: "新增条目",
  replace: "替换所选强度",
  newVersion: "另建版本",
  needs: "待确认",
  skipped: "跳过",
  failed: "不可用",
};

const PORTRAIT_STRENGTH_LABELS: Record<string, string> = {
  texture: "肤质",
  tone: "肤色",
  light: "光影",
};

export function syncPortraitActionLabel(action: string | null | undefined): string {
  if (!action) return "";
  return PORTRAIT_ACTION_LABELS[action] ?? action;
}

export function syncPortraitStrengthLabel(strength: string): string {
  return PORTRAIT_STRENGTH_LABELS[strength] ?? strength;
}

/** 预览回执是否仍属于当前弹窗与当前代次；改选或切行后的迟到回执必须丢弃。 */
export function shouldAcceptSyncPreview(
  activeReview: unknown,
  review: unknown,
  generation: number,
  expectedGeneration: number,
): boolean {
  return activeReview === review && generation === expectedGeneration;
}

const IMPACT_STATUS_LABELS: Record<string, string> = {
  add: "新增",
  replace: "替换",
  reset: "复位",
  keep: "保留",
  skip: "不适用",
};

export function syncImpactStatusLabel(status: string): string {
  return IMPACT_STATUS_LABELS[status] ?? status;
}

/** 把服务端逐项影响投影成可读行：项目名、状态与不适用原因。 */
export function syncImpactRows(
  impact: readonly SyncImpactItemWire[] | null | undefined,
  labelOf: (key: string) => string,
): Array<{ key: string; label: string; status: string; statusText: string; note: string | null }> {
  return (impact ?? []).map((entry) => ({
    key: entry.key,
    label: labelOf(entry.key) || entry.key,
    status: entry.status,
    statusText: syncImpactStatusLabel(entry.status),
    note: entry.status === "skip" && entry.reason ? syncReasonLabel(entry.reason) : null,
  }));
}

const MASK_ACTION_LABELS: Record<string, string> = {
  add: "新增",
  skipped: "跳过",
  replace: "替换指定蒙版",
  newVersion: "另建版本",
  failed: "识别失败",
};

/** 同步与蒙版稳定原因码的中文说明；未知稳定码保留原码便于核对。 */
export function syncReasonLabel(reason: string | null | undefined): string {
  if (!reason) return "";
  const stripped = reason.replace(/^service\.(?:fault|stale)\./, "");
  return REASON_LABELS[reason] ?? REASON_LABELS[stripped] ?? reason;
}

export function syncMaskActionLabel(action: string | null | undefined): string {
  if (!action) return "";
  return MASK_ACTION_LABELS[action] ?? action;
}

/** 把预览行与目标方案投影成对照行：标题、版本标识与影响摘要。 */
export function buildSyncCompareRows(
  previewRows: readonly SyncPreviewRowLike[] | null | undefined,
  targetRows: readonly SyncCompareTargetLookup[] | null | undefined,
  fallbackName?: (photoId: string, variantId: string | null) => string,
): SyncCompareRow[] {
  const targets = new Map((targetRows ?? []).map((row) => [row.photoId, row]));
  return (previewRows ?? []).map((row, index) => {
    const target = targets.get(row.photoId);
    const variantId = row.variantId ?? null;
    const variant = target?.variants?.find((entry) => entry.variantId === variantId);
    const title = target?.name || fallbackName?.(row.photoId, variantId) || row.photoId;
    let versionLabel: string;
    if (variant) {
      versionLabel = `${variant.name || "默认方案"} · 第 ${variant.revision} 版${variant.current ? "（当前）" : ""}`;
    } else if (variantId) {
      versionLabel = fallbackName?.(row.photoId, variantId) || "目标版本";
    } else {
      versionLabel = "首次保存";
    }
    const reason = row.reason ?? null;
    const impactText = reason
      ? syncReasonLabel(reason)
      : row.newVersion
        ? "保存到同步副本"
        : row.changed
          ? "应用到所选版本"
          : "没有可写入的变化";
    return {
      key: `${row.photoId}|${variantId ?? ""}|${row.rowId ?? index}`,
      rowId: row.rowId ?? null,
      photoId: row.photoId,
      variantId,
      title,
      versionLabel,
      impactText,
      changed: Boolean(row.changed),
      newVersion: Boolean(row.newVersion),
      reason,
      beforePng: row.beforePng ?? null,
      afterPng: row.afterPng ?? null,
      impact: row.impact ?? [],
    };
  });
}

export function createSyncCompareState(): SyncCompareState {
  return { index: 0, side: "before", pane: "image" };
}

export function clampSyncCompareIndex(index: number, count: number): number {
  if (count <= 0) return 0;
  return Math.max(0, Math.min(count - 1, Math.trunc(index)));
}

export function stepSyncCompareRow(state: SyncCompareState, delta: number, count: number): SyncCompareState {
  return { ...state, index: clampSyncCompareIndex(state.index + delta, count) };
}

export function selectSyncCompareRow(state: SyncCompareState, index: number, count: number): SyncCompareState {
  return { ...state, index: clampSyncCompareIndex(index, count) };
}

export function setSyncCompareSide(state: SyncCompareState, side: SyncCompareSide): SyncCompareState {
  return { ...state, side };
}

export function setSyncComparePane(state: SyncCompareState, pane: SyncComparePane): SyncCompareState {
  return { ...state, pane };
}

export function syncComparePosition(index: number, total: number): string {
  if (total <= 0) return "暂无目标";
  return `第 ${clampSyncCompareIndex(index, total) + 1} / ${total} 张`;
}

/** 目标行点击定位到当前对照行：优先同照片同版本，其次同照片首行。 */
export function findSyncCompareRowIndex(
  rows: readonly SyncCompareRow[],
  photoId: string,
  variantId: string | null = null,
): number {
  if (variantId) {
    const exact = rows.findIndex((row) => row.photoId === photoId && row.variantId === variantId);
    if (exact >= 0) return exact;
  }
  return rows.findIndex((row) => row.photoId === photoId);
}

/**
 * 键盘换行：焦点在对照区或目标列表时方向键换行；输入、选择与蒙版工具优先；
 * 窄窗对照区里左右键切换同步前/后。
 */
export function resolveSyncCompareKey(key: string, context: SyncCompareKeyContext): SyncCompareKeyAction {
  if (context.editable) return null;
  if (!context.inPreview && !context.inTargets) return null;
  if (key === "ArrowUp") return "prev";
  if (key === "ArrowDown") return "next";
  if (key === "ArrowLeft" || key === "ArrowRight") {
    if (context.inPreview && context.narrow) {
      return key === "ArrowLeft" ? "before" : "after";
    }
    return key === "ArrowLeft" ? "prev" : "next";
  }
  return null;
}
