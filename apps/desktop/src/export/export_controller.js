// FIX04 D1 / FIX05 D2 · C11 导出面板控制器。
// pendingExport / manifest / 意图号只属于本控制器；页面只提供只读上下文快照。
// 原生选址期间的迟到回执先核对原意图，才能碰 UI 或发命令。
import {
  findExportPreset,
  loadExportPresets,
  removeExportPreset,
  renameExportPreset,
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
const LOSSY_FORMATS = new Set(["jpeg", "heic", "webp", "avif", "heif10"]);
function lossyPreviewNote(format) {
  return LOSSY_FORMATS.has(format) ? `预览不含 ${String(format).toUpperCase()} 压缩效果` : "";
}

export function createExportController({
  document: doc,
  invoke,
  listen,
  readExportContext,
  beforeOpenExport = null,
  canRequestOpen = null,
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
  let capabilities = [];
  let review = null;
  let reviewIntent = 0;
  let reviewTimer = null;
  let previewRunning = false;
  let nextPreview = null;
  let hdrPreviewTimer = null;
  const control = (id) => doc.getElementById(id);
  const value = (id, fallback = "") => control(id)?.value || fallback;
  const checked = (id) => Boolean(control(id)?.checked);
  const setValue = (id, next) => { if (control(id)) control(id).value = String(next ?? ""); };
  const setChecked = (id, next) => { if (control(id)) control(id).checked = Boolean(next); };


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
    const sizeChoice = radioValue("export-size", "original");
    const custom = value("export-custom-size");
    const edge = Number(value("export-max-edge"));
    let size = sizeChoice;
    if (custom) {
      const setting = custom === "fitBox" ? { width: edge, height: Number(value("export-size-height")) }
        : custom === "scalePermille" ? Math.round(edge * 10) : edge;
      size = { custom: { mode: { [custom]: setting }, allowUpscale: checked("export-upscale") } };
    }
    const format = pendingExport?.format ?? radioValue("export-format", "png");
    const defaults = buildEncodeSpec(format);
    const encode = {
      ...defaults,
      depth: value("export-depth", defaults.depth),
      color: value("export-color", defaults.color),
      background: value("export-background", defaults.background),
      quality: Number(value("export-quality", defaults.quality)),
      compression: Number(value("export-compression", defaults.compression)),
    };
    const text = value("export-watermark").trim();
    const watermark = text ? {
      text, corner: value("export-watermark-corner", "bottomRight"),
      relativeSizePermille: Math.round(Number(value("export-watermark-size", 7)) * 10),
      opacity: Math.round(Number(value("export-watermark-opacity", 70)) * 255 / 100),
    } : null;
    return { options, size, output: { encode, sharpen: checked("export-sharpen"), watermark } };
  }

  function syncOutputForm(changeFormat = false) {
    const hdrEntry = control("export-format-hdr");
    const hdrSource = pendingExport?.hdrSource && !pendingExport.namedSet && pendingExport.scope === "current";
    if (hdrEntry) hdrEntry.hidden = !hdrSource;
    if (!hdrSource && pendingExport?.format === "heif10") {
      pendingExport.format = "png";
      for (const node of doc.querySelectorAll('input[name="export-format"]')) {
        node.checked = node.value === "png";
      }
      changeFormat = true;
    }
    const format = pendingExport?.format ?? radioValue("export-format", "png");
    const cap = capabilities.find((item) => item.format === format);
    const defaults = buildEncodeSpec(format);
    for (const node of doc.querySelectorAll('input[name="export-format"]') ?? []) {
      const supported = capabilities.find((item) => item.format === node.value);
      node.disabled = supported?.available === false && node.value !== format;
    }
    const reset = [];
    for (const [key, choices, text] of [
      ["depth", cap?.depths, "位深"], ["color", cap?.colors, "色彩"], ["background", cap?.backgrounds, "背景"],
    ]) {
      const node = control(`export-${key}`);
      if (!node) continue;
      if (choices && !choices.includes(node.value) && changeFormat) {
        node.value = choices.includes(defaults[key]) ? defaults[key] : choices[0];
        reset.push(text);
      }
      if (!node.value) node.value = defaults[key];
      node.disabled = format === "heif10";
      for (const option of node.options ?? []) option.disabled = choices && !choices.includes(option.value);
    }
    if (control("export-quality")) control("export-quality").disabled = cap?.quality === false;
    if (control("export-compression")) control("export-compression").disabled = cap?.compression === false;
    if (control("export-format-note")) control("export-format-note").textContent = [
      cap?.available === false ? "此主机无法编码该格式" : cap?.note,
      reset.length ? `已按格式调整${reset.join("、")}` : "",
    ].filter(Boolean).join("。");
    if (control("export-custom-values")) control("export-custom-values").hidden = !value("export-custom-size");
    if (control("export-size-height")) control("export-size-height").hidden = value("export-custom-size") !== "fitBox";
    if (control("export-watermark-settings")) control("export-watermark-settings").hidden = !value("export-watermark").trim();
    if (control("export-preview-region")) control("export-preview-region").hidden = !checked("export-preview-actual");
  }

  function exportRequest(captured, settings) {
    if (captured.namedSet) {
      return {
        workspaceId: captured.workspaceId ?? "", currentPhotoId: captured.currentId ?? "",
        activationId: 0, baseRevision: 0, scope: { scope: "all" },
        format: captured.format, size: settings.size, targetDir: captured.chosenDir,
        ...settings.options,
      };
    }
    return captured.scope === "current"
      ? buildExportRequest(captured, "current", captured.format, settings.size, captured.chosenDir, settings.options)
      : manifest && buildManifestExportRequest(manifest, captured.format, settings.size, captured.chosenDir, settings.options);
  }

  function explainExport(reason) {
    const labels = {
      "export.target_exists": "同名文件已存在，已跳过",
      "export.size.format_limit": "尺寸超出格式支持范围",
      "export.size.invalid": "请输入有效尺寸",
      "export.watermark.text": "水印支持英文字母、数字和常用 ASCII 标点",
      "export.watermark.size": "成片太小，无法放下水印",
      "export.watermark.invalid": "请检查水印大小与不透明度",
      "export.output.combination": "当前格式不支持所选位深、色彩、背景或质量",
      "export.codec.unavailable": "此主机无法编码该格式",
      "export.hdr.single_only": "请从修图工作区单独导出此 HDR 版本",
      "export.hdr.blocked": "此 HDR 版本的输入不可用",
      "export.privacy.unsupported": "当前格式无法保留拍摄参数，请更改元数据设置或选其他格式",
      "target_directory": "目标文件夹不可用",
      "export.review_changed": "清单已变化，请重新核对",
    };
    const text = String(reason ?? "");
    return Object.entries(labels).find(([code]) => text.endsWith(code))?.[1] ?? text;
  }

  function refreshReview() {
    const token = ++reviewIntent;
    clearTimeout(reviewTimer);
    review = null;
    const box = control("export-reviewed-plan");
    if (box) {
      box.hidden = !pendingExport?.chosenDir;
      box.textContent = box.hidden ? "" : "正在核对成片计划…";
    }
    refreshStart();
    const captured = pendingExport;
    if (!captured?.chosenDir || preparingIntent) return;
    const settings = exportOptions();
    const req = exportRequest(captured, settings);
    if (!req) return;
    reviewTimer = setTimeout(async () => {
      try {
        const result = await invoke("prod_export_preflight", { req, output: settings.output, namedSet: captured.namedSet });
        if (token !== reviewIntent || captured !== pendingExport) return;
        const valid = result.rows.filter((row) => !row.reason).length;
        review = { ...result, req, valid };
        if (box) {
          box.hidden = false;
          box.textContent = result.rows.map((row) =>
            `${row.name} → ${row.fileName}${row.dimensions ? ` · ${row.dimensions.join(" × ")}` : ""}${row.reason ? ` · ${explainExport(row.reason)}` : ""}`,
          ).join("\n");
        }
        updateNote();
      } catch (error) {
        if (token === reviewIntent && box) box.textContent = explainExport(error?.message ?? error);
      } finally {
        if (token === reviewIntent) refreshStart();
      }
    }, 70);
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
    if (pendingExport.namedSet) {
      el.note.textContent = `按组图顺序导出 ${pendingExport.members.length} 张`;
      el.start.textContent = "导出";
    } else if (manifest) {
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
    if (review) {
      el.start.textContent = `导出 ${review.valid} 张`;
      const skipped = review.rows.length - review.valid;
      if (skipped) el.note.textContent += `。将跳过 ${skipped} 项，原因见清单。`;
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
    const processable = pendingExport.members?.length ?? (summary ? summary.processable : scopeIds(pendingExport, pendingExport.scope).length);
    el.start.disabled = processable === 0
      || !pendingExport.chosenDir
      || !review?.valid
      || preparingIntent !== 0
      || (!pendingExport.namedSet && pendingExport.scope !== "current" && !manifest);
  }

  function retireIntent() {
    clearTimeout(hdrPreviewTimer);
    if (pendingExport?.format === "heif10") void invoke("prod_edr_hide", { keepProbe: false }).catch(() => {});
    previewToken += 1;
    reviewIntent += 1;
    clearTimeout(reviewTimer);
    review = null;
    nextPreview = null;
    const previous = pendingExport;
    manifest = null;
    pendingExport = null;
    preparingIntent = 0;
    pickIntent += 1;
    if (previous && previous.scope !== "current" && !previous.namedSet) {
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
      updatePreviewRows();
      void refreshPreview();
      updateNote();
    } catch (error) {
      if (intent === exportIntent) fail(error?.message || String(error));
    } finally {
      if (intent === exportIntent) {
        preparingIntent = 0;
        refreshReview();
      }
    }
  }

  let previewToken = 0;

  function updatePreviewRows() {
    const select = control("export-preview-row");
    if (!select) return;
    const rows = pendingExport?.members?.map((member) => ({
      photoId: member.memberId, name: member.displayName,
      variantName: member.variantId ? "指定版本" : "原片",
    })) ?? manifest?.rows.filter((row) => row.kind !== "unavailable") ?? [];
    const selected = select.value;
    select.replaceChildren();
    for (const row of rows) {
      const option = doc.createElement("option");
      option.value = row.photoId;
      option.textContent = row.variantName ? `${row.name} · ${row.variantName}` : row.name;
      select.appendChild(option);
    }
    select.value = rows.find((row) => row.photoId === selected)?.photoId ?? rows[0]?.photoId ?? "";
    select.hidden = !rows.length;
  }

  function refreshPreview() {
    clearTimeout(hdrPreviewTimer);
    const token = ++previewToken;
    if (!el.preview || !pendingExport) return;
    const photoId = pendingExport.scope === "current" ? pendingExport.currentId : value("export-preview-row");
    if (!photoId) {
      el.preview.hidden = true;
      return;
    }
    const actual = checked("export-preview-actual");
    const density = doc.defaultView?.devicePixelRatio || 1;
    const viewport = el.previewCanvas?.parentElement?.getBoundingClientRect?.();
    const region = actual ? [
      Math.max(0, Math.floor(Number(value("export-preview-x")) || 0)),
      Math.max(0, Math.floor(Number(value("export-preview-y")) || 0)),
      Math.max(1, Math.floor((viewport?.width || 320) * density)),
      Math.max(1, Math.floor((viewport?.height || 220) * density)),
    ] : null;
    const { size, output } = exportOptions();
    if (pendingExport.hdrSource) {
      void invoke("prod_edr_hide", { keepProbe: output.encode.format === "heif10" }).catch(() => {});
    }
    el.preview.hidden = false;
    el.previewNote.textContent = "正在生成成片预览…";
    nextPreview = { token, actual, density, args: {
      photoId, revision: pendingExport.baseRevision, manifestId: manifest?.manifestId,
      size, output, namedSet: pendingExport.namedSet, view: { clip: checked("export-preview-clip"), region },
    } };
    if (!previewRunning) void runPreview();
  }

  async function runPreview() {
    const request = nextPreview;
    if (!request) return;
    nextPreview = null;
    previewRunning = true;
    const current = () => request.token === previewToken && !el.dialog.hidden;
    try {
      const hdr = request.args.output.encode.format === "heif10";
      const nativeKey = `export:${request.token}`;
      let headroom = null;
      if (hdr && !request.args.view.clip) {
        const caps = await invoke("prod_edr_capabilities", { probe: true }).catch(() => null);
        if (!current()) return;
        if (caps?.currentHeadroom > 1) headroom = caps.currentHeadroom;
      }
      request.args.view.edrHeadroom = headroom;
      request.args.nativeKey = nativeKey;
      const packet = new Uint8Array(await invoke("prod_export_row_preview", request.args));
      if (!current()) return;
      const header = new DataView(packet.buffer, packet.byteOffset, 8);
      const width = header.getUint32(0, true);
      const height = header.getUint32(4, true);
      const blob = new Blob([packet.subarray(8)], { type: "image/png" });
      const url = URL.createObjectURL(blob);
      try {
        const img = new Image();
        img.src = url;
        await img.decode();
        if (!current()) return;
        const p3 = request.args.output.encode.color === "displayP3";
        const p3Screen = doc.defaultView?.matchMedia?.("(color-gamut: p3)").matches;
        const canvas = el.previewCanvas;
        // The first context fixes canvas gamut. Keep a separate canvas for the selected gamut when it changes.
        const gamut = p3 && p3Screen ? "display-p3" : "srgb";
        if (canvas.dataset.gamut && canvas.dataset.gamut !== gamut && canvas.cloneNode) {
          const replacement = canvas.cloneNode(false);
          canvas.replaceWith(replacement);
          el.previewCanvas = replacement;
        }
        const surface = el.previewCanvas;
        surface.dataset.gamut = gamut;
        const ctx = surface.getContext("2d", { colorSpace: gamut });
        surface.width = img.naturalWidth;
        surface.height = img.naturalHeight;
        surface.style.width = request.actual ? `${img.naturalWidth / request.density}px` : "";
        surface.style.height = request.actual ? `${img.naturalHeight / request.density}px` : "";
        ctx.drawImage(img, 0, 0);
        surface.hidden = false;
        let native = false;
        if (headroom) {
          const rect = surface.getBoundingClientRect();
          if (rect.width > 0 && rect.height > 0 && current()) {
            native = await invoke("prod_edr_present", {
              key: nativeKey, headroom,
              rect: { x: rect.left, y: rect.top, width: rect.width, height: rect.height },
            }).catch(() => false);
          }
          if (!current()) return;
        }
        if (hdr && !native) void invoke("prod_edr_hide", { keepProbe: true }).catch(() => {});
        el.previewMeta.textContent = `${hdr ? "HDR HEIC · BT.2020 PQ · 10 位" : `${p3 ? "Display P3" : "sRGB"} · SDR`} · ${width} × ${height}`;
        el.previewNote.textContent = [
          request.actual ? "100% 局部" : "适窗预览",
          p3 && !p3Screen ? "当前屏幕按 sRGB 显示" : "",
          hdr ? (native ? "原生 EDR" : "HDR 成片 · SDR 模拟") : "",
          lossyPreviewNote(request.args.output.encode.format),
        ].filter(Boolean).join(" · ");
        if (hdr && !request.args.view.clip) {
          const onScreen = async () => {
            if (!current()) return;
            const caps = await invoke("prod_edr_capabilities", { probe: true }).catch(() => null);
            if (!current()) return;
            if (Math.abs((caps?.currentHeadroom ?? 1) - (headroom ?? 1)) > 0.01) refreshPreview();
            else hdrPreviewTimer = setTimeout(onScreen, 650);
          };
          hdrPreviewTimer = setTimeout(onScreen, 650);
        }
      } finally {
        URL.revokeObjectURL(url);
      }
    } catch (error) {
      if (current()) {
        el.previewNote.textContent = request.actual
          ? "100% 局部无法生成，可关闭 100% 返回适窗。"
          : `成片预览无法生成。 ${explainExport(error?.message ?? error)}`;
      }
    } finally {
      previewRunning = false;
      if (nextPreview) void runPreview();
    }
  }

  /** V4-05/2.4：正式单张导出按钮与 ⌘E 共用同一异步结算入口。先过确认结算闸口，再捕获预检上下文。 */
  async function requestOpenExport(named = null, returnToSet = null) {
    if (!named && beforeOpenExport) {
      let verdict = null;
      try {
        verdict = await beforeOpenExport();
      } catch (error) {
        fail(error?.message ?? String(error));
        return;
      }
      if (!verdict?.proceed) {
        if (verdict?.message) fail(verdict.message);
        return;
      }
    }
    openExportDialog(named, returnToSet);
  }

  function openExportDialog(named = null, returnToSet = null) {
    try {
      if (pendingExport) retireIntent();
      refreshPresetList();
      const context = readExportContext();
      if (!named?.setId && !context.sessionToken) throw new Error("service.session.none");
      const captured = openExportContext(context);
      const scope = named?.setId ? "all" : radioValue("export-scope", "current");
      const intent = exportIntent + 1;
      exportIntent = intent;
      pickIntent += 1;
      pendingExport = {
        ...captured,
        hdrSource: Boolean(context.doc?.hdr && !context.doc.hdr.blocked),
        sourceDir: context.sourceDir || null,
        format: radioValue("export-format", "png"),
        scope,
        intent,
        // UI03 D3：新开面板不继承上次目录；关面板作废意图。
        chosenDir: null,
        ...(named?.setId ? {
          namedSet: { setId: named.setId, revision: named.revision },
          members: named.members, returnToSet,
        } : {}),
      };
      manifest = null;
      preparingIntent = 0;
      submitting = false;
      if (el.location) {
        el.location.hidden = true;
        el.location.textContent = "";
      }
      renderManifest(null);
      updatePreviewRows();
      syncOutputForm();
      void invoke("prod_export_capabilities").then((items) => {
        capabilities = items ?? [];
        if (intent === exportIntent) syncOutputForm();
      }).catch(() => {});
      const setLabel = control("export-named-set");
      if (setLabel) {
        setLabel.hidden = !pendingExport.namedSet;
        setLabel.textContent = named?.displayName ?? "";
      }
      const group = Boolean(captured.workspaceId);
      for (const item of ["current", "selected", "all", "stars"]) {
        const scopeEl = doc.getElementById(`export-scope-${item}`);
        if (scopeEl) {
          scopeEl.disabled = Boolean(pendingExport.namedSet) || (!group && item !== "current");
          const label = scopeEl.closest?.("label");
          if (label) label.hidden = Boolean(pendingExport.namedSet);
        }
      }
      const count = scopeIds(captured, "selected").length;
      const selectedEl = doc.getElementById("export-scope-selected");
      const selectedCountEl = doc.getElementById("export-scope-selected-count");
      if (selectedEl) selectedEl.disabled = Boolean(pendingExport.namedSet) || count === 0;
      if (selectedCountEl) selectedCountEl.textContent = `所选 ${count} 张`;
      const allCountEl = doc.getElementById("export-scope-all-count");
      if (allCountEl) allCountEl.textContent = `整组 ${captured.entries.length} 张`;
      // C22：零星标不可选「导出星标」，不回退为整组。
      const starsCount = scopeIds(captured, "stars").length;
      const starsEl = doc.getElementById("export-scope-stars");
      const starsCountEl = doc.getElementById("export-scope-stars-count");
      if (starsEl) starsEl.disabled = Boolean(pendingExport.namedSet) || starsCount === 0;
      if (starsCountEl) starsCountEl.textContent = `星标 ${starsCount} 张`;
      updateNote();
      refreshStart();
      el.dialog.hidden = false;
      onDialogOpen?.(el.dialog);
      clearError();
      // C32-03：没有旧批时也必须能查看和发起核对；打开面板即只读列一次未闭环项。
      void refreshReconcile().catch(() => {});
      void refreshPreview();
      if (!pendingExport.namedSet && scope !== "current") void prepareManifest(intent, pendingExport, scope);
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
    const damaged = result.damaged ?? [];
    const readError = result.readError ?? null;
    if (items.length === 0 && damaged.length === 0 && !readError) {
      el.reconcile.hidden = true;
      return;
    }
    el.reconcile.hidden = false;
    const label = { settling: "正在落定", published: "已确认发布", needs_review: "待核对" };
    const lines = items.map((item) => {
      const when = item.publishedAt ? ` · ${new Date(item.publishedAt * 1000).toLocaleString()}` : "";
      const where = item.path ? ` · ${item.path}` : "";
      const why = item.reason ? `（${item.reason}）` : "";
      return `${item.fileName}：${label[item.status] ?? item.status}${when}${where}${why}`;
    });
    if (readError) lines.push(`发布记录读取受阻：${readError}；修复访问条件后可重新核对`);
    if (damaged.length) lines.push(`损坏记录 ${damaged.length} 项：${damaged.join("、")}；其余健康项照常显示`);
    if (el.reconcileText) el.reconcileText.textContent = `发布核对：\n${lines.join("\n")}`;
    const reviewable = Boolean(readError)
      || damaged.length > 0
      || items.some((item) => item.status === "needs_review" && !item.inFlight);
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
        let defaultPath = captured.chosenDir || captured.sourceDir || undefined;
        if (!captured.chosenDir) {
          const remembered = await invoke("prod_export_directory_default").catch(() => null);
          if (remembered?.path) {
            defaultPath = remembered.path;
            if (!remembered.available) status("上次确认的目录当前不可用，请重新选择文件夹");
          }
        }
        chosen = await invoke("plugin:dialog|open", {
          options: {
            title: "选择导出文件夹",
            directory: true,
            multiple: false,
            defaultPath,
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
      (!captured.namedSet && exportContextStale(captured, readExportContext()))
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
    refreshReview();
    el.pickDir?.focus?.();
    clearError();
  }

  /** UI03 D3/T07：第二步明确提交已展示的清单与目录；只调用一次正式入口。 */
  async function submitExport() {
    const captured = pendingExport;
    if (!captured || submitting) return;
    const scope = captured.scope;
    if (!captured.chosenDir || preparingIntent !== 0 || !review?.valid) {
      status("请先选择文件夹并等待清单就绪");
      return;
    }
    if (!captured.namedSet && !canSubmitExport(captured, readExportContext(), captured.chosenDir)) {
      status("会话已变：请重新打开导出面板");
      return;
    }
    submitting = true;
    refreshStart();
    try {
      const batch = await invoke("prod_export_begin", { req: review.req, preflightId: review.id });
      adoptBatch(batch);
      status(`导出${formatScope(scope)} ${batch.items.length} 张 → ${captured.chosenDir}`);
      clearError();
      el.dialog.hidden = true;
      onDialogClose?.();
      pendingExport = null;
      captured.returnToSet?.();
      manifest = null;
      renderManifest(null);
      pickIntent += 1;
    } catch (error) {
      if (String(error?.message ?? error).includes("stale")) {
        if (!captured.namedSet && scope !== "current") void prepareManifest(captured.intent, captured, scope);
        else refreshReview();
      }
      fail(explainExport(error?.message ?? error));
    } finally {
      submitting = false;
      refreshStart();
    }
  }

  /** UI03 D3：取消当前草案并关面板；迟到的选址／清单回执不得复活。 */
  function closeDialog() {
    const returnToSet = pendingExport?.returnToSet;
    retireIntent();
    el.dialog.hidden = true;
    onDialogClose?.();
    status("已取消导出：未写任何文件");
    if (returnToSet) returnToSet();
    else doc.getElementById("export-open")?.focus?.();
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
    setValue("export-custom-size", settings.customSize ?? (settings.maxEdge ? "longEdge" : ""));
    setValue("export-size-height", settings.height ?? 1080);
    setChecked("export-upscale", settings.upscale);
    for (const key of ["depth", "color", "background", "quality", "compression", "watermark"]) {
      setValue(`export-${key}`, settings[key]);
    }
    setChecked("export-sharpen", settings.sharpen);
    setValue("export-watermark-corner", settings.watermarkCorner ?? "bottomRight");
    setValue("export-watermark-size", settings.watermarkSize ?? 7);
    setValue("export-watermark-opacity", settings.watermarkOpacity ?? 70);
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
    settingsChanged();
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
      maxEdge: value("export-custom-size") ? edge : "",
      ...exportOptions().output.encode,
      customSize: value("export-custom-size"),
      height: value("export-size-height"),
      upscale: checked("export-upscale"),
      sharpen: checked("export-sharpen"),
      watermark: value("export-watermark"),
      watermarkCorner: value("export-watermark-corner"),
      watermarkSize: value("export-watermark-size"),
      watermarkOpacity: value("export-watermark-opacity"),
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

  function renamePreset() {
    const from = value("export-preset-list");
    const name = value("export-preset-name").trim();
    const presets = loadExportPresets(presetStorage());
    const renamed = renameExportPreset(presets, from, name);
    if (renamed === presets) {
      status("请输入未使用的新预设名");
      return;
    }
    saveExportPresets(renamed, presetStorage());
    refreshPresetList();
    setValue("export-preset-list", name);
  }

  function settingsChanged(changeFormat = false) {
    if (!pendingExport) return;
    syncOutputForm(changeFormat);
    updateNote();
    refreshReview();
    void refreshPreview();
  }

  function bindButtons() {
    if (buttonsBound) return;
    buttonsBound = true;
    const refreshHdrLayout = () => {
      if (pendingExport?.format === "heif10" && !el.dialog.hidden) refreshPreview();
    };
    el.dialog?.addEventListener?.("scroll", refreshHdrLayout, true);
    doc.defaultView?.addEventListener?.("resize", refreshHdrLayout);
    doc.getElementById("export-open").addEventListener("click", () => { void requestOpenExport(); });
    // V4-05/2.4：⌘E 与导出按钮共用同一异步结算入口；输入框、已打开的导出面板与其他弹窗不接管。
    doc.defaultView?.addEventListener?.("keydown", (event) => {
      if (!(event.metaKey || event.ctrlKey) || event.shiftKey || event.altKey) return;
      if (String(event.key).toLowerCase() !== "e") return;
      const target = event.target;
      const tag = target?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || target?.isContentEditable) return;
      if (el.dialog && !el.dialog.hidden) return;
      if (canRequestOpen && !canRequestOpen()) return;
      event.preventDefault();
      void requestOpenExport();
    });
    doc.getElementById("export-cancel").addEventListener("click", closeDialog);
    doc.getElementById("export-dismiss")?.addEventListener("click", closeDialog);
    doc.getElementById("export-preset-apply")?.addEventListener("click", applyPreset);
    doc.getElementById("export-preset-save")?.addEventListener("click", savePreset);
    control("export-preset-rename")?.addEventListener("click", renamePreset);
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
        refreshReview();
      }
    });
    bindRadio("export-format", () => {
      if (!pendingExport) return;
      pendingExport.format = radioValue("export-format", "png");
      settingsChanged(true);
    });
    bindRadio("export-size", () => {
      setValue("export-custom-size", "");
      settingsChanged();
    });
    bindRadio("export-naming", () => settingsChanged());
    for (const id of [
      "custom-size", "max-edge", "size-height", "upscale", "color", "depth", "background",
      "quality", "compression", "sharpen", "watermark", "watermark-corner", "watermark-size",
      "watermark-opacity", "naming-prefix", "privacy-shutter", "privacy-aperture", "privacy-iso", "privacy-focal",
    ]) {
      control(`export-${id}`)?.addEventListener("change", () => settingsChanged());
    }
    for (const id of ["preview-actual", "preview-clip", "preview-row", "preview-x", "preview-y"]) {
      control(`export-${id}`)?.addEventListener("change", () => {
        syncOutputForm();
        void refreshPreview();
      });
    }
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
    listen("prod-display-change", () => { if (pendingExport) void refreshPreview(); });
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
    requestOpenExport,
    submitExport,
    refreshBatch,
    refreshReconcile,
    renderReconcile,
    get batch() { return currentBatch; },
    get manifest() { return manifest; },
    get intent() { return exportIntent; },
  };
}
