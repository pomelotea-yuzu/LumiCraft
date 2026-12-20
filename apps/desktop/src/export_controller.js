// FIX04 D1 / FIX05 D2 · C11 导出面板控制器。
// pendingExport / manifest / 意图号只属于本控制器；页面只提供只读上下文快照。
// 原生选址期间的迟到回执先核对原意图，才能碰 UI 或发命令。
import {
  findExportPreset,
  loadExportPresets,
  removeExportPreset,
  saveExportPresets,
  upsertExportPreset,
} from "./export_presets.js";
import {
  buildEncodeSpec,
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

// V3-18：有损格式的成片预览尚未模拟压缩，明确提示（PNG/TIFF 无损，无提示）。
const LOSSY_FORMATS = new Set(["jpeg", "heic", "webp", "avif"]);
function lossyPreviewNote(format) {
  return LOSSY_FORMATS.has(format) ? `预览不含 ${String(format).toUpperCase()} 压缩效果` : "";
}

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
  onReconcile,
  onBatchFailure,
}) {
  const el = {
    dialog: doc.getElementById("export-dialog"),
    note: doc.getElementById("export-note"),
    location: doc.getElementById("export-location"),
    pickDir: doc.getElementById("export-pick-dir"),
    task: doc.getElementById("export-task"),
    taskText: doc.getElementById("export-task-text"),
    progress: doc.getElementById("export-task-progress"),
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
  let progressTimer = null;
  let hideProgress = null;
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
    previewToken += 1;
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
    const { size } = exportOptions();
    const maxLongEdge = typeof size === "object" ? size.maxLongEdge : null;
    el.preview.hidden = false;
    el.previewCanvas.hidden = true;
    el.previewMeta.textContent = "";
    el.previewNote.textContent = "正在生成成片预览…";
    if (maxLongEdge !== null && (!Number.isInteger(maxLongEdge) || maxLongEdge < 64 || maxLongEdge > 16384)) {
      el.previewNote.textContent = "最大长边须为 64–16384 像素的整数。";
      return;
    }
    try {
      const encode = buildEncodeSpec(pendingExport?.format ?? "png");
      const bytes = await invoke("prod_export_preview", { originalSize: size === "original", maxLongEdge, encode });
      if (token !== previewToken || el.dialog.hidden) return; // 迟到/已关：丢弃
      const blob = new Blob([bytes], { type: "image/png" });
      const url = URL.createObjectURL(blob);
      const img = new Image();
      img.onload = () => {
        URL.revokeObjectURL(url);
        if (token !== previewToken || el.dialog.hidden) return;
        const ctx = el.previewCanvas.getContext("2d");
        el.previewCanvas.width = img.naturalWidth;
        el.previewCanvas.height = img.naturalHeight;
        ctx.clearRect(0, 0, img.naturalWidth, img.naturalHeight);
        ctx.drawImage(img, 0, 0);
        el.previewCanvas.hidden = false;
        el.previewMeta.textContent = `sRGB · SDR · ${img.naturalWidth} × ${img.naturalHeight}`;
        el.previewNote.textContent = lossyPreviewNote(pendingExport?.format);
      };
      img.onerror = () => {
        URL.revokeObjectURL(url);
        if (token === previewToken) el.previewNote.textContent = "无法显示成片预览。";
      };
      img.src = url;
    } catch (error) {
      if (token === previewToken) {
        // 预览失败不阻断导出确认（R3）：只在本区说明原因。
        el.preview.hidden = false;
        el.previewNote.textContent = String(error?.message || error).includes("unconfirmed")
          ? "请先确认正在进行的调整，再打开导出。"
          : "成片预览未能生成，可重新打开导出重试。";
      }
    }
  }

  function openExportDialog() {
    try {
      if (pendingExport) retireIntent();
      refreshPresetList();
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
    if (!batch || (currentBatch && batch.batchId < currentBatch.batchId)) return currentBatch;
    if (currentBatch?.batchId === batch.batchId && currentBatch.done && !batch.done) return currentBatch;
    adoptBatch(batch);
    if (batch.done) void refreshReconcile().catch(() => {});
    return batch;
  }

  function adoptBatch(batch) {
    if (currentBatch && batch.batchId < currentBatch.batchId) return;
    currentBatch = batch;
    onBatchRefresh?.(batch);
    const { total, published, failed, done } = summarizeBatch(batch);
    const completed = batch.items.filter((item) => !["pending", "running"].includes(item.status)).length;
    clearTimeout(progressTimer);
    clearTimeout(hideProgress);
    if (el.progress) {
      el.progress.max = Math.max(1, total);
      el.progress.value = completed;
      el.progress.hidden = done;
    }
    if (!done) {
      exportTaskState(`导出中 · ${completed} / ${total}`);
      progressTimer = setTimeout(() => {
        refreshBatch(batch.batchId).catch((error) => fail(error?.message || String(error)));
      }, 450);
      return;
    }
    if (total > 0 && published === total) {
      exportTaskState(`已导出 ${published} 张`);
      hideProgress = setTimeout(() => exportTaskState(""), 4000);
    } else {
      exportTaskState(failed ? `导出有 ${failed} 项失败` : `已导出 ${published} / ${total} · 查看任务`);
    }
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
    onReconcile?.();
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
      adoptBatch(batch);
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

  /** UI03 D3：取消当前草案并关面板；迟到的选址／清单回执不得复活。 */
  function closeDialog() {
    retireIntent();
    el.dialog.hidden = true;
    onDialogClose?.();
    status("已取消导出：未写任何文件");
    doc.getElementById("export-open")?.focus?.();
  }

  // V3-18/2.6：本机导出预设。持久化失败只影响跨会话保留，不影响本次出片。
  function presetStorage() {
    return doc.defaultView?.localStorage ?? null;
  }

  function refreshPresetList() {
    const select = doc.getElementById("export-preset-list");
    if (!select || typeof doc.createElement !== "function") return;
    const presets = loadExportPresets(presetStorage());
    const keep = select.value;
    select.innerHTML = "";
    const empty = doc.createElement("option");
    empty.value = "";
    empty.textContent = "未选择";
    select.appendChild(empty);
    for (const p of presets) {
      const opt = doc.createElement("option");
      opt.value = p.name;
      opt.textContent = p.name;
      select.appendChild(opt);
    }
    select.value = presets.some((p) => p.name === keep) ? keep : "";
  }

  function applyPreset() {
    const name = doc.getElementById("export-preset-list")?.value ?? "";
    const settings = findExportPreset(loadExportPresets(presetStorage()), name);
    if (!settings) {
      status("先选择一个导出预设");
      return;
    }
    const setRadio = (group, value) => {
      // 显式清同组：真实 radio 会自动互斥，桩与无障碍替身不一定，这里保证唯一选中。
      for (const node of doc.querySelectorAll(`input[name="${group}"]`) ?? []) {
        node.checked = node.value === value;
      }
    };
    setRadio("export-format", settings.format);
    setRadio("export-size", settings.size);
    const edge = doc.getElementById("export-max-edge");
    if (edge) edge.value = settings.maxEdge ?? "";
    // 命名与隐私：按预设填回控件（无控件时忽略，不影响出片）。
    const naming = settings.naming ?? {};
    setRadio("export-naming", naming.mode ?? "original");
    const prefix = doc.getElementById("export-naming-prefix");
    if (prefix) prefix.value = naming.prefix ?? "";
    for (const [id, tag] of [
      ["export-privacy-shutter", "shutter"],
      ["export-privacy-aperture", "aperture"],
      ["export-privacy-iso", "iso"],
      ["export-privacy-focal", "focalLength"],
    ]) {
      const node = doc.getElementById(id);
      if (node) node.checked = (settings.privacyKeep ?? []).includes(tag);
    }
    if (pendingExport) pendingExport.format = settings.format ?? "png";
    updateNote?.();
    status(`已应用导出预设：${name}`);
  }

  function currentPresetSettings() {
    const options = buildExportOptions({
      radio: (name) => radioValue(name),
      value: (id) => doc.getElementById(id)?.value ?? "",
      checked: (id) => doc.getElementById(id)?.checked === true,
    });
    const size = radioValue("export-size", "original");
    const edge = doc.getElementById("export-max-edge")?.value ?? "";
    return {
      format: radioValue("export-format", "png"),
      size,
      maxEdge: edge,
      ...buildEncodeSpec(radioValue("export-format", "png")),
      naming: options.naming,
      privacyKeep: options.privacy?.keep ?? [],
    };
  }

  function savePreset() {
    const input = doc.getElementById("export-preset-name");
    const name = (input?.value ?? "").trim() || doc.getElementById("export-preset-list")?.value || "";
    if (!name) {
      status("请先输入预设名");
      return;
    }
    const presets = upsertExportPreset(loadExportPresets(presetStorage()), name, currentPresetSettings());
    saveExportPresets(presets, presetStorage());
    refreshPresetList();
    const select = doc.getElementById("export-preset-list");
    if (select) select.value = name;
    status(`已保存导出预设：${name}`);
  }

  function deletePreset() {
    const name = doc.getElementById("export-preset-list")?.value ?? "";
    if (!name) {
      status("先选择一个导出预设");
      return;
    }
    const presets = removeExportPreset(loadExportPresets(presetStorage()), name);
    saveExportPresets(presets, presetStorage());
    refreshPresetList();
    status(`已删除导出预设：${name}`);
  }

  function bindButtons() {
    if (buttonsBound) return;
    buttonsBound = true;
    doc.getElementById("export-open").addEventListener("click", openExportDialog);
    doc.getElementById("export-cancel").addEventListener("click", closeDialog);
    doc.getElementById("export-dismiss")?.addEventListener("click", closeDialog);
    doc.getElementById("export-preset-apply")?.addEventListener("click", applyPreset);
    doc.getElementById("export-preset-save")?.addEventListener("click", savePreset);
    doc.getElementById("export-preset-delete")?.addEventListener("click", deletePreset);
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
        if (!el.previewCanvas?.hidden && el.previewNote) {
          el.previewNote.textContent = lossyPreviewNote(pendingExport.format);
        }
      }
    });
    bindRadio("export-size", () => {
      if (pendingExport) updateNote();
      // V3-03/4.1：切换原尺寸/2048 后重新取预览，旧帧由 previewToken 作废。
      void refreshPreview(radioValue("export-scope", "current"));
    });
    doc.getElementById("export-max-edge")?.addEventListener("change", () => {
      if (!pendingExport) return;
      updateNote();
      void refreshPreview(pendingExport.scope);
    });
    el.pickDir?.addEventListener("click", () => {
      pickDirectory().catch((error) => fail(error?.message || String(error)));
    });
    el.start.addEventListener("click", () => {
      submitExport().catch((error) => fail(error?.message || String(error)));
    });
    el.reconcileRun?.addEventListener("click", () => {
      refreshReconcile().catch((error) => fail(error?.message || String(error)));
    });
  }

  function bindEvents() {
    if (eventsBound) return;
    eventsBound = true;
    listen("prod-export-batch", (event) => {
      const update = event.payload;
      if (update.batch && update.status === "accepted") adoptBatch(update.batch);
      if (update.status === "failed") {
        if (currentBatch && update.batchId < currentBatch.batchId) return;
        exportTaskState("导出失败 · 查看任务");
        fail("导出未完成，请打开任务查看详情。");
        clearTimeout(progressTimer);
        onBatchFailure?.(update.batchId);
        return;
      }
      if (update.batchId != null) void refreshBatch(update.batchId).catch((error) => fail(error?.message || String(error)));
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
