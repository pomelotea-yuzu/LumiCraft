/**
 * V4-02 · 恢复后的两类队列迁移控制器（纯状态，不持有 DOM）。
 *
 * 负责切换批次后的过期结果丢弃、主动取消计划、失败后的重试，以及
 * 「只读核对 → 输入核对 → 新目标计划预览 → 确认」的完整流程。
 */

export function reasonOf(error) {
  if (typeof error === "string") return error;
  return error?.stableCode || error?.message || String(error ?? "unknown");
}

export function batchProgress(batch) {
  const rows = Array.isArray(batch?.rows) ? batch.rows : [];
  const count = (name) => rows.filter((row) => row.class === name).length;
  return {
    total: rows.length,
    done: count("sourceCompleted") + count("verifiedPublished"),
    resumable: count("resumable"),
    needsReconcile: count("needsReconcile"),
    missingDependency: count("missingDependency"),
  };
}

export const MIGRATION_CLASS_LABELS = {
  sourceCompleted: "已完成（源档）",
  verifiedPublished: "已核实发布（补结算为已完成）",
  needsReconcile: "待核对",
  resumable: "可续跑",
  missingDependency: "缺件",
};

function describeConfirm(plan, result, continued) {
  if (plan.kind === "saveas") {
    const suffix = result?.alreadyConfirmed ? "（已接纳）" : "";
    return `已确认另存一份：${result?.plannedTarget || plan.targetDir}${suffix}`;
  }
  const authorized = result?.authorized?.length ?? 0;
  const skipped = result?.skipped?.length ?? 0;
  const blocked = result?.blocked?.length ?? 0;
  let text = `已确认新目标 ${result?.targetDir || plan.targetDir}：可继续 ${authorized} 行，跳过 ${skipped} 行，阻断 ${blocked} 行`;
  if (continued?.batchId != null) text += `，已继续批次 #${continued.batchId}`;
  if (continued?.error) text += `；继续失败：${continued.error}`;
  return text;
}

