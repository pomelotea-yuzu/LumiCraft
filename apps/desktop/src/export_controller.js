// FIX04 D1 · C11 导出面板控制器。
// pendingExport / currentBatch 只属于本控制器；页面只提供只读上下文快照，
// 不把可写的 state 交进来。原生选址期间的迟到回执由 captured 快照校验。
import {
  buildExportRequest,
  canSubmitExport,
  openExportContext,
  scopeIds,
  summarizeBatch,
} from "./export_ui.js";

export function createExportController({
  document: doc,
  invoke,
  listen,
  readExportContext,
  status,
  clearError,
  fail,
}) {
  const el = {
    dialog: doc.getElementById("export-dialog"),
    note: doc.getElementById("export-note"),
    task: doc.getElementById("export-task"),
    taskText: doc.getElementById("export-task-text"),
  };

  let pendingExport = null;
  let currentBatch = null;
  let buttonsBound = false;
  let eventsBound = false;

  function exportTaskState(text) {
    el.taskText.textContent = text;
    el.task.dataset.open = text ? "1" : "0";
  }

  function exportScope() {
    return doc.querySelector('input[name="export-scope"]:checked')?.value ?? "current";
  }

  function exportSize() {
    return doc.querySelector('input[name="export-size"]:checked')?.value ?? "original";
  }

  function formatScope(scope) {
    return { current: "当前", selected: "所选", all: "整组" }[scope] ?? scope;
  }

  function openExportDialog() {
    try {
      const context = readExportContext();
      if (!context.sessionToken) throw new Error("service.session.none");
      const format = doc.querySelector('input[name="export-format"]:checked')?.value ?? "png";
      const captured = openExportContext(context);
      const ids = scopeIds(captured, exportScope());
      pendingExport = { ...captured, format };
      const group = Boolean(captured.workspaceId);
      for (const scope of ["current", "selected", "all"]) {
        const scopeEl = doc.getElementById(`export-scope-${scope}`);
        if (scopeEl) scopeEl.disabled = !group && scope !== "current";
      }
      const count = scopeIds(captured, "selected").length;
      const selectedEl = doc.getElementById("export-scope-selected");
      const selectedCountEl = doc.getElementById("export-scope-selected-count");
      if (selectedEl) selectedEl.disabled = count === 0;
      if (selectedCountEl) selectedCountEl.textContent = `所选 ${count} 张`;
      const allCountEl = doc.getElementById("export-scope-all-count");
      if (allCountEl) allCountEl.textContent = `整组 ${captured.entries.length} 张`;
      el.note.textContent = `将导出${formatScope(exportScope())} ${ids.length} 张的第 ${context.revision} 版已确认编辑（不含未确认草稿）`;
      el.dialog.hidden = false;
      clearError();
    } catch (error) {
      fail(error?.message || String(error));
    }
  }

  async function refreshBatch(batchId) {
    const batch = await invoke("prod_export_status", batchId == null ? {} : { batchId });
    currentBatch = batch || null;
    renderBatchResult(currentBatch);
    return currentBatch;
  }

  function renderBatchResult(batch) {
    const resultEl = doc.getElementById("export-result");
    if (!resultEl) return;
    const summary = summarizeBatch(batch);
    if (!batch || !summary.total) {
      resultEl.hidden = true;
      resultEl.textContent = "";
      return;
    }
    resultEl.hidden = false;
    const lines = [];
    for (const item of batch.items ?? []) {
      const label = item.photoId;
      const reason = item.reason ? `（${item.reason}）` : "";
      lines.push(`${label}：${item.status}${reason}`);
    }
    const textEl = doc.getElementById("export-result-text") ?? resultEl;
    textEl.textContent = `批次 #${batch.batchId}：成功 ${summary.published}/${summary.total}${summary.failed ? `，失败 ${summary.failed}` : ""}${batch.done ? "（已终态）" : ""}\n${lines.join("\n")}`;
    const stopBtn = doc.getElementById("export-batch-stop");
    if (stopBtn) stopBtn.hidden = Boolean(batch.done);
    const retryBtn = doc.getElementById("export-batch-retry");
    if (retryBtn) retryBtn.hidden = summary.failed === 0;
  }

  async function submitExport() {
    try {
      const captured = pendingExport;
      const scope = exportScope();
      const chosen = await invoke("plugin:dialog|open", {
        options: {
          title: "选择导出文件夹",
          directory: true,
          multiple: false,
          defaultPath: readExportContext().sourceDir || undefined,
        },
      });
      el.dialog.hidden = true;
      pendingExport = null;
      if (!canSubmitExport(captured, readExportContext(), chosen)) {
        status("已取消导出或会话已变：未启动任务");
        return;
      }
      const req = buildExportRequest(captured, scope, captured.format, exportSize(), chosen);
      if (!req) {
        fail("service.fault.export.empty");
        return;
      }
      const batch = await invoke("prod_export_begin", { req });
      currentBatch = batch;
      renderBatchResult(batch);
      exportTaskState(`正在导出批次 #${batch.batchId}…`);
      status(`导出${formatScope(scope)} ${batch.items.length} 张 → ${chosen}`);
      clearError();
    } catch (error) {
      fail(error?.message || String(error));
    }
  }

  async function cancelTask() {
    if (!currentBatch) return;
    const result = await invoke("prod_export_stop", { batchId: currentBatch.batchId });
    exportTaskState(`已请求停止批次 #${currentBatch.batchId}`);
    status(`停止请求 #${currentBatch.batchId}: ${result}`);
  }

  async function stopBatch() {
    if (!currentBatch) return;
    await invoke("prod_export_stop", { batchId: currentBatch.batchId });
    await refreshBatch(currentBatch.batchId);
  }

  async function retryFailed() {
    if (!currentBatch) return;
    const failed = (currentBatch.items ?? []).find((item) => item.status === "failed" && item.reason?.startsWith("io.publish"));
    if (!failed) return;
    const chosen = await invoke("plugin:dialog|open", {
      options: { title: "为失败项选择替代文件夹", directory: true, multiple: false },
    });
    if (!chosen) return;
    await invoke("prod_export_retry", {
      batchId: currentBatch.batchId,
      photoId: failed.photoId,
      targetDir: chosen,
    });
    await refreshBatch(currentBatch.batchId);
  }

  /** 换图只清活动提示，批次与取消入口不动。 */
  function clearTaskState() {
    exportTaskState("");
  }

  function bindButtons() {
    if (buttonsBound) return;
    buttonsBound = true;
    doc.getElementById("export-open").addEventListener("click", openExportDialog);
    doc.getElementById("export-cancel").addEventListener("click", () => {
      el.dialog.hidden = true;
      pendingExport = null;
      status("已取消导出：未写任何文件");
    });
    for (const id of ["export-scope-current", "export-scope-selected", "export-scope-all", "export-format-png", "export-format-jpeg", "export-size-original", "export-size-fit2048"]) {
      doc.getElementById(id)?.addEventListener("change", () => {
        if (pendingExport) openExportDialog();
      });
    }
    doc.getElementById("export-start").addEventListener("click", () => {
      submitExport().catch((error) => fail(error?.message || String(error)));
    });
    doc.getElementById("export-task-cancel").addEventListener("click", () => {
      cancelTask().catch((error) => fail(error?.message || String(error)));
    });
    doc.getElementById("export-batch-stop")?.addEventListener("click", () => {
      stopBatch().catch((error) => fail(error?.message || String(error)));
    });
    doc.getElementById("export-batch-retry")?.addEventListener("click", () => {
      retryFailed().catch((error) => fail(error?.message || String(error)));
    });
  }

  function bindEvents() {
    if (eventsBound) return;
    eventsBound = true;
    listen("prod-export-batch", (event) => {
      const d = event.payload;
      if (d.status === "done") {
        exportTaskState("");
        status(`导出批次 #${d.batchId} 完成`);
      } else if (d.status === "failed") {
        exportTaskState(`导出批次 #${d.batchId} 失败`);
        fail(`导出批次 #${d.batchId} 失败：${d.detail}`);
      } else {
        exportTaskState(`导出批次 #${d.batchId} 已接纳`);
      }
      if (d.batchId != null) {
        void refreshBatch(d.batchId);
      }
    });

    listen("prod-export", (event) => {
      const d = event.payload;
      if (d.status === "done") {
        exportTaskState("");
        status(`导出 #${d.taskId} 完成：${d.detail} (${d.ms}ms)`);
      } else {
        exportTaskState(`导出 #${d.taskId} 失败`);
        fail(`导出 #${d.taskId} 失败：${d.detail}`);
      }
    });
  }

  return {
    bindButtons,
    bindEvents,
    clearTaskState,
    openExportDialog,
    submitExport,
    refreshBatch,
    get batch() { return currentBatch; },
  };
}
