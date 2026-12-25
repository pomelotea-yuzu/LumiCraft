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
