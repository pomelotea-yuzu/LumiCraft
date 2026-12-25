// 源码模块边界整理 · 桌面批：任务区投影、换目录重试与有界刷新。
// 只持有当前批、代次与轮询；照片、编辑与保存状态仍由页面拥有。
import { acceptsResult, canRetrySync, projectBatch, projectSync } from "./task_panel.js";
import { syncRowResultText, syncUndoActionLabel, syncUndoReasonLabel } from "../shared/sync_results.js";

export function createTaskController({ document: doc, invoke, status, fail, onSyncUndo, onPanelOpen }) {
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

  const reportError = (error) => fail(error?.message || String(error));

  function rememberName(photoId, fileName) {
    if (fileName) names.set(photoId, fileName);
  }

  function rememberVersionName(variantId, label) {
    if (variantId && label) versionNames.set(variantId, label);
  }

  function renderEmpty() {
    emptyEl.hidden = Boolean(current || auxRows.size || !unfinishedEl.hidden || !reconcileEl.hidden);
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
        retry.addEventListener("click", () => retryRow(row).catch((e) => fail(e?.message || String(e))));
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
      const resume = doc.createElement("button");
      resume.textContent = "继续导出";
      resume.addEventListener("click", () => {
        invoke("prod_export_continue", { batchId: queue.batchId })
          .then((result) => {
            status(`已继续导出批次 #${result?.batchId ?? ""}`);
            const id = result?.batchId;
            if (id != null) {
              show({ kind: "export", batch: { batchId: id, done: false, items: [] }, generation });
              refreshAfterRetry(id, generation);
            }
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
      box.addEventListener("change", () => {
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
    confirm.addEventListener("click", () => { void confirmUndo(confirm); });
    const cancel = doc.createElement("button");
    cancel.type = "button";
    cancel.textContent = "取消";
    cancel.addEventListener("click", () => {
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
  undoBtn.addEventListener("click", () => { void beginUndo(current?.undoBatchId, undoBtn); });
  recentUndoBtn?.addEventListener("click", () => { void beginUndo(recentUndoId, recentUndoBtn); });

  retrySyncBtn.addEventListener("click", () => {
    if (current?.kind === "sync") openSyncRetry?.(current.batchId);
  });

  function setOpen(open) {
    panel.hidden = !open;
    openBtn.setAttribute?.("aria-expanded", String(open));
    (open ? closeBtn : openBtn).focus();
    if (open) {
      void loadUnfinished().catch(reportError);
      if (recentUndoBtn) void refreshRecentSyncUndo().catch(reportError);
      onPanelOpen?.();
    }
  }
  openBtn.addEventListener("click", () => setOpen(panel.hidden));
  progressButton?.addEventListener("click", () => setOpen(true));
  closeBtn.addEventListener("click", () => setOpen(false));
  panel.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && !event.isComposing) {
      event.stopPropagation();
      setOpen(false);
    }
  });
  stopBtn.addEventListener("click", () => {
    if (!current) return;
    const batch = current;
    const stop = batch.kind === "sync" ? invoke("prod_sync_stop", { id: batch.batchId })
      : invoke("prod_export_stop", { batchId: batch.batchId });
    stop
      .then(() => status(`已请求停止批次 #${current.batchId}`))
      .catch(reportError);
  });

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
        view.addEventListener("click", () => controls.view());
        line.append(view);
      }
      if (typeof controls.stop === "function" && info?.stoppable) {
        const stop = doc.createElement("button");
        stop.textContent = "停止";
        stop.addEventListener("click", () => controls.stop());
        line.append(stop);
      }
      if (typeof controls.retry === "function" && info?.retryable) {
        const retry = doc.createElement("button");
        retry.textContent = "重试";
        retry.addEventListener("click", () => controls.retry());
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
    nameOf(photoId, variantId) {
      return [names.get(photoId) ?? photoId, versionNames.get(variantId)].filter(Boolean).join(" · ");
    },
  };
}
