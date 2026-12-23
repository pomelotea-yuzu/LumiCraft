// V3-23 · 逐张套版草稿的桌面逐行状态（与视图无关的可测逻辑）。
// 与 Core layout_batch.rs 同口径：稳定行 ID 与照片身份分离；排除可恢复；
// 逐行取景覆盖；确认清单只含有绑定、可用且未排除的行。

/** 从待放栏条目建一份逐行草稿。行 ID 只由草稿本地序号决定，与照片身份无关。 */
export function createBatchDraft(draftId, templateId, scope, pending = []) {
  const rows = pending.map((p, i) => ({
    rowId: `${draftId}:r${i}`,
    contentId: p.contentId ?? p.content_id ?? "",
    variantId: p.variantId ?? p.variant_id ?? "",
    revision: p.revision ?? 0,
    displayName: p.displayName ?? p.display_name ?? "",
    binding: p.binding ?? null,
    usable: p.usable !== false,
    reason: p.reason ?? null,
    framing: p.framing ?? null,
  }));
  return { draftId, templateId, scope, rows, excluded: [] };
}

/** 排除一行（可恢复）；行不存在或已排除返回 false。 */
export function excludeRow(draft, rowId) {
  if (!draft.rows.some((r) => r.rowId === rowId)) return false;
  if (draft.excluded.includes(rowId)) return false;
  draft.excluded.push(rowId);
  return true;
}

/** 恢复被排除的一行。 */
export function restoreRow(draft, rowId) {
  const pos = draft.excluded.indexOf(rowId);
  if (pos < 0) return false;
  draft.excluded.splice(pos, 1);
  return true;
}

/** 逐行取景覆盖：fit / centerX / centerY / scalePercent 的部分更新。 */
export function overrideFraming(draft, rowId, patch) {
  const row = draft.rows.find((r) => r.rowId === rowId);
  if (!row) return false;
  const base = row.framing ?? {
    fit: "Fill",
    scalePercent: 100,
    centerX: 500,
    centerY: 500,
  };
  row.framing = {
    fit: patch.fit ?? base.fit,
    scalePercent: patch.scalePercent ?? base.scalePercent,
    centerX: patch.centerX ?? base.centerX,
    centerY: patch.centerY ?? base.centerY,
  };
  return true;
}

/** 标记某行来源不可用并记录原因（清空绑定防误用）。 */
export function markUnusable(draft, rowId, reason) {
  const row = draft.rows.find((r) => r.rowId === rowId);
  if (!row) return false;
  row.usable = false;
  row.reason = reason || "来源不可用";
  row.binding = null;
  return true;
}

/** 确认清单：按顺序，只含有绑定、可用且未排除的行。 */
export function confirmableRows(draft) {
  const excluded = new Set(draft.excluded);
  return draft.rows
    .filter((r) => r.usable && !excluded.has(r.rowId) && r.binding)
    .map((r) => ({
      rowId: r.rowId,
      contentId: r.contentId,
      binding: r.binding,
      framing: r.framing,
    }));
}

/** 全部行 ID（含不可用与排除），供结算保留占位与原因。 */
export function allRowIds(draft) {
  return draft.rows.map((r) => r.rowId);
}
