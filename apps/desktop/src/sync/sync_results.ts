// V4-10/11 · 同步结果投影：实际落盘版本、已应用/保留/不适用原因、下一步与成功提示。
// 纯逻辑，供发起处提示、任务详情与 node:test 共用。

import { syncImpactStatusLabel, syncReasonLabel } from "./sync_compare.js";

export interface SyncSavedVariantWire {
  variantId: string;
  variantName: string;
  revision: number;
  revisionToken?: string;
  action: string;
}

export interface SyncAppliedItemWire {
  key: string;
  status: string;
  reason?: string | null;
}

export interface SyncResultItemWire {
  rowId?: number;
  photoId: string;
  variantId?: string | null;
  outcome?: { kind?: string; reason?: string | null; revision?: number | null } | null;
  saved?: SyncSavedVariantWire | null;
  applied?: readonly SyncAppliedItemWire[] | null;
  nextStep?: string | null;
}

export interface SyncResultBatchWire {
  id?: number;
  undoBatchId?: string;
  done?: boolean;
  stopped?: boolean;
  items?: readonly SyncResultItemWire[] | null;
}

export interface SyncResultTextOptions {
  labelOf?: (key: string) => string;
  nameOf?: (photoId: string, variantId: string | null) => string | null;
  reasonLabel?: (reason: string) => string;
}

export type SyncResultStatus =
  | "processing"
  | "saved"
  | "unchanged"
  | "skipped"
  | "failed"
  | "notRun"
  | "stopped";

export interface SyncResultRow {
  photoId: string;
  name: string;
  status: SyncResultStatus;
  statusText: string;
  versionText: string;
  appliedText: string;
  reasonText: string;
  nextStepText: string;
  detailText: string;
  saved: SyncSavedVariantWire | null;
}

export interface SyncResultSummary {
  text: string;
  single: boolean;
  savedCount: number;
  photoCount: number;
  versionCount: number;
  appliedLabels: string[];
  rows: SyncResultRow[];
}

export interface SyncResultTextInput {
  status?: string | null;
  reason?: string | null;
  saved?: SyncSavedVariantWire | null;
  applied?: readonly SyncAppliedItemWire[] | null;
  nextStep?: string | null;
}

const STATUS_LABELS: Record<string, string> = {
  processing: "处理中",
  saved: "已保存",
  unchanged: "无变化",
  skipped: "跳过",
  failed: "失败",
  notRun: "未执行",
  stopped: "停止未执行",
};

const SAVED_ACTION_LABELS: Record<string, string> = {
  replaced: "替换原版本",
  newVersion: "另建副本",
  firstSave: "无档首存",
};

const NEXT_STEP_LABELS: Record<string, string> = {
  retry: "可在任务中心重试未完成项",
  review: "返回同步窗核对冲突或蒙版决定",
  reopen: "重新打开同步预览核对最新来源与目标",
  resolve_dependency: "恢复缺失依赖后重新预览",
};

export function syncSavedActionLabel(action: string | null | undefined): string {
  if (!action) return "";
  return SAVED_ACTION_LABELS[action] ?? action;
}

export function syncNextStepLabel(step: string | null | undefined): string {
  if (!step) return "";
  return NEXT_STEP_LABELS[step] ?? step;
}

export function syncSavedVersionText(saved: SyncSavedVariantWire | null | undefined): string {
  if (!saved) return "";
  const name = saved.variantName || "默认方案";
  const action = syncSavedActionLabel(saved.action);
  return `${name} · 第 ${saved.revision} 版${action ? `（${action}）` : ""}`;
}

export function syncAppliedText(
  applied: readonly SyncAppliedItemWire[] | null | undefined,
  labelOf?: (key: string) => string,
): string {
  return (applied ?? []).map((entry) => {
    const label = labelOf?.(entry.key) || entry.key;
    const status = entry.status === "skip"
      ? "不适用"
      : syncImpactStatusLabel(entry.status);
    const reason = entry.reason ? `：${syncReasonLabel(entry.reason)}` : "";
    return `${label}（${status}${reason}）`;
  }).join("、");
}

export function syncRowResultText(
  row: SyncResultTextInput,
  options: SyncResultTextOptions = {},
): string {
  const reasonLabel = options.reasonLabel ?? syncReasonLabel;
  const appliedText = syncAppliedText(row.applied, options.labelOf);
  const status = row.status ?? "";
  const parts: string[] = [];
  if (status === "processing" || status === "pending" || status === "running") {
    return "处理中";
  }
  if (status === "saved") {
    if (row.saved) parts.push(`落盘：${syncSavedVersionText(row.saved)}`);
    if (appliedText) parts.push(`项目：${appliedText}`);
    return parts.join(" · ");
  }
  if (status === "unchanged") {
    parts.push("原值保留，不新增修订");
    if (appliedText) parts.push(`核对：${appliedText}`);
    return parts.join(" · ");
  }
  if (row.reason) parts.push(`原因：${reasonLabel(row.reason)}`);
  if (status === "skipped" && appliedText) parts.push(`项目：${appliedText}`);
  if (row.nextStep) parts.push(`下一步：${syncNextStepLabel(row.nextStep)}`);
  return parts.join(" · ");
}

