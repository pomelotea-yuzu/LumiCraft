// 源码模块边界整理 · 桌面批：任务区投影、换目录重试与有界刷新。
// 只持有当前批、代次与轮询；照片、编辑与保存状态仍由页面拥有。
import {
  acceptsResult,
  canRetrySync,
  projectBatch,
  projectSync,
  exportRowStatusLabel,
  taskReasonLabel,
  exportTaskSummary,
} from "./task_panel.js";
import { syncRowResultText, syncUndoActionLabel, syncUndoReasonLabel } from "../sync/sync_results.js";

export function createTaskController({
  document: doc, invoke, status, fail, onSyncUndo, onPanelOpen,
  readCurrentExportBatch = null, onNewExportRow = null, runReconcile = null,
}) {
  const domAbort = new AbortController();
  const domSignal = domAbort.signal;
  const on = (target, event, fn, opts) => target?.addEventListener?.(event, fn, opts === undefined ? { signal: domSignal } : typeof opts === "boolean" ? { capture: opts, signal: domSignal } : { ...opts, signal: domSignal });
  const panel = doc.getElementById("task-panel");
  const rowsEl = doc.getElementById("task-rows");
  const stopBtn = doc.getElementById("task-stop");
  const retrySyncBtn = doc.getElementById("task-retry-sync");
  const undoBtn = doc.getElementById("task-undo");
  const recentUndoBtn = doc.getElementById("task-recent-sync-undo");
  const unfinishedEl = doc.getElementById("task-unfinished");
  const undoPreviewEl = doc.getElementById("task-undo-preview");
  const openBtn = doc.getElementById("task-open");
  const closeBtn = doc.getElementById("task-close");
  const auxEl = doc.getElementById("task-aux");
  const batchEl = doc.getElementById("task-batch");
  const batchTitle = doc.getElementById("task-batch-title");
  const batchStatus = doc.getElementById("task-batch-status");
  const batchProgress = doc.getElementById("task-batch-progress");
  const emptyEl = doc.getElementById("task-empty");
  const progressButton = doc.getElementById("export-task");
  const reconcileEl = doc.getElementById("export-reconcile");
  const exportViewEl = doc.getElementById("task-export-view");
  const exportTitle = doc.getElementById("task-export-title");
  const exportSummaryEl = doc.getElementById("task-export-summary");
  const exportPaused = doc.getElementById("task-export-paused");
  const exportRowsEl = doc.getElementById("task-export-rows");
  const exportStopBtn = doc.getElementById("task-export-stop");
  const exportContinueBtn = doc.getElementById("task-export-continue");
  const exportReconcileBtn = doc.getElementById("task-export-reconcile");
  const exportBackBtn = doc.getElementById("task-export-back");
  const recentExportBtn = doc.getElementById("task-recent-export");
  const auxRows = new Map();
  const names = new Map();
  const versionNames = new Map();
  const syncItemLabels = new Map();
  let current = null;
  let generation = 0;
  let retryIntent = 0;
  let timer = null;
  let openSyncRetry;
  let undoPreview = null;
  let viewed = null;
  let viewTimer = null;
  let viewToken = 0;

  const reportError = (error) => fail(error?.message || String(error));

  function rememberName(photoId, fileName) {
    if (fileName) names.set(photoId, fileName);
  }

  function rememberVersionName(variantId, label) {
    if (variantId && label) versionNames.set(variantId, label);
  }

  function renderEmpty() {
    emptyEl.hidden = Boolean(current || auxRows.size || !unfinishedEl.hidden || !reconcileEl.hidden || viewed);
  }

  function noticeBatchFailure(batchId) {
    if (current?.kind !== "export" || current.batchId !== batchId) return;
    stopBtn.hidden = true;
    batchProgress.hidden = true;
    batchEl.dataset.phase = "attention";
    batchStatus.textContent = "导出中断，请查看未完成队列。";
    void loadUnfinished().catch(reportError);
  }

  /** UI03 D4：把一批权威回执投影到固定任务区；后台刷新不移动焦点。 */
  function show(spec) {
    // V4-11/11：正在查看某一批结果时，其他批次或同步进度不替换当前视图。
    if (viewed) {
      const sameExport = spec.kind === "export" && viewed.batchId != null && spec.batch != null
        && (spec.batch.batchId ?? spec.batch.id) === viewed.batchId;
      if (!sameExport) return;
      void refreshExportResult().catch(reportError);
      return;
    }
    const { kind, batch, generation: seen } = spec;
    if (kind === "sync") {
      for (const item of batch?.items ?? []) {
        const saved = item.saved;
        if (saved?.variantId && saved.variantName) {
          versionNames.set(saved.variantId, saved.variantName);
        }
      }
    }
    const projected = kind === "sync"
      ? projectSync(batch, { nameOf: (id, version) =>
        [names.get(id), versionNames.get(version)].filter(Boolean).join(" · ") || null, generation: seen })
      : projectBatch(batch, { kind, nameOf: (id) => names.get(id), generation: seen });
    const nextUndoId = kind === "sync" ? batch?.undoBatchId : null;
    if (undoPreview && undoPreview.batchId !== nextUndoId) {
      undoPreview = null;
      renderUndoPreview();
    }
    current = {
      kind,
      batchId: projected.batchId ?? batch?.id ?? batch?.batchId,
      generation: seen,
      projected,
      undoBatchId: kind === "sync" ? batch?.undoBatchId : null,
    };
    batchEl.hidden = false;
    batchTitle.textContent = kind === "sync" ? "同步调整" : "导出照片";
    const waiting = projected.rows.filter((row) => row.status === "running" || row.status === "pending").length;
    const processed = projected.rows.length - waiting;
    const failed = projected.rows.filter((row) => row.status === "failed").length;
    const stopped = projected.rows.filter((row) => row.status === "cancelled" || row.status === "notRun").length;
    const complete = projected.rows.filter((row) => row.status === "published" || row.status === "saved").length;
    const unit = kind === "sync" ? "已保存" : "已导出";
    const counter = kind === "sync" ? "项" : "张";
    batchStatus.textContent = projected.done
      ? `${unit} ${complete} ${counter}${failed ? ` · ${failed} ${counter}失败` : ""}${stopped ? ` · ${stopped} ${counter}未执行` : ""}`
      : `已处理 ${processed} / ${projected.rows.length}`;
    batchEl.dataset.phase = projected.done
      ? (failed || stopped ? "attention" : "done")
      : "running";
    batchProgress.hidden = projected.done;
    batchProgress.max = Math.max(1, projected.rows.length);
    batchProgress.value = processed;
    if (projected.done && !panel.hidden) void loadUnfinished().catch(reportError);
    renderEmpty();
    rowsEl.replaceChildren();
    for (const row of projected.rows) {
      const line = doc.createElement("div");
      line.className = "task-row";
      line.dataset.status = row.status;
      line.setAttribute?.("role", "listitem");
      const name = doc.createElement("span");
      name.className = "task-name";
      name.textContent = row.name;
      name.title = row.name;
      const badge = doc.createElement("span");
      badge.className = "task-status";
      badge.textContent = row.status === "published" ? "已导出"
        : row.status === "failed" ? "失败" : row.label;
      if (row.reason) badge.title = row.reason;
      line.append(name, badge);
      if (kind === "sync") {
        const detail = doc.createElement("span");
        detail.className = "task-detail";
        detail.textContent = syncRowResultText({
          status: row.status,
          reason: row.reason,
          saved: row.saved,
          applied: row.applied,
          nextStep: row.nextStep,
        }, { labelOf: (key) => syncItemLabels.get(key) ?? key });
        line.append(detail);
      }
      if (row.retryable) {
        const retry = doc.createElement("button");
        retry.textContent = "换目录重试";
        on(retry, "click", () => retryRow(row).catch((e) => fail(e?.message || String(e))));
        line.append(retry);
      }
      rowsEl.append(line);
    }
    stopBtn.hidden = !projected.stoppable;
    // V3-10：同步批次完成后提供「撤销本批」；导出批次的续跑由「未完成队列」承载。
    undoBtn.hidden = !(kind === "sync" && batch?.done === true && complete && current.undoBatchId);
    if (recentUndoBtn && !undoBtn.hidden) recentUndoBtn.hidden = true;
    // FIX09 T07：同步批次有失败/未执行行时提供「重试未完成」。
    retrySyncBtn.hidden = !(kind === "sync" && canRetrySync(batch, projected));
  }

  /** 单个失败行换目录重试：固定原批/原图/原失败尝试，只提交所选行。 */
  async function retryRow(row) {
    if (!current || row.kind !== "export") return;
    const intent = ++retryIntent;
    const chosen = await invoke("plugin:dialog|open", {
      options: { title: `为 ${row.name} 选择替代文件夹`, directory: true, multiple: false },
    });
    if (intent !== retryIntent || !chosen) return;
    // 复查该行仍有效后才派单。
    if (!current?.projected?.rows.some((r) => r.batchId === row.batchId
      && r.photoId === row.photoId && r.retryable)) return;
    const nextGeneration = ++generation;
    await invoke("prod_export_retry", {
      batchId: row.batchId,
      photoId: row.photoId,
      targetDir: chosen,
      expectedAttempt: row.attempt,
    });
    refreshAfterRetry(row.batchId, nextGeneration);
  }

  function refreshAfterRetry(batchId, seen) {
    clearTimeout(timer);
    const tick = async () => {
      const batch = await invoke("prod_export_status", { batchId });
      // 晚回包先看当前仍在办的是不是原批，再看世代与身份；换批后不能回填。
      if (current?.batchId !== batchId) return;
      if (!acceptsResult(batch, { batchId, generation: seen })) return;
      show({ kind: "export", batch, generation: seen });
      if (!batch.done) timer = setTimeout(tick, 300);
      else void loadUnfinished().catch(reportError);
    };
    timer = setTimeout(tick, 200);
  }

  /** V3-10：重开后列出未完成导出队列，逐批显示可续跑状态（只读）。 */
  async function loadUnfinished() {
    if (!unfinishedEl) return;
    const result = await invoke("prod_export_unfinished");
    const queues = result?.queues ?? [];
    unfinishedEl.replaceChildren();
    unfinishedEl.hidden = queues.length === 0;
    renderEmpty();
    for (const queue of queues) {
      const line = doc.createElement("div");
      line.className = "task-row";
      const name = doc.createElement("span");
      name.className = "task-name";
      const done = queue.items.filter((item) => item.state === "published").length;
      name.textContent = `${queue.batchId}：未完成 ${queue.items.length - done} 项`;
      name.title = queue.items.filter((item) => item.reason).map((item) =>
        `${item.fileName} · ${item.reason}`).join("\n");
      if (name.title) {
        const detail = doc.createElement("span");
        detail.className = "task-name";
        detail.textContent = name.title.replaceAll("\n", "；");
        line.append(name, detail);
      } else {
        line.append(name);
      }
      const viewResult = doc.createElement("button");
      viewResult.textContent = "查看结果";
      on(viewResult, "click", () => openExportResult({ queueId: queue.batchId }));
      line.append(viewResult);
      const resume = doc.createElement("button");
      resume.textContent = "继续导出";
      on(resume, "click", () => {
        invoke("prod_export_continue", { batchId: queue.batchId })
          .then((result) => {
            status(`已继续导出批次 #${result?.batchId ?? ""}`);
            openExportResult({ queueId: queue.batchId });
            return loadUnfinished();
          })
          .catch((error) => {
            void loadUnfinished().catch(() => {});
            reportError(error);
          });
      });
      line.append(resume);
      unfinishedEl.append(line);
    }
  }

  let recentUndoId = null;
  async function refreshRecentSyncUndo() {
    recentUndoId = await invoke("prod_sync_pending_undo");
    if (recentUndoBtn) recentUndoBtn.hidden = !recentUndoId || !undoBtn.hidden;
  }

  function undoCredentialKey(credential) {
    return [credential.photoId, credential.rowId ?? "", credential.variantId, credential.revision, credential.action].join("|");
  }

  function renderUndoPreview() {
    if (!undoPreviewEl) return;
    undoPreviewEl.replaceChildren();
    if (!undoPreview) {
      undoPreviewEl.hidden = true;
      return;
    }
    undoPreviewEl.hidden = false;
    const recoverable = undoPreview.rows.filter((row) => row.recoverable).length;
    const head = doc.createElement("p");
    head.className = "dlg-note";
    head.textContent = `撤回批次 ${undoPreview.batchId}：可恢复 ${recoverable} / ${undoPreview.rows.length} 行。只执行勾选的已展示行。`;
    const list = doc.createElement("div");
    list.className = "task-undo-rows";
    list.setAttribute?.("role", "list");
    for (const row of undoPreview.rows) {
      const line = doc.createElement("label");
      line.className = "task-undo-row";
      line.dataset.recoverable = String(Boolean(row.recoverable));
      const box = doc.createElement("input");
      box.type = "checkbox";
      box.disabled = !row.recoverable;
      const key = undoCredentialKey(row.credential);
      box.checked = undoPreview.checked.has(key);
      on(box, "change", () => {
        if (!undoPreview) return;
        if (box.checked) undoPreview.checked.add(key);
        else undoPreview.checked.delete(key);
        renderUndoPreview();
      });
      const text = doc.createElement("span");
      const name = names.get(row.photoId) ?? row.photoId;
      const version = `${row.variantName || "默认方案"} · 第 ${row.revision} 版`;
      text.textContent = `${name} · ${version} · ${syncUndoActionLabel(row.action)} · ${row.recoverable
        ? "可恢复"
        : `保留：${syncUndoReasonLabel(row.reason)}`}`;
      line.append(box, text);
      list.append(line);
    }
    const actions = doc.createElement("div");
    actions.className = "task-undo-actions";
    const confirm = doc.createElement("button");
    confirm.type = "button";
    confirm.textContent = `确认撤回 ${undoPreview.checked.size} 行`;
    confirm.disabled = undoPreview.checked.size === 0;
    on(confirm, "click", () => { void confirmUndo(confirm); });
    const cancel = doc.createElement("button");
    cancel.type = "button";
    cancel.textContent = "取消";
    on(cancel, "click", () => {
      undoPreview = null;
      renderUndoPreview();
    });
    actions.append(confirm, cancel);
    undoPreviewEl.append(head, list, actions);
  }

  async function beginUndo(batchId, button) {
    if (!batchId || button.disabled) return;
    button.disabled = true;
    try {
      const preview = await invoke("prod_sync_undo_preview", { batchId });
      const rows = preview?.rows ?? [];
      undoPreview = {
        batchId,
        token: preview.token,
        rows,
        checked: new Set(rows.filter((row) => row.recoverable).map((row) => undoCredentialKey(row.credential))),
      };
      renderUndoPreview();
      if (!undoPreview.checked.size) status(`撤回批次 ${batchId}：没有可恢复行`);
    } catch (error) {
      undoPreview = null;
      renderUndoPreview();
      reportError(error);
    } finally {
      button.disabled = false;
    }
  }

  async function confirmUndo(button) {
    if (!undoPreview || button.disabled) return;
    const selected = undoPreview;
    const credentials = selected.rows
      .filter((row) => selected.checked.has(undoCredentialKey(row.credential)))
      .map((row) => row.credential);
    if (!credentials.length) return;
    button.disabled = true;
    try {
      const result = await invoke("prod_sync_undo_execute", {
        batchId: selected.batchId,
        token: selected.token,
        credentials,
      });
      if (result.reloadedActive) await onSyncUndo?.(result);
      const rows = result.rows ?? [];
      const restored = rows.filter((row) => row.restored);
      const blocked = rows.filter((row) => !row.restored);
      status(`已撤回同步批次（${restored.length} 项）${blocked.length ? `，${blocked.length} 项保留` : ""}`);
      if (result.refreshError) fail(`撤回已写入，但活动照片刷新失败：${result.refreshError}`);
      if (blocked.length) {
        const namesOfBlocked = blocked.map((row) =>
          `${names.get(row.credential.photoId) ?? row.credential.photoId}：${syncUndoReasonLabel(row.reason)}`);
        fail(`保留受阻的照片：${namesOfBlocked.join("、")}`);
      }
      undoPreview = null;
      renderUndoPreview();
      if (result.remaining === 0 && current?.undoBatchId === selected.batchId) undoBtn.hidden = true;
      if (current?.undoBatchId === selected.batchId) retrySyncBtn.hidden = true;
      if (recentUndoBtn) await refreshRecentSyncUndo();
    } catch (error) {
      undoPreview = null;
      renderUndoPreview();
      reportError(error);
      if (recentUndoBtn) await refreshRecentSyncUndo().catch(() => {});
    } finally {
      button.disabled = false;
    }
  }
  on(undoBtn, "click", () => { void beginUndo(current?.undoBatchId, undoBtn); });
  on(recentUndoBtn, "click", () => { void beginUndo(recentUndoId, recentUndoBtn); });

  on(retrySyncBtn, "click", () => {
    if (current?.kind === "sync") openSyncRetry?.(current.batchId);
  });

  function setOpen(open) {
    panel.hidden = !open;
    openBtn.setAttribute?.("aria-expanded", String(open));
    if (!open) {
      clearTimeout(viewTimer);
      const ret = viewed?.returnTo;
      viewed = null;
      if (exportViewEl) exportViewEl.hidden = true;
      if (batchEl) batchEl.hidden = false;
      renderEmpty();
      if (typeof ret === "function") {
        ret();
        return;
      }
      openBtn.focus();
      return;
    }
    closeBtn.focus();
    void loadUnfinished().catch(reportError);
    if (recentUndoBtn) void refreshRecentSyncUndo().catch(reportError);
    if (recentExportBtn) {
      recentExportBtn.hidden = Boolean(viewed) || readCurrentExportBatch?.()?.batchId == null;
    }
    if (viewed) {
      if (exportViewEl) exportViewEl.hidden = false;
      if (batchEl) batchEl.hidden = true;
      void refreshExportResult().catch(reportError);
    } else if (exportViewEl) {
      exportViewEl.hidden = true;
    }
    onPanelOpen?.();
  }
  on(openBtn, "click", () => setOpen(panel.hidden));
  on(progressButton, "click", () => {
    const batch = readCurrentExportBatch?.();
    if (batch?.batchId != null) openExportResult({ batchId: batch.batchId });
    else setOpen(true);
  });
  on(recentExportBtn, "click", () => {
    const batch = readCurrentExportBatch?.();
    if (batch?.batchId != null) openExportResult({ batchId: batch.batchId });
  });
  on(closeBtn, "click", () => setOpen(false));
  on(panel, "keydown", (event) => {
    if (event.key === "Escape" && !event.isComposing) {
      event.stopPropagation();
      setOpen(false);
    }
  });
  on(stopBtn, "click", () => {
    if (!current) return;
    const batch = current;
    const stop = batch.kind === "sync" ? invoke("prod_sync_stop", { id: batch.batchId })
      : invoke("prod_export_stop", { batchId: batch.batchId });
    stop
      .then(() => status(`已请求停止批次 #${current.batchId}`))
      .catch(reportError);
  });

  /** V4-11/11-14：统一照片导出任务视图（按批次或队列身份），可固定查看不被其他批次替换。 */
  function openExportResult(spec = {}) {
    clearTimeout(viewTimer);
    viewToken += 1;
    viewed = {
      batchId: spec.batchId ?? null,
      queueId: spec.queueId ?? null,
      returnTo: spec.returnTo ?? null,
      view: null,
    };
    panel.hidden = false;
    openBtn.setAttribute?.("aria-expanded", "true");
    if (batchEl) batchEl.hidden = true;
    if (exportViewEl) exportViewEl.hidden = false;
    if (recentExportBtn) recentExportBtn.hidden = true;
    closeBtn.focus();
    void refreshExportResult().catch(reportError);
  }

  async function refreshExportResult() {
    const target = viewed;
    if (!target) return;
    const token = ++viewToken;
    const args = {};
    if (target.batchId != null) args.batchId = target.batchId;
    if (target.queueId != null) args.queueId = target.queueId;
    const view = await invoke("prod_export_task", args);
    if (viewed !== target || token !== viewToken) return;
    target.view = view;
    renderExportResult(view);
    clearTimeout(viewTimer);
    if (view?.state === "active" && !view.done) {
      viewTimer = setTimeout(() => {
        if (viewed === target) void refreshExportResult().catch(reportError);
      }, 400);
    }
  }

  function findRowError(rowKey) {
    const stack = [exportRowsEl];
    while (stack.length) {
      const node = stack.pop();
      if (!node) continue;
      if (node.className === "task-row-error" && node.dataset?.rowKey === rowKey) return node;
      for (const child of node.children ?? []) stack.push(child);
    }
    return null;
  }

  function setRowError(rowKey, text) {
    const node = findRowError(rowKey);
    if (node) {
      node.hidden = !text;
      node.textContent = text || "";
    }
    if (text) status(text);
  }

  function renderExportResult(view) {
    if (!exportViewEl) return;
    if (!view) {
      exportViewEl.hidden = true;
      return;
    }
    exportViewEl.hidden = false;
    if (batchEl) batchEl.hidden = true;
    if (unfinishedEl) unfinishedEl.hidden = true;
    emptyEl.hidden = true;
    const summary = exportTaskSummary(view);
    if (exportTitle) exportTitle.textContent = view.expired ? "导出结果已过期" : `导出结果 · ${summary.stateLabel}`;
    if (exportSummaryEl) exportSummaryEl.textContent = summary.text;
    if (exportPaused) {
      exportPaused.hidden = !view.pausedReason;
      exportPaused.textContent = view.pausedReason
        ? `已暂停：${view.pausedReason}。目标授权前不会写出，可只读核对发布结果。`
        : "";
    }
    const focused = doc.activeElement;
    const focusAction = focused?.dataset?.action ?? null;
    const focusRow = focused?.dataset?.rowKey ?? null;
    const rows = view.rows ?? [];
    if (exportStopBtn) {
      exportStopBtn.hidden = !(view.state === "active"
        && rows.some((row) => row.status === "pending" || row.status === "running"));
    }
    if (exportContinueBtn) exportContinueBtn.hidden = !view.canContinue || Boolean(view.pausedReason);
    if (exportReconcileBtn) {
      exportReconcileBtn.hidden = !(view.pausedReason || rows.some((row) => row.status === "receiptPending"));
    }
    if (exportBackBtn) exportBackBtn.hidden = !view.expired;
    if (!exportRowsEl) return;
    exportRowsEl.replaceChildren();
    for (const row of rows) {
      const line = doc.createElement("div");
      line.className = "task-row";
      line.dataset.status = row.status;
      line.dataset.rowKey = row.rowKey;
      line.setAttribute?.("role", "listitem");
      const main = doc.createElement("div");
      main.className = "task-row-main";
      const name = doc.createElement("span");
      name.className = "task-name";
      name.textContent = row.name || row.fileName || row.photoId;
      name.title = name.textContent;
      const badge = doc.createElement("span");
      badge.className = "task-status";
      badge.textContent = exportRowStatusLabel(row.status);
      main.append(name, badge);
      const detail = doc.createElement("span");
      detail.className = "task-detail";
      const parts = [];
      if (row.fileName) parts.push(`计划 ${row.fileName}`);
      if (row.reason) parts.push(taskReasonLabel(row.reason));
      if (row.note) parts.push(row.note);
      detail.textContent = parts.join(" · ");
      main.append(detail);
      line.append(main);
      const actions = doc.createElement("div");
      actions.className = "task-row-actions";
      const addAction = (action, label, handler) => {
        const button = doc.createElement("button");
        button.type = "button";
        button.textContent = label;
        button.dataset.action = action;
        button.dataset.rowKey = row.rowKey;
        on(button, "click", () => { void handler(); });
        actions.append(button);
      };
      if (row.status === "published") {
        addAction("open-dir", "打开目录", () => revealRow(row, false));
        addAction("reveal", "定位文件", () => revealRow(row, true));
      } else if (row.status === "failed") {
        if (row.retryable && viewed?.batchId != null) {
          const conflict = /target_exists/.test(row.reason ?? "");
          if (!conflict) addAction("retry", "重试", () => retryExportRow(row, null));
          addAction("retry-dir", "换目录…", () => retryExportRow(row, "pick"));
        } else {
          addAction("new-export", "另发新导出", async () => { onNewExportRow?.(row.photoId); });
        }
      } else if (row.status === "skipped") {
        addAction("new-export", "另发新导出", async () => { onNewExportRow?.(row.photoId); });
      } else if (row.status === "receiptPending") {
        addAction("reconcile", "核对", () => reconcileExport());
      }
      if ((actions.children ?? []).length) line.append(actions);
      const error = doc.createElement("span");
      error.className = "task-row-error";
      error.dataset.rowKey = row.rowKey;
      error.hidden = true;
      line.append(error);
      exportRowsEl.append(line);
    }
    if (focusAction && focusRow) {
      const stack = [exportRowsEl];
      let target = null;
      while (stack.length) {
        const node = stack.pop();
        if (!node) continue;
        if (node.dataset?.action === focusAction && node.dataset?.rowKey === focusRow) {
          target = node;
          break;
        }
        for (const child of node.children ?? []) stack.push(child);
      }
      target?.focus?.({ preventScroll: true });
    }
  }

  async function revealRow(row, locate) {
    const target = viewed;
    if (!target) return;
    try {
      const args = { rowKey: row.rowKey, locate };
      if (target.batchId != null) args.batchId = target.batchId;
      if (target.queueId != null) args.queueId = target.queueId;
      await invoke("prod_export_reveal_row", args);
    } catch (error) {
      setRowError(row.rowKey, `无法打开：${taskReasonLabel(error?.message ?? String(error))}`);
    }
  }

  async function retryExportRow(row, mode) {
    const target = viewed;
    if (!target || target.batchId == null) return;
    let dir = null;
    if (mode === "pick") {
      dir = await invoke("plugin:dialog|open", {
        options: { title: `为 ${row.name ?? row.photoId} 选择替代文件夹`, directory: true, multiple: false },
      }).catch(() => null);
      if (!dir) return;
      let check = null;
      try {
        check = await invoke("prod_export_retry_target_check", {
          batchId: target.batchId,
          photoId: row.photoId,
          targetDir: dir,
        });
      } catch (error) {
        setRowError(row.rowKey, taskReasonLabel(error?.message ?? String(error)));
        return;
      }
      if (!check?.ready) {
        setRowError(row.rowKey, `目标位置已有同名文件：${check?.fileName ?? row.fileName ?? ""}，请另选文件夹`);
        return;
      }
    }
    try {
      await invoke("prod_export_retry", {
        batchId: target.batchId,
        photoId: row.photoId,
        targetDir: dir ?? undefined,
        expectedAttempt: row.attempt ?? undefined,
      });
      setRowError(row.rowKey, "");
      status("已按原冻结规格重试该行");
      void refreshExportResult().catch(reportError);
    } catch (error) {
      setRowError(row.rowKey, `无法重试：${taskReasonLabel(error?.message ?? String(error))}`);
    }
  }

  async function reconcileExport() {
    let report = null;
    let failure = null;
    try {
      report = typeof runReconcile === "function"
        ? await runReconcile()
        : await invoke("prod_publish_reconcile");
    } catch (error) {
      failure = error;
    }
    if (failure) {
      status(`发布记录核对失败：${failure?.message ?? String(failure)}；可稍后重试`);
      return;
    }
    const items = report?.items ?? [];
    const parts = [`已核对：${items.filter((item) => item.status === "published").length} 行已确认发布`];
    const still = items.filter((item) => item.status === "needs_review").length;
    if (still) parts.push(`${still} 行仍待核对`);
    if (report?.damaged?.length) parts.push(`${report.damaged.length} 条发布记录损坏`);
    if (report?.readError) parts.push(`发布记录不可读：${report.readError}`);
    if (report && report.available === false) parts.push("发布记录不可用");
    status(parts.join("；"));
    if (viewed) void refreshExportResult().catch(reportError);
  }

  function leaveExportView() {
    clearTimeout(viewTimer);
    viewed = null;
    if (exportViewEl) exportViewEl.hidden = true;
    if (batchEl) batchEl.hidden = false;
    renderEmpty();
    void loadUnfinished().catch(reportError);
  }

  on(exportStopBtn, "click", () => {
    const batchId = viewed?.view?.batchId ?? viewed?.batchId;
    if (viewed?.view?.batchId == null && batchId == null) return;
    invoke("prod_export_stop", { batchId })
      .then(() => {
        status("已请求停止剩余项");
        if (viewed) void refreshExportResult().catch(reportError);
      })
      .catch(reportError);
  });
  on(exportContinueBtn, "click", () => {
    const queueId = viewed?.view?.queueId ?? viewed?.queueId;
    if (!queueId) return;
    invoke("prod_export_continue", { batchId: queueId })
      .then((result) => {
        status(`已继续导出批次 #${result?.batchId ?? ""}`);
        if (viewed) {
          // 续跑会创建新批次；从已停批次进入的视图改按队列身份跟踪新批次。
          viewed.batchId = null;
          viewed.queueId = queueId;
          void refreshExportResult().catch(reportError);
        }
        void loadUnfinished().catch(() => {});
      })
      .catch(reportError);
  });
  on(exportReconcileBtn, "click", () => { void reconcileExport(); });
  on(exportBackBtn, "click", leaveExportView);

  /**
   * V3-13/3.6：辅助任务行（辅助选片检查、模型下载）按 kind + taskId 路由，
   * 与同步/导出批次互不串用。重复同一 key 只更新该行；关闭面板不停止后台任务，
   * 完成不抢焦点。controls 可给 { label, stop, retry, view } 回调。
   */
  function showAux(kind, taskId, info, controls = {}) {
    if (!auxEl) return;
    const key = `${kind}:${taskId}`;
    auxRows.set(key, { kind, taskId, info, controls });
    renderAux();
  }

  function dropAux(kind, taskId) {
    auxRows.delete(`${kind}:${taskId}`);
    renderAux();
  }

  function renderAux() {
    if (!auxEl) return;
    const focused = doc.activeElement;
    const row = focused?.closest?.(".task-aux-row");
    const restore = row ? [row.dataset.taskKind, row.dataset.taskId, focused.textContent] : null;
    auxEl.replaceChildren();
    for (const { kind, taskId, info, controls } of auxRows.values()) {
      const line = doc.createElement("div");
      line.className = "task-row task-aux-row";
      line.dataset.taskKind = kind;
      line.dataset.taskId = String(taskId);
      const name = doc.createElement("span");
      name.className = "task-name";
      name.textContent = `${kind === "culling" ? "辅助选片" : kind === "model" ? "模型" : kind}：${info?.label ?? info ?? ""}`;
      line.append(name);
      if (typeof controls.view === "function") {
        const view = doc.createElement("button");
        view.textContent = "查看";
        on(view, "click", () => controls.view());
        line.append(view);
      }
      if (typeof controls.stop === "function" && info?.stoppable) {
        const stop = doc.createElement("button");
        stop.textContent = "停止";
        on(stop, "click", () => controls.stop());
        line.append(stop);
      }
      if (typeof controls.retry === "function" && info?.retryable) {
        const retry = doc.createElement("button");
        retry.textContent = "重试";
        on(retry, "click", () => controls.retry());
        line.append(retry);
      }
      auxEl.append(line);
      if (restore?.[0] === kind && restore[1] === String(taskId)) {
        const button = Array.from(line.querySelectorAll("button")).find((btn) => btn.textContent === restore[2]);
        button?.focus({ preventScroll: true });
      }
    }
    auxEl.hidden = auxRows.size === 0;
    renderEmpty();
  }

  return {
    show,
    showAux,
    dropAux,
    rememberName,
    rememberVersionName,
    setSyncItemLabels(entries) {
      syncItemLabels.clear();
      for (const [key, label] of entries ?? []) syncItemLabels.set(key, label);
    },
    generation: () => generation,
    current: () => current,
    loadUnfinished,
    renderEmpty,
    noticeBatchFailure,
    reportError,
    setSyncRetry(handler) { openSyncRetry = handler; },
    openPanel() {
      if (panel.hidden) setOpen(true);
      else onPanelOpen?.();
    },
    openExportResult,
    nameOf(photoId, variantId) {
      return [names.get(photoId) ?? photoId, versionNames.get(variantId)].filter(Boolean).join(" · ");
    },
    dispose() {
      domAbort.abort();
      clearTimeout(timer);
      clearTimeout(viewTimer);
      timer = null;
      viewTimer = null;
      viewed = null;
      panel.hidden = true;
      auxEl.hidden = true;
    },
  };
}
