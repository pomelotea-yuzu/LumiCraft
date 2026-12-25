// UI03 D4/T08 · 任务区状态投影：按权威批次与行呈现，不靠错误码猜资格。
// 纯逻辑，可被 node:test 直接复跑。

/** 可读的状态文案；等待/进行绝不报成功。 */
export function statusLabel(item) {
  switch (item?.status) {
    case "pending": return "排队中";
    case "running": return "进行中";
    case "processing": return "处理中";
    case "published": return `已发布${item.fileName ? ` · ${item.fileName}` : ""}`;
    case "receiptPending": return `成片已写出，待补发布回执${item.fileName ? ` · ${item.fileName}` : ""}`;
    case "saved": return "已保存";
    case "unchanged": return "无变化";
    case "skipped": return `跳过${item.reason ? `（${item.reason}）` : ""}`;
    case "failed": return `失败${item.reason ? `（${item.reason}）` : ""}`;
    case "notRun": return "未执行";
    case "stopped": return "停止未执行";
    case "cancelled": return "停止未交付";
    default: return item?.status ?? "未知";
  }
}

/**
 * 把一批权威回执投影成展示行。nameOf 提供接纳时固定的可读名称映射；
 * 只有权威 retryable 为真且失败状态出现重试动作。
 */
export function projectBatch(batch, { kind, nameOf = () => null, generation = 0 } = {}) {
  if (!batch) return { kind, rows: [], done: true, stoppable: false };
  const rows = (batch.items ?? []).map((item) => ({
    kind,
    batchId: batch.batchId,
    photoId: item.photoId,
    name: nameOf(item.photoId, item.variantId) ?? item.fileName ?? "照片",
    status: item.status,
    label: statusLabel(item),
    reason: item.reason ?? null,
    fileName: item.fileName ?? null,
    attempt: item.attempt ?? null,
    retryable: item.status === "failed" && item.retryable === true,
    saved: item.saved ?? null,
    applied: item.applied ?? [],
    nextStep: item.nextStep ?? null,
  }));
  return {
    kind,
    batchId: batch.batchId,
    generation,
    rows,
    done: Boolean(batch.done),
    stoppable: !batch.done && !batch.stopped,
  };
}

/**
 * 迟到/空回包的世代与身份门禁：旧批、空结果、换代的回包不得覆盖当前在办批。
 */
export function acceptsResult(result, expected) {
  if (!expected) return false;
  if (!result) return false; // 空查询不清空在办批
  if (result.batchId !== expected.batchId) return false;
  if (expected.generation != null && result.generation != null
      && result.generation !== expected.generation) return false;
  return true;
}

/** V4-10/12：只有失败、停止未执行或目标变化行可进入同批重试；已保存、无变化与显式跳过不重跑。 */
export function canRetrySync(batch, projected) {
  if (!batch?.done) return false;
  return (projected?.rows ?? []).some((row) => row.status === "failed"
    || row.status === "notRun"
    || row.status === "stopped"
    || (row.status === "skipped" && row.reason === "sync.target_stale"));
}

/** 同步 outcome 汇总：五类分开，不把跳过/无变化报成已保存。 */
export function projectSync(batch, opts = {}) {
  return projectBatch(
    batch && {
      ...batch,
      items: (batch.items ?? []).map((item) => ({
        photoId: item.photoId,
        variantId: item.saved?.variantId ?? item.variantId,
        status: item.outcome?.kind === "notRun"
          ? (batch.done ? (batch.stopped ? "stopped" : "notRun") : "processing")
          : item.outcome?.kind,
        reason: item.outcome?.reason,
        saved: item.saved ?? null,
        applied: item.applied ?? [],
        nextStep: item.nextStep ?? null,
      })),
      batchId: batch.id,
    },
    { kind: "sync", ...opts },
  );
}

// V4-11 · 照片导出任务视图的纯投影：状态文案、原因说明与批次汇总。
const EXPORT_STATUS = {
  pending: "等待",
  running: "进行中",
  published: "已发布",
  skipped: "预检跳过",
  failed: "失败",
  cancelled: "已停止",
  notRun: "停止未执行",
  receiptPending: "待核对",
};

export function exportRowStatusLabel(status) {
  return EXPORT_STATUS[status] ?? status ?? "未知";
}

const TASK_REASON_LABELS = [
  ["export.target_exists", "同名文件已存在"],
  ["export.hdr.single_only", "请从修图工作区单独导出此 HDR 版本"],
  ["export.hdr.blocked", "HDR 版本输入不可用"],
  ["export.codec.unavailable", "此主机无法编码该格式"],
  ["export.hdr.unavailable", "此主机无法编码 HDR HEIC，请选择其它格式"],
  ["export.output.combination", "当前格式不支持所选输出组合"],
  ["queue.publish_receipt_pending", "成片已写出，待补发布回执"],
  ["queue.publish_needs_check", "发布结果待只读核对"],
  ["queue.directory_changed", "目标文件夹与接纳时不一致，未写出"],
  ["queue.input_offline", "原片或所需资源当前不可用（离线）"],
  ["export.directory_changed", "目标文件夹已被替换或不可用"],
  ["export.reveal.missing", "成片已不在原位置"],
  ["export.reveal.expired", "结果已过期"],
  ["export.reveal.not_published", "该行尚未发布"],
  ["export.reveal.failed", "系统无法打开该位置"],
  ["export.reveal.unsupported", "当前系统不支持打开位置"],
  ["source.unavailable", "原片或所需资源不可用"],
  ["source.changed", "原片内容已变化"],
  ["archive.unreadable", "档库记录不可读"],
  ["migration.paused", "迁移尚未确认新目标"],
  ["io.publish.target_exists", "目标位置已有同名文件"],
];

export function taskReasonLabel(reason) {
  const text = String(reason ?? "");
  if (!text) return "";
  const hit = TASK_REASON_LABELS.find(([code]) => text.endsWith(code));
  return hit ? hit[1] : text;
}

export function exportTaskStateLabel(state) {
  return {
    active: "正在导出",
    done: "导出完成",
    stopped: "已停止",
    durable: "未完成队列",
    expired: "结果已过期",
  }[state] ?? state ?? "导出结果";
}

/** 批次汇总：成功数量只按可证实的已发布行计数。 */
export function exportTaskSummary(view) {
  if (!view) return { stateLabel: "导出结果", text: "" };
  const stateLabel = exportTaskStateLabel(view.state);
  if (view.expired) {
    return { stateLabel, text: "原批次已超出现有可查范围，可打开任务列表查看未完成队列。" };
  }
  const parts = [`${stateLabel}：成功 ${view.published ?? 0} / ${view.total ?? 0}`];
  if (view.failed) parts.push(`失败 ${view.failed}`);
  if (view.skipped) parts.push(`预检跳过 ${view.skipped}`);
  if (view.pending) parts.push(`待处理 ${view.pending}`);
  if (view.queueId) parts.push(`队列 ${view.queueId}`);
  return { stateLabel, text: parts.join(" · ") };
}