export function syncRowResults(
  batch: SyncResultBatchWire | null | undefined,
  options: SyncResultTextOptions = {},
): SyncResultRow[] {
  const done = Boolean(batch?.done);
  return (batch?.items ?? []).map((item) => {
    const kind = item.outcome?.kind ?? "notRun";
    let status: SyncResultStatus;
    if (kind === "notRun") {
      status = done ? (batch?.stopped ? "stopped" : "notRun") : "processing";
    } else if (kind === "saved" || kind === "unchanged" || kind === "skipped" || kind === "failed") {
      status = kind;
    } else {
      status = "notRun";
    }
    const reason = item.outcome?.reason ?? null;
    const saved = item.saved ?? null;
    const name = options.nameOf?.(item.photoId, item.variantId ?? null) || item.photoId;
    const versionText = syncSavedVersionText(saved);
    const appliedText = syncAppliedText(item.applied, options.labelOf);
    const reasonText = reason ? (options.reasonLabel ?? syncReasonLabel)(reason) : "";
    const nextStepText = syncNextStepLabel(item.nextStep);
    const detailText = syncRowResultText(
      { status, reason, saved, applied: item.applied, nextStep: item.nextStep },
      options,
    );
    return {
      photoId: item.photoId,
      name,
      status,
      statusText: STATUS_LABELS[status] ?? status,
      versionText,
      appliedText,
      reasonText,
      nextStepText,
      detailText,
      saved,
    };
  });
}

export function syncResultSummary(
  batch: SyncResultBatchWire | null | undefined,
  options: SyncResultTextOptions = {},
): SyncResultSummary {
  const rows = syncRowResults(batch, options);
  const savedRows = rows.filter((row) => row.status === "saved");
  const savedCount = savedRows.length;
  const photoIds = new Set(savedRows.map((row) => row.photoId));
  const photoCount = photoIds.size;
  const versionCount = savedCount;
  const labelOf = options.labelOf ?? ((key: string) => key);
  const labels = new Map<string, string>();
  for (const item of batch?.items ?? []) {
    if (item.outcome?.kind !== "saved") continue;
    for (const entry of item.applied ?? []) {
      if (entry.status === "skip") continue;
      if (!labels.has(entry.key)) labels.set(entry.key, labelOf(entry.key));
    }
  }
  const appliedLabels = [...labels.values()];
  const counts = {
    unchanged: rows.filter((row) => row.status === "unchanged").length,
    skipped: rows.filter((row) => row.status === "skipped").length,
    failed: rows.filter((row) => row.status === "failed").length,
    notRun: rows.filter((row) => row.status === "notRun" || row.status === "stopped").length,
  };
  const otherParts: string[] = [];
  if (counts.unchanged) otherParts.push(`无变化 ${counts.unchanged}`);
  if (counts.skipped) otherParts.push(`跳过 ${counts.skipped}`);
  if (counts.failed) otherParts.push(`失败 ${counts.failed}`);
  if (counts.notRun) otherParts.push(`未执行 ${counts.notRun}`);
  const suffix = otherParts.length ? `；${otherParts.join("、")}` : "";
  if (!savedCount) {
    const text = counts.failed || counts.skipped || counts.unchanged || counts.notRun
      ? `同步完成：未写入目标${suffix}`
      : "同步完成：没有目标可处理";
    return {
      text,
      single: false,
      savedCount: 0,
      photoCount: 0,
      versionCount: 0,
      appliedLabels: [],
      rows,
    };
  }
  const itemsText = appliedLabels.length ? appliedLabels.join("、") : "所选调整";
  const first = savedRows[0];
  let text: string;
  let single = false;
  if (photoCount === 1) {
    if (versionCount === 1) {
      single = true;
      text = `已把${itemsText}同步到 1 张（${first.name}${first.versionText ? ` · ${first.versionText}` : ""}）`;
    } else {
      text = `已把${itemsText}同步到 1 张的 ${versionCount} 个版本（${first.name}）`;
    }
  } else {
    text = `已把${itemsText}同步到 ${photoCount} 张${versionCount > photoCount ? `（${versionCount} 个目标版本）` : ""}`;
  }
  return {
    text: `${text}${suffix}`,
    single,
    savedCount,
    photoCount,
    versionCount,
    appliedLabels,
    rows,
  };
}

const UNDO_ACTION_LABELS: Record<string, string> = {
  replaced: "还原既有版本",
  created: "移除同步副本",
  firstSave: "撤销无档首存",
};

const UNDO_REASON_LABELS: Record<string, string> = {
  "undo.locate": "档库无法定位该版本",
  "undo.head_changed": "版本在同步后有后续编辑",
  "undo.source_missing": "原片失联",
  "undo.source_changed": "原片内容已变化",
  "undo.active_draft": "活动照片有未确认草稿",
  "undo.active_version": "该版本正在编辑，不能移除",
  "undo.current_version": "该版本是当前版本，不能移除",
  "undo.other_versions": "该照片仍有其他版本，不能恢复无档",
  "undo.referenced": "被组图成员或保存点引用",
  "undo.changed": "撤回时版头或引用已变化",
  "undo.binding": "版本归属无法确认",
  "undo.archive": "档库读取失败",
  "undo.credential": "行凭据已失效",
};

export function syncUndoActionLabel(action: string | null | undefined): string {
  if (!action) return "";
  return UNDO_ACTION_LABELS[action] ?? action;
}

export function syncUndoReasonLabel(reason: string | null | undefined): string {
  if (!reason) return "";
  return UNDO_REASON_LABELS[reason] ?? reason;
}
