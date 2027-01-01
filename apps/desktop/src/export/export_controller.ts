// FIX04 D1 / FIX05 D2 · C11 导出面板控制器。
// pendingExport / manifest / 意图号只属于本控制器；页面只提供只读上下文快照。
// 原生选址期间的迟到回执先核对原意图，才能碰 UI 或发命令。
// V4-11：迁移为严格 TypeScript；入口、范围投影与 IPC 请求从这里统一发出。
import {
  findExportPreset,
  loadExportPresets,
  removeExportPreset,
  renameExportPreset,
  saveExportPresets,
  upsertExportPreset,
} from "./export_presets.js";
import type { ExportPresetSettings, PresetStorage } from "./export_presets.js";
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
import type {
  ExportBatchView,
  ExportCapturedContext,
  ExportManifestRowView,
  ExportManifestView,
  ExportScopeName,
  ExportContextInput,
} from "./export_ui.js";
import {
  buildCullingExportPlan,
  buildCullingExportRequest,
  buildCullingManifestRequest,
  cullingManifestStale,
  defaultCullingExportScope,
} from "./export_culling.js";
import type {
  CullingExportInput,
  CullingExportPlan,
  CullingExportScope,
  CullingManifestCapture,
  CullingManifestView,
} from "./export_culling.js";
import {
  buildPhotoSetExportRequest,
  buildPhotoSetManifestRequest,
  photoSetManifestStale,
} from "./export_photo_set.js";
import type { PhotoSetManifestView } from "./export_photo_set.js";
import {
  watermarkSaveRequest,
  watermarkToFormFields,
  type NamedWatermarkRecord,
} from "./named_watermarks.js";
import {
  clampUnit,
  createExportObservationMemory,
  entryFromMeta,
  framePercent,
  moveRegionBy,
  normalizeHandoff,
  normalizedCenter,
  previewObservationMeta,
  reconcileEntryGeometry,
  regionForCoords,
  regionForTarget,
} from "./export_observation.js";
import type {
  ExportHandoffView,
  ExportPreviewMetaView,
  Rect4,
} from "./export_observation.js";
import { exportColorStatus } from "../develop/color_status.js";
import {
  acceptExportDiagnostics,
  decodeDiagnosticsPacket,
  formatTargetSample,
  formatTargetStats,
  legendItems,
  overlayPixels,
  selectionAny,
  selectionKey,
} from "../shared/diagnostics_view.js";
import type {
  DiagnosticSelectionView,
  DiagnosticsMetaView,
} from "../shared/diagnostics_view.js";

type InvokeFn = (command: string, args?: Record<string, unknown>) => Promise<any>;
type ListenFn = (event: string, handler: (event: { payload: any }) => void) => unknown;

interface ControlEl extends HTMLElement {
  value?: string;
  checked?: boolean;
  disabled?: boolean;
  options?: ArrayLike<{ value: string; disabled?: boolean }>;
}

export interface NamedSetArg {
  setId: string;
  revision: number;
  displayName?: string;
}

export interface ExportCapability {
  format: string;
  depths?: string[];
  colors?: string[];
  backgrounds?: string[];
  quality?: boolean;
  compression?: boolean;
  available?: boolean;
  note?: string;
}

export interface ReviewRow {
  photoId: string;
  name: string;
  fileName: string;
  dimensions: number[] | null;
  reason: string | null;
  revision?: number | null;
  variantId?: string | null;
  variantName?: string | null;
  kind?: string | null;
  target?: string | null;
  changed?: boolean;
  change?: string | null;
  excluded?: boolean;
}

export interface ExportReview {
  id: number;
  rows: ReviewRow[];
}

interface PendingExport extends ExportCapturedContext {
  hdrSource: boolean;
  sourceDir: string | null;
  format: string;
  scope: ExportScopeName;
  intent: number;
  chosenDir: string | null;
  returnToSet?: ((batch?: unknown) => void) | null;
  /** V4-11：命名组图来源；按组 ID 与组修订从档库读取全组清单。 */
  photoSet?: { setId: string; revision: number; displayName: string };
  /** V4-11：选片纯浏览来源；与编辑器来源共用面板控件，但清单与预检走选片协议。 */
  culling?: {
    input: CullingExportInput;
    scope: CullingExportScope;
    includeHidden: boolean;
    orderedPhotoIds: string[];
  };
}

interface ReviewState extends ExportReview {
  req: Record<string, unknown>;
  valid: number;
}

interface ExportSettings {
  options: ReturnType<typeof buildExportOptions>;
  size: unknown;
  output: {
    encode: ReturnType<typeof buildEncodeSpec>;
    sharpen: boolean;
    watermark: {
      text: string;
      corner: string;
      relativeSizePermille: number;
      opacity: number;
    } | null;
  };
}

export interface ExportControllerDeps {
  document: Document;
  invoke: InvokeFn;
  listen: ListenFn;
  readExportContext: () => ExportContextInput;
  /** V4-12/9：当前显示环境目标/代次与回退原因（屏幕配置变化时刷新）。 */
  readDisplayState?: (() => {
    target?: string | null;
    generation?: number | null;
    fallbackReason?: string | null;
    snapshot?: unknown;
  }) | null;
  beforeOpenExport?: (() => Promise<{ proceed?: boolean; message?: string } | null | undefined>) | null;
  canRequestOpen?: (() => boolean) | null;
  status: (text: string) => void;
  clearError: () => void;
  fail: (message: string) => void;
  onDialogOpen?: (dialog: HTMLElement) => void;
  onDialogClose?: () => void;
  onBatchRefresh?: (batch: ExportBatchView) => void;
  onReconcile?: () => void;
  onBatchFailure?: (batchId: number | null | undefined) => void;
}

interface ReconcileView {
  available?: boolean;
  items?: Array<{
    fileName?: string;
    status?: string;
    inFlight?: boolean;
    publishedAt?: number | null;
    path?: string | null;
    reason?: string | null;
  }>;
  damaged?: string[];
  readError?: string | null;
}

