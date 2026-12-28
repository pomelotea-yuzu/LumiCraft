// V4-02 · 任务面板里的恢复队列迁移视图：进度、原因、重连、只读核对与目标预览确认。
import {
  batchProgress,
  createMigrationController,
  MIGRATION_CLASS_LABELS,
} from "./migration_controller.js";

const BUSY_TEXT = {
  verify: "正在核对冻结输入与依赖…",
  reconcile: "正在只读核对旧发布证据…",
  plan: "正在生成新目标计划…",
  confirm: "正在确认新目标并继续…",
};

const ACTION_TEXT = { write: "写出", skip: "跳过", blocked: "阻断" };

function makeButton(document, label, onClick) {
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = label;
  on(button, "click", onClick);
  return button;
}

export function bindMigrationPanel({
  document,
  invoke,
  openTopLayer,
  closeTopLayer,
  status,
  openReconnect,
}) {
  const domAbort = new AbortController();
  const domSignal = domAbort.signal;
  const on = (target, event, fn, opts) => target?.addEventListener?.(event, fn, opts === undefined ? { signal: domSignal } : typeof opts === "boolean" ? { capture: opts, signal: domSignal } : { ...opts, signal: domSignal });
  const els = {
    section: document.getElementById("task-migration"),
    list: document.getElementById("task-migration-list"),
    note: document.getElementById("task-migration-note"),
    refresh: document.getElementById("task-migration-refresh"),
    dialog: document.getElementById("migration-target-dialog"),
    meta: document.getElementById("migration-target-meta"),
    rows: document.getElementById("migration-target-rows"),
    noteDialog: document.getElementById("migration-target-note"),
    cancel: document.getElementById("migration-target-cancel"),
    apply: document.getElementById("migration-target-apply"),
  };
  if (!els.section || !els.list) {
    return { refresh: async () => ({ ok: false, reason: "unsupported" }), controller: null, dispose() { domAbort.abort(); } };
  }

  let dialogOpen = false;
  let renderedPlanKey = "";

  function hideDialog() {
    if (!dialogOpen || !els.dialog) return;
    els.dialog.hidden = true;
    closeTopLayer?.(els.dialog);
    dialogOpen = false;
    renderedPlanKey = "";
  }

  function showDialog() {
    if (!els.dialog) return;
    els.dialog.hidden = false;
    if (!dialogOpen) {
      openTopLayer?.(els.dialog, els.apply, () => els.cancel?.click());
      dialogOpen = true;
    }
  }

  const controller = createMigrationController({
    status: () => invoke("prod_bundle_migration_status"),
    verify: (queueKind, batchId) =>
      invoke("prod_bundle_migration_verify_inputs", { queueKind, batchId }),
    reconcile: (queueKind, batchId) =>
      invoke("prod_bundle_migration_reconcile", { queueKind, batchId }),
    planTarget: (queueKind, batchId, targetDir) =>
      invoke("prod_bundle_migration_plan_target", { queueKind, batchId, targetDir }),
    confirmTarget: (queueKind, batchId, targetDir, planDigest) =>
      invoke("prod_bundle_migration_confirm_target", {
        queueKind,
        batchId,
        targetDir,
        planDigest,
      }),
    planSaveAs: (queueKind, batchId, rowId, targetDir) =>
      invoke("prod_bundle_migration_save_as_plan", {
        queueKind,
        batchId,
        rowId,
        targetDir,
      }),
    confirmSaveAs: (queueKind, batchId, rowId, targetDir, planDigest) =>
      invoke("prod_bundle_migration_save_as_confirm", {
        queueKind,
        batchId,
        rowId,
        targetDir,
        planDigest,
      }),
    pickTargetDir: async () => {
      const hint = await invoke("prod_boot_hint").catch(() => ({}));
      if (hint?.v402MigrationDir) return hint.v402MigrationDir;
      const chosen = await invoke("plugin:dialog|open", {
        options: { title: "选择迁移输出的新目标目录", directory: true, multiple: false },
      }).catch(() => null);
      if (!chosen) return null;
      return Array.isArray(chosen) ? chosen[0] : chosen;
    },
    continueBatch: async (queueKind, batchId) => {
      if (queueKind === "layout") {
        return await invoke("prod_layout_export_continue", { batchId });
      }
      const id = await invoke("prod_export_continue", { batchId });
      return { batchId: id };
    },
    onChange: (state) => render(state),
  });

  function renderRows(state) {
    els.rows?.replaceChildren();
    if (!els.rows) return;
    const plan = state.plan;
    if (!plan) return;
    if (plan.kind === "target") {
      for (const row of plan.data.rows || []) {
        const line = document.createElement("div");
        line.className = "task-row";
        line.setAttribute?.("role", "listitem");
        const action = ACTION_TEXT[row.action] || row.action;
        const parts = [
          `${row.ordinal}. ${row.fileName || row.rowId} → ${row.plannedTarget || "（无）"}`,
          action,
        ];
        if (row.reason) parts.push(row.reason);
        if (row.oldDestination) parts.push(`旧：${row.oldDestination}`);
        line.textContent = parts.join(" · ");
        els.rows.append(line);
      }
      return;
    }
    const row = plan.data;
    const line = document.createElement("div");
    line.className = "task-row";
    line.setAttribute?.("role", "listitem");
    const parts = [`${row.rowId} 另存 → ${row.plannedTarget}`];
    if (row.fileName) parts.push(`文件名 ${row.fileName}`);
    if (row.oldDestination) parts.push(`旧：${row.oldDestination}`);
    if (row.oldAttemptKey) parts.push(`旧尝试：${row.oldAttemptKey}`);
    line.textContent = parts.join(" · ");
    els.rows.append(line);
  }

  function renderPlanDialog(state) {
    const plan = state.plan;
    if (!plan) {
      hideDialog();
      return;
    }
    showDialog();
    const key = `${plan.kind}:${plan.queueKind}:${plan.batchId}:${plan.rowId || ""}:${plan.data?.planDigest || ""}`;
    if (key !== renderedPlanKey) {
      renderedPlanKey = key;
      if (els.meta) {
        if (plan.kind === "target") {
          const kindLabel = plan.queueKind === "photo" ? "照片队列" : "排版出片";
          els.meta.textContent = `${kindLabel} ${plan.batchId} · 新目标 ${plan.targetDir} · 计划 ${String(plan.data?.planDigest || "").slice(0, 12)}…`;
        } else {
          els.meta.textContent = `${plan.queueKind === "photo" ? "照片队列" : "排版出片"} ${plan.batchId} · 另存一份 ${plan.rowId} → ${plan.targetDir}`;
        }
      }
      renderRows(state);
    }
    if (els.apply) {
      els.apply.textContent = state.lastError?.action === "confirm" ? "重试确认" : "确认并继续";
      els.apply.disabled = Boolean(state.busy);
    }
    if (els.cancel) els.cancel.disabled = state.busy === "confirm";
    if (els.noteDialog) {
      if (state.lastError) {
        els.noteDialog.textContent = `操作失败：${state.lastError.reason}（可重试）`;
      } else if (state.busy === "confirm") {
        els.noteDialog.textContent = "正在确认并继续…";
      } else {
        els.noteDialog.textContent = "请核对逐行计划与实际路径，再确认写入与继续。";
      }
    }
  }

  function renderBatch(batch, state) {
    const box = document.createElement("div");
    box.className = "task-migration-batch";
    box.setAttribute?.("role", "listitem");
    const progress = batchProgress(batch);
    const kindLabel = batch.queueKind === "photo" ? "照片队列" : "排版出片";
    const head = document.createElement("div");
    head.className = "task-migration-head";
    head.textContent = `${kindLabel} ${batch.batchId} · ${batch.paused ? "待确认新目标" : "已确认"}${batch.targetDir ? ` → ${batch.targetDir}` : ""}`;
    box.append(head);

    const bar = document.createElement("progress");
    bar.max = Math.max(1, progress.total);
    bar.value = progress.done;
    bar.setAttribute?.("aria-label", `${batch.batchId} 迁移进度`);
    box.append(bar);
    const stat = document.createElement("div");
    stat.className = "dlg-note";
    stat.textContent = `已完成 ${progress.done} / ${progress.total} · 可续 ${progress.resumable} · 待核对 ${progress.needsReconcile} · 缺件 ${progress.missingDependency}`;
    box.append(stat);

    for (const row of batch.rows || []) {
      const line = document.createElement("div");
      line.className = "task-row";
      line.dataset.class = row.class;
      line.setAttribute?.("role", "listitem");
      const label = document.createElement("span");
      label.className = "task-name";
      const labelText = MIGRATION_CLASS_LABELS[row.class] || row.class;
      const detail = [
        `${row.ordinal}. ${row.fileName || row.rowId}（${row.rowId}）`,
        labelText,
        row.reason,
        row.sourceHint ? `来源：${row.sourceHint}` : null,
        row.oldDestination ? `旧目标：${row.oldDestination}` : null,
      ].filter(Boolean);
      label.textContent = detail.join(" · ");
      line.append(label);
      if (row.class === "missingDependency") {
        line.append(makeButton(document, "重连…", () => {
          controller.selectBatch(batch.queueKind, batch.batchId);
          openReconnect?.();
          status("已打开重连入口；重连后请点「核对输入」重新检查受影响行");
        }));
      }
      if (row.class === "needsReconcile") {
        const button = makeButton(document, "另存一份…", () => {
          void controller.planSaveAs(batch.queueKind, batch.batchId, row.rowId);
        });
        button.disabled = Boolean(state.busy);
        line.append(button);
      }
      box.append(line);
    }

    const ops = document.createElement("div");
    ops.className = "dlg-actions";
    const verify = makeButton(document, "核对输入", () => {
      void controller.verify(batch.queueKind, batch.batchId);
    });
    const reconcile = makeButton(document, "只读核对", () => {
      void controller.reconcile(batch.queueKind, batch.batchId);
    });
    const plan = makeButton(document, "选择新目标…", () => {
      void controller.planTarget(batch.queueKind, batch.batchId);
    });
    for (const button of [verify, reconcile, plan]) button.disabled = Boolean(state.busy);
    ops.append(verify, reconcile, plan);
    box.append(ops);
    return box;
  }

  function render(state) {
    const batches = state.migration?.batches || [];
    const show = batches.length > 0 || state.loading || Boolean(state.error);
    els.section.hidden = !show;
    if (!show) {
      hideDialog();
      return;
    }
    els.list.replaceChildren();
    for (const batch of batches) els.list.append(renderBatch(batch, state));
    if (els.note) {
      els.note.replaceChildren();
      if (state.busy) {
        els.note.textContent = BUSY_TEXT[state.busy] || "正在处理…";
      } else if (state.error) {
        els.note.textContent = `读取迁移队列失败：${state.error}`;
      } else if (state.lastError) {
        els.note.textContent = `操作失败：${state.lastError.reason}`;
        const retry = makeButton(document, "重试", () => {
          void controller.retry();
        });
        els.note.append(" ", retry);
      } else if (state.notice) {
        els.note.textContent = state.notice;
      } else if (state.loading) {
        els.note.textContent = "正在读取迁移队列…";
      } else {
        els.note.textContent = "";
      }
    }
    renderPlanDialog(state);
  }

  on(els.refresh, "click", () => {
    void controller.refreshStatus();
  });
  on(els.cancel, "click", () => {
    controller.cancelPlan();
  });
  on(els.apply, "click", () => {
    void controller.confirmPlan();
  });

  return {
    refresh: () => controller.refreshStatus(),
    controller,
    dispose() {
      domAbort.abort();
      hideDialog();
    },
  };
}
