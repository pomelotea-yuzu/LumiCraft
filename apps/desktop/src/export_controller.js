// FIX04 D1 / FIX05 D2 · C11 导出面板控制器。
// pendingExport / manifest / 意图号只属于本控制器；页面只提供只读上下文快照。
// 原生选址期间的迟到回执先核对原意图，才能碰 UI 或发命令。
import {
  buildExportOptions,
  buildExportRequest,
  buildManifestExportRequest,
  buildManifestRequest,
  canSubmitExport,
  confirmButtonLabel,
  exportContextStale,
  manifestStale,
  manifestSummary,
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
  onDialogOpen,
  onDialogClose,
  onBatchRefresh,
}) {
  const el = {
    dialog: doc.getElementById("export-dialog"),
    note: doc.getElementById("export-note"),
    location: doc.getElementById("export-location"),
    pickDir: doc.getElementById("export-pick-dir"),
    task: doc.getElementById("export-task"),
    taskText: doc.getElementById("export-task-text"),
    start: doc.getElementById("export-start"),
    preview: doc.getElementById("export-preview"),
    previewCanvas: doc.getElementById("export-preview-canvas"),
    previewMeta: doc.getElementById("export-preview-meta"),
    previewNote: doc.getElementById("export-preview-note"),
    reconcile: doc.getElementById("export-reconcile"),
    reconcileText: doc.getElementById("export-reconcile-text"),
    reconcileRun: doc.getElementById("export-reconcile-run"),
  };

  let pendingExport = null;
  let manifest = null;
  let exportIntent = 0;
  let preparingIntent = 0;
  let pickIntent = 0;
  let currentBatch = null;
  let submitting = false;
  let buttonsBound = false;
  let eventsBound = false;

  function radioValue(name, fallback) {
    const node = doc.querySelector(`input[name="${name}"]:checked`);
    return node?.value ?? fallback;
  }

  /** V3-10：从面板控件读取命名/隐私/长边规格。 */
  function exportOptions() {
    const read = {
      radio: (name) => radioValue(name),
      value: (id) => doc.getElementById(id)?.value ?? "",
      checked: (id) => doc.getElementById(id)?.checked === true,
    };
    const options = buildExportOptions(read);
    const size = radioValue("export-size", "original");
    const edge = read.value("export-max-edge");
    return { options, size: edge.trim() ? { maxLongEdge: Number(edge) } : size };
  }

  function bindRadio(name, handler) {
    const nodes = doc.querySelectorAll(`input[name="${name}"]`) ?? [];
    for (const node of nodes) node.addEventListener("change", handler);
  }

  function exportTaskState(text) {
    el.taskText.textContent = text;
    el.task.dataset.open = text ? "1" : "0";
  }

  function formatScope(scope) {
    return { current: "当前", selected: "所选", all: "整组", stars: "星标" }[scope] ?? scope;
  }

  function renderManifest(value) {
    const box = doc.getElementById("export-manifest");
    if (!box) return;
    if (!value) {
      box.hidden = true;
      box.textContent = "";
      return;
    }
    box.hidden = false;
    const labels = {
      currentConfirmed: "会话确认",
      archiveConfirmed: "存档确认",
      noRecord: "正常无档（基线）",
      unavailable: "不可用",
    };
    box.textContent = value.rows
      .map((row) => {
        const label = labels[row.kind] ?? row.kind;
        const identity = row.variantName ? ` · ${row.variantName}` : "";
        const revision = row.kind === "noRecord" ? "" : ` · 第 ${row.revision} 版`;
        const reason = row.reason ? ` · ${row.reason}` : "";
        return `${row.name}　${label}${identity}${revision}${reason}`;
      })
      .join("\n");
  }

  function updateNote() {
    if (!pendingExport) return;
    if (manifest) {
      const summary = manifestSummary(manifest);
      const parts = [`范围 ${summary.range} 张`, `当前可处理 ${summary.processable} 张`];
      if (summary.mixed) parts.push(`不可用 ${summary.unavailable} 张`);
      el.note.textContent = `将导出${formatScope(pendingExport.scope)}：${parts.join("／")}（已确认编辑，不含草稿）`;
      if (summary.reasons.length) el.note.textContent += `\n${summary.reasons.join("；")}`;
      el.start.textContent = confirmButtonLabel(summary);
    } else {
      const ids = scopeIds(pendingExport, pendingExport.scope);
      el.note.textContent = `将导出${formatScope(pendingExport.scope)} ${ids.length} 张的已确认编辑（不含未确认草稿）`;
      el.start.textContent = "导出";
    }
    refreshStart();
  }

  /** UI03 D3：清单就绪且已选目录才允许最终提交；防重复提交。 */
  function refreshStart() {
    if (!pendingExport || submitting) {
      el.start.disabled = true;
      return;
    }
    const summary = manifest ? manifestSummary(manifest) : null;
    const processable = summary ? summary.processable : scopeIds(pendingExport, pendingExport.scope).length;
    el.start.disabled = processable === 0
      || !pendingExport.chosenDir
      || preparingIntent !== 0
      || (pendingExport.scope !== "current" && !manifest);
  }

  function retireIntent() {
    const previous = pendingExport;
    manifest = null;
    pendingExport = null;
    preparingIntent = 0;
    pickIntent += 1;
    if (previous && previous.scope !== "current") {
      void invoke("prod_export_manifest_cancel", { intent: previous.intent }).catch(() => {});
    }
  }

  async function prepareManifest(intent, captured, scope) {
    preparingIntent = intent;
    refreshStart();
    try {
      const req = buildManifestRequest(captured, scope, intent);
      const value = await invoke("prod_export_manifest", { req });
      if (intent !== exportIntent || pendingExport !== captured) return;
      if (manifestStale(value, captured, scope)) {
        renderManifest(null);
        return;
      }
      manifest = value;
      renderManifest(manifest);
      updateNote();
    } catch (error) {
      if (intent === exportIntent) fail(error?.message || String(error));
    } finally {
      if (intent === exportIntent) {
        preparingIntent = 0;
        refreshStart();
      }
    }
  }

  // V3-03/4.1：当前一张的成片预览。收到 PNG 字节后按 blob 画到画布；
  // 更换尺寸/范围作废旧预览，只有 scope=current 才显示（批量走清单）。
  let previewToken = 0;
  async function refreshPreview(scope) {
    const token = ++previewToken;
    if (!el.preview) return;
    if (scope !== "current") {
      el.preview.hidden = true;
      return;
    }
    const originalSize = radioValue("export-size", "original") === "original";
    try {
      const res = await invoke("prod_export_preview", { originalSize });
      if (token !== previewToken || el.dialog.hidden) return; // 迟到/已关：丢弃
      const bytes = new Uint8Array(res.png);
      const blob = new Blob([bytes], { type: "image/png" });
      const url = URL.createObjectURL(blob);
      const img = new Image();
      img.onload = () => {
        if (token !== previewToken) return;
        const ctx = el.previewCanvas.getContext("2d");
        el.previewCanvas.width = img.naturalWidth;
        el.previewCanvas.height = img.naturalHeight;
        ctx.clearRect(0, 0, img.naturalWidth, img.naturalHeight);
        ctx.drawImage(img, 0, 0);
        URL.revokeObjectURL(url);
      };
      img.onerror = () => URL.revokeObjectURL(url);
      img.src = url;
      const space = res.colorSpace === "display-p3" ? "Display P3" : "sRGB";
      el.previewMeta.textContent = `${space} · SDR · ${res.width}×${res.height}`;
      el.previewNote.textContent = res.note || "";
      el.preview.hidden = false;
    } catch (error) {
      if (token === previewToken) {
        // 预览失败不阻断导出确认（R3）：只在本区说明原因。
        el.preview.hidden = false;
        el.previewNote.textContent = `预览不可用：${error?.message || error}`;
      }
    }
  }

  function openExportDialog() {
    try {
      if (pendingExport) retireIntent();
      const context = readExportContext();
      if (!context.sessionToken) throw new Error("service.session.none");
      const captured = openExportContext(context);
      const scope = radioValue("export-scope", "current");
      const intent = exportIntent + 1;
      exportIntent = intent;
      pickIntent += 1;
      pendingExport = {
        ...captured,
        sourceDir: context.sourceDir || null,
        format: radioValue("export-format", "png"),
        scope,
        intent,
        // UI03 D3：新开面板不继承上次目录；关面板作废意图。
        chosenDir: null,
      };
      manifest = null;
      preparingIntent = 0;
      submitting = false;
      if (el.location) {
        el.location.hidden = true;
        el.location.textContent = "";
      }
      renderManifest(null);
      const group = Boolean(captured.workspaceId);
      for (const item of ["current", "selected", "all", "stars"]) {
        const scopeEl = doc.getElementById(`export-scope-${item}`);
        if (scopeEl) scopeEl.disabled = !group && item !== "current";
      }
      const count = scopeIds(captured, "selected").length;
      const selectedEl = doc.getElementById("export-scope-selected");
      const selectedCountEl = doc.getElementById("export-scope-selected-count");
      if (selectedEl) selectedEl.disabled = count === 0;
      if (selectedCountEl) selectedCountEl.textContent = `所选 ${count} 张`;
      const allCountEl = doc.getElementById("export-scope-all-count");
      if (allCountEl) allCountEl.textContent = `整组 ${captured.entries.length} 张`;
      // C22：零星标不可选「导出星标」，不回退为整组。
      const starsCount = scopeIds(captured, "stars").length;
      const starsEl = doc.getElementById("export-scope-stars");
      const starsCountEl = doc.getElementById("export-scope-stars-count");
      if (starsEl) starsEl.disabled = starsCount === 0;
      if (starsCountEl) starsCountEl.textContent = `星标 ${starsCount} 张`;
      updateNote();
      refreshStart();
      el.dialog.hidden = false;
      onDialogOpen?.(el.dialog);
      clearError();
      // C32-03：没有旧批时也必须能查看和发起核对；打开面板即只读列一次未闭环项。
      void refreshReconcile().catch(() => {});
      void refreshPreview(scope);
      if (scope !== "current") void prepareManifest(intent, pendingExport, scope);
    } catch (error) {
      fail(error?.message || String(error));
    }
  }

  async function refreshBatch(batchId) {
    const batch = await invoke("prod_export_status", batchId == null ? {} : { batchId });
    currentBatch = batch || null;
    renderBatchResult(currentBatch);
    onBatchRefresh?.(currentBatch);
    // C32：与批次结果并列的发布核对，旧批不存在也能显示。失败不遮断批次渲染。
    void refreshReconcile().catch(() => {});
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

  // C32 D4：发布核对区。首次/刷新时只读核对未闭环项；有在途发布者只显示"正在落定"，
  // 不开放核对；无可证对象的待核对项保留状态，服务端不提供普通同票重试。
  function renderReconcile(result) {
    if (!el.reconcile) return;
    if (!result?.available) {
      el.reconcile.hidden = true;
      return;
    }
    const items = result.items ?? [];
    if (items.length === 0) {
      el.reconcile.hidden = true;
      return;
    }
    el.reconcile.hidden = false;
    const label = { settling: "正在落定", published: "已发布", needs_review: "待核对" };
    const lines = items.map((item) => `${item.fileName}：${label[item.status] ?? item.status}`);
    if (el.reconcileText) el.reconcileText.textContent = `发布核对：\n${lines.join("\n")}`;
    const reviewable = items.some((item) => item.status === "needs_review" && !item.inFlight);
    if (el.reconcileRun) el.reconcileRun.hidden = !reviewable;
  }

  async function refreshReconcile() {
    const result = await invoke("prod_publish_reconcile");
    renderReconcile(result);
    return result;
  }

  /**
   * UI03 D3/T07：第一步只选目录并回填面板，绝不启动批次。取消保留先前目录，
   * 关面板／上下文过期作废；原生对话框返回后焦点回选址控件。
   */
  async function pickDirectory() {
    const captured = pendingExport;
    if (!captured) return;
    const intent = captured.intent;
    const pick = ++pickIntent;
    let chosen;
    // C23 T03：真 GUI 混合串预置目录提示，绕过自动化不可达的原生目录面板。
    // 只在提示非空时短路选址，仍回填同一 chosenDir 并走同一 submitExport；
    // 默认未设置时保持原生面板路径不变。提示只含目录字符串，不改清单/成像。
    try {
      const hint = await invoke("prod_boot_hint").catch(() => ({}));
      if (typeof hint?.c23ExportDir === "string" && hint.c23ExportDir) {
        chosen = hint.c23ExportDir;
      } else {
        chosen = await invoke("plugin:dialog|open", {
          options: {
            title: "选择导出文件夹",
            directory: true,
            multiple: false,
            defaultPath: captured.chosenDir || captured.sourceDir || undefined,
          },
        });
      }
    } catch (error) {
      if (pick === pickIntent) fail(error?.message || String(error));
      return;
    }
    if (
      pick !== pickIntent ||
      intent !== exportIntent ||
      pendingExport !== captured ||
      exportContextStale(captured, readExportContext())
    ) return;
    if (!chosen) {
      // 取消选址保留先前已选目录与面板；焦点回选址控件。
      el.pickDir?.focus?.();
      status("已取消选择文件夹：保留先前位置");
      return;
    }
    captured.chosenDir = chosen;
    if (el.location) {
      el.location.hidden = false;
      el.location.textContent = `位置：${chosen}`;
    }
    refreshStart();
    el.pickDir?.focus?.();
    clearError();
  }

  /** UI03 D3/T07：第二步明确提交已展示的清单与目录；只调用一次正式入口。 */
  async function submitExport() {
    const captured = pendingExport;
    if (!captured || submitting) return;
    const scope = captured.scope;
    if (!captured.chosenDir || preparingIntent !== 0 || (scope !== "current" && !manifest)) {
      status("请先选择文件夹并等待清单就绪");
      return;
    }
    if (!canSubmitExport(captured, readExportContext(), captured.chosenDir)) {
      status("会话已变：请重新打开导出面板");
      return;
    }
    submitting = true;
    refreshStart();
    try {
      // 发令前固定不可变摘要；响应按发令意图与批次 ID 归属。
      const { options, size } = exportOptions();
      const base = scope === "current"
        ? buildExportRequest(captured, "current", captured.format, size, captured.chosenDir, options)
        : buildManifestExportRequest(manifest, captured.format, size, captured.chosenDir, options);
      if (!base) {
        fail("service.fault.export.empty");
        return;
      }
      const batch = await invoke("prod_export_begin", { req: base });
      currentBatch = batch;
      renderBatchResult(batch);
      onBatchRefresh?.(batch);
      exportTaskState(`正在导出批次 #${batch.batchId}…`);
      status(`导出${formatScope(scope)} ${batch.items.length} 张 → ${captured.chosenDir}`);
      clearError();
      el.dialog.hidden = true;
      onDialogClose?.();
      pendingExport = null;
      manifest = null;
      renderManifest(null);
      pickIntent += 1;
    } catch (error) {
      fail(error?.message || String(error));
    } finally {
      submitting = false;
      refreshStart();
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

  /** UI03 D3：取消当前草案并关面板；迟到的选址／清单回执不得复活。 */
  function closeDialog() {
    retireIntent();
    el.dialog.hidden = true;
    onDialogClose?.();
    status("已取消导出：未写任何文件");
    doc.getElementById("export-open")?.focus?.();
  }

  /** 换图只清活动提示，批次与取消入口不动。 */
  function clearTaskState() {
    exportTaskState("");
  }

  function bindButtons() {
    if (buttonsBound) return;
    buttonsBound = true;
    doc.getElementById("export-open").addEventListener("click", openExportDialog);
    doc.getElementById("export-cancel").addEventListener("click", () => closeDialog());
    bindRadio("export-scope", () => {
      // UI03 D3：改范围才重取清单，但同一面板保留已选目录。
      const keepDir = pendingExport?.chosenDir ?? null;
      openExportDialog();
      if (keepDir && pendingExport) {
        pendingExport.chosenDir = keepDir;
        if (el.location) {
          el.location.hidden = false;
          el.location.textContent = `位置：${keepDir}`;
        }
        refreshStart();
      }
    });
    bindRadio("export-format", () => {
      if (pendingExport) {
        pendingExport.format = radioValue("export-format", "png");
        updateNote();
      }
    });
    bindRadio("export-size", () => {
      if (pendingExport) updateNote();
      // V3-03/4.1：切换原尺寸/2048 后重新取预览，旧帧由 previewToken 作废。
      void refreshPreview(radioValue("export-scope", "current"));
    });
    el.pickDir?.addEventListener("click", () => {
      pickDirectory().catch((error) => fail(error?.message || String(error)));
    });
    el.start.addEventListener("click", () => {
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
    el.reconcileRun?.addEventListener("click", () => {
      refreshReconcile().catch((error) => fail(error?.message || String(error)));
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
    closeDialog,
    pickDirectory,
    openExportDialog,
    submitExport,
    refreshBatch,
    refreshReconcile,
    renderReconcile,
    get batch() { return currentBatch; },
    get manifest() { return manifest; },
    get intent() { return exportIntent; },
  };
}