export function createExportController({
  document: doc,
  invoke,
  listen,
  readExportContext,
  readDisplayState = null,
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
}: ExportControllerDeps) {
  const control = (id: string): ControlEl | null => doc.getElementById(id) as ControlEl | null;
  const must = (id: string): ControlEl => control(id) as ControlEl;
  const el = {
    dialog: must("export-dialog"),
    scopeBar: control("export-scope-bar"),
    note: must("export-note"),
    location: must("export-location"),
    locationText: control("export-location-text"),
    pickDir: must("export-pick-dir"),
    useDefault: control("export-use-default") as HTMLButtonElement | null,
    task: must("export-task"),
    taskText: must("export-task-text"),
    progress: must("export-task-progress") as unknown as HTMLProgressElement,
    start: must("export-start") as HTMLButtonElement,
    preview: control("export-preview"),
    previewPane: control("export-preview-pane"),
    previewNav: control("export-preview-nav"),
    prev: control("export-prev") as HTMLButtonElement | null,
    next: control("export-next") as HTMLButtonElement | null,
    position: control("export-position"),
    rowName: control("export-row-name"),
    rowVersion: control("export-row-version"),
    rowOutput: control("export-row-output"),
    previewCanvas: control("export-preview-canvas") as HTMLCanvasElement | null,
    previewMeta: must("export-preview-meta"),
    previewNote: must("export-preview-note"),
    previewBlocked: control("export-preview-blocked"),
    previewActions: control("export-preview-actions"),
    previewRetry: control("export-preview-retry") as HTMLButtonElement | null,
    previewFit: control("export-preview-fit") as HTMLButtonElement | null,
    previewCancel: control("export-preview-cancel") as HTMLButtonElement | null,
    previewX: control("export-preview-x") as HTMLInputElement | null,
    previewY: control("export-preview-y") as HTMLInputElement | null,
    minimap: control("export-preview-minimap"),
    minimapStage: control("export-preview-minimap-stage"),
    minimapCanvas: control("export-preview-minimap-canvas") as HTMLCanvasElement | null,
    minimapFrame: control("export-preview-minimap-frame") as HTMLElement | null,
    minimapNote: control("export-preview-minimap-note"),
    colorViewing: control("export-color-viewing"),
    colorPresentation: control("export-color-presentation"),
    colorTarget: control("export-color-target"),
    diagExposure: control("export-diag-exposure"),
    diagGamut: control("export-diag-gamut"),
    diagPick: control("export-diag-pick"),
    diagLegend: control("export-diag-legend"),
    diagStats: control("export-diag-stats"),
    diagSample: control("export-diag-sample"),
    fileRows: control("export-file-rows"),
    fileCount: control("export-file-count"),
    presetNote: control("export-preset-note"),
    changedActions: control("export-changed-actions"),
    changedNote: control("export-changed-note"),
    excludeChangedBtn: control("export-exclude-changed") as HTMLButtonElement | null,
    reconcile: must("export-reconcile"),
    reconcileText: must("export-reconcile-text"),
    reconcileRun: control("export-reconcile-run") as HTMLButtonElement | null,
  };

  let pendingExport: PendingExport | null = null;
  let manifest: (ExportManifestView & { manifestId: number }) | null = null;
  let exportIntent = 0;
  let preparingIntent = 0;
  let pickIntent = 0;
  let currentBatch: ExportBatchView | null = null;
  let cullingPlan: CullingExportPlan | null = null;
  let cullingOrigin: { scrollTop: number; returnFocus: HTMLElement | null } | null = null;
  let progressTimer: ReturnType<typeof setTimeout> | null = null;
  let hideProgress: ReturnType<typeof setTimeout> | null = null;
  let submitting = false;
  let buttonsBound = false;
  let eventsBound = false;
  let capabilities: ExportCapability[] = [];
  // V4-21/任务2：具名文字水印（档库具名资源）；装载挂代次，重开面板刷新。
  let namedWatermarks: NamedWatermarkRecord[] = [];
  let namedWatermarkSeq = 0;
  let savingWatermark = false;
  let review: ReviewState | null = null;
  let reviewIntent = 0;
  let reviewTimer: ReturnType<typeof setTimeout> | null = null;
  let previewRunning = false;
  let nextPreview: {
    token: number;
    actual: boolean;
    density: number;
    tag: string;
    rowKey: string;
    source: "fit" | "focus" | "explicit";
    target?: [number, number];
    region?: Rect4 | null;
    specKey: string;
    displayGeneration: number;
    diagSelection: DiagnosticSelectionView;
    diagSample: [number, number] | null;
    diagRequested: boolean;
    diagScope: string;
    checkView: boolean;
    args: Record<string, any>;
  } | null = null;
  let hdrPreviewTimer: ReturnType<typeof setTimeout> | null = null;
  let currentRowIndex = 0;
  let reviewError: string | null = null;
  let formatNotice = "";
  let excludeChanged = false;
  let defaultCandidate: string | null = null;
  let submitFlight: { captured: PendingExport; closed: boolean } | null = null;
  let submitUncertain = false;
  let blockedReviewId: number | null = null;
  let previewState: "idle" | "loading" | "ready" | "failed" = "idle";
  let nativePresented = false;
  // V4-12/8：面板会话内的逐行观察点、定位图与当前实际区域。
  const previewMemory = createExportObservationMemory();
  const minimapCache = new Map<string, { bindingSha256: string; canvas: HTMLCanvasElement }>();
  let panelHandoff: ExportHandoffView | null = null;
  let previewMeta: ExportPreviewMetaView | null = null;
  let previewMetaSpecKey = "";
  let activeSpecKey = "";
  let currentActualRegion: Rect4 | null = null;
  let nextRegionRequest: { region: Rect4; source: "drag" | "coords" | "key" } | null = null;
  let minimapPendingKey: string | null = null;
  let minimapToken = 0;
  let minimapDrag: { pointerId: number } | null = null;
  let previewNotice = "";
  // V4-12/9：导出面板的原生 EDR 所有权、显示代次与呈现回执。
  let panelOwner = "";
  let panelOwnerSeq = 0;
  let exportDisplayUpdating = false;
  let lastNativeHeadroom: number | null = null;
  let lastExportPresentation: "hdr" | "simulated" | "sdr" | null = null;
  // V4-12/10–11：导出目标诊断开关、图例、目标统计与只读取样（默认关闭，不进规格/历史）。
  let exportDiagPick = false;
  let exportDiagPending = false;
  let exportDiagFailed = false;
  let exportDiagData: {
    meta: DiagnosticsMetaView;
    mask: Uint8Array;
    tag: string;
    selection: DiagnosticSelectionView;
    scopeLabel: string;
  } | null = null;
  let exportDiagSampleText = "";
  let exportDiagOverlayCanvas: HTMLCanvasElement | null = null;
  let exportDiagOverlayKey = "";
  let exportDiagNextSample: [number, number] | null = null;
  let previewSurfaceTag = "";
  let timing = {
    openedAt: 0,
    rowsReadyAt: 0,
    previewReadyAt: 0,
    preflightReadyAt: 0,
    lastRowsMs: null as number | null,
    lastPreviewMs: null as number | null,
    lastPreflightMs: null as number | null,
  };

  const nowMs = (): number => (typeof performance !== "undefined" && typeof performance.now === "function"
    ? performance.now()
    : Date.now());

  function resetTiming(): void {
    timing = {
      openedAt: nowMs(),
      rowsReadyAt: 0,
      previewReadyAt: 0,
      preflightReadyAt: 0,
      lastRowsMs: null,
      lastPreviewMs: null,
      lastPreflightMs: null,
    };
  }

  function markRowsReady(): void {
    if (!timing.openedAt) return;
    timing.rowsReadyAt = nowMs();
    timing.lastRowsMs = timing.rowsReadyAt - timing.openedAt;
  }

  function markPreviewReady(): void {
    if (!timing.openedAt || timing.previewReadyAt) return;
    timing.previewReadyAt = nowMs();
    timing.lastPreviewMs = timing.previewReadyAt - timing.openedAt;
  }

  function markPreflightReady(): void {
    if (!timing.openedAt) return;
    timing.preflightReadyAt = nowMs();
    timing.lastPreflightMs = timing.preflightReadyAt - timing.openedAt;
  }

  const value = (id: string, fallback = ""): string => control(id)?.value || fallback;
  const checked = (id: string): boolean => Boolean(control(id)?.checked);
  const setValue = (id: string, next: unknown): void => {
    const node = control(id);
    if (node) node.value = String(next ?? "");
  };
  const setChecked = (id: string, next: unknown): void => {
    const node = control(id);
    if (node) node.checked = Boolean(next);
  };

  function radioValue(name: string, fallback?: string): string | undefined {
    const node = doc.querySelector<HTMLInputElement>(`input[name="${name}"]:checked`);
    return node?.value ?? fallback;
  }

  /** V3-10：从面板控件读取命名/隐私/长边规格。 */
  function exportOptions(): ExportSettings {
    const read = {
      radio: (name: string) => radioValue(name),
      value: (id: string) => (doc.getElementById(id) as ControlEl | null)?.value ?? "",
      checked: (id: string) => (doc.getElementById(id) as ControlEl | null)?.checked === true,
    };
    const options = buildExportOptions(read);
    const sizeChoice = radioValue("export-size", "original");
    const custom = value("export-custom-size");
    const edge = Number(value("export-max-edge"));
    let size: unknown = sizeChoice;
    if (custom) {
      const setting = custom === "fitBox" ? { width: edge, height: Number(value("export-size-height")) }
        : custom === "scalePermille" ? Math.round(edge * 10) : edge;
      size = { custom: { mode: { [custom]: setting }, allowUpscale: checked("export-upscale") } };
    }
    const format = pendingExport?.format ?? radioValue("export-format", "png") ?? "png";
    const defaults = buildEncodeSpec(format);
    const encode = {
      ...defaults,
      depth: value("export-depth", defaults.depth),
      color: value("export-color", defaults.color),
      background: value("export-background", defaults.background),
      quality: Number(value("export-quality", String(defaults.quality))),
      compression: Number(value("export-compression", String(defaults.compression))),
    };
    const text = value("export-watermark").trim();
    const watermark = text ? {
      text, corner: value("export-watermark-corner", "bottomRight"),
      relativeSizePermille: Math.round(Number(value("export-watermark-size", "7")) * 10),
      opacity: Math.round(Number(value("export-watermark-opacity", "70")) * 255 / 100),
    } : null;
    return { options, size, output: { encode, sharpen: checked("export-sharpen"), watermark } };
  }

  /** V4-11：把服务编码能力转成可读的组合说明。 */
  function describeCapability(cap: ExportCapability): string {
    const depth = (cap.depths ?? [])
      .map((item) => (item === "sixteen" ? "16 位" : item === "eight" ? "8 位" : item)).join("/");
    const colors = (cap.colors ?? [])
      .map((item) => (item === "displayP3" ? "Display P3" : item === "srgb" ? "sRGB" : item)).join("/");
    const backgrounds = (cap.backgrounds ?? [])
      .map((item) => (item === "keepAlpha" ? "保留透明" : item === "linearWhite" ? "白底" : item)).join("/");
    const parts: string[] = [];
    if (depth) parts.push(depth);
    if (colors) parts.push(colors);
    if (backgrounds) parts.push(backgrounds);
    if (cap.quality) parts.push("质量");
    if (cap.compression) parts.push("压缩");
    return parts.join(" · ");
  }

  function syncOutputForm(changeFormat = false): void {
    const hdrEntry = control("export-format-hdr");
    const hdrSource = Boolean(pendingExport?.hdrSource && !pendingExport.photoSet && !pendingExport.culling && pendingExport.scope === "current");
    if (hdrEntry) hdrEntry.hidden = !hdrSource;
    let formatResetNote = "";
    if (!hdrSource && pendingExport?.format === "heif10") {
      pendingExport.format = "png";
      for (const node of Array.from(doc.querySelectorAll<HTMLInputElement>('input[name="export-format"]'))) {
        node.checked = node.value === "png";
      }
      changeFormat = true;
      formatResetNote = "HDR HEIC 仅适用于修图工作区单张 HDR，已改回 PNG";
      formatNotice = formatResetNote;
    }
    const format = pendingExport?.format ?? radioValue("export-format", "png") ?? "png";
    const cap = capabilities.find((item) => item.format === format);
    const defaults = buildEncodeSpec(format);
    const unavailableFormats: string[] = [];
    for (const node of Array.from(doc.querySelectorAll<HTMLInputElement>('input[name="export-format"]') ?? [])) {
      const supported = capabilities.find((item) => item.format === node.value);
      const unavailable = supported?.available === false;
      node.disabled = unavailable && node.value !== format;
      const label = node.closest?.("label") as HTMLElement | null;
      if (label) {
        if (unavailable) {
          label.title = "此主机无法编码该格式";
          if (label.dataset) label.dataset.unavailable = "1";
        } else {
          label.title = supported?.note ?? "";
          if (label.dataset) delete label.dataset.unavailable;
        }
      }
      if (unavailable) unavailableFormats.push(node.value.toUpperCase());
    }
    const reset: string[] = [];
    for (const [key, choices, text] of [
      ["depth", cap?.depths, "位深"], ["color", cap?.colors, "色彩"], ["background", cap?.backgrounds, "背景"],
    ] as const) {
      const node = control(`export-${key}`);
      if (!node) continue;
      const current = node.value ?? "";
      if (choices && !choices.includes(current) && changeFormat) {
        node.value = choices.includes(defaults[key]) ? defaults[key] : choices[0];
        reset.push(text);
      }
      if (!node.value) node.value = defaults[key];
      node.disabled = format === "heif10";
      for (const option of Array.from(node.options ?? [])) option.disabled = Boolean(choices && !choices.includes(option.value));
    }
    const quality = control("export-quality");
    if (quality) quality.disabled = cap?.quality === false;
    const compression = control("export-compression");
    if (compression) compression.disabled = cap?.compression === false;
    const formatNote = control("export-format-note");
    if (formatNote) {
      const noteParts: string[] = [];
      if (cap?.available === false) {
        noteParts.push("此主机无法编码该格式（缺少可用编码器），请选择其它格式");
      } else {
        if (cap?.note) noteParts.push(cap.note);
        const combo = cap ? describeCapability(cap) : "";
        if (combo) noteParts.push(`支持：${combo}`);
      }
      if (reset.length) noteParts.push(`已按 ${format.toUpperCase()} 默认规格调整${reset.join("、")}`);
      const notice = formatResetNote || formatNotice;
      if (notice) noteParts.push(notice);
      if (unavailableFormats.length) noteParts.push(`不可用：${unavailableFormats.join("、")}`);
      formatNote.textContent = noteParts.join("。");
    }
    const customValues = control("export-custom-values");
    if (customValues) customValues.hidden = !value("export-custom-size");
    const sizeHeight = control("export-size-height");
    if (sizeHeight) sizeHeight.hidden = value("export-custom-size") !== "fitBox";
    const watermarkSettings = control("export-watermark-settings");
    if (watermarkSettings) watermarkSettings.hidden = !value("export-watermark").trim();
    const previewRegion = control("export-preview-region");
    if (previewRegion) previewRegion.hidden = !checked("export-preview-actual");
    syncExportColorStatus();
  }

  function exportRequest(captured: PendingExport, settings: ExportSettings): Record<string, unknown> | null {
    if (captured.culling) {
      if (!manifest) return null;
      return buildCullingExportRequest(
        manifest as unknown as CullingManifestView,
        cullingCapture(captured),
        captured.culling.orderedPhotoIds,
        captured.format,
        settings.size,
        captured.chosenDir,
        settings.options,
      );
    }
    if (captured.photoSet) {
      if (!manifest) return null;
      return buildPhotoSetExportRequest(
        manifest as unknown as PhotoSetManifestView,
        captured.photoSet,
        captured.format,
        settings.size,
        captured.chosenDir,
        settings.options,
      );
    }
    return captured.scope === "current"
      ? buildExportRequest(captured, "current", captured.format, settings.size, captured.chosenDir, settings.options)
      : manifest && buildManifestExportRequest(manifest, captured.format, settings.size, captured.chosenDir, settings.options);
  }

  function explainExport(reason: unknown): string {
    const labels: Record<string, string> = {
      "export.target_exists": "同名文件已存在，已跳过",
      "export.size.format_limit": "尺寸超出格式支持范围",
      "export.size.invalid": "请输入有效尺寸",
      "export.watermark.text": "水印支持英文字母、数字和常用 ASCII 标点",
      "export.watermark.size": "成片太小，无法放下水印",
      "export.watermark.invalid": "请检查水印大小与不透明度",
      "export.output.combination": "当前格式不支持所选位深、色彩、背景或质量",
      "export.codec.unavailable": "此主机无法编码该格式",
      "export.hdr.unavailable": "此主机无法编码 HDR HEIC，请选择其它格式",
      "export.hdr.single_only": "请从修图工作区单独导出此 HDR 版本",
      "export.hdr.blocked": "此 HDR 版本的输入不可用",
      "export.privacy.unsupported": "当前格式无法保留拍摄参数，请更改元数据设置或选其他格式",
      "target_directory": "目标文件夹不可用",
      "export.review_changed": "清单已变化，请重新核对",
      "export.directory_changed": "目标文件夹已被替换或不可用，请重新选择后核对",
      "queue.directory_changed": "目标文件夹与接纳时不一致，该行未写出，请重新核对目录",
      "export.photo_set": "组图已变化，请重新打开组图后再导出",
      "export.photo_set_variant": "组图成员版本已变化，请重新打开组图后再导出",
      "manifest.revision": "清单中的版本已变化，请重新核对后再导出",
      "manifest.current": "当前照片或版本已变化，请重新核对后再导出",
      "manifest.id": "清单已更新，请重新核对后再导出",
      "manifest.row": "清单已变化，请重新核对后再导出",
      "manifest.scope": "清单范围已变化，请重新核对后再导出",
      "manifest.header": "清单已变化，请重新核对后再导出",
      "manifest.bindings": "清单绑定已变化，请重新核对后再导出",
      "manifest.intent": "清单已更新，请重新核对后再导出",
      "manifest.workspace": "工作区已变化，请重新核对后再导出",
      "manifest.activation": "当前照片已切换，请重新核对后再导出",
      "manifest.consumed": "这份清单已提交，请重新打开导出",
    };
    const text = String(reason ?? "");
    const known = Object.entries(labels).find(([code]) => text.endsWith(code))?.[1];
    if (known) return known;
    if (text.includes("service.budget") || text.includes(".budget.")) {
      return "当前可用资源不足，未能生成这一行成片预览。可稍后重试、回到适窗查看，或按有效计划继续导出。";
    }
    return text;
  }

  function refreshReview(): void {
    const token = ++reviewIntent;
    if (reviewTimer) clearTimeout(reviewTimer);
    review = null;
    reviewError = null;
    excludeChanged = false;
    renderRowNavigation();
    updateNote();
    const captured = pendingExport;
    if (!captured?.chosenDir || preparingIntent) return;
    const settings = exportOptions();
    const req = exportRequest(captured, settings);
    if (!req) return;
    reviewTimer = setTimeout(async () => {
      try {
        const result = await invoke("prod_export_preflight", { req, output: settings.output }) as ExportReview;
        if (token !== reviewIntent || captured !== pendingExport) return;
        const valid = result.rows.filter((row) => !row.reason).length;
        review = { ...result, req, valid };
        reviewError = null;
        markPreflightReady();
        renderRowNavigation();
        updateNote();
      } catch (error: any) {
        if (token === reviewIntent) {
          reviewError = explainExport(error?.message ?? error);
          renderFileRows();
          updateNote();
        }
      } finally {
        if (token === reviewIntent) refreshStart();
      }
    }, 70);
  }

  function bindRadio(name: string, handler: () => void): void {
    const nodes = Array.from(doc.querySelectorAll<HTMLInputElement>(`input[name="${name}"]`) ?? []);
    for (const node of nodes) node.addEventListener("change", handler);
  }

  function exportTaskState(text: string): void {
    el.taskText.textContent = text;
    el.task.dataset.open = text ? "1" : "0";
  }

  function formatScope(scope: string): string {
    return ({ current: "当前", selected: "所选", all: "整组", stars: "星标" } as Record<string, string>)[scope] ?? scope;
  }

  function changeLabel(change?: string | null): string {
    const labels: Record<string, string> = {
      revision: "已变化：版本已推进，请重新核对",
      conflict: "已变化：目标位置出现同名文件",
      conflict_cleared: "已变化：同名冲突已解除",
      reason: "已变化：受阻原因已变",
      name: "已变化：输出名已变",
      size: "已变化：输出尺寸已变",
      added: "新增行，请核对",
      kind: "已变化：来源版本已变",
    };
    return (change && labels[change]) || "已变化，请重新核对";
  }

  interface ExportRowItem {
    key: string;
    name: string;
    kind: string;
    variantName: string | null;
    revision: number | null;
    revisionToken: string | null;
    reason: string | null;
    unavailable: boolean;
  }

  /** V4-11：把当前来源投影成逐张核对的有序行；缺件成员占原序位。 */
  function exportRows(): ExportRowItem[] {
    if (manifest?.rows?.length) {
      return manifest.rows.map((row) => ({
        key: row.photoId,
        name: row.name ?? row.photoId,
        kind: row.kind ?? "",
        variantName: row.variantName
          ?? (row.kind === "noRecord" ? "原片" : row.kind === "archiveConfirmed" ? "已保存版本" : null),
        revision: typeof row.revision === "number" ? row.revision : null,
        revisionToken: row.revisionToken ?? null,
        reason: row.reason ?? null,
        unavailable: row.kind === "unavailable",
      }));
    }
    if (pendingExport?.culling) {
      return (cullingPlan?.items ?? []).map((item) => ({
        key: item.photoId,
        name: item.name,
        kind: "pending",
        variantName: item.side,
        revision: null,
        revisionToken: null,
        reason: item.reason,
        unavailable: item.failed,
      }));
    }
    if (pendingExport && !pendingExport.photoSet && pendingExport.scope === "current" && pendingExport.currentId) {
      const id = pendingExport.currentId;
      const entry = pendingExport.entries.find((item) => item.photoId === id);
      return [{
        key: id,
        name: entry?.name ?? id,
        kind: "currentConfirmed",
        variantName: pendingExport.variant?.variantId ? "当前确认版本" : "当前确认",
        revision: pendingExport.baseRevision,
        revisionToken: pendingExport.variant?.revisionToken ?? null,
        reason: null,
        unavailable: false,
      }];
    }
    return [];
  }

  function expectedRowIdentity(photoId: string): ExportRowItem | null {
    return exportRows().find((row) => row.key === photoId) ?? null;
  }

  /** 重新核对清单后尽量停留在同一行；该行已不在新清单时回到首行。 */
  function setRowsPreservingKey(key: string | null): void {
    const rows = exportRows();
    const index = key ? rows.findIndex((row) => row.key === key) : -1;
    currentRowIndex = index >= 0 ? index : 0;
  }

  function reviewRowFor(key: string): ReviewRow | null {
    return review?.rows.find((row) => row.photoId === key) ?? null;
  }

  /** V4-11：相对上次核对发生变化、需要重新核对或明确排除的行。 */
  function changedReviewRows(): ReviewRow[] {
    return (review?.rows ?? []).filter((row) => row.changed);
  }

  function excludedRowKeys(): string[] {
    if (!excludeChanged) return [];
    return changedReviewRows().map((row) => row.photoId);
  }

  function activeReviewValid(): number {
    if (!review) return 0;
    const excluded = new Set(excludedRowKeys());
    return review.rows.filter((row) => !row.reason && !excluded.has(row.photoId)).length;
  }

  function previewRevisionFor(): number {
    if (!pendingExport) return 0;
    if (pendingExport.culling || pendingExport.photoSet) return 0;
    return pendingExport.baseRevision;
  }

  function renderRowNavigation(): void {
    const rows = exportRows();
    currentRowIndex = rows.length ? Math.min(Math.max(0, currentRowIndex), rows.length - 1) : 0;
    if (el.previewNav) el.previewNav.hidden = rows.length <= 1;
    if (el.prev) el.prev.disabled = currentRowIndex <= 0;
    if (el.next) el.next.disabled = currentRowIndex >= rows.length - 1;
    if (el.position) {
      el.position.textContent = rows.length
        ? `第 ${currentRowIndex + 1} / ${rows.length} 张`
        : "第 0 / 0 张";
    }
    const row = rows[currentRowIndex] ?? null;
    const reviewRow = row ? reviewRowFor(row.key) : null;
    if (el.rowName) el.rowName.textContent = row ? row.name : "";
    if (el.rowVersion) {
      const label = row
        ? (row.unavailable
          ? `不可用：${explainExport(row.reason ?? "source.unavailable")}`
          : [row.variantName, row.revision && row.kind !== "noRecord" ? `第 ${row.revision} 版` : ""].filter(Boolean).join(" · "))
        : "";
      el.rowVersion.textContent = label;
    }
    if (el.rowOutput) {
      const excluded = excludedRowKeys().includes(row?.key ?? "");
      el.rowOutput.textContent = reviewRow?.fileName
        ? `→ ${reviewRow.fileName}${excluded ? "（已排除）" : reviewRow.changed ? "（已变化）" : ""}`
        : "";
    }
    renderFileRows();
  }

  function renderFileRows(): void {
    const rows = exportRows();
    if (el.fileCount) el.fileCount.textContent = rows.length ? `共 ${rows.length} 张` : "";
    const host = el.fileRows;
    if (!host) return;
    host.replaceChildren?.();
    rows.forEach((row, index) => {
      const reviewRow = reviewRowFor(row.key);
      const line = doc.createElement("button");
      line.type = "button";
      line.className = "export-file-row";
      if (line.dataset) {
        line.dataset.rowKey = row.key;
        line.dataset.current = index === currentRowIndex ? "1" : "0";
      }
      line.setAttribute?.("role", "listitem");
      const name = doc.createElement("span");
      name.className = "export-file-name";
      name.textContent = row.name;
      line.appendChild(name);
      const meta = doc.createElement("span");
      meta.className = "export-file-meta";
      meta.textContent = [
        reviewRow?.fileName ? `→ ${reviewRow.fileName}` : "输出名核对后生成",
        reviewRow?.dimensions ? reviewRow.dimensions.join(" × ") : "",
      ].filter(Boolean).join(" · ");
      line.appendChild(meta);
      const isExcluded = excludedRowKeys().includes(row.key);
      const reason = reviewRow?.reason ?? row.reason;
      if (isExcluded) {
        const why = doc.createElement("span");
        why.className = "export-file-reason";
        if (why.dataset) why.dataset.change = "1";
        why.textContent = "已排除（保留原序位与编号）";
        line.appendChild(why);
      } else if (reason) {
        const why = doc.createElement("span");
        why.className = "export-file-reason";
        if (why.dataset && reviewRow?.changed) why.dataset.change = "1";
        why.textContent = explainExport(reason);
        line.appendChild(why);
      } else if (reviewRow?.changed) {
        const why = doc.createElement("span");
        why.className = "export-file-reason";
        if (why.dataset) why.dataset.change = "1";
        why.textContent = changeLabel(reviewRow.change);
        line.appendChild(why);
      }
      line.addEventListener?.("click", () => { goToRow(index); });
      host.appendChild(line);
    });
    if (reviewError) {
      const error = doc.createElement("p");
      error.className = "export-file-reason";
      error.textContent = reviewError;
      host.appendChild(error);
    }
  }

  function goToRow(index: number): void {
    const rows = exportRows();
    if (!rows.length) return;
    const next = Math.min(Math.max(0, index), rows.length - 1);
    if (next === currentRowIndex) {
      el.previewPane?.focus?.();
      return;
    }
    currentRowIndex = next;
    // 换行保留各行记忆，但清除旧行的实际框与在特定尺寸下的临时元数据。
    previewMeta = null;
    previewMetaSpecKey = "";
    currentActualRegion = null;
    nextRegionRequest = null;
    clearExportDiagData({ exitPick: true });
    minimapToken += 1;
    minimapPendingKey = null;
    minimapDrag = null;
    renderMinimapFrame();
    renderRowNavigation();
    void refreshPreview();
    el.previewPane?.focus?.();
  }

  function renderManifest(_next: ExportManifestView | null): void {
    renderRowNavigation();
  }

  function updateNote(): void {
    if (!pendingExport) return;
    if (pendingExport.culling) {
      const plan = cullingPlan;
      const rangeCount = plan?.count ?? 0;
      el.note.textContent = plan?.emptyReason
        ? [plan.emptyReason, plan.hiddenNote].filter(Boolean).join(" ")
        : [`将导出 ${rangeCount} 张（按网格顺序）`, plan?.hiddenNote ?? ""].filter(Boolean).join("。");
    } else if (pendingExport.photoSet) {
      const ps = pendingExport.photoSet;
      const rows = manifest?.rows ?? [];
      const unavailable = rows.filter((row) => row.kind === "unavailable").length;
      el.note.textContent = manifest
        ? `按组图「${ps.displayName || "组图"}」顺序导出 ${rows.length} 张${unavailable ? `（${unavailable} 张不可用，已跳过）` : ""}`
        : `正在读取组图「${ps.displayName || "组图"}」清单…`;
      const setLabel = control("export-named-set");
      if (setLabel) setLabel.textContent = manifest ? `${ps.displayName || "组图"} · ${rows.length} 张` : (ps.displayName || "组图");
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
    const rows = exportRows();
    const changed = changedReviewRows();
    if (el.changedActions) el.changedActions.hidden = !(review && changed.length > 0);
    if (el.changedNote) {
      if (review && changed.length > 0) {
        const validChanged = changed.filter((row) => !row.reason).length;
        el.changedNote.textContent = excludeChanged
          ? `已排除 ${changed.length} 行变化（其中 ${validChanged} 行原可导出），余项保持原序位与文件名`
          : `有 ${changed.length} 行与上次核对不同，请重新核对或明确排除`;
      } else {
        el.changedNote.textContent = "";
      }
    }
    if (el.excludeChangedBtn) {
      el.excludeChangedBtn.textContent = excludeChanged ? "恢复包含变化行" : "排除变化行";
      el.excludeChangedBtn.setAttribute?.("aria-pressed", String(excludeChanged));
    }
    if (review) {
      const valid = activeReviewValid();
      const excludedValid = review.rows.filter((row) => !row.reason).length - valid;
      el.start.textContent = valid > 0 ? `导出 ${valid} 张` : "无可导出项";
      const pendingCount = Math.max(0, rows.length - valid);
      if (pendingCount > 0) el.note.textContent += `。范围 ${rows.length} 张，待处理 ${pendingCount} 张`;
      if (excludedValid > 0) el.note.textContent += `。已排除 ${excludedValid} 行变化，余项保持原序位与文件名`;
    } else if (preparingIntent !== 0) {
      el.start.textContent = "正在读取清单…";
    } else if (pendingExport.chosenDir && rows.length > 0) {
      el.start.textContent = "正在核对…";
    }
    if (reviewError) el.note.textContent += `。${reviewError}`;
    if (submitUncertain) el.start.textContent = "正在确认导出…";
    refreshStart();
  }

  /** UI03 D3：清单就绪且已选目录才允许最终提交；防重复提交。 */
  function refreshStart(): void {
    if (!pendingExport || submitting || submitUncertain) {
      el.start.disabled = true;
      return;
    }
    if (pendingExport.culling) {
      const rangeCount = cullingPlan?.count ?? 0;
      el.start.disabled = rangeCount === 0
        || !pendingExport.chosenDir
        || activeReviewValid() === 0
        || preparingIntent !== 0
        || !manifest;
      return;
    }
    if (pendingExport.photoSet) {
      const valid = (manifest?.rows ?? []).filter((row) => row.kind !== "unavailable").length;
      el.start.disabled = valid === 0
        || !pendingExport.chosenDir
        || activeReviewValid() === 0
        || preparingIntent !== 0
        || !manifest;
      return;
    }
    const summary = manifest ? manifestSummary(manifest) : null;
    const processable = summary ? summary.processable : scopeIds(pendingExport, pendingExport.scope).length;
    el.start.disabled = processable === 0
      || !pendingExport.chosenDir
      || activeReviewValid() === 0
      || preparingIntent !== 0
      || (!pendingExport.photoSet && pendingExport.scope !== "current" && !manifest);
  }

  function retireIntent(): void {
    resetExportDiagnostics(true);
    if (hdrPreviewTimer) clearTimeout(hdrPreviewTimer);
    if (pendingExport?.format === "heif10" || nativePresented || pendingExport?.hdrSource) {
      hideExportEdr(false);
    }
    nativePresented = false;
    defaultCandidate = null;
    if (el.useDefault) el.useDefault.hidden = true;
    clearPreviewSurface();
    previewState = "idle";
    setPreviewActions("none", false);
    previewToken += 1;
    reviewIntent += 1;
    if (reviewTimer) clearTimeout(reviewTimer);
    review = null;
    reviewError = null;
    excludeChanged = false;
    nextPreview = null;
    currentRowIndex = 0;
    const previous = pendingExport;
    manifest = null;
    cullingPlan = null;
    pendingExport = null;
    preparingIntent = 0;
    pickIntent += 1;
    if (previous && previous.scope !== "current" && !previous.photoSet) {
      // 服务作废该意图时会预留下一号；下一次打开跳过预留号，避免与作废意图相撞。
      exportIntent = Math.max(exportIntent, previous.intent + 1);
      void invoke("prod_export_manifest_cancel", { intent: previous.intent }).catch(() => {});
    }
  }

  async function prepareManifest(intent: number, captured: PendingExport, scope: ExportScopeName): Promise<void> {
    preparingIntent = intent;
    refreshStart();
    try {
      const req = buildManifestRequest(captured, scope, intent);
      const value = await invoke("prod_export_manifest", { req }) as ExportManifestView & { manifestId: number };
      if (intent !== exportIntent || pendingExport !== captured) return;
      if (manifestStale(value, captured, scope)) {
        renderManifest(null);
        return;
      }
      const previousKey = currentRow()?.key ?? null;
      manifest = value;
      setRowsPreservingKey(previousKey);
      markRowsReady();
      renderManifest(manifest);
      updatePreviewRows();
      void refreshPreview();
      updateNote();
    } catch (error: any) {
      if (intent === exportIntent) fail(error?.message || String(error));
    } finally {
      if (intent === exportIntent) {
        preparingIntent = 0;
        refreshReview();
      }
    }
  }

  function cullingCapture(captured: PendingExport): CullingManifestCapture {
    const workspace = captured.culling?.input.workspace;
    return {
      workspaceId: workspace?.workspaceId ?? captured.workspaceId ?? "",
      bindingGeneration: workspace?.bindingGeneration ?? 0,
    };
  }

  function setScopeRadio(scope: ExportScopeName): void {
    for (const node of Array.from(doc.querySelectorAll<HTMLInputElement>('input[name="export-scope"]') ?? [])) {
      node.checked = node.value === scope;
    }
  }

  /** V4-11：选片范围控件按当前筛选与勾选显示实际张数、隐藏张数与可用性。 */
  function syncCullingScopeControls(): void {
    const culling = pendingExport?.culling;
    if (!culling) return;
    const base = culling.input;
    const selectedPlan = buildCullingExportPlan({ ...base, includeHidden: culling.includeHidden }, "selected");
    const allPlan = buildCullingExportPlan(base, "all");
    const starsPlan = buildCullingExportPlan(base, "stars");
    const currentPlan = buildCullingExportPlan(base, "current");
    const plans: Array<[CullingExportScope, CullingExportPlan]> = [
      ["current", currentPlan], ["selected", selectedPlan], ["all", allPlan], ["stars", starsPlan],
    ];
    const radioNodes = Array.from(doc.querySelectorAll<HTMLInputElement>('input[name="export-scope"]') ?? []);
    for (const [scope, plan] of plans) {
      const node = radioNodes.find((item) => item.value === scope)
        ?? (doc.getElementById(`export-scope-${scope}`) as HTMLInputElement | null);
      if (!node) continue;
      const label = node.closest?.("label") as HTMLElement | null;
      const hasCurrent = Boolean(base.workspace?.currentPhotoId);
      if (label) label.hidden = scope === "current" && !hasCurrent;
      node.disabled = (scope === "current" && !hasCurrent) || (scope !== "selected" && !plan.available);
    }
    const selectedCount = doc.getElementById("export-scope-selected-count");
    if (selectedCount) {
      selectedCount.textContent = selectedPlan.hiddenCount > 0
        ? `所选 ${selectedPlan.count} 张（隐藏 ${selectedPlan.hiddenCount}）`
        : `所选 ${selectedPlan.count} 张`;
    }
    const allCount = doc.getElementById("export-scope-all-count");
    if (allCount) {
      allCount.textContent = allPlan.hiddenCount > 0
        ? `整组 ${allPlan.count} 张（隐藏 ${allPlan.hiddenCount}）`
        : `整组 ${allPlan.count} 张`;
    }
    const starsCount = doc.getElementById("export-scope-stars-count");
    if (starsCount) {
      starsCount.textContent = starsPlan.hiddenCount > 0
        ? `星标 ${starsPlan.count} 张（隐藏 ${starsPlan.hiddenCount}）`
        : `星标 ${starsPlan.count} 张`;
    }
    const hiddenRow = control("export-culling-hidden-row");
    if (hiddenRow) hiddenRow.hidden = !(culling.scope === "selected" && selectedPlan.hiddenCount > 0);
    setChecked("export-culling-include-hidden", culling.includeHidden);
    const hiddenCount = control("export-culling-hidden-count");
    if (hiddenCount) hiddenCount.textContent = selectedPlan.hiddenCount > 0 ? `${selectedPlan.hiddenCount} 张` : "";
  }

  /** V4-11：按当前选片范围重算清单；服务核对工作区、绑定代次与有序实际文件 ID。 */
  function prepareCullingScope(captured: PendingExport): void {
    if (!captured.culling) return;
    const plan = buildCullingExportPlan(
      { ...captured.culling.input, includeHidden: captured.culling.includeHidden },
      captured.culling.scope,
    );
    cullingPlan = plan;
    captured.culling.orderedPhotoIds = [...plan.orderedPhotoIds];
    manifest = null;
    review = null;
    reviewError = null;
    currentRowIndex = 0;
    reviewIntent += 1;
    if (reviewTimer) clearTimeout(reviewTimer);
    renderManifest(null);
    updatePreviewRows();
    updateNote();
    if (!plan.orderedPhotoIds.length) {
      if (el.preview) el.preview.hidden = true;
      refreshStart();
      return;
    }
    void prepareCullingManifest(captured.intent, captured);
  }

  async function prepareCullingManifest(intent: number, captured: PendingExport): Promise<void> {
    const culling = captured.culling;
    if (!culling) return;
    preparingIntent = intent;
    refreshStart();
    try {
      const capture = cullingCapture(captured);
      const req = buildCullingManifestRequest(capture, culling.orderedPhotoIds, intent);
      if (!req) return;
      const value = await invoke("prod_export_manifest", { req }) as ExportManifestView & { manifestId: number };
      if (intent !== exportIntent || pendingExport !== captured) return;
      if (cullingManifestStale(value as unknown as CullingManifestView, capture, culling.orderedPhotoIds)) {
        renderManifest(null);
        return;
      }
      const previousKey = currentRow()?.key ?? null;
      manifest = value;
      setRowsPreservingKey(previousKey);
      markRowsReady();
      renderManifest(manifest);
      updatePreviewRows();
      void refreshPreview();
      updateNote();
    } catch (error: any) {
      if (intent === exportIntent) fail(error?.message || String(error));
    } finally {
      if (intent === exportIntent) {
        preparingIntent = 0;
        refreshReview();
      }
    }
  }

  function restoreCullingOrigin(): void {
    const origin = cullingOrigin;
    cullingOrigin = null;
    if (!origin) return;
    const slot = doc.getElementById("grid-slot") as HTMLElement | null;
    if (slot) slot.scrollTop = origin.scrollTop;
    const target = origin.returnFocus && origin.returnFocus.isConnected !== false
      ? origin.returnFocus
      : (doc.getElementById("grid-export-open") as HTMLElement | null);
    target?.focus?.();
  }

  /** V4-11：选片网格批量区进入导出；关闭或已接纳后恢复滚动、筛选与焦点。 */
  function openCullingExport(input: CullingExportInput): void {
    if (!guardPendingConfirmation()) return;
    resetExportDiagnostics(true);
    try {
      if (pendingExport) retireIntent();
      previewMemory.clear();
      minimapCache.clear();
      panelHandoff = null;
      previewMeta = null;
      previewMetaSpecKey = "";
      activeSpecKey = "";
      currentActualRegion = null;
      nextRegionRequest = null;
      minimapToken += 1;
      minimapPendingKey = null;
      minimapDrag = null;
      const context = readExportContext();
      const workspace = input.workspace;
      const workspaceId = workspace?.workspaceId ?? context.workspaceState?.workspaceId ?? null;
      if (!workspaceId) throw new Error("选片范围尚未就绪，请先打开文件夹");
      refreshPresetList();
      const intent = exportIntent + 1;
      exportIntent = intent;
      pickIntent += 1;
      panelOwner = `export:${intent}:${++panelOwnerSeq}`;
      nativePresented = false;
      lastNativeHeadroom = null;
      lastExportPresentation = null;
      exportDisplayUpdating = true;
      claimExportEdr();
      const scope = defaultCullingExportScope(input);
      pendingExport = {
        session: "0",
        sourceSha256: null,
        editContext: 0,
        workspaceId,
        currentId: null,
        selected: [],
        stars: [],
        starGeneration: 0,
        sourceDir: context.sourceDir ?? null,
        baseRevision: 0,
        variant: null,
        entries: [],
        hdrSource: false,
        format: radioValue("export-format", "png") ?? "png",
        scope,
        intent,
        chosenDir: null,
        culling: { input, scope, includeHidden: false, orderedPhotoIds: [] },
      };
      manifest = null;
      cullingPlan = null;
      preparingIntent = 0;
      submitting = false;
      currentRowIndex = 0;
      reviewError = null;
      excludeChanged = false;
      resetTiming();
      const slot = doc.getElementById("grid-slot") as HTMLElement | null;
      cullingOrigin = {
        scrollTop: slot?.scrollTop ?? 0,
        returnFocus: (doc.activeElement as HTMLElement | null) ?? null,
      };
      if (el.location) {
        el.location.hidden = true;
        el.location.textContent = "";
      }
      if (el.locationText) el.locationText.textContent = "尚未选择文件夹";
      if (el.scopeBar) el.scopeBar.hidden = false;
      renderManifest(null);
      updatePreviewRows();
      syncOutputForm();
      void invoke("prod_export_capabilities").then((items: ExportCapability[]) => {
        capabilities = items ?? [];
        if (intent === exportIntent) syncOutputForm();
      }).catch(() => {});
      const setLabel = control("export-named-set");
      if (setLabel) {
        setLabel.hidden = false;
        setLabel.textContent = "选片导出 · 按网格顺序";
      }
      setScopeRadio(scope);
      syncCullingScopeControls();
      updateNote();
      refreshStart();
      el.dialog.hidden = false;
      onDialogOpen?.(el.dialog);
      clearError();
      void refreshReconcile().catch(() => {});
      prepareCullingScope(pendingExport);
      void loadDefaultDirectory(pendingExport);
    } catch (error: any) {
      fail(error?.message || String(error));
    }
  }

  let previewToken = 0;

  function updatePreviewRows(): void {
    renderRowNavigation();
  }

  function currentRow(): ExportRowItem | null {
    const rows = exportRows();
    if (!rows.length) return null;
    currentRowIndex = Math.min(Math.max(0, currentRowIndex), rows.length - 1);
    return rows[currentRowIndex] ?? null;
  }

  function clearPreviewSurface(): void {
    previewSurfaceTag = "";
    const canvas = el.previewCanvas;
    if (!canvas) return;
    canvas.hidden = true;
    if (canvas.style) {
      canvas.style.width = "";
      canvas.style.height = "";
      canvas.style.left = "";
      canvas.style.top = "";
      canvas.style.transform = "";
    }
    try {
      canvas.width = 0;
      canvas.height = 0;
    } catch {
      // 测试替身可能没有尺寸属性；忽略。
    }
  }

  function setPreviewActions(mode: "none" | "loading" | "failed", actual: boolean): void {
    if (el.previewActions) el.previewActions.hidden = mode === "none";
    if (el.previewCancel) el.previewCancel.hidden = mode !== "loading";
    if (el.previewRetry) el.previewRetry.hidden = mode !== "failed";
    if (el.previewFit) el.previewFit.hidden = !(mode === "failed" && actual);
  }

  function hideNativePreview(): void {
    if (!pendingExport) return;
    if (pendingExport.hdrSource || pendingExport.format === "heif10" || nativePresented) {
      hideExportEdr(pendingExport.format === "heif10");
    }
  }

  function cancelPreview(): void {
    previewToken += 1;
    nextPreview = null;
    previewState = "idle";
    clearPreviewSurface();
    setPreviewActions("failed", false);
    el.previewNote.textContent = "已取消成片预览；可重试，或按有效计划继续导出。";
    hideNativePreview();
  }

  // ---- V4-12/8：成片预览观察点、定位图与物理像素取景 ----
  function currentSpecKey(settings: { size: unknown; output: ExportSettings["output"] }): string {
    return JSON.stringify({
      size: settings.size,
      encode: settings.output.encode,
      sharpen: settings.output.sharpen,
      watermark: settings.output.watermark,
    });
  }

  function previewViewport(): [number, number] {
    const density = doc.defaultView?.devicePixelRatio || 1;
    const viewport = el.previewCanvas?.parentElement?.getBoundingClientRect?.();
    return [
      Math.max(1, Math.floor((viewport?.width || 320) * density)),
      Math.max(1, Math.floor((viewport?.height || 220) * density)),
    ];
  }

  function displayState(): { target: string; generation: number; fallbackReason: string | null } {
    const value = readDisplayState?.() ?? null;
    const target = value?.target === "display-p3" ? "display-p3" : "srgb";
    const raw = Number(value?.generation);
    const generation = Number.isFinite(raw) && raw >= 0 ? Math.floor(raw) : 0;
    return { target, generation, fallbackReason: value?.fallbackReason ?? null };
  }

  function claimExportEdr(): void {
    if (!panelOwner) return;
    const display = displayState();
    void invoke("prod_edr_claim", {
      owner: panelOwner,
      displayGeneration: display.generation,
    }).catch(() => {});
  }

  function hideExportEdr(keepProbe: boolean): void {
    if (!panelOwner) return;
    const display = displayState();
    nativePresented = false;
    lastNativeHeadroom = null;
    lastExportPresentation = null;
    void invoke("prod_edr_hide", {
      keepProbe,
      owner: panelOwner,
      displayGeneration: display.generation,
    }).catch(() => {});
  }

  // ---- V4-12/10–11：导出目标警示开关、统计/取样与 SDR 检查视图 ----
  function currentExportDiagSelection(): DiagnosticSelectionView {
    return {
      exposure: checked("export-diag-exposure"),
      gamut: checked("export-diag-gamut"),
    };
  }

  function exportDiagnosticCheckActive(format?: string | null): boolean {
    const fmt = format ?? pendingExport?.format ?? radioValue("export-format", "png") ?? "png";
    return fmt === "heif10" && selectionAny(currentExportDiagSelection());
  }

  function renderExportDiagLegend(selection: DiagnosticSelectionView): void {
    if (!el.diagLegend) return;
    if (!selectionAny(selection)) {
      el.diagLegend.hidden = true;
      el.diagLegend.replaceChildren?.();
      return;
    }
    el.diagLegend.hidden = false;
    const items = legendItems(selection).map((item) => {
      const span = doc.createElement("span");
      const swatch = doc.createElement("i");
      swatch.className = "diag-swatch";
      if (swatch.style) swatch.style.background = item.color;
      const label = doc.createElement("span");
      label.textContent = item.label;
      span.appendChild(swatch);
      span.appendChild(label);
      return span;
    });
    el.diagLegend.replaceChildren?.(...items);
  }

  function syncExportDiagUi(): void {
    const selection = currentExportDiagSelection();
    if (el.diagExposure) el.diagExposure.checked = selection.exposure;
    if (el.diagGamut) el.diagGamut.checked = selection.gamut;
    if (el.diagPick) {
      el.diagPick.disabled = !pendingExport;
      el.diagPick.setAttribute?.("aria-pressed", String(exportDiagPick));
      el.diagPick.textContent = exportDiagPick ? "取色中…点画面" : "目标取色";
    }
    renderExportDiagLegend(selection);
    if (el.diagStats) {
      let text = "";
      if (!pendingExport) text = "";
      else if (exportDiagPending) text = selectionAny(selection) ? "检查更新中…" : "目标取样读取中…";
      else if (exportDiagFailed) text = "检查失败，可调整视图后重试";
      else if (exportDiagData) {
        const meta = exportDiagData.meta;
        text = meta.targetStats
          ? formatTargetStats(meta.targetStats, meta.stats ?? null, exportDiagData.selection, exportDiagData.scopeLabel)
          : (selectionAny(exportDiagData.selection) ? "目标统计暂不可用" : "");
      } else if (selectionAny(selection)) {
        text = "等待当前预览的目标统计";
      }
      el.diagStats.textContent = text;
    }
    if (el.diagSample) {
      el.diagSample.textContent = exportDiagSampleText
        || (exportDiagPick && pendingExport
          ? "取色中：点击成片预览查看目标取样（只读，不改规格）"
          : "");
    }
  }

  function clearExportDiagData(options: { exitPick?: boolean; clearToggles?: boolean } = {}): void {
    exportDiagPending = false;
    exportDiagFailed = false;
    exportDiagData = null;
    exportDiagSampleText = "";
    exportDiagOverlayCanvas = null;
    exportDiagOverlayKey = "";
    exportDiagNextSample = null;
    if (options.exitPick) exportDiagPick = false;
    if (options.clearToggles) {
      setChecked("export-diag-exposure", false);
      setChecked("export-diag-gamut", false);
    }
    syncExportDiagUi();
  }

  function resetExportDiagnostics(clearToggles = true): void {
    clearExportDiagData({ exitPick: true, clearToggles });
  }

  function drawExportDiagnosticOverlay(): void {
    const canvas = el.previewCanvas;
    const data = exportDiagData;
    if (!canvas || !data || !selectionAny(data.selection) || !data.mask.length || !data.meta.stats) return;
    if (!previewSurfaceTag || previewSurfaceTag !== data.tag) return;
    const stats = data.meta.stats;
    const width = Math.round(Number(stats.width) || 0);
    const height = Math.round(Number(stats.height) || 0);
    if (!(width > 0 && height > 0) || !(canvas.width > 0 && canvas.height > 0)) return;
    const key = `${data.tag}|${selectionKey(data.selection)}|${canvas.width}x${canvas.height}`;
    if (!exportDiagOverlayCanvas || exportDiagOverlayKey !== key) {
      const surface = doc.createElement("canvas") as HTMLCanvasElement;
      surface.width = width;
      surface.height = height;
      const off = surface.getContext("2d");
      if (!off || typeof off.createImageData !== "function" || typeof off.putImageData !== "function") return;
      const imageData = off.createImageData(width, height);
      imageData.data.set(overlayPixels(data.mask, width, height, data.selection));
      off.putImageData(imageData, 0, 0);
      exportDiagOverlayCanvas = surface;
      exportDiagOverlayKey = key;
    }
    const colorSpace = canvas.dataset?.gamut === "display-p3" ? "display-p3" : "srgb";
    const ctx = canvas.getContext("2d", { colorSpace }) ?? canvas.getContext("2d");
    if (!ctx || typeof ctx.drawImage !== "function") return;
    ctx.drawImage(exportDiagOverlayCanvas, 0, 0, width, height, 0, 0, canvas.width, canvas.height);
  }

  function exportPreviewSamplePoint(event: any): [number, number] | null {
    const canvas = el.previewCanvas;
    if (!canvas) return null;
    const rect = canvas.getBoundingClientRect?.();
    if (!rect || !(rect.width > 0) || !(rect.height > 0)) return null;
    const width = Number(canvas.width) || 0;
    const height = Number(canvas.height) || 0;
    if (!(width > 0) || !(height > 0)) return null;
    // CSS 画布以 object-fit: contain 等比放入容器：先扣掉留边再换算成预览图像素。
    const aspect = width / height;
    const rectAspect = rect.width / rect.height;
    let contentWidth = rect.width;
    let contentHeight = rect.height;
    let left = rect.left;
    let top = rect.top;
    if (rectAspect > aspect) {
      contentWidth = rect.height * aspect;
      left = rect.left + (rect.width - contentWidth) / 2;
    } else if (rectAspect < aspect) {
      contentHeight = rect.width / aspect;
      top = rect.top + (rect.height - contentHeight) / 2;
    }
    const nx = (Number(event.clientX) - left) / contentWidth;
    const ny = (Number(event.clientY) - top) / contentHeight;
    if (!(nx >= 0 && nx <= 1 && ny >= 0 && ny <= 1)) return null;
    return [
      Math.min(width - 1, Math.max(0, Math.floor(nx * width))),
      Math.min(height - 1, Math.max(0, Math.floor(ny * height))),
    ];
  }

  async function fetchExportDiagnostics(
    request: NonNullable<typeof nextPreview>,
    identity: Record<string, any> | null,
    actualRegion: Rect4 | null,
  ): Promise<void> {
    const expected = {
      tag: request.tag,
      photoId: request.rowKey,
      revision: typeof identity?.revision === "number" ? identity.revision : previewRevisionFor(),
      view: (request.actual ? "region" : "fit") as "fit" | "region",
      region: Array.isArray(identity?.region) && identity.region.length === 4
        ? identity.region.map((value: unknown) => Number(value))
        : (request.actual ? (actualRegion ?? request.region ?? null) : null),
      clip: Boolean(request.args.view.clip),
      displayGeneration: request.displayGeneration,
    };
    try {
      const buffer = await invoke("prod_export_diagnostics", { tag: request.tag });
      const decoded = decodeDiagnosticsPacket(new Uint8Array(buffer));
      if (!decoded) throw new Error("diagnostics.decode");
      const currentSelection = currentExportDiagSelection();
      if (
        request.token !== previewToken
        || el.dialog.hidden
        || displayState().generation !== request.displayGeneration
        || previewSurfaceTag !== request.tag
        || !pendingExport
        || selectionKey(currentSelection) !== selectionKey(request.diagSelection)
      ) {
        return;
      }
      if (!acceptExportDiagnostics(decoded.meta, expected)) {
        throw new Error("diagnostics.stale");
      }
      exportDiagPending = false;
      exportDiagFailed = false;
      exportDiagData = {
        meta: decoded.meta,
        mask: decoded.mask,
        tag: request.tag,
        selection: { ...request.diagSelection },
        scopeLabel: request.diagScope,
      };
      exportDiagSampleText = decoded.meta.sample
        ? formatTargetSample(decoded.meta.sample, request.diagScope)
        : "";
      exportDiagOverlayCanvas = null;
      exportDiagOverlayKey = "";
      syncExportDiagUi();
      drawExportDiagnosticOverlay();
    } catch {
      if (
        request.token !== previewToken
        || el.dialog.hidden
        || previewSurfaceTag !== request.tag
      ) return;
      exportDiagPending = false;
      exportDiagFailed = true;
      exportDiagData = null;
      exportDiagSampleText = "";
      exportDiagOverlayCanvas = null;
      exportDiagOverlayKey = "";
      syncExportDiagUi();
    }
  }

  function syncExportColorStatus(): void {
    if (!pendingExport) {
      if (el.colorViewing) el.colorViewing.textContent = "";
      if (el.colorPresentation) el.colorPresentation.textContent = "";
      if (el.colorTarget) el.colorTarget.textContent = "";
      return;
    }
    const settings = exportOptions();
    const format = settings.output.encode.format ?? pendingExport.format;
    const row = currentRow();
    const reviewRow = row ? reviewRowFor(row.key) : null;
    const dims = previewMeta && row && previewMeta.rowKey === row.key
      ? previewMeta.dimensions
      : (Array.isArray(reviewRow?.dimensions) && reviewRow!.dimensions!.length >= 2
        ? [Number(reviewRow!.dimensions![0]), Number(reviewRow!.dimensions![1])] as [number, number]
        : null);
    const display = displayState();
    const cap = capabilities.find((item) => item.format === format);
    const hdrOutput = format === "heif10";
    const hdrAvailable = hdrOutput
      ? cap?.available !== false && Boolean(pendingExport.hdrSource)
      : false;
    const capabilityReason = hdrOutput && cap?.available === false
      ? "此主机无法编码 HDR HEIC，请选择其它格式"
      : (hdrOutput && !hdrAvailable ? "当前版本不可直接导出 HDR" : null);
    const ready = previewState === "ready";
    const model = exportColorStatus({
      hdrDoc: false,
      format,
      color: settings.output.encode.color,
      depth: settings.output.encode.depth,
      background: settings.output.encode.background,
      dimensions: dims,
      previewReady: ready,
      previewActual: checked("export-preview-actual"),
      region: currentActualRegion,
      nativeEdrAccepted: nativePresented,
      hdrHeadroom: lastNativeHeadroom,
      hdrAvailable,
      capabilityReason,
      checkView: hdrOutput && selectionAny(currentExportDiagSelection()),
      displayTarget: display.target,
      displayGeneration: display.generation,
      displayFallbackReason: display.fallbackReason,
      updating: exportDisplayUpdating || (previewState === "loading" && !ready),
    });
    if (el.colorViewing) el.colorViewing.textContent = model.viewing;
    if (el.colorPresentation) el.colorPresentation.textContent = model.presentation;
    if (el.colorTarget) el.colorTarget.textContent = model.target;
  }

  /** V4-12/9：屏幕配置/代次推进后的导出刷新入口（由页面的显示环境回调调用）。 */
  function handleDisplayEnvironmentChanged(): void {
    if (!pendingExport || el.dialog.hidden) return;
    exportDisplayUpdating = true;
    claimExportEdr();
    syncExportColorStatus();
    void refreshPreview();
  }

  function handoffForRow(rowKey: string): ExportHandoffView | null {
    const handoff = panelHandoff;
    if (!handoff || !pendingExport) return null;
    if (handoff.photoId && handoff.photoId !== rowKey) return null;
    if (handoff.bindingSha256 && pendingExport.sourceSha256 && handoff.bindingSha256 !== pendingExport.sourceSha256) return null;
    if (handoff.variantId && (pendingExport.variant?.variantId ?? "") !== handoff.variantId) return null;
    if (handoff.revision != null && pendingExport.baseRevision !== handoff.revision) return null;
    return handoff;
  }

  function targetForRow(rowKey: string): { target: [number, number]; handoff: ExportHandoffView | null } {
    const entry = previewMemory.get(rowKey);
    if (entry) return { target: entry.target, handoff: null };
    const handoff = handoffForRow(rowKey);
    if (handoff) return { target: handoff.target, handoff };
    return { target: [0.5, 0.5], handoff: null };
  }

  function currentOutputDims(): [number, number] | null {
    const row = currentRow();
    if (!row || !previewMeta || previewMeta.rowKey !== row.key) return null;
    if (previewMetaSpecKey !== activeSpecKey) return null;
    if (!(previewMeta.dimensions[0] > 0 && previewMeta.dimensions[1] > 0)) return null;
    return previewMeta.dimensions;
  }

  function parsePreviewPacket(packet: Uint8Array): {
    identity: Record<string, any> | null;
    width: number;
    height: number;
    pngStart: number;
    bytes: Uint8Array;
  } {
    let width = 0;
    let height = 0;
    let pngStart = 8;
    let identity: Record<string, any> | null = null;
    if (packet.byteLength >= 4) {
      const view = new DataView(packet.buffer, packet.byteOffset, packet.byteLength);
      const metaLen = view.getUint32(0, true);
      if (metaLen > 0 && 4 + metaLen + 8 <= packet.byteLength) {
        try {
          identity = JSON.parse(new TextDecoder().decode(packet.subarray(4, 4 + metaLen))) as Record<string, any>;
        } catch {
          identity = null;
        }
        width = view.getUint32(4 + metaLen, true);
        height = view.getUint32(4 + metaLen + 4, true);
        pngStart = 4 + metaLen + 8;
      } else if (packet.byteLength >= 8) {
        width = view.getUint32(0, true);
        height = view.getUint32(4, true);
      }
    }
    return { identity, width, height, pngStart, bytes: packet.subarray(pngStart) };
  }

  async function decodePreviewPng(bytes: Uint8Array): Promise<HTMLImageElement | null> {
    if (!bytes.length) return null;
    const url = URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: "image/png" }));
    try {
      const img = new Image();
      img.src = url;
      await img.decode();
      return img;
    } catch {
      return null;
    } finally {
      URL.revokeObjectURL(url);
    }
  }

  function storeMinimapFromImage(
    rowKey: string,
    specKey: string,
    bindingSha256: string,
    img: HTMLImageElement,
  ): void {
    const surface = doc.createElement("canvas") as HTMLCanvasElement;
    surface.width = Math.max(1, img.naturalWidth || 1);
    surface.height = Math.max(1, img.naturalHeight || 1);
    const ctx = surface.getContext?.("2d");
    ctx?.clearRect?.(0, 0, surface.width, surface.height);
    ctx?.drawImage?.(img, 0, 0);
    const key = `${rowKey}|${specKey}`;
    if (!minimapCache.has(key) && minimapCache.size >= 6) {
      const oldest = minimapCache.keys().next().value;
      if (oldest !== undefined) minimapCache.delete(oldest);
    }
    minimapCache.set(key, { bindingSha256, canvas: surface });
  }

  function renderMinimapFrame(): void {
    const frame = el.minimapFrame;
    if (!frame) return;
    const row = currentRow();
    const dims = row && previewMeta && previewMeta.rowKey === row.key && previewMetaSpecKey === activeSpecKey
      ? previewMeta.dimensions
      : null;
    const pct = framePercent(currentActualRegion, dims ?? [0, 0]);
    if (!currentActualRegion || !pct || !dims) {
      frame.hidden = true;
      return;
    }
    frame.hidden = false;
    if (frame.style) {
      frame.style.left = `${pct.left.toFixed(4)}%`;
      frame.style.top = `${pct.top.toFixed(4)}%`;
      frame.style.width = `${pct.width.toFixed(4)}%`;
      frame.style.height = `${pct.height.toFixed(4)}%`;
    }
    if (frame.dataset) {
      frame.dataset.x = String(currentActualRegion[0]);
      frame.dataset.y = String(currentActualRegion[1]);
      frame.dataset.width = String(currentActualRegion[2]);
      frame.dataset.height = String(currentActualRegion[3]);
      frame.dataset.outputWidth = String(dims[0]);
      frame.dataset.outputHeight = String(dims[1]);
    }
    frame.setAttribute?.(
      "aria-valuetext",
      `实际区域 左 ${currentActualRegion[0]}，上 ${currentActualRegion[1]}，${currentActualRegion[2]}×${currentActualRegion[3]}`,
    );
  }

  function syncMinimapVisual(actual: boolean): void {
    if (!el.minimap) return;
    el.minimap.hidden = !actual;
    if (!actual) {
      if (el.minimapFrame) el.minimapFrame.hidden = true;
      return;
    }
    const row = currentRow();
    const key = row ? `${row.key}|${activeSpecKey}` : "";
    const cached = key ? minimapCache.get(key) : undefined;
    const sameRowMeta = Boolean(row && previewMeta && previewMeta.rowKey === row.key);
    const allowed = Boolean(
      cached
      && !(sameRowMeta && previewMeta?.bindingSha256 && cached.bindingSha256
        && previewMeta.bindingSha256 !== cached.bindingSha256),
    );
    const surface = el.minimapCanvas;
    if (allowed && cached && surface) {
      if (surface.width !== cached.canvas.width) surface.width = cached.canvas.width;
      if (surface.height !== cached.canvas.height) surface.height = cached.canvas.height;
      const ctx = surface.getContext?.("2d");
      ctx?.clearRect?.(0, 0, surface.width, surface.height);
      ctx?.drawImage?.(cached.canvas, 0, 0);
      surface.hidden = false;
      if (el.minimapNote) el.minimapNote.textContent = "定位图：拖动框，或聚焦取景框后用方向键移动";
    } else if (surface) {
      surface.hidden = true;
      if (el.minimapNote) el.minimapNote.textContent = "定位图准备中，仍可用坐标或方向键移动取景框";
    }
    renderMinimapFrame();
  }

  function ensureMinimap(rowKey: string, specKey: string, baseArgs: Record<string, any>): void {
    const key = `${rowKey}|${specKey}`;
    if (minimapCache.has(key)) {
      syncMinimapVisual(checked("export-preview-actual"));
      return;
    }
    if (minimapPendingKey === key) return;
    minimapPendingKey = key;
    const token = ++minimapToken;
    const args = {
      ...baseArgs,
      view: { clip: Boolean(baseArgs?.view?.clip), region: null, edrHeadroom: null },
      nativeKey: null,
      tag: `minimap:${token}`,
    };
    void (async () => {
      try {
        const packet = new Uint8Array(await invoke("prod_export_row_preview", args));
        if (token !== minimapToken || !pendingExport) return;
        const parsed = parsePreviewPacket(packet);
        if (!parsed.identity || parsed.identity.view !== "fit" || parsed.identity.photoId !== rowKey) return;
        const img = await decodePreviewPng(parsed.bytes);
        if (!img || token !== minimapToken || !pendingExport) return;
        const row = currentRow();
        if (!row || row.key !== rowKey || activeSpecKey !== specKey) return;
        storeMinimapFromImage(rowKey, specKey, String(parsed.identity.bindingSha256 ?? ""), img);
        syncMinimapVisual(checked("export-preview-actual"));
      } catch {
        // 定位图是辅助信息：准备失败不遮当前画面，坐标/键盘仍可用。
      } finally {
        if (minimapPendingKey === key) minimapPendingKey = null;
      }
    })();
  }

  function submitUserRegion(region: Rect4, source: "drag" | "coords" | "key"): void {
    const row = currentRow();
    if (!row) return;
    const dims = currentOutputDims();
    if (dims) {
      const target = normalizedCenter(region, dims);
      const existing = previewMemory.get(row.key);
      if (existing) previewMemory.put({ ...existing, target });
      else if (previewMeta) previewMemory.put(entryFromMeta(previewMeta, row.key, target));
      currentActualRegion = region;
      setValue("export-preview-x", region[0]);
      setValue("export-preview-y", region[1]);
      renderMinimapFrame();
    }
    clearExportDiagData();
    nextRegionRequest = { region, source };
    syncOutputForm();
    void refreshPreview();
  }

  function releasePreviewObservation(): void {
    previewToken += 1;
    minimapToken += 1;
    minimapPendingKey = null;
    minimapDrag = null;
    previewMemory.clear();
    minimapCache.clear();
    panelHandoff = null;
    previewMeta = null;
    previewMetaSpecKey = "";
    activeSpecKey = "";
    currentActualRegion = null;
    nextRegionRequest = null;
    resetExportDiagnostics(true);
    if (el.minimap) el.minimap.hidden = true;
    if (el.minimapFrame) el.minimapFrame.hidden = true;
    if (el.minimapCanvas) {
      try {
        el.minimapCanvas.width = 0;
        el.minimapCanvas.height = 0;
      } catch {
        // 测试替身忽略尺寸重置。
      }
    }
  }

  /** V4-11：预览回执与当前行身份不一致时，清旧画面并重新核对清单与预检。 */
  function handleRowIdentityChanged(rowKey: string): void {
    previewMeta = null;
    previewMetaSpecKey = "";
    currentActualRegion = null;
    nextRegionRequest = null;
    clearExportDiagData({ exitPick: true });
    minimapToken += 1;
    minimapPendingKey = null;
    for (const key of [...minimapCache.keys()]) {
      if (key.startsWith(`${rowKey}|`)) minimapCache.delete(key);
    }
    clearPreviewSurface();
    previewState = "failed";
    setPreviewActions("failed", false);
    hideNativePreview();
    syncMinimapVisual(checked("export-preview-actual"));
    const row = expectedRowIdentity(rowKey);
    el.previewNote.textContent = `${row?.name ?? rowKey} 的版本已推进，已清除旧画面并重新核对清单…`;
    recheckRows();
  }

  function recheckRows(): void {
    const captured = pendingExport;
    if (!captured) return;
    const nextIntent = exportIntent + 1;
    exportIntent = nextIntent;
    captured.intent = nextIntent;
    if (captured.photoSet) {
      void preparePhotoSetManifest(nextIntent, captured);
      return;
    }
    if (captured.culling) {
      void prepareCullingManifest(nextIntent, captured);
      return;
    }
    if (captured.scope !== "current") {
      void prepareManifest(nextIntent, captured, captured.scope);
      return;
    }
    refreshReview();
  }

  function refreshPreview(): void {
    if (hdrPreviewTimer) clearTimeout(hdrPreviewTimer);
    const token = ++previewToken;
    if (!el.preview || !pendingExport) return;
    const row = currentRow();
    const photoId = row?.key ?? null;
    if (!photoId) {
      clearPreviewSurface();
      clearExportDiagData({ exitPick: true });
      previewState = "idle";
      setPreviewActions("none", false);
      el.preview.hidden = true;
      if (el.previewBlocked) el.previewBlocked.hidden = true;
      syncMinimapVisual(false);
      return;
    }
    if (row?.unavailable) {
      clearPreviewSurface();
      clearExportDiagData({ exitPick: true });
      previewState = "idle";
      setPreviewActions("none", false);
      hideNativePreview();
      el.preview.hidden = true;
      if (el.previewBlocked) {
        el.previewBlocked.hidden = false;
        el.previewBlocked.textContent = `${row.name} 暂不可导出：${explainExport(row.reason ?? "source.unavailable")}。可检查原片是否可读或版本是否已变化，或继续核对其他行。`;
      }
      el.previewNote.textContent = "";
      syncMinimapVisual(false);
      return;
    }
    const reviewRow = reviewRowFor(photoId);
    if (el.previewBlocked) {
      if (reviewRow?.reason) {
        el.previewBlocked.hidden = false;
        el.previewBlocked.textContent = `此行暂不会导出：${explainExport(reviewRow.reason)}。可检查目标位置中的同名文件或回到修图核对，或继续核对其他行。`;
      } else {
        el.previewBlocked.hidden = true;
      }
    }
    hideNativePreview();
    const actual = checked("export-preview-actual");
    const density = doc.defaultView?.devicePixelRatio || 1;
    const viewport = previewViewport();
    const { size, output } = exportOptions();
    const specKey = currentSpecKey({ size, output });
    activeSpecKey = specKey;
    const display = displayState();
    const previousState = previewState;
    const clip = checked("export-preview-clip");
    const diagSelection = currentExportDiagSelection();
    const diagAny = selectionAny(diagSelection);
    const diagSample = exportDiagNextSample;
    exportDiagNextSample = null;
    const format = String(output.encode.format ?? pendingExport.format ?? "png");
    const checkView = format === "heif10" && diagAny;
    const diagRequested = diagAny || Boolean(diagSample);
    const diagScope = actual ? "100% 局部" : "适窗预览";
    let view: Record<string, unknown> = { clip, region: null };
    let source: "fit" | "focus" | "explicit" = "fit";
    let plannedTarget: [number, number] | undefined;
    let plannedRegion: Rect4 | null = null;
    if (actual) {
      const explicit = nextRegionRequest;
      nextRegionRequest = null;
      const dims = currentOutputDims();
      if (explicit) {
        plannedRegion = regionForCoords(
          explicit.region[0],
          explicit.region[1],
          [explicit.region[2], explicit.region[3]],
          dims,
        );
        view = { clip, region: plannedRegion, viewport };
        source = "explicit";
      } else {
        const choice = targetForRow(photoId);
        plannedTarget = choice.target;
        if (choice.handoff && !previewMemory.get(photoId)) {
          // 交接锚点先按修图身份入档；回执若与绑定/几何不符会清回中心。
          previewMemory.put({
            rowKey: photoId,
            bindingSha256: choice.handoff.bindingSha256,
            compositionId: choice.handoff.compositionId,
            cropDimensions: [
              choice.handoff.cropDimensions[0],
              choice.handoff.cropDimensions[1],
            ],
            target: choice.target,
          });
        }
        const knownSameSpec = Boolean(
          previewMeta
          && previewMeta.rowKey === photoId
          && previewMetaSpecKey === specKey
          && previewMeta.dimensions[0] > 0
          && previewMeta.dimensions[1] > 0,
        );
        const hasObservation = Boolean(previewMemory.get(photoId));
        if (knownSameSpec) {
          plannedRegion = regionForTarget(choice.target, previewMeta!.dimensions, viewport);
          view = { clip, region: plannedRegion, focus: choice.target, viewport };
          source = "focus";
        } else if (previousState === "failed" && !hasObservation) {
          // V4-11 兼容：适窗失败后直接切 100% 仍按当前输入发显式区域，回执再补全尺寸与定位图。
          const x = Math.max(0, Math.floor(Number(value("export-preview-x")) || 0));
          const y = Math.max(0, Math.floor(Number(value("export-preview-y")) || 0));
          plannedRegion = regionForCoords(x, y, viewport, null);
          view = { clip, region: plannedRegion, viewport };
          source = "explicit";
        } else {
          // 由服务按实际输出尺寸映射观察点并居中（行切换、改尺寸、修订重核、首次进入）。
          view = { clip, region: null, focus: choice.target, viewport };
          source = "focus";
        }
      }
    } else {
      nextRegionRequest = null;
    }
    view.displayGeneration = display.generation;
    if (diagSelection.exposure) view.diagnoseExposure = true;
    if (diagSelection.gamut) view.diagnoseGamut = true;
    if (diagSample) view.sample = diagSample;
    // 新请求开始即清除旧画面；晚回包按面板、行、规格与显示代次身份丢弃。
    clearPreviewSurface();
    currentActualRegion = actual ? plannedRegion : null;
    exportDiagPending = diagRequested;
    exportDiagFailed = false;
    exportDiagData = null;
    exportDiagSampleText = "";
    exportDiagOverlayCanvas = null;
    exportDiagOverlayKey = "";
    syncExportDiagUi();
    previewState = "loading";
    setPreviewActions("loading", actual);
    el.preview.hidden = false;
    el.previewNote.textContent = previewNotice
      || (checkView ? "正在生成 SDR 检查视图…" : "正在生成成片预览…");
    previewNotice = "";
    syncMinimapVisual(actual);
    syncExportColorStatus();
    const tag = `${token}:${photoId}:${actual ? "region" : "fit"}:${clip ? 1 : 0}`;
    nextPreview = {
      token, actual, density, tag, rowKey: photoId, source, target: plannedTarget,
      region: plannedRegion, specKey, displayGeneration: display.generation,
      diagSelection, diagSample, diagRequested, diagScope, checkView, args: {
        photoId, revision: previewRevisionFor(), manifestId: manifest?.manifestId,
        size, output, view, tag,
      },
    };
    if (!previewRunning) void runPreview();
  }

  async function runPreview(): Promise<void> {
    const request = nextPreview;
    if (!request) return;
    nextPreview = null;
    previewRunning = true;
    const current = (): boolean => request.token === previewToken && !el.dialog.hidden
      && displayState().generation === request.displayGeneration;
    try {
      const hdr = request.args.output.encode.format === "heif10";
      const nativeKey = `export:${request.token}`;
      let headroom: number | null = null;
      if (hdr && !request.args.view.clip && !request.checkView) {
        const caps = await invoke("prod_edr_capabilities", { probe: true }).catch(() => null);
        if (!current()) return;
        if (caps?.currentHeadroom > 1) headroom = caps.currentHeadroom;
      }
      request.args.view.edrHeadroom = headroom;
      request.args.nativeKey = nativeKey;
      const packet = new Uint8Array(await invoke("prod_export_row_preview", request.args));
      if (!current()) return;
      // V4-11：回执带行键、绑定、修订与规格身份；与当前请求或行身份不符即丢弃。
      const parsed = parsePreviewPacket(packet);
      const { identity, width, height, pngStart } = parsed;
      if (identity) {
        const expected = expectedRowIdentity(request.args.photoId);
        const tagOk = identity.tag === request.tag;
        const viewOk = identity.view === (request.actual ? "region" : "fit")
          && Boolean(identity.clip) === Boolean(request.args.view.clip);
        if (!tagOk || identity.photoId !== request.args.photoId || !viewOk) return;
        if (
          identity.displayGeneration != null
          && Number(identity.displayGeneration) !== request.displayGeneration
        ) {
          // 旧显示环境迟到的回执不得绘制或覆盖当前目标。
          return;
        }
        const revisionMoved = Boolean(expected) && (
          (expected?.revision != null && typeof identity.revision === "number" && identity.revision !== expected.revision)
          || (Boolean(expected?.revisionToken) && identity.revisionToken !== expected?.revisionToken)
        );
        if (revisionMoved) {
          handleRowIdentityChanged(request.args.photoId);
          return;
        }
      }
      let observationMeta: ExportPreviewMetaView | null = null;
      let actualRegion: Rect4 | null = null;
      if (identity) {
        observationMeta = previewObservationMeta(identity, request.rowKey);
        if (request.actual) {
          if (Array.isArray(identity.region) && identity.region.length === 4) {
            actualRegion = identity.region.map((value: unknown) => Number(value)) as Rect4;
          } else if (request.region) {
            actualRegion = request.region;
          } else {
            actualRegion = regionForCoords(0, 0, previewViewport(), observationMeta.dimensions);
          }
          const stored = previewMemory.get(request.rowKey);
          const compat = stored ? reconcileEntryGeometry(stored, observationMeta) : null;
          if (compat && !compat.compatible) {
            // 行修订推进/换版后绑定或几何不能承接：清回中心并重新申请，不绘制旧取景。
            previewMemory.put(entryFromMeta(observationMeta, request.rowKey, [0.5, 0.5]));
            currentActualRegion = null;
            nextRegionRequest = null;
            previewState = "loading";
            setPreviewActions("loading", true);
            previewNotice = compat.reason === "binding"
              ? "原片绑定已变化，已从画面中心重新查看 100% 局部…"
              : "构图已变化，已从画面中心重新查看 100% 局部…";
            el.previewNote.textContent = previewNotice;
            syncMinimapVisual(true);
            void refreshPreview();
            return;
          }
          const target = request.source === "explicit" || !request.target
            ? normalizedCenter(actualRegion, observationMeta.dimensions)
            : request.target;
          previewMemory.put(entryFromMeta(observationMeta, request.rowKey, target));
        } else {
          const stored = previewMemory.get(request.rowKey);
          if (stored && !reconcileEntryGeometry(stored, observationMeta).compatible) {
            previewMemory.put(entryFromMeta(observationMeta, request.rowKey, [0.5, 0.5]));
          }
        }
      } else if (request.actual) {
        actualRegion = request.region ?? regionForCoords(0, 0, previewViewport(), null);
      }
      const bytes = packet.subarray(pngStart);
      if (!bytes.length) throw new Error("empty preview");
      const blob = new Blob([bytes], { type: "image/png" });
      const url = URL.createObjectURL(blob);
      try {
        const img = new Image();
        img.src = url;
        await img.decode();
        if (!current()) return;
        const p3 = request.args.output.encode.color === "displayP3";
        const p3Screen = doc.defaultView?.matchMedia?.("(color-gamut: p3)").matches;
        const canvas = el.previewCanvas;
        if (!canvas) return;
        // The first context fixes canvas gamut. Keep a separate canvas for the selected gamut when it changes.
        const gamut = p3 && p3Screen ? "display-p3" : "srgb";
        if (canvas.dataset.gamut && canvas.dataset.gamut !== gamut && canvas.cloneNode) {
          const replacement = canvas.cloneNode(false) as HTMLCanvasElement;
          canvas.replaceWith(replacement);
          el.previewCanvas = replacement;
        }
        const surface = el.previewCanvas;
        if (!surface) return;
        surface.dataset.gamut = gamut;
        const ctx = surface.getContext("2d", { colorSpace: gamut });
        if (!ctx) return;
        surface.width = img.naturalWidth;
        surface.height = img.naturalHeight;
        if (request.actual) {
          // 100%：一个成片像素对应一个设备像素（CSS 尺寸按 DPR 折算），不缩放。
          surface.style.width = `${img.naturalWidth / request.density}px`;
          surface.style.height = `${img.naturalHeight / request.density}px`;
          surface.style.left = "50%";
          surface.style.top = "50%";
          surface.style.transform = "translate(-50%, -50%)";
        } else {
          surface.style.width = "";
          surface.style.height = "";
          surface.style.left = "";
          surface.style.top = "";
          surface.style.transform = "";
        }
        ctx.drawImage(img, 0, 0);
        surface.hidden = false;
        previewSurfaceTag = request.tag;
        if (observationMeta) {
          previewMeta = observationMeta;
          previewMetaSpecKey = request.specKey;
        }
        if (request.actual && actualRegion) {
          currentActualRegion = actualRegion;
          setValue("export-preview-x", actualRegion[0]);
          setValue("export-preview-y", actualRegion[1]);
          syncMinimapVisual(true);
        } else if (!request.actual) {
          currentActualRegion = null;
          if (observationMeta) {
            storeMinimapFromImage(
              request.rowKey,
              request.specKey,
              observationMeta.bindingSha256,
              img,
            );
          }
          syncMinimapVisual(false);
        }
        let native = false;
        const presentOwner = panelOwner;
        if (headroom) {
          const rect = surface.getBoundingClientRect();
          if (rect.width > 0 && rect.height > 0 && current()) {
            native = await invoke("prod_edr_present", {
              key: nativeKey, headroom, owner: presentOwner,
              displayGeneration: request.displayGeneration,
              rect: { x: rect.left, y: rect.top, width: rect.width, height: rect.height },
            }).catch(() => false);
          }
          if (!current()) {
            if (native) {
              // 迟到接纳的原生层按发起所有权撤下；过期所有权的隐藏会被服务端拒绝。
              void invoke("prod_edr_hide", {
                keepProbe: false, owner: presentOwner, displayGeneration: request.displayGeneration,
              }).catch(() => {});
            }
            return;
          }
        }
        nativePresented = Boolean(native);
        lastNativeHeadroom = native ? headroom : null;
        lastExportPresentation = hdr
          ? (request.checkView ? "simulated" : native ? "hdr" : "simulated")
          : "sdr";
        if (hdr && !native) hideExportEdr(true);
        exportDisplayUpdating = false;
        el.previewMeta.textContent = `${hdr ? "HDR HEIC · BT.2020 PQ · 10 位" : `${p3 ? "Display P3" : "sRGB"} · SDR`} · ${width} × ${height}`;
        el.previewNote.textContent = [
          request.actual && actualRegion
            ? `100% 局部 · 实际区域 左 ${actualRegion[0]} 上 ${actualRegion[1]} · ${actualRegion[2]}×${actualRegion[3]} · 1 像素 = 1 设备像素`
            : "适窗预览",
          p3 && !p3Screen ? "当前屏幕按 sRGB 显示" : "",
          hdr
            ? (request.checkView
              ? "HDR 成片 · SDR 检查（原生 EDR 不可叠加警示）"
              : native ? "原生 EDR" : "HDR 成片 · SDR 模拟")
            : "",
          lossyPreviewNote(request.args.output.encode.format),
        ].filter(Boolean).join(" · ");
        previewState = "ready";
        setPreviewActions("none", request.actual);
        markPreviewReady();
        syncExportColorStatus();
        if (request.diagRequested) {
          void fetchExportDiagnostics(request, identity, actualRegion);
        } else {
          exportDiagPending = false;
          syncExportDiagUi();
        }
        if (request.actual && !minimapCache.has(`${request.rowKey}|${request.specKey}`)) {
          ensureMinimap(request.rowKey, request.specKey, request.args);
        }
        if (hdr && !request.args.view.clip && !request.checkView) {
          const onScreen = async (): Promise<void> => {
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
    } catch (error: any) {
      if (current()) {
        previewState = "failed";
        exportDisplayUpdating = false;
        clearPreviewSurface();
        clearExportDiagData();
        if (request.actual) {
          currentActualRegion = null;
          renderMinimapFrame();
          syncMinimapVisual(true);
        }
        setPreviewActions("failed", request.actual);
        const reason = explainExport(error?.message ?? error);
        el.previewNote.textContent = request.actual
          ? `100% 局部无法生成：${reason} 可重试、回到适窗，或按有效计划继续导出。目标位置已保留。`
          : `成片预览暂未生成：${reason} 可重试，或按有效计划继续导出。`;
        syncExportColorStatus();
      }
    } finally {
      previewRunning = false;
      if (nextPreview) void runPreview();
    }
  }

  /** V4-11/9：应用一个已核验的目标目录并进入预检。 */
  function applyChosenDir(captured: PendingExport, path: string): void {
    if (pendingExport !== captured) return;
    defaultCandidate = null;
    if (el.useDefault) el.useDefault.hidden = true;
    captured.chosenDir = path;
    if (el.location) {
      el.location.hidden = false;
      el.location.textContent = `位置：${path}`;
    }
    if (el.locationText) el.locationText.textContent = path;
    refreshReview();
  }

  /** V4-11/9：打开面板时读取本机上次确认目录：身份仍可用直接预检，旧偏好仅路径需确认。 */
  async function loadDefaultDirectory(captured: PendingExport): Promise<void> {
    const intent = captured.intent;
    const result = await invoke("prod_export_directory_default").catch(() => null) as {
      path?: string; available?: boolean; identity?: string | null; identityMatches?: boolean;
    } | null;
    if (pendingExport !== captured || intent !== exportIntent || captured.chosenDir) return;
    defaultCandidate = null;
    if (el.useDefault) el.useDefault.hidden = true;
    if (!result?.path) return;
    const path = String(result.path);
    if (result.available && result.identityMatches) {
      applyChosenDir(captured, path);
      return;
    }
    if (result.available && !result.identity) {
      defaultCandidate = path;
      if (el.useDefault) el.useDefault.hidden = false;
      if (el.locationText) el.locationText.textContent = `上次位置：${path}（仅记录路径，请确认使用）`;
      return;
    }
    if (result.available && result.identity && !result.identityMatches) {
      if (el.locationText) el.locationText.textContent = `上次位置已被其他目录替换：${path}，请重新选择文件夹`;
      status("上次确认的目录已被替换，请重新选择文件夹");
      return;
    }
    if (el.locationText) el.locationText.textContent = `上次确认的目录当前不可用：${path}，请重新选择文件夹`;
    status("上次确认的目录当前不可用，请重新选择文件夹");
  }

  async function confirmDefaultDirectory(): Promise<void> {
    const captured = pendingExport;
    const path = defaultCandidate;
    if (!captured || !path) return;
    const intent = captured.intent;
    try {
      const result = await invoke("prod_export_directory_confirm", { path }) as {
        path?: string; available?: boolean;
      } | null;
      if (pendingExport !== captured || intent !== exportIntent) return;
      if (!result?.available) {
        fail("该位置当前不可用，请重新选择文件夹");
        return;
      }
      applyChosenDir(captured, String(result.path ?? path));
      clearError();
    } catch (error: any) {
      if (pendingExport === captured) fail(error?.message || String(error));
    }
  }

  /** V4-05/2.4：正式单张导出按钮与 ⌘E 共用同一异步结算入口。先过确认结算闸口，再捕获预检上下文。 */
  async function requestOpenExport(named: NamedSetArg | null = null, returnToSet: ((batch?: unknown) => void) | null = null): Promise<void> {
    if (!named && beforeOpenExport) {
      let verdict: { proceed?: boolean; message?: string } | null = null;
      try {
        verdict = (await beforeOpenExport()) ?? null;
      } catch (error: any) {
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

  /** 把持久偏好默认格式与尺寸写到新表单的单选控件（不影响已打开草稿）。 */
  function applyExportDefaults(): void {
    let defaults: { format?: unknown; size?: unknown } | null = null;
    try {
      const raw = doc.defaultView?.localStorage?.getItem("lumicraft.export.defaults.v1");
      if (raw) defaults = JSON.parse(raw) as { format?: unknown; size?: unknown };
    } catch {
      defaults = null;
    }
    const format = defaults?.format === "jpeg" || defaults?.format === "tiff" ? defaults.format : "png";
    const size = defaults?.size === "fit2048" ? "fit2048" : "original";
    for (const input of Array.from(doc.querySelectorAll<HTMLInputElement>(`input[name="export-format"][value="${format}"]`) ?? [])) {
      input.checked = true;
    }
    for (const input of Array.from(doc.querySelectorAll<HTMLInputElement>(`input[name="export-size"][value="${size}"]`) ?? [])) {
      input.checked = true;
    }
  }

  function openExportDialog(named: NamedSetArg | null = null, returnToSet: ((batch?: unknown) => void) | null = null): void {
    if (!guardPendingConfirmation()) return;
    if (named?.setId) {
      openPhotoSetExport(named, returnToSet);
      return;
    }
    resetExportDiagnostics(true);
    try {
      const fresh = el.dialog.hidden || !pendingExport;
      if (pendingExport) retireIntent();
      refreshPresetList();
      // V4-21/任务2：打开面板时装载具名水印（迟到结果按代次丢弃）。
      void refreshNamedWatermarks();
      const context = readExportContext();
      if (!context.sessionToken) throw new Error("service.session.none");
      const captured = openExportContext(context);
      if (fresh) {
        // V4-21/任务12：新建导出表单采用持久偏好中的格式/尺寸默认值；
        // 已打开的草稿、命名预设与冻结队列不受影响。
        applyExportDefaults();
        previewMemory.clear();
        minimapCache.clear();
        panelHandoff = normalizeHandoff(context.observation);
      }
      previewMeta = null;
      previewMetaSpecKey = "";
      activeSpecKey = "";
      currentActualRegion = null;
      nextRegionRequest = null;
      minimapToken += 1;
      minimapPendingKey = null;
      minimapDrag = null;
      const scope = (radioValue("export-scope", "current") ?? "current") as ExportScopeName;
      const intent = exportIntent + 1;
      exportIntent = intent;
      pickIntent += 1;
      pendingExport = {
        ...captured,
        hdrSource: Boolean(context.doc?.hdr && !context.doc.hdr.blocked),
        sourceDir: context.sourceDir || null,
        format: radioValue("export-format", "png") ?? "png",
        scope,
        intent,
        // UI03 D3：新开面板不继承上次目录；关面板作废意图。
        chosenDir: null,
      };
      if (fresh) {
        panelOwner = `export:${intent}:${++panelOwnerSeq}`;
        nativePresented = false;
        lastNativeHeadroom = null;
        lastExportPresentation = null;
        exportDisplayUpdating = true;
        claimExportEdr();
      } else {
        exportDisplayUpdating = false;
      }
      manifest = null;
      cullingPlan = null;
      preparingIntent = 0;
      submitting = false;
      currentRowIndex = 0;
      reviewError = null;
      excludeChanged = false;
      resetTiming();
      if (el.location) {
        el.location.hidden = true;
        el.location.textContent = "";
      }
      if (el.locationText) el.locationText.textContent = "尚未选择文件夹";
      if (el.scopeBar) el.scopeBar.hidden = false;
      renderManifest(null);
      updatePreviewRows();
      syncOutputForm();
      void invoke("prod_export_capabilities").then((items: ExportCapability[]) => {
        capabilities = items ?? [];
        if (intent === exportIntent) syncOutputForm();
      }).catch(() => {});
      const setLabel = control("export-named-set");
      if (setLabel) setLabel.hidden = true;
      const hiddenRow = control("export-culling-hidden-row");
      if (hiddenRow) hiddenRow.hidden = true;
      const group = Boolean(captured.workspaceId);
      for (const item of ["current", "selected", "all", "stars"]) {
        const scopeEl = doc.getElementById(`export-scope-${item}`) as HTMLInputElement | null;
        if (scopeEl) {
          scopeEl.disabled = !group && item !== "current";
          const label = scopeEl.closest?.("label");
          if (label) label.hidden = false;
        }
      }
      const count = scopeIds(captured, "selected").length;
      const selectedEl = doc.getElementById("export-scope-selected") as HTMLInputElement | null;
      const selectedCountEl = doc.getElementById("export-scope-selected-count");
      if (selectedEl) selectedEl.disabled = count === 0;
      if (selectedCountEl) selectedCountEl.textContent = `所选 ${count} 张`;
      const allCountEl = doc.getElementById("export-scope-all-count");
      if (allCountEl) allCountEl.textContent = `整组 ${captured.entries.length} 张`;
      // C22：零星标不可选「导出星标」，不回退为整组。
      const starsCount = scopeIds(captured, "stars").length;
      const starsEl = doc.getElementById("export-scope-stars") as HTMLInputElement | null;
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
      void refreshPreview();
      if (scope !== "current") void prepareManifest(intent, pendingExport, scope);
      void loadDefaultDirectory(pendingExport);
    } catch (error: any) {
      fail(error?.message || String(error));
    }
  }

  /** V4-11/3：命名组图导出。按组 ID 与组修订读取全组清单；开窗失败或组已变化时交还组图。 */
  function openPhotoSetExport(named: NamedSetArg, returnToSet: ((batch?: unknown) => void) | null): void {
    if (!guardPendingConfirmation()) return;
    resetExportDiagnostics(true);
    let opened = false;
    try {
      if (pendingExport) retireIntent();
      previewMemory.clear();
      minimapCache.clear();
      panelHandoff = null;
      previewMeta = null;
      previewMetaSpecKey = "";
      activeSpecKey = "";
      currentActualRegion = null;
      nextRegionRequest = null;
      minimapToken += 1;
      minimapPendingKey = null;
      minimapDrag = null;
      refreshPresetList();
      const intent = exportIntent + 1;
      exportIntent = intent;
      pickIntent += 1;
      panelOwner = `export:${intent}:${++panelOwnerSeq}`;
      nativePresented = false;
      lastNativeHeadroom = null;
      lastExportPresentation = null;
      exportDisplayUpdating = true;
      claimExportEdr();
      pendingExport = {
        session: "0",
        sourceSha256: null,
        editContext: 0,
        workspaceId: null,
        currentId: null,
        selected: [],
        stars: [],
        starGeneration: 0,
        sourceDir: null,
        baseRevision: 0,
        variant: null,
        entries: [],
        hdrSource: false,
        format: radioValue("export-format", "png") ?? "png",
        scope: "all",
        intent,
        chosenDir: null,
        photoSet: { setId: named.setId, revision: named.revision, displayName: named.displayName ?? "" },
        returnToSet,
      };
      manifest = null;
      cullingPlan = null;
      preparingIntent = 0;
      submitting = false;
      currentRowIndex = 0;
      reviewError = null;
      excludeChanged = false;
      resetTiming();
      if (el.location) {
        el.location.hidden = true;
        el.location.textContent = "";
      }
      if (el.locationText) el.locationText.textContent = "尚未选择文件夹";
      if (el.scopeBar) el.scopeBar.hidden = true;
      renderManifest(null);
      updatePreviewRows();
      syncOutputForm();
      void invoke("prod_export_capabilities").then((items: ExportCapability[]) => {
        capabilities = items ?? [];
        if (intent === exportIntent) syncOutputForm();
      }).catch(() => {});
      const setLabel = control("export-named-set");
      if (setLabel) {
        setLabel.hidden = false;
        setLabel.textContent = named.displayName ?? "";
      }
      const hiddenRow = control("export-culling-hidden-row");
      if (hiddenRow) hiddenRow.hidden = true;
      for (const item of ["current", "selected", "all", "stars"]) {
        const scopeEl = doc.getElementById(`export-scope-${item}`) as HTMLInputElement | null;
        if (scopeEl) {
          scopeEl.disabled = true;
          const label = scopeEl.closest?.("label");
          if (label) label.hidden = true;
        }
      }
      updateNote();
      refreshStart();
      el.dialog.hidden = false;
      onDialogOpen?.(el.dialog);
      clearError();
      void refreshReconcile().catch(() => {});
      opened = true;
      void preparePhotoSetManifest(intent, pendingExport);
      void loadDefaultDirectory(pendingExport);
    } catch (error: any) {
      if (!opened) returnToSet?.();
      fail(error?.message || String(error));
    }
  }

  async function preparePhotoSetManifest(intent: number, captured: PendingExport): Promise<void> {
    const ps = captured.photoSet;
    if (!ps) return;
    preparingIntent = intent;
    refreshStart();
    try {
      const req = buildPhotoSetManifestRequest(ps, intent);
      const value = await invoke("prod_export_manifest", { req }) as ExportManifestView & { manifestId: number };
      if (intent !== exportIntent || pendingExport !== captured) return;
      if (photoSetManifestStale(value as unknown as PhotoSetManifestView, ps)) {
        renderManifest(null);
        abortPhotoSetOpen();
        fail("组图已变化，请重新打开组图后再导出");
        return;
      }
      const previousKey = currentRow()?.key ?? null;
      manifest = value;
      setRowsPreservingKey(previousKey);
      markRowsReady();
      renderManifest(manifest);
      updatePreviewRows();
      void refreshPreview();
      updateNote();
    } catch (error: any) {
      if (intent === exportIntent) {
        const message = error?.message || String(error);
        abortPhotoSetOpen();
        fail(message);
      }
    } finally {
      if (intent === exportIntent) {
        preparingIntent = 0;
        refreshReview();
      }
    }
  }

  function abortPhotoSetOpen(): void {
    const returnToSet = pendingExport?.returnToSet;
    retireIntent();
    if (el.dialog) el.dialog.hidden = true;
    onDialogClose?.();
    returnToSet?.();
  }

  async function refreshBatch(batchId?: number | null): Promise<ExportBatchView | null> {
    const batch = await invoke("prod_export_status", batchId == null ? {} : { batchId }) as ExportBatchView | null;
    if (!batch || (currentBatch && (currentBatch.batchId ?? 0) > (batch.batchId ?? 0))) return currentBatch;
    if (currentBatch?.batchId === batch.batchId && currentBatch?.done && !batch.done) return currentBatch;
    adoptBatch(batch);
    if (batch.done) void refreshReconcile().catch(() => {});
    return batch;
  }

  function adoptBatch(batch: ExportBatchView): void {
    if (currentBatch && (batch.batchId ?? 0) < (currentBatch.batchId ?? 0)) return;
    currentBatch = batch;
    onBatchRefresh?.(batch);
    const { total, published, failed, done } = summarizeBatch(batch);
    const completed = (batch.items ?? []).filter((item) => !["pending", "running"].includes(item.status ?? "")).length;
    if (progressTimer) clearTimeout(progressTimer);
    if (hideProgress) clearTimeout(hideProgress);
    if (el.progress) {
      el.progress.max = Math.max(1, total);
      el.progress.value = completed;
      el.progress.hidden = done;
    }
    if (!done) {
      exportTaskState(`导出中 · ${completed} / ${total}`);
      progressTimer = setTimeout(() => {
        refreshBatch(batch.batchId).catch((error: any) => fail(error?.message || String(error)));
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
  function renderReconcile(result: ReconcileView | null | undefined): void {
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
    const label: Record<string, string> = { settling: "正在落定", published: "已确认发布", needs_review: "待核对" };
    const lines = items.map((item) => {
      const when = item.publishedAt ? ` · ${new Date(item.publishedAt * 1000).toLocaleString()}` : "";
      const where = item.path ? ` · ${item.path}` : "";
      const why = item.reason ? `（${item.reason}）` : "";
      return `${item.fileName}：${label[item.status ?? ""] ?? item.status}${when}${where}${why}`;
    });
    if (readError) lines.push(`发布记录读取受阻：${readError}；修复访问条件后可重新核对`);
    if (damaged.length) lines.push(`损坏记录 ${damaged.length} 项：${damaged.join("、")}；其余健康项照常显示`);
    if (el.reconcileText) el.reconcileText.textContent = `发布核对：\n${lines.join("\n")}`;
    const reviewable = Boolean(readError)
      || damaged.length > 0
      || items.some((item) => item.status === "needs_review" && !item.inFlight);
    if (el.reconcileRun) el.reconcileRun.hidden = !reviewable;
  }

  async function refreshReconcile(): Promise<ReconcileView> {
    const result = await invoke("prod_publish_reconcile") as ReconcileView;
    renderReconcile(result);
    onReconcile?.();
    return result;
  }

  /**
   * UI03 D3/T07：第一步只选目录并回填面板，绝不启动批次。取消保留先前目录，
   * 关面板／上下文过期作废；原生对话框返回后焦点回选址控件。
   */
  async function pickDirectory(): Promise<void> {
    const captured = pendingExport;
    if (!captured) return;
    const intent = captured.intent;
    const pick = ++pickIntent;
    let chosen: string | null | undefined;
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
    } catch (error: any) {
      if (pick === pickIntent) fail(error?.message || String(error));
      return;
    }
    if (
      pick !== pickIntent ||
      intent !== exportIntent ||
      pendingExport !== captured ||
      (!captured.photoSet && !captured.culling && exportContextStale(captured, readExportContext()))
    ) return;
    if (!chosen) {
      // 取消选址保留先前已选目录与面板；焦点回选址控件。
      el.pickDir?.focus?.();
      status("已取消选择文件夹：保留先前位置");
      return;
    }
    defaultCandidate = null;
    if (el.useDefault) el.useDefault.hidden = true;
    captured.chosenDir = chosen;
    if (el.location) {
      el.location.hidden = false;
      el.location.textContent = `位置：${chosen}`;
    }
    if (el.locationText) el.locationText.textContent = chosen;
    refreshReview();
    el.pickDir?.focus?.();
    clearError();
  }

  async function queryAcceptState(reviewId: number): Promise<{ state: string; batchId?: number; queueId?: string } | null> {
    try {
      const result = await invoke("prod_export_accept_state", { preflightId: reviewId }) as {
        state?: string; batchId?: number; queueId?: string;
      } | null;
      if (!result?.state) return null;
      return { state: String(result.state), batchId: result.batchId, queueId: result.queueId };
    } catch {
      return null;
    }
  }

  function closePanelAfterAccept(captured: PendingExport, wasCulling: boolean, batch?: unknown): void {
    if (pendingExport !== captured) return;
    if (submitFlight?.closed) {
      pendingExport = null;
      cullingPlan = null;
      manifest = null;
      renderManifest(null);
      pickIntent += 1;
      return;
    }
    el.dialog.hidden = true;
    hideExportEdr(false);
    releasePreviewObservation();
    onDialogClose?.();
    pendingExport = null;
    cullingPlan = null;
    if (wasCulling) restoreCullingOrigin();
    captured.returnToSet?.(batch ?? null);
    manifest = null;
    renderManifest(null);
    pickIntent += 1;
  }

  /** V4-11/10：提交回执异常时以确认标识查询服务记录：已接纳转任务视图，未接纳可重核，未明禁止重发。 */
  async function handleUncertainAccept(
    captured: PendingExport,
    preflight: { id: number; valid: number },
    message: string,
    wasCulling: boolean,
  ): Promise<void> {
    const state = await queryAcceptState(preflight.id);
    const closed = submitFlight?.closed === true;
    if (state?.state === "accepted") {
      const batchId = state.batchId;
      const wire = batchId != null
        ? await invoke("prod_export_status", { batchId }).catch(() => null) as ExportBatchView | null
        : null;
      if (wire) adoptBatch(wire);
      if (!wire) exportTaskState("已接纳导出 · 可在任务中继续");
      status(`已接纳导出 ${preflight.valid} 张：${wire ? "正在后台执行" : "尚未开始，可在任务中继续"}`);
      clearError();
      if (!closed) {
        const acceptedBatch = wire ?? (batchId != null ? { batchId } : null);
        closePanelAfterAccept(captured, wasCulling, acceptedBatch);
      }
      return;
    }
    if (state?.state === "notAccepted") {
      if (!closed) {
        fail(explainExport(message));
        refreshReview();
      } else {
        status("导出未接纳，可重新进入导出重试");
      }
      return;
    }
    // accepting 或 unknown：状态未明，维持同一请求，禁止按同一计划再次起批。
    blockedReviewId = preflight.id;
    submitUncertain = true;
    exportTaskState("正在确认导出…");
    status("正在确认导出：状态未明，暂不能按同一计划再次起批，可从任务入口查看");
    if (!closed) fail("正在确认导出：状态未明，暂不能按同一计划再次起批，可从任务入口查看");
    updateNote();
  }

  function guardPendingConfirmation(): boolean {
    if (!submitUncertain && blockedReviewId == null) return true;
    const reviewId = blockedReviewId;
    if (reviewId != null) {
      void queryAcceptState(reviewId).then((state) => {
        if (!state || state.state === "unknown" || state.state === "accepting") return;
        blockedReviewId = null;
        submitUncertain = false;
        if (state.state === "accepted") {
          exportTaskState("已接纳导出 · 可在任务中继续");
          status(`上次导出已接纳${state.queueId ? `（队列 ${state.queueId}）` : ""}，可在任务中查看`);
        } else {
          status("上次导出未接纳，可重新核对后提交");
        }
      }).catch(() => {});
    }
    fail("上次提交状态尚未确认，请稍候重试或从任务入口查看");
    return false;
  }

  /** UI03 D3/T07：第二步明确提交已展示的清单与目录；只调用一次正式入口。 */
  async function submitExport(): Promise<void> {
    const captured = pendingExport;
    if (!captured || submitting || submitUncertain) return;
    const scope = captured.scope;
    if (!captured.chosenDir || preparingIntent !== 0 || !review?.valid) {
      status("请先选择文件夹并等待清单就绪");
      return;
    }
    if (!captured.photoSet && !captured.culling && !canSubmitExport(captured, readExportContext(), captured.chosenDir)) {
      status("会话已变：请重新打开导出面板");
      return;
    }
    const wasCulling = Boolean(captured.culling);
    const preflight = review;
    const excludedRows = excludedRowKeys();
    submitting = true;
    submitFlight = { captured, closed: false };
    refreshStart();
    try {
      const batch = await invoke("prod_export_begin", {
        req: preflight.req,
        preflightId: preflight.id,
        ...(excludedRows.length ? { excludedRows } : {}),
      }) as ExportBatchView;
      adoptBatch(batch);
      status(`导出${formatScope(scope)} ${batch.items?.length ?? 0} 张 → ${captured.chosenDir}`);
      clearError();
      closePanelAfterAccept(captured, wasCulling, batch);
    } catch (error: any) {
      const message = String(error?.message ?? error);
      if (message.includes("stale")) {
        // V4-11：清单/版本变化后以新意图重取清单并重新预检，列出变化行供核对或排除。
        recheckRows();
        if (submitFlight?.closed) status(explainExport(message));
        else fail(explainExport(message));
      } else {
        await handleUncertainAccept(captured, preflight, message, wasCulling);
      }
    } finally {
      const flight = submitFlight;
      submitting = false;
      submitFlight = null;
      if (flight?.closed && pendingExport === captured) {
        pendingExport = null;
        manifest = null;
        cullingPlan = null;
        renderManifest(null);
        pickIntent += 1;
      }
      refreshStart();
    }
  }

  /** UI03 D3：取消当前草案并关面板；迟到的选址／清单回执不得复活。送交后关闭保留在途请求。 */
  function closeDialog(): void {
    hideExportEdr(false);
    releasePreviewObservation();
    const returnToSet = pendingExport?.returnToSet;
    const wasCulling = Boolean(pendingExport?.culling);
    if (submitting && submitFlight && pendingExport) {
      submitFlight.closed = true;
      el.dialog.hidden = true;
      onDialogClose?.();
      status("正在确认导出：可稍后在任务中查看");
      if (wasCulling) restoreCullingOrigin();
      else if (returnToSet) returnToSet();
      else doc.getElementById("export-open")?.focus?.();
      return;
    }
    formatNotice = "";
    if (submitUncertain) {
      retireIntent();
      el.dialog.hidden = true;
      onDialogClose?.();
      status("正在确认导出：状态未明，可从任务入口查看后再试");
      if (wasCulling) restoreCullingOrigin();
      else if (returnToSet) returnToSet();
      else doc.getElementById("export-open")?.focus?.();
      return;
    }
    retireIntent();
    el.dialog.hidden = true;
    onDialogClose?.();
    status("已取消导出：未写任何文件");
    if (wasCulling) {
      restoreCullingOrigin();
      return;
    }
    if (returnToSet) returnToSet();
    else doc.getElementById("export-open")?.focus?.();
  }

  // V3-18/2.6：本机导出预设。持久化失败只影响跨会话保留，不影响本次出片。
  function presetStorage(): PresetStorage | null {
    return (doc.defaultView?.localStorage ?? null) as PresetStorage | null;
  }

  function refreshPresetList(): void {
    const select = doc.getElementById("export-preset-list") as HTMLSelectElement | null;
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

  function applyPreset(): void {
    const name = (doc.getElementById("export-preset-list") as HTMLSelectElement | null)?.value ?? "";
    const settings = findExportPreset(loadExportPresets(presetStorage()), name);
    if (!settings) {
      status("先选择一个导出预设");
      return;
    }
    const setRadio = (group: string, target: string): void => {
      // 显式清同组：真实 radio 会自动互斥，桩与无障碍替身不一定，这里保证唯一选中。
      for (const node of Array.from(doc.querySelectorAll<HTMLInputElement>(`input[name="${group}"]`) ?? [])) {
        node.checked = node.value === target;
      }
    };
    setRadio("export-format", settings.format);
    setRadio("export-size", settings.size);
    const edge = doc.getElementById("export-max-edge") as HTMLInputElement | null;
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
    const naming = settings.naming ?? { mode: "original", prefix: "", suffix: "" };
    setRadio("export-naming", naming.mode ?? "original");
    const prefix = doc.getElementById("export-naming-prefix") as HTMLInputElement | null;
    if (prefix) prefix.value = naming.prefix ?? "";
    for (const [id, tag] of [
      ["export-privacy-shutter", "shutter"],
      ["export-privacy-aperture", "aperture"],
      ["export-privacy-iso", "iso"],
      ["export-privacy-focal", "focalLength"],
    ] as const) {
      const node = control(id);
      if (node) node.checked = (settings.privacyKeep ?? []).includes(tag);
    }
    if (pendingExport) pendingExport.format = settings.format ?? "png";
    formatNotice = "";
    settingsChanged();
    const note = control("export-preset-note");
    if (note) note.textContent = `已应用预设「${name}」：${formatSummary()}。当前范围与导出目录仍由本面板确认。`;
    status(`已应用导出预设：${name}`);
  }

  /** V4-11：应用预设后可见的生效规格摘要（格式、裁后尺寸、色彩与位深等）。 */
  function formatSummary(): string {
    const format = (pendingExport?.format ?? radioValue("export-format", "png") ?? "png").toUpperCase();
    const sizeChoice = radioValue("export-size", "original");
    const custom = value("export-custom-size");
    const customLabel: Record<string, string> = {
      longEdge: "长边", shortEdge: "短边", fitBox: "宽高框", scalePermille: "缩放",
    };
    const sizeText = custom
      ? custom === "fitBox"
        ? `${value("export-max-edge")}×${value("export-size-height")}（宽高框）`
        : custom === "scalePermille"
          ? `${Number(value("export-max-edge")) / 10}%（缩放）`
          : `${value("export-max-edge")}（${customLabel[custom] ?? custom}）`
      : sizeChoice === "fit2048" ? "长边 2048" : "原尺寸";
    const color = value("export-color", "srgb") === "displayP3" ? "Display P3" : "sRGB";
    const depth = value("export-depth", "eight") === "sixteen" ? "16 位" : "8 位";
    const parts = [format, sizeText, color, depth];
    if (checked("export-sharpen")) parts.push("输出锐化");
    if (value("export-watermark").trim()) parts.push("水印");
    return parts.join(" · ");
  }

  function currentPresetSettings(): ExportPresetSettings {
    const options = buildExportOptions({
      radio: (name) => radioValue(name),
      value: (id) => (doc.getElementById(id) as ControlEl | null)?.value ?? "",
      checked: (id) => (doc.getElementById(id) as ControlEl | null)?.checked === true,
    });
    const size = radioValue("export-size", "original") ?? "original";
    const edge = (doc.getElementById("export-max-edge") as HTMLInputElement | null)?.value ?? "";
    const encode = exportOptions().output.encode;
    return {
      ...encode,
      format: radioValue("export-format", "png") ?? encode.format,
      size,
      maxEdge: value("export-custom-size") ? edge : "",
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

  function savePreset(): void {
    const input = doc.getElementById("export-preset-name") as HTMLInputElement | null;
    const name = (input?.value ?? "").trim() || (doc.getElementById("export-preset-list") as HTMLSelectElement | null)?.value || "";
    if (!name) {
      status("请先输入预设名");
      return;
    }
    const presets = upsertExportPreset(loadExportPresets(presetStorage()), name, currentPresetSettings());
    saveExportPresets(presets, presetStorage());
    refreshPresetList();
    const select = doc.getElementById("export-preset-list") as HTMLSelectElement | null;
    if (select) select.value = name;
    status(`已保存导出预设：${name}`);
  }

  function deletePreset(): void {
    const name = (doc.getElementById("export-preset-list") as HTMLSelectElement | null)?.value ?? "";
    if (!name) {
      status("先选择一个导出预设");
      return;
    }
    const presets = removeExportPreset(loadExportPresets(presetStorage()), name);
    saveExportPresets(presets, presetStorage());
    refreshPresetList();
    status(`已删除导出预设：${name}`);
  }

  function renamePreset(): void {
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

  function settingsChanged(changeFormat = false): void {
    if (!pendingExport) return;
    const presetNote = control("export-preset-note");
    if (presetNote) presetNote.textContent = "";
    // 尺寸/格式/颜色变化：旧的实际区域与临时尺寸作废，保留逐行观察点由服务重新映射。
    previewMeta = null;
    previewMetaSpecKey = "";
    currentActualRegion = null;
    nextRegionRequest = null;
    clearExportDiagData({ exitPick: true });
    minimapToken += 1;
    minimapPendingKey = null;
    minimapDrag = null;
    renderMinimapFrame();
    syncOutputForm(changeFormat);
    updateNote();
    refreshReview();
    void refreshPreview();
  }

  // ---- V4-21/任务2：具名文字水印 ----------------------------------------------------

  function namedWatermarkNote(text: string): void {
    const node = control("export-watermark-named-note");
    if (node) node.textContent = text;
  }

  /** 装载具名水印并填充选用列表；档库未接入或读取失败时整行隐藏。 */
  async function refreshNamedWatermarks(): Promise<void> {
    const row = control("export-watermark-named-row");
    const select = control("export-watermark-named") as HTMLSelectElement | null;
    if (!row || !select) return;
    const seq = ++namedWatermarkSeq;
    let list: NamedWatermarkRecord[] | null = null;
    try {
      const value = await invoke("prod_resource_watermarks") as NamedWatermarkRecord[] | null;
      list = Array.isArray(value) ? value : [];
    } catch {
      list = null;
    }
    if (seq !== namedWatermarkSeq) return; // 重开面板后的迟到结果不再应用
    if (!list) {
      row.hidden = true;
      return;
    }
    namedWatermarks = list;
    const previous = select.value;
    select.replaceChildren();
    const blank = doc.createElement("option");
    blank.value = "";
    blank.textContent = "（不使用具名水印）";
    select.appendChild(blank);
    for (const record of list) {
      const option = doc.createElement("option");
      option.value = record.watermarkId;
      option.textContent = record.name;
      select.appendChild(option);
    }
    if (list.some((record) => record.watermarkId === previous)) select.value = previous;
    row.hidden = false;
  }

  /** 选用具名水印：把保存时的文字与样式四元组填回表单字段。 */
  function applyNamedWatermark(id: string): void {
    const record = namedWatermarks.find((item) => item.watermarkId === id);
    if (!record) return;
    const fields = watermarkToFormFields(record);
    setValue("export-watermark", fields.text);
    setValue("export-watermark-corner", fields.corner);
    setValue("export-watermark-size", fields.sizePercent);
    setValue("export-watermark-opacity", fields.opacityPercent);
    settingsChanged();
  }

  async function saveNamedWatermark(): Promise<void> {
    if (savingWatermark) return;
    const text = value("export-watermark").trim();
    const name = value("export-watermark-name").trim();
    if (!text || !name) {
      namedWatermarkNote(!text ? "先填写水印文字" : "请填写另存名称");
      return;
    }
    savingWatermark = true;
    try {
      const req = watermarkSaveRequest(
        name,
        text,
        value("export-watermark-corner", "bottomRight"),
        value("export-watermark-size", "7"),
        value("export-watermark-opacity", "70"),
      );
      await invoke("prod_resource_save_watermark", { req });
      namedWatermarkNote(`已另存「${name}」`);
      setValue("export-watermark-name", "");
      await refreshNamedWatermarks();
      const created = namedWatermarks.find((item) => item.name === name);
      if (created) setValue("export-watermark-named", created.watermarkId);
    } catch (error: unknown) {
      namedWatermarkNote(
        String(error).includes("preset.duplicate") ? "同名具名水印已存在" : "另存失败，请重试",
      );
    } finally {
      savingWatermark = false;
    }
  }

  function bindButtons(): void {
    if (buttonsBound) return;
    buttonsBound = true;
    const refreshHdrLayout = (): void => {
      if (pendingExport?.format === "heif10" && !el.dialog.hidden) refreshPreview();
    };
    el.dialog?.addEventListener?.("scroll", refreshHdrLayout, true);
    doc.defaultView?.addEventListener?.("resize", refreshHdrLayout);
    doc.getElementById("export-open")?.addEventListener("click", () => { void requestOpenExport(); });
    // V4-05/2.4：⌘E 与导出按钮共用同一异步结算入口；输入框、已打开的导出面板与其他弹窗不接管。
    doc.defaultView?.addEventListener?.("keydown", (event: KeyboardEvent) => {
      if (!(event.metaKey || event.ctrlKey) || event.shiftKey || event.altKey) return;
      if (String(event.key).toLowerCase() !== "e") return;
      const target = event.target as HTMLElement | null;
      const tag = target?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || target?.isContentEditable) return;
      if (el.dialog && !el.dialog.hidden) return;
      if (canRequestOpen && !canRequestOpen()) return;
      event.preventDefault();
      void requestOpenExport();
    });
    doc.getElementById("export-cancel")?.addEventListener("click", closeDialog);
    doc.getElementById("export-dismiss")?.addEventListener("click", closeDialog);
    doc.getElementById("export-preset-apply")?.addEventListener("click", applyPreset);
    doc.getElementById("export-preset-save")?.addEventListener("click", savePreset);
    control("export-preset-rename")?.addEventListener("click", renamePreset);
    doc.getElementById("export-preset-delete")?.addEventListener("click", deletePreset);
    // V4-21/任务2：具名文字水印的选用与另存。
    control("export-watermark-named")?.addEventListener("change", () => {
      applyNamedWatermark(value("export-watermark-named"));
    });
    doc.getElementById("export-watermark-save-named")?.addEventListener("click", () => {
      void saveNamedWatermark();
    });
    bindRadio("export-scope", () => {
      const scopeValue = (radioValue("export-scope", "current") ?? "current") as ExportScopeName;
      if (pendingExport?.culling) {
        pendingExport.culling.scope = scopeValue as CullingExportScope;
        pendingExport.scope = scopeValue;
        syncCullingScopeControls();
        prepareCullingScope(pendingExport);
        return;
      }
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
    control("export-culling-include-hidden")?.addEventListener("change", () => {
      const culling = pendingExport?.culling;
      if (!culling) return;
      culling.includeHidden = checked("export-culling-include-hidden");
      syncCullingScopeControls();
      prepareCullingScope(pendingExport as PendingExport);
    });
    bindRadio("export-format", () => {
      if (!pendingExport) return;
      formatNotice = "";
      pendingExport.format = radioValue("export-format", "png") ?? "png";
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
    control("export-preview-actual")?.addEventListener("change", () => {
      nextRegionRequest = null;
      syncOutputForm();
      void refreshPreview();
    });
    control("export-preview-clip")?.addEventListener("change", () => {
      syncOutputForm();
      void refreshPreview();
    });
    control("export-diag-exposure")?.addEventListener("change", () => {
      if (!pendingExport) return;
      clearExportDiagData();
      syncExportColorStatus();
      void refreshPreview();
    });
    control("export-diag-gamut")?.addEventListener("change", () => {
      if (!pendingExport) return;
      clearExportDiagData();
      syncExportColorStatus();
      void refreshPreview();
    });
    control("export-diag-pick")?.addEventListener("click", () => {
      if (!pendingExport) return;
      exportDiagPick = !exportDiagPick;
      if (!exportDiagPick) exportDiagNextSample = null;
      syncExportDiagUi();
    });
    el.preview?.addEventListener?.("click", (event: any) => {
      const canvas = el.previewCanvas;
      if (event?.target && canvas && event.target !== canvas) return;
      if (!pendingExport || !exportDiagPick || previewState !== "ready") return;
      const sample = exportPreviewSamplePoint(event);
      if (!sample) return;
      exportDiagNextSample = sample;
      exportDiagFailed = false;
      syncExportDiagUi();
      previewNotice = "正在读取目标取样…";
      event.preventDefault?.();
      void refreshPreview();
    });
    control("export-preview-row")?.addEventListener("change", () => {
      syncOutputForm();
      void refreshPreview();
    });
    for (const id of ["preview-x", "preview-y"]) {
      control(`export-${id}`)?.addEventListener("change", () => {
        if (!pendingExport) return;
        if (checked("export-preview-actual")) {
          const region = regionForCoords(
            Number(value("export-preview-x")) || 0,
            Number(value("export-preview-y")) || 0,
            previewViewport(),
            currentOutputDims(),
          );
          submitUserRegion(region, "coords");
          return;
        }
        syncOutputForm();
        void refreshPreview();
      });
    }
    // 定位图：拖动取景框/点击定位；取景框聚焦后方向键按输出像素移动（Shift 10 像素）。
    const minimapStage = el.minimapStage;
    if (minimapStage) {
      const fractionAt = (event: any): [number, number] | null => {
        const rect = el.minimapCanvas?.getBoundingClientRect?.()
          ?? minimapStage.getBoundingClientRect?.();
        if (!rect || !rect.width || !rect.height) return null;
        return [
          clampUnit((Number(event.clientX) - rect.left) / rect.width),
          clampUnit((Number(event.clientY) - rect.top) / rect.height),
        ];
      };
      const dragMove = (event: any): void => {
        if (!minimapDrag) return;
        if ((event.pointerId ?? 0) !== minimapDrag.pointerId) return;
        const dims = currentOutputDims();
        if (!dims) return;
        const fraction = fractionAt(event);
        if (!fraction) return;
        event.preventDefault?.();
        const region = regionForTarget(fraction, dims, previewViewport());
        submitUserRegion(region, "drag");
      };
      const startDrag = (event: any): void => {
        if (minimapDrag) return;
        if (event.button != null && event.button !== 0) return;
        if (!checked("export-preview-actual") || !currentOutputDims()) return;
        const id = event.pointerId ?? 0;
        minimapDrag = { pointerId: id };
        try {
          minimapStage.setPointerCapture?.(id);
        } catch {
          // 测试替身或不支持捕获的环境仍可按 move/up 事件拖动。
        }
        event.preventDefault?.();
        dragMove(event);
      };
      const endDrag = (event: any): void => {
        if (!minimapDrag) return;
        const id = event.pointerId ?? 0;
        if (id !== minimapDrag.pointerId) return;
        minimapDrag = null;
        try {
          minimapStage.releasePointerCapture?.(id);
        } catch {
          // 捕获已释放。
        }
      };
      minimapStage.addEventListener?.("pointerdown", startDrag);
      minimapStage.addEventListener?.("pointermove", dragMove);
      minimapStage.addEventListener?.("pointerup", endDrag);
      minimapStage.addEventListener?.("pointercancel", endDrag);
      minimapStage.addEventListener?.("lostpointercapture", endDrag);
    }
    el.minimapFrame?.addEventListener?.("keydown", (event: KeyboardEvent) => {
      if (!checked("export-preview-actual") || !pendingExport) return;
      const dims = currentOutputDims();
      const row = currentRow();
      if (!dims || !row) return;
      const current = currentActualRegion
        ?? regionForTarget(targetForRow(row.key).target, dims, previewViewport());
      const step = event.shiftKey ? 10 : 1;
      let dx = 0;
      let dy = 0;
      if (event.key === "ArrowLeft") dx = -step;
      else if (event.key === "ArrowRight") dx = step;
      else if (event.key === "ArrowUp") dy = -step;
      else if (event.key === "ArrowDown") dy = step;
      if (!dx && !dy) return;
      event.preventDefault?.();
      event.stopPropagation?.();
      submitUserRegion(moveRegionBy(current, dx, dy, dims), "key");
    });
    el.pickDir?.addEventListener("click", () => {
      pickDirectory().catch((error: any) => fail(error?.message || String(error)));
    });
    el.useDefault?.addEventListener("click", () => {
      confirmDefaultDirectory().catch((error: any) => fail(error?.message || String(error)));
    });
    el.prev?.addEventListener("click", () => { if (pendingExport) goToRow(currentRowIndex - 1); });
    el.next?.addEventListener("click", () => { if (pendingExport) goToRow(currentRowIndex + 1); });
    el.previewRetry?.addEventListener("click", () => { if (pendingExport) refreshPreview(); });
    el.previewFit?.addEventListener("click", () => {
      if (!pendingExport) return;
      setChecked("export-preview-actual", false);
      syncOutputForm();
      refreshPreview();
    });
    el.previewCancel?.addEventListener("click", () => { if (pendingExport) cancelPreview(); });
    el.excludeChangedBtn?.addEventListener("click", () => {
      if (!pendingExport || !review) return;
      excludeChanged = !excludeChanged;
      renderRowNavigation();
      updateNote();
    });
    // V4-11/5：预览区接收 ←/↑ 与 →/↓ 换片；输入框、下拉、菜单和输入法组合使用控件自己的按键。
    el.previewPane?.addEventListener?.("keydown", (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (event.metaKey || event.ctrlKey || event.altKey) return;
      const target = event.target as HTMLElement | null;
      const tag = target?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || target?.isContentEditable) return;
      if (target?.id === "export-preview-minimap-frame" || target?.closest?.(".export-minimap")) return;
      let direction = 0;
      if (event.key === "ArrowLeft" || event.key === "ArrowUp") direction = -1;
      else if (event.key === "ArrowRight" || event.key === "ArrowDown") direction = 1;
      if (!direction || !pendingExport) return;
      event.preventDefault();
      event.stopPropagation?.();
      goToRow(currentRowIndex + direction);
    });
    el.start.addEventListener("click", () => {
      submitExport().catch((error: any) => fail(error?.message || String(error)));
    });
    el.reconcileRun?.addEventListener("click", () => {
      refreshReconcile().catch((error: any) => fail(error?.message || String(error)));
    });
    syncExportDiagUi();
  }

  function bindEvents(): void {
    if (eventsBound) return;
    eventsBound = true;
    listen("prod-display-change", () => {
      if (!pendingExport) return;
      // 具体代次由页面刷新显示环境后经 handleDisplayEnvironmentChanged 传入；先标更新中。
      exportDisplayUpdating = true;
      syncExportColorStatus();
    });
    listen("prod-export-batch", (event) => {
      const update = event.payload;
      if (update.batch && update.status === "accepted") adoptBatch(update.batch);
      if (update.status === "failed") {
        if (currentBatch && update.batchId < (currentBatch.batchId ?? 0)) return;
        exportTaskState("导出失败 · 查看任务");
        fail("导出未完成，请打开任务查看详情。");
        if (progressTimer) clearTimeout(progressTimer);
        onBatchFailure?.(update.batchId);
        return;
      }
      if (update.batchId != null) void refreshBatch(update.batchId).catch((error: any) => fail(error?.message || String(error)));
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
    openCullingExport,
    requestOpenExport,
    submitExport,
    refreshBatch,
    refreshReconcile,
    renderReconcile,
    get batch(): ExportBatchView | null { return currentBatch; },
    get manifest(): (ExportManifestView & { manifestId: number }) | null { return manifest; },
    get intent(): number { return exportIntent; },
    get previewState(): typeof previewState { return previewState; },
    handleDisplayEnvironmentChanged,
    timings: () => ({ ...timing }),
  };
}

// V3-18：有损格式的成片预览尚未模拟压缩，明确提示（PNG/TIFF 无损，无提示）。
const LOSSY_FORMATS = new Set(["jpeg", "heic", "webp", "avif", "heif10"]);
function lossyPreviewNote(format: string): string {
  return LOSSY_FORMATS.has(format) ? `预览不含 ${String(format).toUpperCase()} 压缩效果` : "";
}