export function createMigrationController(deps) {
  const snapshot = () => ({
    ...state,
    selected: selection ? { queueKind: selection.queueKind, batchId: selection.batchId } : null,
  });
  const emit = () => deps.onChange?.(snapshot());

  let state = {
    migration: null,
    loaded: false,
    loading: false,
    busy: null,
    error: null,
    notice: null,
    plan: null,
    confirmResult: null,
    lastError: null,
  };
  let selection = null;
  let epoch = 0;
  let loadEpoch = 0;

  function selectionStillValid() {
    if (!selection || !state.migration) return;
    const exists = (state.migration.batches || []).some(
      (batch) => batch.queueKind === selection.queueKind && batch.batchId === selection.batchId,
    );
    if (!exists) {
      selection = null;
      state.plan = null;
    }
  }

  async function refreshStatus() {
    const token = ++loadEpoch;
    state.loading = true;
    emit();
    try {
      const migration = await deps.status();
      if (token !== loadEpoch) return { ok: false, reason: "stale", stale: true };
      state.migration = migration ?? null;
      state.loaded = true;
      state.loading = false;
      state.error = null;
      selectionStillValid();
      emit();
      return { ok: true, migration: state.migration };
    } catch (error) {
      if (token !== loadEpoch) return { ok: false, reason: "stale", stale: true };
      state.loading = false;
      state.error = reasonOf(error);
      emit();
      return { ok: false, reason: state.error };
    }
  }

  function selectBatch(queueKind, batchId) {
    selection = { queueKind, batchId };
    epoch += 1;
    state.plan = null;
    state.busy = null;
    state.notice = null;
    state.confirmResult = null;
    state.lastError = null;
    emit();
    return epoch;
  }

  function beginOperation(queueKind, batchId, busy) {
    if (
      !selection
      || selection.queueKind !== queueKind
      || selection.batchId !== batchId
    ) {
      selection = { queueKind, batchId };
      state.plan = null;
      state.confirmResult = null;
    }
    const token = ++epoch;
    if (busy !== "confirm") state.plan = null;
    state.busy = busy;
    state.lastError = null;
    state.notice = null;
    state.confirmResult = null;
    emit();
    return token;
  }

  function stillCurrent(token, queueKind, batchId) {
    return token === epoch
      && selection?.queueKind === queueKind
      && selection?.batchId === batchId;
  }

  function failOperation(token, queueKind, batchId, action, error, extra = {}) {
    if (!stillCurrent(token, queueKind, batchId)) {
      return { ok: false, reason: "stale", stale: true };
    }
    const reason = reasonOf(error);
    state.busy = null;
    state.lastError = { action, queueKind, batchId, reason, ...extra };
    emit();
    return { ok: false, reason };
  }

  async function batchOperation(kind, queueKind, batchId, call, successNotice) {
    const token = beginOperation(queueKind, batchId, kind);
    try {
      const result = await call();
      if (!stillCurrent(token, queueKind, batchId)) {
        return { ok: false, reason: "stale", stale: true };
      }
      if (result && Array.isArray(result.batches)) {
        state.migration = result;
        state.loaded = true;
      }
      state.busy = null;
      state.notice = successNotice;
      emit();
      return { ok: true, result };
    } catch (error) {
      return failOperation(token, queueKind, batchId, kind, error);
    }
  }

  function verify(queueKind, batchId) {
    return batchOperation(
      "verify",
      queueKind,
      batchId,
      () => deps.verify(queueKind, batchId),
      "输入核对完成",
    );
  }

  function reconcile(queueKind, batchId) {
    return batchOperation(
      "reconcile",
      queueKind,
      batchId,
      () => deps.reconcile(queueKind, batchId),
      "只读核对完成",
    );
  }

  async function ensurePicked(token, queueKind, batchId) {
    const dir = await deps.pickTargetDir({ queueKind, batchId });
    if (token !== epoch) return { stale: true };
    if (!dir) {
      state.busy = null;
      state.notice = "已取消：未选择新目录";
      emit();
      return { cancelled: true };
    }
    return { dir };
  }

  async function planTarget(queueKind, batchId) {
    const token = beginOperation(queueKind, batchId, "plan");
    try {
      const picked = await ensurePicked(token, queueKind, batchId);
      if (picked.stale) return { ok: false, reason: "stale", stale: true };
      if (picked.cancelled) return { ok: false, reason: "cancelled" };
      const plan = await deps.planTarget(queueKind, batchId, picked.dir);
      if (!stillCurrent(token, queueKind, batchId)) {
        return { ok: false, reason: "stale", stale: true };
      }
      state.busy = null;
      state.lastError = null;
      state.plan = {
        kind: "target",
        queueKind,
        batchId,
        targetDir: plan.targetDir || picked.dir,
        data: plan,
      };
      emit();
      return { ok: true, plan };
    } catch (error) {
      return failOperation(token, queueKind, batchId, "planTarget", error);
    }
  }

  async function planSaveAs(queueKind, batchId, rowId) {
    const token = beginOperation(queueKind, batchId, "plan");
    try {
      const picked = await ensurePicked(token, queueKind, batchId);
      if (picked.stale) return { ok: false, reason: "stale", stale: true };
      if (picked.cancelled) return { ok: false, reason: "cancelled" };
      const plan = await deps.planSaveAs(queueKind, batchId, rowId, picked.dir);
      if (!stillCurrent(token, queueKind, batchId)) {
        return { ok: false, reason: "stale", stale: true };
      }
      state.busy = null;
      state.lastError = null;
      state.plan = {
        kind: "saveas",
        queueKind,
        batchId,
        rowId,
        targetDir: plan.targetDir || picked.dir,
        data: plan,
      };
      emit();
      return { ok: true, plan };
    } catch (error) {
      return failOperation(token, queueKind, batchId, "saveAsPlan", error, { rowId });
    }
  }

  async function confirmPlan() {
    const plan = state.plan;
    if (!plan) return { ok: false, reason: "no_plan" };
    const { queueKind, batchId } = plan;
    const token = beginOperation(queueKind, batchId, "confirm");
    try {
      let result;
      if (plan.kind === "target") {
        result = await deps.confirmTarget(
          queueKind,
          batchId,
          plan.targetDir,
          plan.data.planDigest,
        );
      } else {
        result = await deps.confirmSaveAs(
          queueKind,
          batchId,
          plan.rowId,
          plan.targetDir,
          plan.data.planDigest,
        );
      }
      if (!stillCurrent(token, queueKind, batchId)) {
        return { ok: false, reason: "stale", stale: true };
      }
      const shouldContinue = !Array.isArray(result?.authorized) || result.authorized.length > 0;
      let continued = null;
      if (shouldContinue && deps.continueBatch) {
        try {
          continued = await deps.continueBatch(queueKind, batchId, result);
        } catch (error) {
          continued = { error: reasonOf(error) };
        }
      }
      if (!stillCurrent(token, queueKind, batchId)) {
        return { ok: false, reason: "stale", stale: true };
      }
      try {
        const latest = await deps.status();
        if (stillCurrent(token, queueKind, batchId) && latest) {
          state.migration = latest;
          state.loaded = true;
        }
      } catch {
        // 状态刷新失败不清掉已确认结果；下一次手动刷新可恢复。
      }
      if (!stillCurrent(token, queueKind, batchId)) {
        return { ok: false, reason: "stale", stale: true };
      }
      state.plan = null;
      state.busy = null;
      state.lastError = null;
      state.confirmResult = result;
      state.notice = describeConfirm(plan, result, continued);
      emit();
      return { ok: true, result, continued };
    } catch (error) {
      return failOperation(token, queueKind, batchId, "confirm", error, { rowId: plan.rowId });
    }
  }

  function cancelPlan() {
    epoch += 1;
    state.plan = null;
    state.busy = null;
    state.lastError = null;
    state.confirmResult = null;
    state.notice = "已取消";
    emit();
    return { ok: true };
  }

  async function retry() {
    const last = state.lastError;
    if (!last) return { ok: false, reason: "no_error" };
    switch (last.action) {
      case "verify":
        return verify(last.queueKind, last.batchId);
      case "reconcile":
        return reconcile(last.queueKind, last.batchId);
      case "planTarget":
        return planTarget(last.queueKind, last.batchId);
      case "saveAsPlan":
        return planSaveAs(last.queueKind, last.batchId, last.rowId);
      case "confirm":
        return confirmPlan();
      default:
        return { ok: false, reason: "no_error" };
    }
  }

  return {
    state: snapshot,
    refreshStatus,
    selectBatch,
    verify,
    reconcile,
    planTarget,
    planSaveAs,
    confirmPlan,
    cancelPlan,
    retry,
  };
}
