// C03 生产服务验证页 + C04 单张非破坏编辑工作区。
// 前端只做选图、输入与画布：不重算像素、不自己判坐标语义，一切换算走 region.js 的纯函数。
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { createLeaveRequests, createSaveStatus } from "./shared/save_status.js";
import { bindBackupDialogs } from "./shell/backup_dialog_controller.js";
import { bindBundleDialogs } from "./shell/bundle_dialog_controller.js";
import { createVersionWorkspace } from "./shell/version_workspace.js";
import { createComparisonController } from "./develop/comparison_controller.js";
import {
  clampRegion,
  composedSize,
  composedToSource,
  gradientUsable,
  gradientWeight,
  pointerToComposed,
  savePending,
  historyEnabled,
} from "./shared/region.js";
import { createPanel, formatValue, panelModel } from "./shared/panel.js";
import { CHANNELS, createCurveEditor, isIdentity } from "./develop/curve_editor.js";
import { createLightColorControls } from "./develop/light_color_controls.js";
import { createHdrControls } from "./develop/hdr_controls.js";
import { highlightCentiEv, highlightPatch, resetPatch } from "./develop/hdr_panel.js";
import { createHdrView, VIEW_HDR, VIEW_SDR, VIEW_SIMULATED } from "./develop/hdr_view.js";
import { drawHistogram as drawHistogramView, endpointText } from "./develop/histogram_view.js";
import {
  curveTick,
  hueOf,
  isSampleable,
  createSampleGuard,
  splitCandidate,
} from "./shared/sampling.js";

import {
  withGradingAxis,
  withGradingField,
  withSplitField,
  withSplitFields,
  splitParams,
  withMonoEnabled,
  withMonoWeight,
  withLumaCurve,
  resetGroup,
} from "./develop/light_color_panel.js";
import {
  BANDS,
  adjustWithAxis,
  createColorMixPanel,
  isNeutral,
} from "./develop/color_mix_panel.js";
import {
  allocateRegionId,
  clampSourcePoint,
  insideSource,
  radialFromDrag,
  MAX_STROKE_POINTS,
  radialHandles,
  regionLabel,
  regionParam,
  strokePointCount,
  withRegionParam,
  regionPointCount,
} from "./develop/local_tools.js";
import {
  DEFAULT_REPAIR_RADIUS,
  allocateSpotId,
  clampRadius,
  hitSpot,
  insideSourcePixel,
  repairSpots,
  spotCenter,
  spotLabel,
  spotPatch,
  spotRemovePatch,
} from "./develop/repair_tool.js";
import {
  TOOL_KINDS,
  TOOL_LABELS,
  allocateRepairId,
  anchorCenter,
  circleShape,
  clampBrushRadius,
  clampStrength,
  gestureBaseline,
  lassoShape,
  makeSegment,
  newRepair,
  removeItem,
  repairLabel,
  segmentItems,
  segmentPatch,
  singlePointStroke,
  toggleItem,
} from "./develop/sampled_repair_tools.js";
import { createSampledRepairQueue } from "./develop/sampled_repair_queue.js";
import { createSettleGuard } from "./shared/gesture_settle.js";
import { bindSliderControl } from "./develop/slider_binding.js";
import { createGestureController } from "./develop/gesture_controller.js";
import { createCanvasPreview } from "./develop/canvas_preview.js";
import {
  fitZoom as computeFitZoom,
  panAfterZoom,
  pointerAnchor,
  clampZoom,
  regionForZoom,
} from "./shared/zoom_view.js";
import {
  anchorFromPan,
  clampPan,
  panFromAnchor,
  panRange,
  viewZoom,
} from "./shared/viewport_anchor.js";
import {
  initialLayout, enterFocus, exitFocus, togglePanel, toggleStrip, applyNarrowRules,
  NARROW_WIDTH, VERY_NARROW_WIDTH,
} from "./shared/focus_layout.js";
import { createToolFinder } from "./shared/tool_finder.js";
import {
  SRGB as DISPLAY_SRGB,
  createDisplayMode,
} from "./shared/display_mode.js";
import { createDialogLayers } from "./shared/dialog_layers.js";
import { bindDesktopShell } from "./shell/desktop_shell.js";
import { createStartPage } from "./shell/start_page.js";
import { createRecentWork } from "./shell/recent_work.js";
import { createThemeController } from "./shell/theme_prefs.js";
import { createSettingsDialog } from "./shell/settings_dialog.js";
import { ZH, errorContextZh } from "./shell/i18n_zh.js";
import { createToolNavigation } from "./shared/tool_navigation.js";
import { createAdjustmentActions } from "./develop/adjustment_actions.js";
import { acceptsResult, projectBatch, projectSync } from "./shell/task_panel.js";
import { photoDialogFilter } from "./shared/open_formats.js";
import { sourcePathAfterOpen, createOpenSequence } from "./shared/session_open.js";
import { archiveNoteText } from "./shell/archive_note.js";
import {
  adoptActivation,
  adoptStarReceipt,
  createWorkspaceState,
  isGroup,
  markCurrent,
  markFailed,
  selectedCountLabel,
  setView as setWorkspaceView,
  stepPhotoId,
  clearSelection,
} from "./culling/workspace_ui.js";
import { createExportController } from "./export/export_controller.js";
import { createEditorExportGuard } from "./export/export_entry.js";
import { createStyleController } from "./develop/style_controller.js";
import { createSharedIntent } from "./shared/style_intent.js";
import { createFilmController } from "./develop/film_controller.js";
import { createCreativeStyleController } from "./develop/creative_style_controller.js";
import { createReferenceView } from "./develop/reference_view.js";
import { matchRows, selectionOf, anyAvailable } from "./develop/match_panel.js";
import { createRawDevelopController } from "./develop/raw_develop_controller.js";
import { developDetailRows } from "./develop/develop_summary.js";
import { editorColorStatus } from "./develop/color_status.js";
import {
  formatWorkSample,
  formatWorkStats,
  legendItems,
  overlayPixels,
  selectionAny,
  selectionKey,
} from "./develop/diagnostics_view.js";
import {
  createObservationMemory,
  observationBinding,
  observationCenter,
  observationReasonText,
  observationSlot,
  reconcileObservation,
  resolveObservation,
  viewFromObservation,
} from "./develop/view_observation.js";
import { createLensController } from "./develop/lens_controller.js";
import { createPhotoBlurController } from "./develop/photo_blur_controller.js";
import {
  createLayersController,
  contentKind,
  stackFromWire,
  stackToWire,
} from "./develop/layers_controller.js";
import {
  createLayerTreeController,
  treeFromWire,
  treeToWire,
  nodeKind,
  flatRows,
} from "./develop/layer_tree_controller.js";
import { maskWhite, maskBlack, setEdge } from "./develop/layer_tree_mask.js";
import { createManualMaskPanel } from "./develop/manual_mask_panel.js";
import { setMaskParam, maskParam, addRefineStroke, automaticComponent, createMask, allocateMaskId, attachAutoMask, componentKindLabel } from "./develop/manual_mask_tools.js";
import { createDepthBandController } from "./develop/depth_band_controller.js";
import { depthBandUsable, depthRangeRequest } from "./develop/depth_band_ui.js";
import { createMaskCompareController } from "./develop/mask_compare_controller.js";
import {
  regionViewFromComponent,
  findComponent,
  applyRegionToSegment,
  maskPatch,
} from "./develop/mask_draw.js";
import { drawMaskOverlay, imageDataFromOverlay } from "./develop/mask_overlay_view.js";
import { acceptsEdgeStroke, strokeFrameFromPaint } from "./develop/layer_transform.js";
import {
  createLocalRepairModes,
  describeLocal,
  describeRepair,
  localToolName,
  repairToolName,
} from "./develop/local_repair_modes.js";

// FIX08/R03：修边落笔守卫。只有已绘制、未叠层变换、同激活同修订的 c18-tool 帧可接源落点。
function edgeStrokeAllowed() {
  const frame = strokeFrameFromPaint(state.paintedEdit);
  if (!frame) return false;
  const identity = { activation: state.activationId, revision: state.revision };
  return acceptsEdgeStroke(frame, identity);
}
import { createLeaveController } from "./shared/leave_controller.js";
import { bindProjectDialogs } from "./shell/project_dialogs.js";
import {
  adoptExitIntent,
  canChoose,
  createExitState,
  exitPrompt,
} from "./shell/exit_controller.js";
import { createTaskController } from "./shell/task_controller.js";
import { bindMigrationPanel } from "./shell/migration_panel.js";
import { createOverlayRenderer } from "./shared/overlay_renderer.js";
import { createColorAssignment, targetOptions } from "./develop/color_assignment.js";
import { createMatchCandidate } from "./develop/match_candidate.js";
import {
  drawCreativeEffectHandles,
  dragCreativeShape,
  handleGeometry,
  hitTestHandle,
} from "./develop/creative_handles.js";
import { createWorkspaceView } from "./culling/workspace_view.js";
import { createPairView, resolveEditTarget } from "./culling/pairing_view.js";
import { projectStrip } from "./culling/strip_projection.js";
import { createNavigationQueue } from "./culling/navigation_queue.js";
// V3-06 · 筛选、标记、比较、组图
import { createCurationWorkspace } from "./culling/curation_workspace.js";
// V3-23 · 排版工作区
import { createLayoutPanel } from "./layout/layout_panel.js";
import { serializeView } from "./layout/layout_workspace.js";
// V3-24 · 自由拼贴画布手势与视图
import { reorderFrames as reorderLayoutFrames } from "./layout/layout_canvas_gesture.js";
import { renderCanvas } from "./layout/layout_canvas_view.js";
import { createModelDialogController } from "./develop/model_dialog_controller.js";
import { createGenerativePrefsController } from "./develop/generative_prefs_controller.js";
import { createGenerativeConfirmController } from "./develop/generative_confirm_controller.js";
import {
  createFrameProbe,
} from "./shared/frame_delivery.js";
import {
  canChooseInputProfile,
  colorInfoRows,
  inputProfilePatch,
} from "./develop/color_info_panel.js";
import {
  autoStroke,
  createAutoMaskController,
  isAutoKind,
  paintCandidatePreview,
} from "./develop/auto_mask_controller.js";
import { createSkinController } from "./develop/skin_controller.js";
import { createPortraitController } from "./develop/portrait_controller.js";
import { createPortraitFeaturesController } from "./develop/portrait_features_controller.js";
import { createMakeupController } from "./develop/makeup_controller.js";
import { createWarpController } from "./develop/warp_controller.js";
import { createRefineController } from "./develop/refine_controller.js";
import { createPortraitWorkspace } from "./develop/portrait_workspace.js";
import { createWarpProjector, warpActive } from "./develop/warp_projection.js";

// C16-02 · 当帧形变投影器：落点经 toSource 锚到 S，标记经 toWarp 投回画面 W。
// 投影由核心查询，缓存键含 activation/revision，改档或冷开自动 miss。
const warpProjector = createWarpProjector({ invoke });
import {
  clampOutputRegion,
  composePatches,
  cropDragCandidate,
  cropDragShouldCommit,
  cropHitTest,
  outputSize,
  sourceToVisible as geometrySourceToVisible,
  visibleGrid,
  visibleToSource,
} from "./shared/geometry.js";
// V3-07 构图草稿：进工具取基线，所有操作更新同一份候选，完成一次提交、取消恢复基线。
import {
  applyComposeResult,
  commitPatches as cropCommitPatches,
  composeRequest as cropComposeRequest,
  createCropDraft,
  draftChanged as cropDraftChanged,
} from "./develop/crop_controller.js";
// V4-08/1.1：构图参数共用参数行（名称、滑杆、可编辑读数、单位、单项复位）。
import {
  CROP_PARAM_ITEMS,
  composeOpForParam,
  cropParamDefault,
  cropParamValues,
  normalizeCropExtras,
} from "./develop/composition_params.js";
import { createParamRow } from "./shared/param_row.js";
// V4-08/1.2：右栏项目展开与固定状态、本机工作区偏好。
import {
  PANEL_PROJECTS,
  PROJECT_TITLES,
  activateProject,
  projectForFold,
  projectOpenMap,
  projectOrder,
  setProjectOpen,
  togglePinnedProject,
  loadProjectState,
} from "./shared/panel_projects.js";
import { defaultWorkspacePrefs, loadWorkspacePrefs, saveWorkspacePrefs } from "./shell/workspace_prefs.js";
import {
  WIDTH_STEP,
  clampHistoryWidth,
  clampPanelWidth,
  effectiveHistoryWidth,
  effectivePanelWidth,
} from "./shared/workspace_layout.js";
// V4-01/3.1 · 右栏实例作用域与重建代次协调
import { createPanelRebuild } from "./shell/panel_lifecycle.js";
// V4-01/3.2 · 面板可操作与正确照片绘制两个独立端点
import { createSwitchDiagnostics, diagnosticsEnabled } from "./shared/switch_metrics.js";

const panelRebuild = createPanelRebuild();
function workspaceStorage() {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}
const initialWorkspacePrefs = loadWorkspacePrefs(workspaceStorage());
const canvas = document.getElementById("view-canvas");
// 启动期错误直写状态区：Release 无 devtools，真 GUI 冒烟时 AX 能读到失败原因
window.addEventListener("error", (event) => {
  const el = document.getElementById("error");
  if (el) el.textContent = `启动错误：${event.message} @${event.filename}:${event.lineno}`;
});
window.addEventListener("unhandledrejection", (event) => {
  const el = document.getElementById("error");
  if (el) el.textContent = `启动拒绝：${String(event.reason?.message ?? event.reason)}`;
});
const overlay = document.getElementById("overlay");
const octx = overlay.getContext("2d");
const statusEl = document.getElementById("status");
const archiveNoteEl = document.getElementById("archive-note");
const errorEl = document.getElementById("error");
const diagEl = document.getElementById("diag");
const regionListEl = document.getElementById("region-list");
const personControlsEl = document.getElementById("person-controls");
const personDetectEl = document.getElementById("person-detect");
const personApplyEl = document.getElementById("person-apply");
const personCandidatesEl = document.getElementById("person-candidates");
const personStatusEl = document.getElementById("person-status");
// V3-14/2.6：逐人分区——部位选择与建蒙版。
const personPartEl = document.getElementById("person-part");
const personBuildMaskEl = document.getElementById("person-build-mask");
const autoControlsEl = document.getElementById("auto-controls");
// V3-14/2.2：点选物体面板。
const objectControlsEl = document.getElementById("object-controls");
const objectDetectEl = document.getElementById("object-detect");
const objectApplyEl = document.getElementById("object-apply");
const objectCancelEl = document.getElementById("object-cancel");
const objectStatusEl = document.getElementById("object-status");
// V3-14/2.4：深度区间面板。
const depthBandBoxEl = document.getElementById("depth-band-box");
const depthBandHintEl = document.getElementById("depth-band-hint");
const depthBandEstimateEl = document.getElementById("depth-band-estimate");
const depthBandApplyEl = document.getElementById("depth-band-apply");
const depthBandCancelEl = document.getElementById("depth-band-cancel");
const depthBandRestoreEl = document.getElementById("depth-band-restore");
const depthBandRuleEl = document.getElementById("depth-band-rule");
const depthBandActionEl = document.getElementById("depth-band-action");
const depthBandInputs = [...(depthBandRuleEl?.querySelectorAll("[data-depth-rule]") ?? [])];
// V3-14/3.3：双覆盖对照浮层。
const maskCompareOpenEl = document.getElementById("mask-compare-open");
const maskCompareDialogEl = document.getElementById("mask-compare-dialog");
const maskCompareLeftEl = document.getElementById("mask-compare-left");
const maskCompareRightEl = document.getElementById("mask-compare-right");
const maskCompareLeftCanvas = document.getElementById("mask-compare-left-canvas");
const maskCompareRightCanvas = document.getElementById("mask-compare-right-canvas");
const maskCompareStatusEl = document.getElementById("mask-compare-status");
const autoDetectEl = document.getElementById("auto-detect");
const autoApplyEl = document.getElementById("auto-apply");
const autoReplaceEl = document.getElementById("auto-replace");
const autoCancelEl = document.getElementById("auto-cancel");
const autoInvertEl = document.getElementById("auto-invert");
const autoPreviewEl = document.getElementById("auto-preview");
const autoStatusEl = document.getElementById("auto-status");
const localParamsEl = document.getElementById("local-params");
// V3-14/3.1：蒙版专用六项光色容器，与旧选区三项分开。
const maskParamsEl = document.getElementById("mask-params");
const maskSharedEl = document.getElementById("mask-shared");
const linkedMaskIds = new Set();
const localHintEl = document.getElementById("local-hint");
const radialControlsEl = document.getElementById("radial-controls");
const radialFeatherEl = document.getElementById("radial-feather");
const radialFeatherOut = document.getElementById("radial-feather-out");
const brushControlsEl = document.getElementById("brush-controls");
const brushSizeEl = document.getElementById("brush-size");
const brushSizeOut = document.getElementById("brush-size-out");
const brushFeatherEl = document.getElementById("brush-feather");
const brushFeatherOut = document.getElementById("brush-feather-out");
const brushEraseEl = document.getElementById("brush-erase");
const repairControlsEl = document.getElementById("repair-controls");
// V4-16：修复半径与强度改由共用参数行承载（见 buildRepairParams）。
const repairParamsEl = document.getElementById("repair-params");
const repairDeleteBtn = document.getElementById("repair-delete");
const repairListEl = document.getElementById("repair-list");
const repairHintEl = document.getElementById("repair-hint");
const sampledBorrowBtn = document.getElementById("sampled-borrow-btn");
// V3-12：四种取样修复工具控件；V4-16：指定取样/重新查找/绘制保护按钮。
const repairToolsEl = document.getElementById("repair-tools");
const sampledListEl = document.getElementById("sampled-list");
const sampledSourceBtn = document.getElementById("sampled-source-btn");
const sampledRelocateBtn = document.getElementById("sampled-relocate-btn");
const sampledProtectBtn = document.getElementById("sampled-protect-btn");
const repairCandidateRowEl = document.getElementById("repair-candidate-row");
const repairCandidateTextEl = document.getElementById("repair-candidate-text");
const repairCandidateAdoptEl = document.getElementById("repair-candidate-adopt");
const repairCandidateCancelEl = document.getElementById("repair-candidate-cancel");
const repairProtectToolsEl = document.getElementById("repair-protect-tools");
const repairProtectHintEl = document.getElementById("repair-protect-hint");
const sampledToggleBtn = document.getElementById("sampled-toggle-btn");
const sampledDeleteBtn = document.getElementById("sampled-delete-btn");
const sampledMarkersBtn = document.getElementById("sampled-markers-btn");
const localRangeParamsEl = document.getElementById("range-params");
const rangeSampleBasisEl = document.getElementById("range-sample-basis");
const maskOverlayScopeEl = document.getElementById("mask-overlay-scope");
const maskOverlayNoteEl = document.getElementById("mask-overlay-note");
const localContextEl = {
  box: document.getElementById("local-context"),
  tool: document.getElementById("local-context-tool"),
  badge: document.getElementById("local-context-badge"),
  target: document.getElementById("local-context-target"),
  action: document.getElementById("local-context-action"),
  exit: document.getElementById("local-context-exit"),
};
const repairContextEl = {
  box: document.getElementById("repair-context"),
  tool: document.getElementById("repair-context-tool"),
  badge: document.getElementById("repair-context-badge"),
  target: document.getElementById("repair-context-target"),
  action: document.getElementById("repair-context-action"),
  exit: document.getElementById("repair-context-exit"),
};
const regionToggleBtn = document.getElementById("region-toggle");
const regionDeleteBtn = document.getElementById("region-delete");
const regionResetBtn = document.getElementById("region-reset");
const panelEl = document.getElementById("panel");
const panelBody = document.getElementById("panel-body");
const stageWrap = document.getElementById("stage-wrap");
const saveChip = document.getElementById("save-chip");
const saveDetailEl = document.getElementById("save-detail");
const saveRetryBtn = document.getElementById("save-retry");
const undoBtn = document.getElementById("undo");
const redoBtn = document.getElementById("redo");
const aspectEl = document.getElementById("aspect");
const levelBtn = document.getElementById("level");
const leaveEl = document.getElementById("leave");
const leaveText = document.getElementById("leave-text");
const blankEl = document.getElementById("blank");
const fileNameEl = document.getElementById("file-name");
const fileTitleEl = document.getElementById("file-title");
const toolBackBtn = document.getElementById("tool-back");
const cropControlsEl = document.getElementById("crop-controls");
// V4-08/1.1：构图参数行与基础光色共用同一控件；显示角度/百分比，内部仍用成像单位。
const CROP_ROW_SLOTS = {
  angle: "crop-row-angle",
  "persp-p": "crop-row-perspective",
  "persp-q": "crop-row-perspective",
  "geo-aspect": "crop-row-scale",
  "geo-zoom": "crop-row-scale",
  "geo-offset-x": "crop-row-offset",
  "geo-offset-y": "crop-row-offset",
};
const cropRows = new Map();
for (const item of CROP_PARAM_ITEMS) {
  const row = createParamRow(document, item, {
    onInput: (key, value) => applyCropParam(key, value),
    onCommit: (key, value) => applyCropParam(key, value),
    onReset: (key) => applyCropParam(key, cropParamDefault(key)),
  });
  cropRows.set(item.key, row);
  const slot = document.getElementById(CROP_ROW_SLOTS[item.key]);
  if (slot) slot.appendChild(row.row);
}
const localControlsEl = document.getElementById("local-controls");
const portraitControlsEl = document.getElementById("portrait-workspace");
const adjustSlot = document.getElementById("adjust-slot");
const curveSlot = document.getElementById("curve-slot");
const mixSlot = document.getElementById("mix-slot");
const curveFold = document.getElementById("curve-fold");
const mixFold = document.getElementById("mix-fold");
const lightColorSlot = document.getElementById("light-color-slot");
const lightColorFold = document.getElementById("light-color-fold");
const hdrSlot = document.getElementById("hdr-slot");
const hdrFold = document.getElementById("hdr-fold");
const hdrViewBar = document.getElementById("hdr-view-bar");
const hdrViewSdr = document.getElementById("hdr-view-sdr");
const hdrViewHdr = document.getElementById("hdr-view-hdr");
const hdrViewNote = document.getElementById("hdr-view-note");
const editorColorStatusEl = document.getElementById("editor-color-status");
const diagExposureEl = document.getElementById("diag-exposure");
const diagGamutEl = document.getElementById("diag-gamut");
const diagPickEl = document.getElementById("diag-pick");
const diagLegendEl = document.getElementById("diag-legend");
const diagStatsEl = document.getElementById("diag-stats");
const diagSampleEl = document.getElementById("diag-sample");
const histogramCanvas = document.getElementById("histogram-canvas");
const histogramPlot = document.getElementById("histogram-plot");
const histogramNote = document.getElementById("histogram-note");
const histogramToggle = document.getElementById("histogram-toggle");
const endpointToggle = document.getElementById("endpoint-toggle");
const workspaceBarEl = document.getElementById("workspace-bar");
const stripEl = document.getElementById("strip-slot");
const gridEl = document.getElementById("grid-view");
const gridSlotEl = document.getElementById("grid-slot");
const selectedCountEl = document.getElementById("selected-count");
const gridCountEl = document.getElementById("grid-count");
// V4-17：正式「人像」工作区控制器（严格 TS）；在工具导航之前声明，供子类别路由引用。
let portraitWorkspace = null;
const toolNavigation = createToolNavigation({
  document,
  readLocalTool: () => state.localTool,
  confirmCrop: () => resolveCropBeforeLocate(),
  expandPanel: () => {
    if (state.layout.focus) state.layout = exitFocus(state.layout);
    if (state.layout.panelCollapsed) state.layout = togglePanel(state.layout);
    applyLayout();
  },
  setTool: (tool) => setTool(tool),
  // V4-17/1：正式「人像」页的子选择是八类入口，其余工具仍走局部子工具。
  setLocalTool: (tool) => (state.tool === "portrait" && portraitWorkspace
    ? portraitWorkspace.setCategory(tool)
    : selectLocalTool(tool)),
  setPanelMode: (mode) => styleController.setPanelMode(mode),
  fail: (error) => fail(error?.message || String(error)),
  openFold: (foldId) => {
    const project = projectForFold(foldId);
    if (project) openPanelProject(project);
  },
});
const { select: selectToolCategory, show: setActiveToolAction } = toolNavigation;

/** 没接会话前不可用的控件：空白态整批禁用，只留「打开照片…」（UI01-01）。 */
const photoControls = [
  "compare", "undo", "redo", "export-open",
  "tool-view", "tool-crop", "tool-local", "tool-repair", "tool-develop", "tool-portrait",
  "tool-style", "tool-layers", "view-fit", "view-100",
].map((id) => document.getElementById(id));

const dialogs = createDialogLayers(document, () =>
  document.getElementById(state.gridOpen ? "ws-cull" : "ws-edit"));
function openTopLayer(...args) {
  dialogs.open(...args);
  if (nativeEdrActive || hdrProbing) void hideNativeHdr();
  void syncHdrViewPresentation();
}
function closeTopLayer(...args) {
  dialogs.close(...args);
  void syncHdrViewPresentation();
}

const workspaceView = createWorkspaceView({
  document,
  window,
  invoke,
  photoControls,
  readWorkspace: () => state.workspaceState,
  readGridOpen: () => state.gridOpen,
  readSourceId: () => state.sourceId,
  readBrowseMode: () => state.browseMode,
  readPairView: () => state.browsePairs,
  readGridEntries: () => curation.entries,
  readCardSelection: (id) => curation.hasSelection(id),
  onCardSelection: (id, checked) => curation.select(id, checked),
  onPairToggle: (id, open) => curation.expandPair(id, open),
  onPairConfirm: (rawId, jpegId) => curation.openPairConfirm(rawId, jpegId),
  onMark: (id) => curation.markPhoto(id),
  readFlag: (id) => curation.flagFor(id),
  readStrip: () => {
    const group = state.workspaceState;
    if (!group?.workspaceId) return null;
    const mv = curation.markView();
    return projectStrip({
      workspace: group,
      marksState: mv.marksState,
      flags: mv.flags,
      confirmedPairs: mv.confirmedPairs,
      meta: mv.meta,
      sort: curation.sortView(),
      currentId: state.currentPhotoId || group.currentId || null,
      editSides: state.editSides ?? {},
    });
  },
  onRetryStrip: () => { void curation.loadMarks(); },
  onExpandFolder: () => { void expandCurrentFolder(); },
  onClearSelection: () => curation.clearSelection(),
  onGridFilter: (starredOnly) => curation.filterStarred(starredOnly),
  onWorkspaceChange: (next) => {
    const changed = next?.workspaceId !== state.workspaceState?.workspaceId;
    if (changed) curation.reset();
    state.workspaceState = next;
    if (state.gridOpen) curation.refresh();
  },
  onGridChange: (on) => setGridOpen(on),
  onActivate: (id) => activateGroupPhoto(id),
  onViewLarge: (id) => curation.openSingleReview(id),
  // V3-05/3.3：明确指定 JPEG 单独进修图（走同一离页守门的激活路径）。
  onChooseJpeg: (id) => activateGroupPhoto(id),
  onStar: (id, starred) => { void toggleWorkspaceStar(id, starred); },
  onCompareSelected: () => { void curation.enterMultiCompare(); },
  readComparePlan: () => curation.comparePlan(),
  openTopLayer,
  closeTopLayer,
});

function syncProjectSaveButton() {
  const btn = document.getElementById("project-save");
  if (!btn) return;
  const ws = state.workspaceState;
  btn.hidden = !state.sourceId || !ws?.workspaceId || Boolean(ws?.projectId);
}

function setBlank(on) {
  if (on && state.browseMode && state.gridOpen) void saveBrowseState();
  // V4-06/3.1：进入工作区后原生视图可能重置 NSWindow appearance，再同步标题栏外观。
  if (!on) theme?.syncNative();
  blankEl.hidden = !on;
  document.body.dataset.blank = on ? "1" : "0";
  if (on) void refreshRecentList();
  syncProjectSaveButton();
  for (const el of photoControls) el.disabled = on;
  for (const id of ["grid-open", "selected-clear", "sync-open", "preset-save", "preset-apply",
    "style-browse-open", "style-current-open", "style-save-open", "style-import-files",
  "style-import-dir", "style-import-preset"]) {
    const el = document.getElementById(id);
    if (el) el.disabled = on;
  }
  fileNameEl.hidden = on;
  if (on) {
    // V4-01/3.1：关闭照片或回到空态走与重建替换相同的可重复清理路径。
    panelRebuild.close();
    panelEl.hidden = true;
    fileTitleEl.textContent = "";
    document.title = "LumiCraft";
    workspaceBarEl.hidden = true;
    gridEl.hidden = true;
  }
}

function showFileName(path) {
  const name = String(path).split("/").pop() || String(path);
  fileTitleEl.textContent = name;
  fileTitleEl.title = name;
  fileNameEl.hidden = false;
  document.title = `${name} – LumiCraft`;
}

const state = {
  sourceId: null,
  sourceSha256: null,
  // 单图不建照片栏，但导出面板仍要冻结这一组/这一张的确认快照。
  workspaceExportId: "",
  currentPhotoId: "",
  // C09 D3：会话/导出/手势的唯一令牌是激活代次，原片摘要只用于存档命中与导出前重验
  sessionToken: null,
  activationId: 0,
  workspaceState: createWorkspaceState(null),
  gridOpen: false,
  // V3-05/2.1：纯浏览态——已接纳清单但尚未激活任何照片（无会话、无大图）。
  browseMode: false,
  // V4-06/2.2：当前纯浏览目录路径，供浏览位置独立写回。
  browsePath: "",
  browseScanGeneration: 0,
  // V3-05/3.1：浏览清单的配对合并视图（只读投影，不改清单/勾选/编辑来源）。
  browsePairs: createPairView({ pairs: [] }, []),
  // V4-04：显式切侧后记住的续修侧（pairId → "raw" | "jpeg"），单独记录不影响共享标记。
  editSides: {},
  // UI03 D3：当前接管键盘的最上层（网格／同步窗／导出窗）；为空时背景照常。
  // 原片所在目录：另存为面板的默认落点
  sourceDir: null,
  sourcePath: null,
  sourceLabel: null,
  // C26：当前方案与不可复用修订身份。发令前固定，迟到回执不匹配即丢弃。
  variant: null,
  // C22 D2：双照片比较——独立会话、左右照片身份、视窗模式与两侧 O 尺寸。
  // V3-03/2.2：同图分割对照——基准、分界线、临时查看；独立会话不改历史。
  size: { width: 0, height: 0 },
  doc: { global: {}, crop: null, local_regions: [], repair_spots: [] },
  draft: null,
  gesture: null,
  gesturePending: null,
  intent: 0,
  patchSeq: 0,
  panel: null,
  panelModel: null,
  curveEditor: null,
  colorMixPanel: null,
  lightColorControls: null,
  // V3-08：工具偏好（本机 localStorage），不进照片历史。
  // V3-08：取样模式与防乱序守卫。sampleMode ∈ {null, "curve", "split"}；
  // 取样只写查看状态（标记/候选），不进历史。
  sampleMode: null,
  sampleChannel: "luma",
  sampleGuard: createSampleGuard(),
  curveSampleTick: null,
  splitDraft: null,
  revision: 0,
  imagingId: null,
  viewGeneration: 0,
  viewIntent: 0,
  publishedView: null,
  editGeneration: 0,
  seq: 0,
  lastFrameSeq: 0,
  // V3-03/3.4：送显模式（目标 + 显示环境代次）。默认 sRGB，探测到可靠 P3 才切换。
  displayMode: createDisplayMode(DISPLAY_SRGB),
  // V4-12/9：显示环境快照、回退原因、实际呈现回执与更新状态。
  displaySnapshot: null,
  displayEnvironment: null,
  presentationReceipt: null,
  presentationUpdating: true,
  // V4-12/10–11：工作图诊断开关、按需统计/叠层与只读取色（不进编辑/历史）。
  diagnostics: { exposure: false, gamut: false },
  workDiagnostics: null,
  workDiagnosticsPending: false,
  workDiagnosticsFailed: false,
  workDiagnosticSample: "",
  workDiagnosticMark: null,
  workDiagnosticPick: false,
  workDiagnosticOverlayCanvas: null,
  workDiagnosticOverlayKey: "",
  // V3-03/1.2：布局状态（专注查看/右栏/照片带收起），只在本窗口内保存。
  layout: initialLayout(),
  // V4-08/1.3：本机工作区偏好（栏宽、显隐、直方图高度、固定项目）。
  prefs: { ...initialWorkspacePrefs },
  // V4-08/1.2：右栏项目展开与固定状态；固定项随工作区偏好保存。
  projects: loadProjectState({ pinned: initialWorkspacePrefs.pinnedProjects }),
  pan: { x: 0, y: 0 },
  frame: { width: 0, height: 0 },
  region: { x: 0, y: 0 },
  // 服务给的构图回执（三种观察配方各一份）与"当前画面属于哪份几何"
  geometryReport: null,
  geometryStable: false,
  // V4-5.5/1.4：原生照片层模式（WebView 下方呈现）与按需取色探针。
  nativePhoto: false,
  compareOverlay: false,
  canvasProbe: false,
  traceFrontend: false,
  presentedFrame: null,
  prevPresentedKey: null,
  composition: null,
  compositionMode: "fit",
  // 视图模式：适窗 / 100% / custom（V3-03/2.1 中间倍率）。切换入口在画面浮动条。
  view: "fit",
  // 中间倍率：目标物理像素 / 成片像素（1=100%）；pan 仍是成片 O 网格左上角。
  zoom: 1,
  // V4-08/2.1：画布中心下的成片点（O 网格）；布局变化时据此重算 pan。
  // V4-12/7：保留用户目标锚点，服务夹紧后的实际区域另记 viewActual。
  viewAnchor: null,
  viewGeometry: null,
  viewActual: null,
  pendingObservation: null,
  observationSlot: "",
  // V4-08/2.2：临时抓手（下次按下起接管平移）与在途平移。
  tempHand: false,
  panDrag: null,
  // 构图工具：比例锁只在本次操作生效，不入档；拉水平是一次两点手势
  cropAspect: "",
  levelling: false,
  levelLine: null,
  // V3-07 构图草稿：进工具取基线；所有几何操作改候选；完成一次提交、取消恢复。
  cropDraft: null,
  // V4-08/2.3：进工具前普通查看取景、进检查前的 G 取景，以及基线构图用于完成映射。
  cropSavedView: null,
  cropOriginView: null,
  cropGView: null,
  cropBaseComposition: null,
  cropBaseDistortion: false,
  cropSavedComposition: null,
  cropSavedDistortion: false,
  checkingFinal: false,
  save: "detached",
  saveRetry: null,
  // UI04：共享滚动容器在进入专用栏前的位置；只记调整子模式，不记忆各专用栏。
  panelScrollTop: 0,
  compare: false,
  // V3-15 补齐 · 人像单项/整人前后对照：空=不旁路；否则 texture/tone/light/all。
  // 只是送显观察配方，不改档库、不进历史；切工具/离面板时清空。
  portraitCompare: "",
  featureCompare: "",
  // V4-17/13：单处修复对照（repair:item@<id>）。
  repairCompare: "",
  // V4-17/2：本人覆盖对象 → 覆盖内容身份，用于同覆盖异 ID 的人物配对。
  personCoverage: {},
  // V4-15/10：景深/动态模糊「按住看调整前」的只读对照（空、dof、motion），不写编辑。
  blurCompare: null,
  // V4-15/4：候选景深预览开关；为真时预览用服务端候选段 + 临时深度附件。
  blurCandidateActive: false,
  // V4-15/5-7：景深/动态模糊的画布操作、覆盖预览与在途笔迹/中心拖动。
  blurCanvasOp: null,
  blurDepthOverlay: null,
  blurPaint: null,
  blurCenterDrag: null,
  blurPreviewCenter: null,
  // 服务侧离页冻结的权威回显：取消离页只解这一成因，不顺手解开「前」。
  serviceFrozen: false,
  tool: "view",
  // 局部：工具、选中选区、画笔设置、拖拽中的候选与编辑上下文
  localTool: "linear",
  selectedRegionId: null,
  selectedComponentId: null,
  nextRegionId: 1,
  brush: { radius: 40, feather: 0.5, erase: false },
  // V3-14/3.3：补擦模式——画笔写入选中蒙版的 refine 而非组件几何。
  // V4-16/2：画布模式（补擦/保护/取色/取源）与绘制目标由 canvasModes 控制器管理。

  // V3-11：命名蒙版段的权威前端镜像。面板段替换与画布绘制共用，避免服务隐式草稿
  // 被切工具/无效化取消后丢失对象；每次提交仍由服务按整段严格校验（不绕过门禁）。
  manualMaskSegment: null,
  // V3-11：蒙版权重覆盖预览（服务求值），随覆盖模式/蒙版段变化刷新。
  maskOverlay: null,
  maskOverlaySeq: 0,
  // V3-11：范围候选覆盖预览（对照用），随候选生成/取消刷新。
  rangeCandidateOverlay: null,
  rangeKind: null,
  // V4-16：显影底图颜色取样标记（同帧设备坐标；跨帧或上下文变化清除）。
  colorSampleMark: null,
  overlayScope: "mask",
  // C14：候选只在本代次有效；确认前不写文档，所有点选都经服务复核。
  person: { candidates: [], handle: null, status: "" },
  repair: { radius: DEFAULT_REPAIR_RADIUS, selectedId: null },
  // V3-12：四种取样修复工具与当前工具/选中项。
  // V4-16：来源取点目标、待用来源、仿制偏移、待采用候选、按序队列与保护画笔。
  sampledRepair: {
    tool: TOOL_KINDS.point, selectedId: null, radius: 12, strength: 1, lastSource: null,
    pickTarget: "next", pendingSource: null, cloneSource: null, cloneOffset: null,
    pendingCandidate: null, candidateBusy: false, relocateSeq: 0,
    queue: [], queueBusy: false, failedHead: null, protectBrush: "paint",
  },
  repairProtectPaint: null,
  // V4-17/4：人像手工建人当前笔迹（松手后提交到服务暂存）。
  portraitPaint: null,
  // V4-17/5：人物/部位有效覆盖视图与当前目标（按呈现帧对齐）。
  portraitOverlay: null,
  portraitOverlayTarget: null,
  nextSpotId: 1,
  localDrag: null,
  editContext: 0,
  taskId: null,
  pendingPointer: null,
  // 离页意图：none / switch / close。Rust 侧 CloseRequested 是关闭的权威判据，
  // 这里只负责把"被拦下"呈现出来并驱动重试／放弃后的下一步。
  // FIX07 D4：默认关闭的本机帧取证配置；只有环境门打开时才非 null。
  // V4-01/3.2：切换测量仅由本次运行显式启用，默认不记录、不写入。
  switchDiagnostics: null,
  switchOpId: null,
  switchExpectCanvas: false,
};
const createDiagnostics = (enabled) => createSwitchDiagnostics({
  enabled,
  maxRecords: 500,
  // 仅显式启用时写有界本机记录；端点计时完成后异步上报，不阻塞交互。
  sink: (record) => {
    void invoke("report_samples", {
      line: JSON.stringify({ event: "switch-diagnostics", ...record }),
    }).catch(() => {});
  },
});
state.switchDiagnostics = createDiagnostics(
  diagnosticsEnabled({ search: window.location?.search, host: window }),
);
// V4-16：局部/修复的画布模式与目标互斥由严格 TS 控制器统一管理。
const canvasModes = createLocalRepairModes();
// V4-08/2.2：空格临时抓手（V4-16：指针形状随画布模式切换，空格期间统一为抓手指针）。
let spaceHeld = false;

function syncCanvasCursor() {
  if (!canvas) return;
  canvas.style.cursor = canvasModes.cursor(spaceHeld || state.tempHand);
}

/** 「局部」上下文栏：滚动、窄窗或切换工具后仍显示当前对象、动作与退出方式。 */
function syncLocalContextBar() {
  if (!localContextEl.box) return;
  const modes = canvasModes.snapshot();
  const seg = state.manualMaskSegment ?? current()?.manual_masks;
  const maskId = maskPanel.state.selectedMaskId;
  const mask = (seg?.masks ?? []).find((m) => m.id === maskId) ?? null;
  let component = null;
  const componentId = state.selectedComponentId ?? (modes.maskDrawTarget != null ? state.selectedRegionId : null);
  if (mask && componentId != null) {
    const found = (mask.components ?? []).find((c) => c.id === componentId);
    if (found) {
      component = {
        id: found.id,
        kind: found.geometry?.kind === "automatic" ? "自动选区" : componentKindLabel(found.geometry?.kind),
        inverted: Boolean(found.inverted),
      };
    }
  }
  const candidate = rangeFlow.candidate;
  const overlayLabel = maskPanel.state.overlay === "grayscale"
    ? "黑白蒙版" : maskPanel.state.overlay === "hidden" ? "隐藏覆盖" : "彩色叠加";
  const text = describeLocal({
    localTool: state.localTool,
    mask: mask ? { id: mask.id, name: mask.name } : null,
    component,
    overlayLabel,
    maskDrawTarget: modes.maskDrawTarget,
    refineMode: modes.refineMode,
    paintMaskProtection: modes.paintMaskProtection,
    rangeColorPick: modes.rangeColorPick,
    rangeKind: state.rangeKind,
    candidate: Boolean(candidate),
    status: modes.rangeColorPick ? "picking" : (candidate ? "candidate" : modes.status),
    statusText: state.localContextStatus ?? undefined,
  });
  localContextEl.tool.textContent = text.toolLine;
  localContextEl.badge.textContent = text.badge;
  localContextEl.badge.dataset.status = modes.rangeColorPick ? "picking" : (candidate ? "candidate" : (modes.status || "idle"));
  localContextEl.target.textContent = text.targetLine;
  localContextEl.action.textContent = text.actionLine;
  localContextEl.exit.textContent = text.exitLine;
}

/** 「修复」上下文栏：显示当前工具、作用对象、来源条件与下一步。 */
function syncRepairContextBar() {
  if (!repairContextEl.box) return;
  const modes = canvasModes.snapshot();
  const sr = state.sampledRepair;
  const target = repairPickTargetItem();
  const targetItem = target?.item ?? null;
  let targetLabel = null;
  if (target) {
    targetLabel = targetItem
      ? repairLabel(targetItem, 0)
      : (target.spot ? spotLabel(target.spot, 0) : `#${target.id}`);
  }
  const bare = targetItem && targetItem.entry !== "legacy" ? targetItem : null;
  const anchor = bare?.source_anchor;
  let sourceText;
  if (bare && anchor) {
    sourceText = `${bare.source_mode === "manual" ? "手动" : "自动"} (${Math.round(anchor.x)}, ${Math.round(anchor.y)})`;
  } else if (target?.spot || targetItem?.entry === "legacy") {
    sourceText = "原有点修";
  } else if (sr.pendingSource) {
    sourceText = `手动 (${Math.round(sr.pendingSource.x)}, ${Math.round(sr.pendingSource.y)})`;
  } else if (sr.cloneSource && sr.cloneOffset == null) {
    sourceText = `仿制来源 (${Math.round(sr.cloneSource.x)}, ${Math.round(sr.cloneSource.y)})`;
  } else if (sr.cloneOffset) {
    sourceText = `仿制沿用偏移 (${Math.round(sr.cloneOffset.x)}, ${Math.round(sr.cloneOffset.y)})`;
  } else {
    sourceText = "自动就近";
  }
  const cloneNeedsSource = sr.tool === TOOL_KINDS.clone
    && !modes.rangeColorPick
    && !sr.cloneSource && !sr.cloneOffset
    && !(bare && bare.source_mode === "manual");
  let status = modes.status;
  let statusText;
  if (sr.pendingCandidate) {
    status = "candidate";
    statusText = "候选待采用";
  } else if (sr.failedHead) {
    status = "failed";
    statusText = sr.failedHead.error === "confirm_unknown" ? "确认状态未明" : "找源失败";
  } else if (sr.queueBusy || sr.queue.length) {
    status = "waiting";
    statusText = `等待处理 ${sr.queue.length} 笔`;
  }
  const text = describeRepair({
    repairTool: sr.tool,
    targetLabel,
    sourcePick: modes.repairSourcePick,
    repairProtection: modes.repairProtection,
    cloneNeedsSource,
    sourceText,
    status,
    statusText,
  });
  repairContextEl.tool.textContent = text.toolLine;
  repairContextEl.badge.textContent = text.badge;
  repairContextEl.badge.dataset.status = status || "idle";
  repairContextEl.target.textContent = text.targetLine;
  repairContextEl.action.textContent = text.actionLine;
  repairContextEl.exit.textContent = text.exitLine;
}
// V4-12/7：同一次页面会话内的观察点记忆（按照片身份 + 版本，有界淘汰）。
const observationMemory = createObservationMemory();
// V4-12/9：编辑器原生 EDR 层最近一次 claim 的所有者与显示代次。
let editorEdrClaim = { owner: "", generation: -1 };
if (state.switchDiagnostics.enabled) {
  window.__LUMICRAFT_DIAGNOSTICS_SNAPSHOT__ = () => state.switchDiagnostics.snapshot();
  // V4-04/3.4：缩略图请求、并发、驻留与释放观察值（诊断开启时只读暴露）。
  window.__LUMICRAFT_THUMB_SNAPSHOT__ = () => workspaceView.thumbStats();
}

// UI04：保存区的只读投影与就地派单只走这一个入口；离页／导出回执不得直接写它。
const leaveRequests = createLeaveRequests(invoke);
const saveStatus = createSaveStatus({
  invoke,
  matches: (status) => status.activationId === state.activationId
    && (status.revision == null || status.revision >= state.revision),
  canRetry: () => leaveController.idle(),
  onProjection: ({ save, retry, detail }) => applySaveProjection(save, retry, detail),
  fail: (message) => fail(message),
});
const leaveController = createLeaveController({
  document,
  invoke,
  listen,
  leaveRequests,
  saveStatus,
  setServiceFrozen,
  keepCurrentSession,
  defaultResume: () => pickAndOpen,
  status,
  fail,
});

// V3-07（审阅 R1）：原生关窗/退出会由 Rust 拦下并 emit `prod-leave`，不经 JS 按钮守门。
// 这里在草稿仍活跃时先把整次构图作为一步确认，避免原生关窗丢掉未完成的取景。
listen("prod-leave", () => {
  if (state.cropDraft) void completeCropDraft().catch(() => {});
});

// C22 D4/T09：有在办出片时的退出确认；等待/停止/留下共用后端代次仲裁。
const exitEl = {
  dialog: document.getElementById("exit-dialog"),
  text: document.getElementById("exit-text"),
  wait: document.getElementById("exit-wait"),
  stop: document.getElementById("exit-stop"),
  stay: document.getElementById("exit-stay"),
};
let exitState = createExitState();

function closeExitDialog() {
  exitEl.dialog.dataset.open = "0";
  exitEl.wait.hidden = false;
  exitEl.stop.hidden = false;
  exitState = createExitState();
}

async function finishExitSaveGate(generation) {
  let finalizing = false;
  const stay = async () => {
    await invoke("prod_exit_choose", { generation, choice: "stay" });
    closeExitDialog();
  };
  const finish = async () => {
    if (exitState.generation !== generation || finalizing) return;
    finalizing = true;
    try {
      const verdict = await invoke("prod_exit_final", { generation, finalClose: true });
      if (verdict?.generation === generation && verdict.status === "finalizing") {
        await invoke("prod_exit_perform", { generation });
      }
    } catch (error) {
      fail(error?.message || String(error));
      // 最终关闭已仲裁，不能回到编辑；保留同代收尾重试。
      exitEl.text.textContent = "工作区尚未完成关闭，可重试收尾";
      exitEl.wait.hidden = false;
      exitEl.wait.textContent = "重试收尾";
      exitEl.stay.hidden = true;
      exitEl.dialog.dataset.open = "1";
    } finally {
      finalizing = false;
    }
  };
  exitState = { ...exitState, status: "saving", finish };
  exitEl.dialog.dataset.open = "0";
  if (await mayLeaveWithSettle("close", finish, stay)) await finish();
}

/** 选择与落定分开；只有服务的同代任务门允许时才进入保存流程。 */
async function chooseExit(choice) {
  const { generation } = exitState;
  if (exitState.status === "saving" && choice === "wait") {
    await exitState.finish?.();
    return;
  }
  if (!canChoose(exitState, generation) && !(choice === "stay" && exitState.status === "awaiting")) return;
  // 点击即封住两条执行路径的重复选择；等待期间仍可单独取消退出意图。
  exitState = { ...exitState, status: choice === "stay" ? "canceling" : "awaiting" };
  exitEl.wait.hidden = true;
  exitEl.stop.hidden = true;
  try {
    const verdict = await invoke("prod_exit_choose", { generation, choice });
    if (generation !== exitState.generation) return;
    if (choice === "stay") {
      closeExitDialog();
      status("已留下：不再退出；已经发出的停止不会撤回");
      return;
    }
    if (verdict?.status !== "awaiting") return;
    exitEl.text.textContent = choice === "stop" ? "正在停止未发布任务…" : "等待在办任务落定…";
    while (exitState.generation === generation && exitState.status === "awaiting") {
      const settled = await invoke("prod_exit_tasks_settled", { generation });
      if (exitState.generation !== generation || exitState.status !== "awaiting") return;
      if (settled?.generation === generation && settled.status === "save-gate") {
        await finishExitSaveGate(generation);
        return;
      }
      if (settled?.status !== "awaiting") return;
      await new Promise((resolve) => setTimeout(resolve, 125));
    }
  } catch (error) {
    fail(error?.message || String(error));
  }
}

exitEl.wait.addEventListener("click", () => { void chooseExit("wait"); });
exitEl.stop.addEventListener("click", () => { void chooseExit("stop"); });
exitEl.stay.addEventListener("click", () => { void chooseExit("stay"); });

// V3-03/3.4：原生窗口层报告的像素比例/屏幕变化；推进显示代次并重取帧。
// V4-12/9：事件与显示环境快照一起推进代次（同 DPR/同 headroom 的换屏或配置变化也生效）。
listen("prod-display-change", async () => {
  const snapshot = await invoke("prod_display_environment").catch(() => null);
  refreshDisplayEnvironment({ snapshot });
});
let displayPollBusy = false;
async function pollDisplayEnvironment() {
  if (displayPollBusy) return;
  displayPollBusy = true;
  try {
    const snapshot = await invoke("prod_display_environment").catch(() => null);
    refreshDisplayEnvironment({ snapshot });
  } finally {
    displayPollBusy = false;
  }
}

listen("prod-exit", (event) => {
  const verdict = event.payload;
  if (exitState.generation === verdict?.generation) return;
  if (verdict?.status === "save-gate") {
    exitState = { generation: verdict.generation, kind: verdict.kind, status: "saving" };
    void finishExitSaveGate(verdict.generation).catch((e) => fail(e?.message || String(e)));
    return;
  }
  exitState = adoptExitIntent(exitState, verdict);
  if (exitState.status !== "need-choice") return;
  exitEl.text.textContent = exitPrompt(exitState.kind, exitState.activeTask);
  exitEl.dialog.dataset.open = "1";
});

// 冻结在预览发令处、按帧 key 关联；成功绘制并取证后立刻删除，不留第二份像素。
const frameProbe = createFrameProbe(invoke);
const {
  requestPreview, requestPreviewFinal, publishViewport, resizeSurfaces, displayReqFields,
  refreshDisplayEnvironment, frameDigest, photoLayerTransformed,
} = createCanvasPreview({
  document, canvas, overlay, state, invoke, frameProbe, showHistogram, drawOverlay,
  readPanelMode: () => styleController.mode,
  onObservationMismatch: () => status("对照目标已变化，待更新；可再次点按退出对照"),
  onBeforePlan: (report, vp) => reconcileViewForReport(report, vp),
  onDiagnosticsUpdated: (update) => handleWorkDiagnosticsUpdated(update),
  onFrameAccepted: (accepted) => {
    // V4-12/9：实际呈现回执只取自分发的有效帧与呈现结果。
    state.presentationReceipt = {
      frameColorSpace: accepted.frameColorSpace ?? accepted.meta?.colorSpace ?? null,
      displayTarget: accepted.requestedDisplay?.displayTarget ?? state.displayMode.target,
      displayGeneration: accepted.requestedDisplay?.displayGeneration ?? state.displayMode.generation,
      frameSeq: accepted.meta?.seq ?? null,
      nativePhoto: Boolean(accepted.nativePhotoPresented),
      edr: Boolean(accepted.edrHeadroom),
    };
    state.presentationUpdating = false;
    syncColorStatus();
    // V4-15/10：对照帧实际被接纳呈现后再把按钮旁状态切到「调整前」。
    queueMicrotask(() => {
      if (state.blurCompare) syncBlurHoldNote(state.blurCompare);
      // V4-16/6：新取景帧接纳后按新网格刷新覆盖与候选覆盖（过期网格不贴新帧）。
      if (state.tool === "gradient" && maskPanel.state.overlay !== "hidden") {
        void refreshMaskOverlay({ contentChanged: false });
      }
      if (state.tool === "portrait" && state.portraitOverlayTarget) {
        void refreshPortraitOverlay();
      }
      if (rangeFlow.requestId && rangeFlow.candidate) {
        void refreshRangeCandidateOverlay(rangeFlow.requestId);
      }
    });
  },
  onDisplayEnvironmentChanged: (env) => {
    state.displayEnvironment = {
      snapshot: env.snapshot ?? null,
      target: env.target,
      fallbackReason: env.fallbackReason ?? null,
      generation: env.generation,
      changed: Boolean(env.changed),
    };
    if (env.changed) {
      handleDisplayEnvironmentChanged(env);
      if (exportController && !document.getElementById("export-dialog")?.hidden) {
        exportController.handleDisplayEnvironmentChanged?.();
      }
    } else {
      syncColorStatus();
    }
  },
  syncFitZoom: (output, viewport) => {
    state.zoom = computeFitZoom(output, viewport);
    syncViewTabs();
  },
  scheduleViewportRefresh, fix02, fail, clearError,
  nativeHeadroom: () => canvasHdrAllowed() && !diagnosticCheckActive()
    && hdrViewState.view === VIEW_HDR ? hdrViewState.headroom : null,
  presentNative: async (key, rect, headroom) => {
    await ensureEditorEdrClaim();
    const owner = editorLayerOwner();
    const generation = currentDisplayGeneration();
    const result = await invoke("prod_edr_present", {
      key, rect, headroom, owner, displayGeneration: generation,
    }).catch(() => false);
    const stillWanted = () => canvasHdrAllowed() && hdrViewState.selected === VIEW_HDR
      && !diagnosticCheckActive()
      && editorLayerOwner() === owner && currentDisplayGeneration() === generation;
    if (!stillWanted()) {
      // 迟到的原生呈现不得盖住检查视图、换屏/换片后的新层；按原所有权尝试撤下。
      if (result) {
        void invoke("prod_edr_hide", {
          keepProbe: false, owner, displayGeneration: generation,
        }).catch(() => {});
      }
      nativeEdrActive = false;
      if (canvasHdrAllowed()) updateHdrLabel(hdrViewState.selected === VIEW_HDR ? VIEW_SIMULATED : VIEW_SDR);
      syncColorStatus();
      return false;
    }
    if (!result) {
      // 原生 EDR 未被接纳：先退到已标注的 SDR 模拟，稍后按所选模式重新申请恢复。
      hdrCapabilityReason = "原生 EDR 暂未接纳，按 SDR 模拟查看";
      hdrNativeFallbackUntil = performance.now() + 650;
      nativeEdrActive = false;
      void invoke("prod_edr_hide", { keepProbe: true, owner, displayGeneration: generation }).catch(() => {});
      hdrViewState.onDisplayChange(false, 1);
      updateHdrLabel(VIEW_SIMULATED);
      setTimeout(() => { void requestPreview(); }, 0);
      syncColorStatus();
      return false;
    }
    nativeEdrActive = true;
    hdrCapabilityReason = null;
    updateHdrLabel(VIEW_HDR);
    syncColorStatus();
  },
});
invoke("prod_fix07_probe_config")
  .then((config) => frameProbe.configure(config))
  .catch(() => {});

// FIX04 D1：这两个只读投影是控制器访问页面上下文的唯一入口，不传可写 state。
const readEditorContext = () => ({
  sourceId: state.sourceId,
  sourceSha256: state.sourceSha256,
  workspaceExportId: state.workspaceExportId,
  currentPhotoId: state.currentPhotoId,
  sourceDir: state.sourceDir,
  variant: state.variant,
  activationId: state.activationId,
  editContext: state.editContext,
  revision: state.revision,
  workspaceState: state.workspaceState,
  sessionToken: state.sessionToken,
  // 用 state 直接取值，避免构造期调用 current() 触碰其 TDZ。
  skinSlot: (state.draft ?? state.doc)?.skin ?? null,
  portraitSegment: (state.draft ?? state.doc)?.portrait ?? null,
  refineSegment: (state.draft ?? state.doc)?.refine ?? null,
  makeupSlot: (state.draft ?? state.doc)?.makeup ?? null,
  compare: state.compare,
  personCoverage: state.personCoverage,
  filmStyle: (state.draft ?? state.doc)?.film_style ?? null,
  creativeStyle: (state.draft ?? state.doc)?.creative_style ?? null,
  developInfo: state.developInfo ?? null,
  document: state.draft ?? state.doc,
  makeupRect: state.makeupRect ?? null,
  doc: state.doc,
  sourceSize: state.size ?? null,
  sourceHex: state.sourceId ?? "",
  // V4-12/8：导出预览交接已结算的裁后观察点；构图草稿/改框网格不作为成片坐标。
  observation: editorObservationHandoff(),
});

// FIX07：首存后服务侧才按档库回填方案 ID／修订令牌；开图与每次确认后都从
// 权威状态刷新，避免出片票带着开图时的空身份被判 stale.variant。
async function refreshVariantIdentity() {
  const activation = state.activationId;
  try {
    const identity = await invoke("prod_variant_identity");
    if (activation === state.activationId && identity?.variantId) {
      const previousSlot = state.observationSlot;
      state.variant = identity;
      // V4-12/7：首存后方案 ID 才回填；把当前观察点迁到新槽，避免返回该版本找不到记忆。
      if (state.viewAnchor && state.geometryReport?.after && canRememberObservation()) {
        rememberCurrentObservation();
        if (previousSlot && previousSlot !== state.observationSlot) {
          observationMemory.forget(previousSlot);
        }
      }
    }
  } catch {
    // 无会话时保留既有身份，下一次确认会再取。
  }
}

const migrationPanel = bindMigrationPanel({
  document,
  invoke,
  openTopLayer,
  closeTopLayer,
  status,
  openReconnect: () => document.getElementById("menu-reconnect")?.click(),
});
let exportController = null;
const taskController = createTaskController({
  document, invoke, status, fail,
  readCurrentExportBatch: () => exportController?.batch ?? null,
  onNewExportRow: (photoId) => {
    if (state.currentPhotoId === photoId) {
      void exportController.requestOpenExport();
    } else if (state.workspaceState?.entries?.some((entry) => entry.photoId === photoId)) {
      status("请切换到该照片后从修图入口重新导出，或在选片网格重新选择后导出");
    } else {
      status("请从原入口重新选择该照片后再导出");
    }
  },
  runReconcile: () => (exportController ? exportController.refreshReconcile().catch(() => null) : null),
  onPanelOpen: () => { void migrationPanel.refresh?.(); },
  onSyncUndo: async (result) => {
    if (!state.currentPhotoId) return;
    if (result?.open) {
      const open = result.open;
      const path = open.sourceDir && open.fileName
        ? `${open.sourceDir}/${open.fileName}`
        : (open.sourceDir ? `${open.sourceDir}/${open.currentPhotoId}` : state.sourcePath);
      state.sourcePath = path;
      await adoptOpenInfo(open, path);
      return;
    }
    const info = await invoke("prod_workspace_activate", { photoId: state.currentPhotoId });
    await adoptOpenInfo(info, state.sourcePath);
  },
});

/** V4-05/2.4 · V4-11/1：单张导出的异步结算闸口。等待中换片/换版/新导出请求作废原意图；末值被拒或未明停在预检前。 */
const guardExportEntry = createEditorExportGuard({
  readIdentity: () => ({
    activation: state.activationId,
    sourceId: state.sourceId,
    currentPhotoId: state.currentPhotoId,
    variantId: state.variant?.variantId ?? null,
  }),
  awaitSettleDecision: () => gestureController.awaitSettleDecision(),
});

let syncEntrySeq = 0;
/** V4-10/1：修图发起同步前按现有规则结算草稿与在途写入；留在编辑则不开窗。 */
async function guardSyncEntry() {
  const entry = ++syncEntrySeq;
  const identity = {
    activation: state.activationId,
    sourceId: state.sourceId,
    currentPhotoId: state.currentPhotoId,
    variantId: state.variant?.variantId ?? null,
  };
  const sameIdentity = () => identity.activation === state.activationId
    && identity.sourceId === state.sourceId
    && identity.currentPhotoId === state.currentPhotoId
    && identity.variantId === (state.variant?.variantId ?? null);
  try {
    if (state.cropDraft) {
      if (cropDraftChanged(state.cropDraft)) {
        if (!(await resolveCropDraftDecision())) return { proceed: false };
      } else {
        await completeCropDraft();
      }
      if (!sameIdentity() || entry !== syncEntrySeq) return { proceed: false };
    }
    const decision = await settleBeforeContextChange();
    if (!sameIdentity() || entry !== syncEntrySeq) return { proceed: false };
    if (decision && decision.activation === identity.activation
        && (decision.status === "rejected" || decision.status === "unknown" || decision.status === "unsettled")) {
      return {
        proceed: false,
        message: decision.status === "rejected"
          ? "末值确认被拒绝，请先核对当前确认值后再同步"
          : "末值确认状态未明，请回到原片核对当前确认值后再同步",
      };
    }
    const verdict = await new Promise((resolve) => {
      let settled = false;
      const finish = (value) => {
        if (settled) return;
        settled = true;
        resolve(value);
      };
      const resume = async () => {
        try {
          await resumeEditingForSync();
          finish({ proceed: true });
        } catch (error) {
          fail(error?.message || String(error));
          finish({ proceed: false });
        }
      };
      void leaveController.mayLeave(
        "sync",
        resume,
        async () => { finish({ proceed: false }); },
      ).then(async (free) => {
        if (!free) return;
        try {
          await resumeEditingForSync();
          finish({ proceed: true });
        } catch (error) {
          fail(error?.message || String(error));
          finish({ proceed: false });
        }
      }).catch((error) => {
        fail(error?.message || String(error));
        finish({ proceed: false });
      });
    });
    if (!verdict.proceed) return verdict;
    if (!sameIdentity() || entry !== syncEntrySeq) return { proceed: false };
    await refreshVariantIdentity();
    state.draft = null;
    return { proceed: true };
  } catch (error) {
    return { proceed: false, message: error?.message || String(error) };
  }
}

/** 离页试探只为等待已确认落定；同步不离开当前照片，捕获来源前解除离页冻结并刷新确认投影。 */
async function resumeEditingForSync() {
  leaveController.close();
  const out = await invoke("prod_leave_cancel").catch(() => null);
  setServiceFrozen(out?.freeze ?? { leave: false });
  state.draft = null;
  if (!state.sourceId) return;
  await saveStatus.refresh().catch(() => null);
  syncControlsFrom(state.doc);
  await requestPreview().catch(() => {});
  await refreshVariantIdentity();
}

/** V4-12/8：导出前先按既有规则结算未完成构图草稿；仍在裁剪视图时交接按无锚点处理。 */
async function guardExportOpen() {
  if (state.cropDraft) {
    if (cropDraftChanged(state.cropDraft)) {
      if (!(await resolveCropDraftDecision())) return { proceed: false };
    } else {
      await completeCropDraft();
    }
    if (state.cropDraft) return { proceed: false };
  }
  return guardExportEntry();
}

exportController = createExportController({
  document,
  invoke,
  listen,
  readExportContext: readEditorContext,
  readDisplayState: () => ({
    target: state.displayMode.target,
    generation: state.displayMode.generation,
    fallbackReason: state.displayEnvironment?.fallbackReason ?? null,
    snapshot: state.displayEnvironment?.snapshot ?? state.displaySnapshot ?? null,
  }),
  beforeOpenExport: () => guardExportOpen(),
  canRequestOpen: () => !state.gridOpen && !dialogs.active,
  status: (text) => status(text),
  clearError: () => clearError(),
  fail: (message) => fail(message),
  onDialogOpen: (dialog) => {
    // V4-11：首屏以可聚焦的预览区为主；方向键换片，Tab 可达其它控件。
    const initial = dialog.querySelector("#export-preview-pane")
      ?? dialog.querySelector("#export-scope-current")
      ?? dialog.querySelector("button, input");
    openTopLayer(dialog, initial, () => exportController.closeDialog());
  },
  onDialogClose: () => {
    closeTopLayer(document.getElementById("export-dialog"));
    // V4-12/9：导出层退出后作废旧所有权，按当前显示代次与所选 HDR 模式重领原生层。
    invalidateEditorEdrClaim();
    void syncHdrViewPresentation().catch(() => {});
    if (state.sourceId && !state.gridOpen) {
      void requestPreview().catch(() => {});
    }
    syncColorStatus();
  },
  onBatchRefresh: (batch) => {
    if (!batch) return;
    // UI03 D4：接纳时固定批次的 ID→可读名称映射，供切图后回看仍按名可辨。
    for (const item of batch.items ?? []) {
      const sourceName = state.workspaceState.entries.find((entry) => entry.photoId === item.photoId)?.name;
      const currentName = item.photoId === state.currentPhotoId ? fileTitleEl.textContent : "";
      taskController.rememberName(item.photoId, sourceName || currentName || item.fileName);
    }
    taskController.show({ kind: "export", batch, generation: taskController.generation() });
  },
  onReconcile: taskController.renderEmpty,
  onBatchFailure: taskController.noticeBatchFailure,
});

// V3-09：预设与 LUT 两类试套共用单调意图序列，防止较新操作被旧回执覆盖。
const styleSharedIntent = createSharedIntent();

const styleController = createStyleController({
  document,
  sharedIntent: styleSharedIntent,
  invoke,
  readContext: readEditorContext,
  publishViewport: () => publishViewport(),
  requestPreview: () => requestPreview(),
  applyStackGesture: (stack) =>
    applyPatches([
      {
        kind: "lutStack",
        clear: stack == null,
        segmentJson: stack == null ? undefined : JSON.stringify(stack),
      },
    ]),
  finishStackGesture: () => finishGesture(),
  cancelStackGesture: () => cancelGesture(),
  applyColorOrder: (order) => creativeStyleController.setColorOrder(order),
  status: (text) => status(text),
  clearError: () => clearError(),
  fail: (message) => fail(message),
  applyRevision: (out) => {
    state.revision = out.revision;
    state.editGeneration = out.renderGeneration;
    if (out.document) {
      state.doc = out.document;
      syncControlsFrom(state.doc);
    }
    void refreshVariantIdentity();
  },
  refreshStatus: () => refreshStatus(),
  refreshPanel: () => refreshPanel(),
  onModeChange: (mode) => {
    if (mode === "layers") {
      layerController.invalidate();
      renderLayers();
      void layerController.diagnose().then(renderLayers);
    }
  },
});

const filmController = createFilmController({
  document,
  invoke,
  readContext: readEditorContext,
  isTrialActive: () => Boolean(styleController.trialActive) || Boolean(styleController.trialToken),
  status: (text) => status(text),
  fail: (message) => fail(message),
  applyRevision: (out) => {
    // 必须写回权威文档：否则下一次开关从 stale 的 current() 取基线，
    // 会把刚拖出的强度覆盖掉（真 GUI 已复现）。
    state.doc = out.document;
    state.revision = out.revision;
    state.editGeneration = out.renderGeneration;
    syncControlsFrom(state.doc);
    void refreshVariantIdentity();
  },
  refreshStatus: () => refreshStatus(),
  refreshPanel: () => refreshPanel(),
  requestPreview: () => requestPreview(),
});

// V4-14/2：创意风格控制器在共享手势控制器之后装配（见下方），统一走 creativeStyle 补丁。

// V3-20：参考图分栏视图（外部只读文件 + 取色）。
// 取色赋色目标钩子：选中某个色标/染色区/光效颜色控件时由对应面板设置；未设置时色样仅显示。
let applySampledColor = null;
const referenceView = createReferenceView({
  document,
  invoke,
  status: (text) => status(text),
  fail: (message) => fail(message),
  onColorSample: (sample) => {
    if (typeof applySampledColor === "function") applySampledColor(sample);
  },
  onReferenceChanged: () => {
    clearReferenceMatch();
    matchCandidate?.invalidate();
    colorAssignment?.invalidate();
    syncSampleAssignUi?.();
    scheduleViewportRefresh();
  },
});

// V3-20：参考匹配面板——分析后逐项勾选并采用。
const matchEls = {
  panel: document.getElementById("match-panel"),
  run: document.getElementById("match-run"),
  results: document.getElementById("match-results"),
  trial: document.getElementById("match-trial"),
  before: document.getElementById("match-before"),
  adopt: document.getElementById("match-adopt"),
  cancel: document.getElementById("match-cancel"),
};
let matchAnalysis = null;
let matchState = [];
let matchRequest = 0;
function clearReferenceMatch() {
  matchRequest += 1;
  matchAnalysis = null;
  matchState = [];
  matchCandidate?.invalidate();
  if (matchEls.panel) matchEls.panel.hidden = true;
  syncMatchCandidateUi();
}
function syncMatchCandidateUi() {
  if (matchEls.adopt) matchEls.adopt.disabled = !matchCandidate?.canAdopt;
  if (matchEls.before) {
    matchEls.before.disabled = !matchCandidate?.active;
    matchEls.before.setAttribute("aria-pressed", String(Boolean(matchCandidate?.comparing)));
  }
}
function renderMatchRows() {
  if (!matchEls.results) return;
  const frag = document.createDocumentFragment();
  for (const row of matchState) {
    const label = document.createElement("label");
    const box = document.createElement("input");
    box.type = "checkbox";
    box.checked = row.checked;
    box.disabled = !row.available;
    box.dataset.matchKey = row.key;
    const strength = document.createElement("input");
    strength.type = "range";
    strength.min = "0";
    strength.max = "100";
    strength.step = "1";
    strength.value = String(matchCandidate?.strengths?.[row.key] ?? 100);
    strength.disabled = !row.available;
    strength.setAttribute("aria-label", `${row.label}强度`);
    const out = document.createElement("output");
    out.textContent = `${strength.value}%`;
    box.addEventListener("change", () => {
      row.checked = box.checked;
      matchCandidate.setSelected(row.key, box.checked);
      if (matchCandidate.active) void matchCandidate.preview().then(syncMatchCandidateUi);
      else syncMatchCandidateUi();
    });
    strength.addEventListener("input", () => {
      out.textContent = `${strength.value}%`;
      matchCandidate.setStrength(row.key, Number(strength.value));
      syncMatchCandidateUi();
    });
    strength.addEventListener("change", () => {
      if (matchCandidate.active) void matchCandidate.preview().then(syncMatchCandidateUi);
    });
    label.append(box, ` ${row.label}`, strength, out);
    if (row.reason) {
      const hint = document.createElement("span");
      hint.className = "tool-hint";
      hint.textContent = ` ${row.reason}`;
      label.append(hint);
    }
    frag.append(label);
  }
  matchEls.results.replaceChildren(frag);
  syncMatchCandidateUi();
}
matchEls.run?.addEventListener("click", async () => {
  const sessionId = referenceView.sessionId;
  if (!sessionId || !state.sourceId) return;
  clearReferenceMatch();
  const request = matchRequest;
  const activation = state.activationId;
  const revision = state.revision;
  try {
    const analysis = await invoke("prod_reference_match_analyze", { req: { sessionId } });
    if (request !== matchRequest || activation !== state.activationId || revision !== state.revision) return;
    matchAnalysis = { analysis, activation, revision };
    matchState = matchRows(analysis);
    matchCandidate.start(analysis);
    if (matchEls.panel) matchEls.panel.hidden = false;
    renderMatchRows();
    status("匹配建议已生成，可逐项勾选、试用强度后采用");
  } catch (error) {
    fail(error?.message || String(error));
    if (matchEls.panel) matchEls.panel.hidden = false;
  }
});
matchEls.trial?.addEventListener("click", () => {
  void matchCandidate.preview().then(syncMatchCandidateUi).catch((error) => fail(error?.message || String(error)));
});
matchEls.before?.addEventListener("pointerdown", (event) => {
  event.preventDefault();
  void matchCandidate.compareBefore().then(syncMatchCandidateUi).catch((error) => fail(error?.message || String(error)));
});
for (const name of ["pointerup", "pointerleave", "pointercancel"]) {
  matchEls.before?.addEventListener(name, () => {
    void matchCandidate.releaseCompare().then(syncMatchCandidateUi).catch((error) => fail(error?.message || String(error)));
  });
}
matchEls.adopt?.addEventListener("click", async () => {
  if (!matchAnalysis) return;
  const { activation, revision } = matchAnalysis;
  if (activation !== state.activationId || revision !== state.revision) {
    clearReferenceMatch();
    status("当前修法已变化，请重新匹配");
    return;
  }
  try {
    await matchCandidate.adopt();
    clearReferenceMatch();
  } catch (error) { fail(error?.message || String(error)); }
});
matchEls.cancel?.addEventListener("click", clearReferenceMatch);

// V3-04：显影面板（基础恢复/降噪/锐化 + 镜头/暗角/紫边）走专用命令，
// 逐片初值由服务从解码器锁定；这里只做控件绑定与回填。
const rawDevelopController = createRawDevelopController({
  document,
  invoke,
  readContext: readEditorContext,
  status: (text) => status(text),
  fail: (message) => fail(message),
  applyRevision: (out) => {
    state.doc = out.document ?? state.doc;
    state.revision = out.revision ?? state.revision;
    state.editGeneration = out.renderGeneration ?? state.editGeneration;
    syncControlsFrom(state.doc);
    void refreshVariantIdentity();
  },
  refreshStatus: () => refreshStatus(),
  requestPreview: () => requestPreview(),
});

const lensController = createLensController({
  document,
  invoke,
  readContext: readEditorContext,
  // C21：与胶片相同的试用互斥；lutPanel 在下方定义，这里延迟读取。
  isTrialActive: () => Boolean(styleController.trialActive) || Boolean(styleController.trialToken),
  status: (text) => status(text),
  fail: (message) => fail(message),
  applyRevision: (out) => {
    state.doc = out.document;
    state.revision = out.revision;
    state.editGeneration = out.renderGeneration;
    syncControlsFrom(state.doc);
    void refreshVariantIdentity();
    // V4-15：旧镜头确认/开关/强度变化后同步新版面板的「旧版正在生效」标示。
    queueMicrotask(() => { void photoBlurController?.refresh(); });
  },
  refreshStatus: () => refreshStatus(),
  refreshPanel: () => refreshPanel(),
  requestPreview: () => requestPreview(),
  fix02,
});

// V4-15：风格分类沿用查看工具承载样式面板，画布操作（模糊焦点/中心/涂画与光效手柄）按面板模式判定。
function stylePanelActive() {
  return state.tool === "view" && styleController.mode === "style";
}

// V4-15/10：按住看调整前的只读对照：只换观察配方旁路所选子效果，不改文档、不推历史。
function setBlurHoldNote(which, text) {
  const note = document.getElementById(which === "dof" ? "dof-hold-note" : "motion-hold-note");
  if (!note) return;
  note.textContent = text || "";
  note.hidden = !text;
}

function syncBlurHoldNote(which) {
  if (state.blurCompare !== which) return;
  const seen = state.paintedEdit?.observe === `blur:${which}`;
  setBlurHoldNote(which, seen ? "调整前（松开恢复）" : "正在显示调整前…");
}

function beginBlurHold(which) {
  if (!stylePanelActive() || state.compare || state.serviceFrozen) return;
  state.blurCompare = which;
  setBlurHoldNote(which, "正在显示调整前…");
  void requestPreview().then(() => syncBlurHoldNote(which)).catch(() => {});
}

function endBlurHold(which) {
  if (state.blurCompare !== which) return;
  state.blurCompare = null;
  setBlurHoldNote(which, "");
  void requestPreview();
}

// V4-15/4：采用凭据读取最近一次已呈现的非对照正常效果帧。
function readPresentedFrameCredential() {
  const painted = state.paintedEdit;
  if (!painted || !painted.drawn) return null;
  return {
    planId: painted.planId ?? "",
    seq: painted.frameSeq ?? 0,
    revision: painted.revision ?? state.revision ?? 0,
    editGeneration: painted.generation ?? 0,
    observe: painted.observe ?? "",
    activation: painted.activation ?? 0,
  };
}

function setBlurCandidatePreview(active) {
  const next = Boolean(active);
  if (state.blurCandidateActive === next) return;
  state.blurCandidateActive = next;
  void requestPreview();
}

// V4-15：统一手势控制器在文件后段初始化（依赖确认保存配对）；这里按需转发，
// 避免在模块顶层初始化顺序里提前取到尚未建立的绑定。
const blurSharedIntent = {
  apply: (patches, options) => gestureController.apply(patches, options),
  finish: () => gestureController.finish(),
  cancel: () => gestureController.cancel(),
};

// V3-21 · 景深与动态模糊控制器：与胶片同样的试用互斥，段编辑走草稿链。
const photoBlurController = createPhotoBlurController({
  document,
  invoke,
  activation: () => readEditorContext()?.activationId,
  isTrialActive: () => Boolean(styleController.trialActive) || Boolean(styleController.trialToken),
  fail: (message) => fail(message),
  applyRevision: (out) => {
    state.doc = out.document;
    state.revision = out.revision;
    state.editGeneration = out.renderGeneration;
    syncControlsFrom(state.doc);
    void refreshVariantIdentity();
  },
  requestPreview: () => requestPreview(),
  status: (text) => status(text),
  holdCompare: { begin: beginBlurHold, end: endBlurHold },
  readPresentedFrame: readPresentedFrameCredential,
  setCandidatePreview: setBlurCandidatePreview,
  // V4-15/9：滑杆与中心拖动走统一意图手势（同一账本、合并草稿、可判别结算）。
  sharedIntent: blurSharedIntent,
  // V4-15/5：清晰区间/过渡/无深度覆盖预览（只读）。
  setDepthOverlay: (overlay) => {
    state.blurDepthOverlay = overlay;
    scheduleOverlay();
  },
  // V4-15/7：当前明确的画布操作；切换时清理未完成的拖动/笔迹。
  setCanvasOp: (op) => {
    state.blurCanvasOp = op;
    if (op !== "paint" && state.blurPaint) {
      try { canvas.releasePointerCapture?.(state.blurPaint.pointerId); } catch { /* 无捕获 */ }
      state.blurPaint = null;
    }
    if (op !== "center" && state.blurCenterDrag) {
      try { canvas.releasePointerCapture?.(state.blurCenterDrag.pointerId); } catch { /* 无捕获 */ }
      state.blurCenterDrag = null;
      state.blurPreviewCenter = null;
      photoBlurController.cancelCanvasDraft?.();
    }
    scheduleOverlay();
  },
  readMasks: () => state.doc?.manual_masks?.masks ?? [],
});

// FIX08 · 图层合成右栏：内部模型 ↔ 生产命令 wire 在此边界转换；无合成栈的照片不预写空档。
const layersEl = {
  enabled: document.getElementById("layers-enabled"),
  diagnose: document.getElementById("layers-diagnose"),
  templatePhotoCard: document.getElementById("layers-template-photo-card"),
  templateApply: document.getElementById("layers-template-apply"),
  templateCancel: document.getElementById("layers-template-cancel"),
  list: document.getElementById("layers-list"),
  addImage: document.getElementById("layers-add-image"),
  importBtn: document.getElementById("layers-import"),
  status: document.getElementById("layers-status"),
};

function layersStatus(text) {
  if (!layersEl.status) return;
  layersEl.status.textContent = text || "";
  layersEl.status.hidden = !text;
}

const layerController = createLayersController({
  invoke,
  currentStack: () => {
    const raw = state.doc?.composition ?? null;
    return raw ? stackFromWire(raw) : null;
  },
  applyStack: async (next) => {
    const ctx = readEditorContext();
    const out = await invoke("prod_composition_set_stack", {
      req: { stack: stackToWire(next), activation: ctx.activationId },
    });
    if (ctx.activationId !== state.activationId) return false;
    if (out.document) state.doc = out.document;
    state.revision = out.revision ?? state.revision;
    state.editGeneration = out.renderGeneration ?? state.editGeneration;
    void refreshVariantIdentity();
    renderLayers();
    await requestPreview();
    return true;
  },
  status: (text) => layersStatus(text),
  captureIntent: () => {
    const ctx = readEditorContext();
    return {
      activationId: ctx.activationId,
      variantId: ctx.variant?.variantId ?? "",
      revision: ctx.revision,
      revisionToken: ctx.variant?.revisionToken ?? "",
    };
  },
});

// V3-22 · 图层树右栏：树替换走 prod_layer_tree_set，查看操作只改内存不写历史。
const layerTreeEl = {
  enterRow: document.getElementById("layer-tree-enter-row"),
  enter: document.getElementById("layer-tree-enter"),
  box: document.getElementById("layer-tree-box"),
  list: document.getElementById("layer-tree-list"),
  props: document.getElementById("layer-tree-props"),
  name: document.getElementById("layer-tree-name"),
  opacity: document.getElementById("layer-tree-opacity"),
  visible: document.getElementById("layer-tree-visible"),
  locked: document.getElementById("layer-tree-locked"),
  transform: document.getElementById("layer-tree-transform"),
  cx: document.getElementById("layer-tree-cx"),
  cy: document.getElementById("layer-tree-cy"),
  scale: document.getElementById("layer-tree-scale"),
  angle: document.getElementById("layer-tree-angle"),
  flipH: document.getElementById("layer-tree-fliph"),
  flipV: document.getElementById("layer-tree-flipv"),
  maskBox: document.getElementById("layer-tree-mask"),
  maskWhite: document.getElementById("layer-tree-mask-white"),
  maskBlack: document.getElementById("layer-tree-mask-black"),
  maskLink: document.getElementById("layer-tree-mask-link"),
  maskInset: document.getElementById("layer-tree-mask-inset"),
  maskFeather: document.getElementById("layer-tree-mask-feather"),
  maskSmooth: document.getElementById("layer-tree-mask-smooth"),
  defringe: document.getElementById("layer-tree-defringe"),
  shadow: document.getElementById("layer-tree-shadow"),
  shadowX: document.getElementById("layer-tree-shadow-x"),
  shadowY: document.getElementById("layer-tree-shadow-y"),
  shadowBlur: document.getElementById("layer-tree-shadow-blur"),
  addPhoto: document.getElementById("layer-tree-add-photo"),
  addSolid: document.getElementById("layer-tree-add-solid"),
  addGroup: document.getElementById("layer-tree-add-group"),
  addAdjust: document.getElementById("layer-tree-add-adjust"),
  addRepair: document.getElementById("layer-tree-add-repair"),
  bgTry: document.getElementById("layer-tree-bg-try"),
  bgCommit: document.getElementById("layer-tree-bg-commit"),
  bgCancel: document.getElementById("layer-tree-bg-cancel"),
  matchEv: document.getElementById("layer-tree-match-ev"),
  matchTemp: document.getElementById("layer-tree-match-temp"),
  matchAdopt: document.getElementById("layer-tree-match-adopt"),
  duplicate: document.getElementById("layer-tree-duplicate"),
  clip: document.getElementById("layer-tree-clip"),
  background: document.getElementById("layer-tree-background"),
  remove: document.getElementById("layer-tree-remove"),
  group: document.getElementById("layer-tree-group"),
  ungroup: document.getElementById("layer-tree-ungroup"),
  status: document.getElementById("layer-tree-status"),
};

function layerTreeStatus(text) {
  if (!layerTreeEl.status) return;
  layerTreeEl.status.textContent = text || "";
  layerTreeEl.status.hidden = !text;
}

const layerTreeController = createLayerTreeController({
  currentTree: () => {
    const raw = state.doc?.layer_composition ?? null;
    return raw ? treeFromWire(raw) : null;
  },
  applyTree: async (next) => {
    const ctx = readEditorContext();
    const out = await invoke("prod_layer_tree_set", {
      req: { tree: treeToWire(next), activation: ctx.activationId },
    });
    if (ctx.activationId !== state.activationId) return false;
    if (out.document) state.doc = out.document;
    state.revision = out.revision ?? state.revision;
    state.editGeneration = out.renderGeneration ?? state.editGeneration;
    void refreshVariantIdentity();
    renderLayerTree();
    await requestPreview();
    return true;
  },
  status: (text) => layerTreeStatus(text),
});

// V3-11 · 手动蒙版右栏面板：段替换走 prod_set_manual_masks，覆盖模式是纯面板状态。
const maskPanelEl = {
  box: document.getElementById("manual-mask-box"),
  list: document.getElementById("mask-list"),
  newMask: document.getElementById("mask-new"),
  duplicate: document.getElementById("mask-duplicate"),
  delete: document.getElementById("mask-delete"),
  toggle: document.getElementById("mask-toggle"),
  invert: document.getElementById("mask-invert"),
  draw: document.getElementById("mask-draw"),
  refine: document.getElementById("mask-refine"),
  boundary: document.getElementById("mask-boundary"),
  protection: document.getElementById("mask-protection"),
  rangeColor: document.getElementById("range-sample-color"),
  rangeLuma: document.getElementById("range-sample-luma"),
  rangeConfirm: document.getElementById("range-confirm"),
  rangeCancel: document.getElementById("range-cancel"),
  rangeHint: document.getElementById("range-hint"),
  recompute: document.getElementById("range-recompute"),
  brushRadius: document.getElementById("mask-brush-radius"),
  brushSize: document.getElementById("mask-brush-size"),
  presets: document.getElementById("mask-brush-presets"),
  presetSave: document.getElementById("mask-brush-save"),
  presetDelete: document.getElementById("mask-brush-delete"),
};

const maskPanel = createManualMaskPanel({
  document: () => {
    const doc = current();
    // 绘制模式下以权威镜像为准，保证新建/绘制的组件在列表可见。
    return state.manualMaskSegment ? { ...doc, manual_masks: state.manualMaskSegment } : doc;
  },
  segmentFromDocument: (doc) => doc?.manual_masks ?? null,
  setSegment: async (segment) => {
    const ctx = readEditorContext();
    try {
      await invoke("prod_set_manual_masks", {
        segmentJson: segment && Object.keys(segment).length ? JSON.stringify(segment) : null,
        activation: ctx.activationId,
      });
      // 权威镜像：段替换成功后立即记录，画布绘制据此定位/追加组件。
      state.manualMaskSegment = segment ? structuredClone(segment) : null;
      void refreshMaskOverlay();
      // 段替换是草稿意图；确认走右下「应用/提交」。刷新草稿投影后可立即预览，
      // 且画布绘制要从同一份草稿定位目标蒙版（prod_document 只读已确认段，不含新草稿）。
      const refreshed = await invoke("prod_draft_document").catch(() => null);
      if (refreshed && ctx.activationId === state.activationId) {
        state.draft = refreshed;
      }
      return true;
    } catch (error) {
      status(error?.message || String(error));
      return false;
    }
  },
  requestPreview: () => requestPreview(),
  storage: typeof localStorage !== "undefined" ? localStorage : null,
  invoke,
  readContext: readEditorContext,
  // V4-13：删除蒙版前列出引用它的 LUT 条目；确认后与蒙版段同一草稿批移除（一步撤销恢复）。
  lutDepsForMask: (maskId) => {
    const doc = current();
    const names = [];
    if (doc?.lut_stack?.entries) {
      for (const entry of doc.lut_stack.entries) {
        if (entry.mask_id === maskId) {
          const short = String(entry.content_sha256 ?? "").slice(0, 8);
          names.push(`LUT ${short}${entry.enabled === false ? "（已停用）" : ""}`);
        }
      }
    } else if (doc?.local_lut && doc.local_lut.mask_id === maskId) {
      names.push(`LUT ${String(doc.local_lut.content_sha256 ?? "").slice(0, 8)}`);
    }
    return names;
  },
  unbindLutsForMask: async (maskId, nextSegment) => {
    const ctx = readEditorContext();
    try {
      await invoke("prod_unbind_luts_for_mask", {
        req: {
          segmentJson: nextSegment && Object.keys(nextSegment).length ? JSON.stringify(nextSegment) : null,
          maskId,
          activation: ctx.activationId,
        },
      });
      state.manualMaskSegment = nextSegment ? structuredClone(nextSegment) : null;
      void refreshMaskOverlay();
      const refreshed = await invoke("prod_draft_document").catch(() => null);
      if (refreshed && ctx.activationId === state.activationId) state.draft = refreshed;
      status("已移除引用该蒙版的 LUT 条目；确认后可一步撤销");
      return true;
    } catch (error) {
      status(error?.message || String(error));
      return false;
    }
  },
});

/**
 * V4-16/6：按实际呈现帧的取景与几何／形变，从服务取可见网格覆盖视图。
 * 取景变化请求新网格；过期网格不贴到新帧；在途请求合并为最新一次。
 */
let maskOverlayBusy = false;
let maskOverlayDirty = false;
let maskOverlayEpoch = 0;

function currentFrameViewSpec() {
  const frame = state.paintedEdit;
  if (!frame || !frame.drawn || !frame.composition || !frame.mapping) return null;
  if (frame.frameActivation !== state.activationId) return null;
  if (state.compare || comparison.comparing || state.serviceFrozen) return null;
  if (!(frame.grid?.width > 0 && frame.grid?.height > 0)) return null;
  const key = [
    frame.frameActivation, frame.frameRevision, frame.generation, frame.view,
    frame.mode, `${frame.origin.x},${frame.origin.y},${frame.grid.width}x${frame.grid.height}`,
    `${canvas.width}x${canvas.height}`,
  ].join("|");
  return {
    viewKey: key,
    activation: state.activationId,
    revision: frame.frameRevision,
    gridWidth: frame.grid.width,
    gridHeight: frame.grid.height,
    originX: frame.origin.x,
    originY: frame.origin.y,
    cropView: frame.mode === "cropview",
    maxSide: 512,
  };
}

function syncOverlayNote() {
  if (!maskOverlayNoteEl) return;
  const candidate = rangeFlow?.candidate;
  const hidden = maskPanel.state.overlay === "hidden";
  if (hidden && !candidate) {
    maskOverlayNoteEl.hidden = true;
    maskOverlayNoteEl.textContent = "";
    return;
  }
  const parts = [];
  if (candidate) parts.push("候选覆盖待采用");
  if (!hidden) {
    const componentId = state.overlayScope === "component" ? state.selectedComponentId : null;
    const maskId = maskPanel.state.selectedMaskId;
    const scope = componentId != null ? `组成区 #${componentId}`
      : (maskId != null ? `蒙版 #${maskId}` : "全部蒙版");
    parts.push(`覆盖：${scope}`);
  }
  maskOverlayNoteEl.hidden = false;
  maskOverlayNoteEl.textContent = parts.join(" · ");
}

async function refreshMaskOverlay({ contentChanged = true } = {}) {
  if (contentChanged) maskOverlayEpoch += 1;
  const mode = maskPanel.state.overlay;
  const spec = currentFrameViewSpec();
  if (mode === "hidden" || !state.sourceId || !spec) {
    state.maskOverlay = null;
    drawOverlay();
    return;
  }
  const maskId = maskPanel.state.selectedMaskId ?? null;
  const componentId = state.overlayScope === "component" ? (state.selectedComponentId ?? null) : null;
  const key = `${spec.viewKey}|${maskOverlayEpoch}|${mode}|${maskId ?? "all"}|${componentId ?? ""}`;
  if (state.maskOverlay?.key === key) return;
  if (maskOverlayBusy) {
    maskOverlayDirty = true;
    return;
  }
  maskOverlayBusy = true;
  const seq = ++state.maskOverlaySeq;
  const activation = state.activationId;
  try {
    const out = await invoke("prod_mask_overlay_view", {
      spec: {
        ...spec,
        mode: mode === "grayscale" ? "gray" : "color",
        maskId,
        componentId,
      },
    });
    if (activation !== state.activationId || seq !== state.maskOverlaySeq) return;
    state.maskOverlay = out && out.width ? { ...out, key } : null;
    drawOverlay();
  } catch {
    if (activation === state.activationId && seq === state.maskOverlaySeq) {
      // 帧几何尚未对应当前修订时保留上一份覆盖？设计：过期网格不贴到新帧 → 清空等待新帧。
      state.maskOverlay = null;
      drawOverlay();
    }
  } finally {
    maskOverlayBusy = false;
    if (maskOverlayDirty) {
      maskOverlayDirty = false;
      void refreshMaskOverlay({ contentChanged: false });
    }
  }
}

let portraitOverlaySeq = 0;
let portraitOverlayBusy = false;

/** V4-17/5：按当前呈现帧刷新人物/部位有效覆盖视图（过期映射不贴新帧）。 */
async function refreshPortraitOverlay() {
  const target = state.portraitOverlayTarget;
  if (!target || state.tool !== "portrait" || state.compare) {
    state.portraitOverlay = null;
    drawOverlay();
    return;
  }
  if (portraitOverlayBusy) return;
  const spec = currentFrameViewSpec();
  if (!spec) {
    state.portraitOverlay = null;
    drawOverlay();
    return;
  }
  portraitOverlayBusy = true;
  const seq = ++portraitOverlaySeq;
  const activation = state.activationId;
  try {
    const out = target.shaping
      ? await invoke("prod_shaping_overlay_view", {
        req: {
          entryId: target.entryId,
          partId: target.part,
          kind: target.kind || "action",
          spec: { ...spec, mode: "color", maxSide: 512 },
        },
      })
      : await invoke("prod_portrait_overlay_view", {
        req: {
          entryId: target.entryId,
          part: target.part,
          spec: { ...spec, mode: "color", maxSide: 512 },
        },
      });
    if (seq !== portraitOverlaySeq || activation !== state.activationId) return;
    if (state.tool !== "portrait" || !state.portraitOverlayTarget) return;
    state.portraitOverlay = out && out.width
      ? { ...out, key: `${spec.viewKey}|${target.entryId}|${target.part}|${target.kind ?? ""}` }
      : null;
    drawOverlay();
  } catch {
    if (seq === portraitOverlaySeq) {
      state.portraitOverlay = null;
      drawOverlay();
    }
  } finally {
    portraitOverlayBusy = false;
  }
}

function renderMaskPanel() {
  if (!maskPanelEl.list) return;
  const vm = maskPanel.viewModel();
  maskPanelEl.list.replaceChildren();
  for (const mask of vm.masks) {
    const row = document.createElement("div");
    row.className = "mask-row";
    row.dataset.maskId = String(mask.id);
    row.dataset.active = mask.selected ? "1" : "0";
    const label = document.createElement("button");
    label.type = "button";
    label.className = "mask-select";
    label.textContent = mask.label;
    label.addEventListener("click", () => {
      maskPanel.selectMask(mask.id);
      state.selectedComponentId = null;
      // 绘制模式开启时，选中蒙版即切换绘制目标。
      canvasModes.selectMask(mask.id);
      invalidateRangeCandidateOnTargetChange();
      renderMaskPanel();
      refreshDepthBandPanel();
      void refreshMaskOverlay();
    });
    row.append(label);
    const link = document.createElement("input");
    link.type = "checkbox";
    link.checked = linkedMaskIds.has(mask.id);
    link.setAttribute("aria-label", `共同调节 ${mask.label}`);
    link.addEventListener("change", () => {
      if (link.checked) linkedMaskIds.add(mask.id);
      else linkedMaskIds.delete(mask.id);
      syncMaskParams();
    });
    row.append(link);
    // V3-11：选中蒙版展开组件列表（启停/组合/反选/删除）。
    if (mask.selected && mask.components.length) {
      const box = document.createElement("div");
      box.className = "mask-components";
      for (const comp of mask.components) {
        const line = document.createElement("div");
        line.className = "mask-component";
        line.dataset.componentId = String(comp.id);
        const info = document.createElement("button");
        info.type = "button";
        info.className = "mask-component-select";
        info.textContent = `#${comp.id} ${comp.kind} · ${comp.blend}${comp.inverted ? " · 反选" : ""}${comp.enabled ? "" : " · 停用"}`;
        info.setAttribute("aria-pressed", String(state.selectedComponentId === comp.id));
        info.title = "选中此组成区（范围规则与重算作用于所选项）";
        info.addEventListener("click", () => {
          state.selectedComponentId = state.selectedComponentId === comp.id ? null : comp.id;
          invalidateRangeCandidateOnTargetChange();
          renderMaskPanel();
          syncAutoPanel();
          syncLocalContextBar();
          syncRangeUi();
          void refreshMaskOverlay();
          drawOverlay();
        });
        line.append(info);
        const toggle = document.createElement("button");
        toggle.type = "button";
        toggle.textContent = comp.enabled ? "停用" : "启用";
        toggle.addEventListener("click", () => {
          void maskPanel.toggleComponent(mask.id, comp.id).then(renderMaskPanel);
        });
        const blend = document.createElement("button");
        blend.type = "button";
        blend.textContent = "组合";
        blend.title = "切换添加/减去/相交";
        blend.addEventListener("click", () => {
          const next = comp.blend === "add" ? "subtract" : comp.blend === "subtract" ? "intersect" : "add";
          void maskPanel.setComponentBlend(mask.id, comp.id, next).then(renderMaskPanel);
        });
        const invert = document.createElement("button");
        invert.type = "button";
        invert.textContent = "反选";
        invert.addEventListener("click", () => {
          void maskPanel.invertComponent(mask.id, comp.id).then(renderMaskPanel);
        });
        const del = document.createElement("button");
        del.type = "button";
        del.textContent = "删除";
        del.addEventListener("click", () => {
          void maskPanel.deleteComponent(mask.id, comp.id).then(renderMaskPanel);
        });
        line.append(toggle, blend, invert, del);
        box.append(line);
      }
      row.append(box);
    }
    maskPanelEl.list.append(row);
  }
  for (const id of linkedMaskIds) {
    if (!vm.masks.some((mask) => mask.id === id)) linkedMaskIds.delete(id);
  }
  const selected = vm.masks.find((m) => m.selected);
  for (const el of [maskPanelEl.duplicate, maskPanelEl.delete, maskPanelEl.toggle, maskPanelEl.invert]) {
    if (el) el.disabled = !selected;
  }
  // V3-14/3.3：至少两个蒙版才可打开覆盖对照。
  if (maskCompareOpenEl) maskCompareOpenEl.disabled = (vm.masks?.length ?? 0) < 2;
  // V3-14/3.3：边界/保护按钮仅在选中含自动组成区的蒙版时可用。
  const hasAutoRef = Boolean(currentAutoRef());
  if (maskPanelEl.boundary) maskPanelEl.boundary.disabled = !hasAutoRef;
  if (maskPanelEl.protection) {
    maskPanelEl.protection.disabled = !selected;
    maskPanelEl.protection.setAttribute("aria-pressed", String(canvasModes.snapshot().paintMaskProtection));
  }
  const clearProtection = document.getElementById("mask-clear-protection");
  if (clearProtection) {
    const mask = state.manualMaskSegment?.masks.find((mask) => mask.id === selected?.id)
      ?? current()?.manual_masks?.masks.find((mask) => mask.id === selected?.id);
    clearProtection.disabled = !mask?.protection;
  }
  for (const btn of document.querySelectorAll("[data-overlay]")) {
    btn.dataset.active = btn.dataset.overlay === vm.overlay ? "1" : "0";
  }
  syncMaskDrawButton();
  // V3-14/3.1：选中蒙版变化后回填六项光色，禁用态随选中项走。
  syncMaskParams();
  syncOverlayNote();
}

maskPanelEl.newMask?.addEventListener("click", () => {
  void maskPanel.newMask().then(renderMaskPanel);
});
maskPanelEl.duplicate?.addEventListener("click", () => {
  const id = maskPanel.state.selectedMaskId;
  if (id != null) void maskPanel.duplicate(id).then(renderMaskPanel);
});
maskPanelEl.delete?.addEventListener("click", () => {
  const id = maskPanel.state.selectedMaskId;
  if (id != null) {
    void maskPanel.deleteMask(id).then(() => {
      if (canvasModes.snapshot().maskDrawTarget === id) {
        canvasModes.exitMaskDraw();
        state.selectedRegionId = null;
        syncMaskDrawButton();
      }
      renderMaskPanel();
    });
  }
});
maskPanelEl.toggle?.addEventListener("click", () => {
  const id = maskPanel.state.selectedMaskId;
  if (id != null) void maskPanel.toggleMask(id).then(renderMaskPanel);
});
maskPanelEl.invert?.addEventListener("click", () => {
  const id = maskPanel.state.selectedMaskId;
  if (id != null) void maskPanel.invertMask(id).then(renderMaskPanel);
});

/**
 * V3-11：切换「在选中蒙版上绘制」。开启需先有选中蒙版；开启后画布线性/径向/画笔
 * 手势的 regionPatch 被翻译成该蒙版的组件补丁（走手势账本，一笔一撤销）。
 * 关闭回到旧局部区。删除蒙版时若它是绘制目标则一并关闭。
 */
function syncMaskDrawButton() {
  if (!maskPanelEl.draw) return;
  const modes = canvasModes.snapshot();
  const on = modes.maskDrawTarget != null;
  maskPanelEl.draw.setAttribute("aria-pressed", on ? "true" : "false");
  maskPanelEl.draw.textContent = on ? "退出蒙版绘制" : "在选中蒙版上绘制";
  maskPanelEl.draw.title = on ? "退出当前蒙版的画布绘制" : "开启后画布绘制写入选中蒙版";
  if (maskPanelEl.refine) {
    maskPanelEl.refine.setAttribute("aria-pressed", modes.refineMode ? "true" : "false");
    maskPanelEl.refine.disabled = !on;
    maskPanelEl.refine.title = on ? "在选中蒙版上加画或擦除" : "先开启蒙版绘制才能补擦";
  }
  if (maskPanelEl.protection) {
    maskPanelEl.protection.title = maskPanel.state.selectedMaskId != null
      ? "在画布上涂画最终保护范围"
      : "先选中一张蒙版再绘制保护";
  }
  syncCanvasCursor();
  syncLocalContextBar();
}
maskPanelEl.refine?.addEventListener("click", () => {
  const modes = canvasModes.snapshot();
  if (modes.maskDrawTarget == null) {
    status("先开启「在选中蒙版上绘制」再补擦");
    return;
  }
  const on = !modes.refineMode;
  canvasModes.setRefine(on);
  syncMaskDrawButton();
  drawOverlay();
  status(on
    ? "补擦模式：画笔在选中蒙版上加画/擦除（首笔须加画）。"
    : "已退出补擦模式：画笔写组件几何。");
});

/** V3-14/3.3：取当前蒙版已挂的首个自动范围引用，供边界/保护覆盖使用。 */
function currentAutoRef() {
  const seg = state.manualMaskSegment ?? current()?.manual_masks;
  const mask = (seg?.masks ?? []).find((m) => m.id === maskPanel.state.selectedMaskId);
  const comp = (mask?.components ?? []).find((c) => c.enabled !== false && c.geometry?.object_id);
  return comp ? { object_id: comp.geometry.object_id, develop_prefix: comp.geometry.develop_prefix ?? "" } : null;
}

maskPanelEl.boundary?.addEventListener("click", () => {
  const id = maskPanel.state.selectedMaskId;
  const ref = currentAutoRef();
  if (id == null || !ref) { status("先选中含自动组成区的蒙版"); return; }
  void maskPanel.setBoundary(id, ref).then(renderMaskPanel);
});
maskPanelEl.protection?.addEventListener("click", async () => {
  const id = maskPanel.state.selectedMaskId;
  if (id == null) {
    status("先选中一张蒙版再绘制保护");
    return;
  }
  if (canvasModes.snapshot().paintMaskProtection) {
    canvasModes.setMaskProtection(false);
    renderMaskPanel();
    drawOverlay();
    return;
  }
  try {
    await commitNewMaskBaseline();
    await selectToolCategory("gradient", "brush");
    const out = canvasModes.setMaskProtection(true, id);
    if (!out.ok) { status(out.reason ?? "无法进入保护画笔"); return; }
    state.selectedRegionId = null;
    renderMaskPanel();
    drawOverlay();
    status("在画布涂画保护范围。使用画笔擦除可移除部分保护。");
  } catch (error) {
    fail(error?.message ?? String(error));
  }
});
document.getElementById("mask-clear-protection")?.addEventListener("click", async () => {
  const id = maskPanel.state.selectedMaskId;
  if (id == null) return;
  if (await maskPanel.setProtection(id, null)) {
    await commitNewMaskBaseline();
    renderMaskPanel();
  }
});
maskPanelEl.draw?.addEventListener("click", async () => {
  if (canvasModes.snapshot().maskDrawTarget != null) {
    canvasModes.exitMaskDraw();
    state.selectedRegionId = null;
  } else {
    const id = maskPanel.state.selectedMaskId;
    if (id == null) {
      status("请先新建或选中一个蒙版");
      return;
    }
    // 面板建蒙版是隐式草稿；先提交成确认基线，否则画布显式手势被 gesture.owned 拒绝。
    try {
      const out = await invoke("prod_commit_draft");
      if (out?.document) {
        state.doc = out.document;
        state.draft = null;
        state.revision = out.revision ?? state.revision;
      }
    } catch (error) {
      fail(error?.message || String(error));
      return;
    }
    state.selectedRegionId = null;
    // 进入蒙版绘制时确保切到局部工具，画布手势才接管。
    if (state.tool !== "gradient") {
      state.tool = "gradient";
      await invalidateContext();
    }
    canvasModes.enterMaskDraw(id);
  }
  syncMaskDrawButton();
  renderMaskPanel();
  drawOverlay();
  status(canvasModes.snapshot().maskDrawTarget != null
    ? "蒙版绘制：画布绘制写入选中蒙版"
    : "已退出蒙版绘制，回到局部选区");
});
for (const btn of document.querySelectorAll("[data-overlay]")) {
  btn.addEventListener("click", () => {
    maskPanel.setOverlay(btn.dataset.overlay);
    renderMaskPanel();
    void refreshMaskOverlay();
  });
}
maskOverlayScopeEl?.addEventListener("change", () => {
  state.overlayScope = maskOverlayScopeEl.value === "component" ? "component" : "mask";
  syncOverlayNote();
  void refreshMaskOverlay();
});

// ---- V4-16/3–5：固定范围取色、规则校验、候选身份与事务化采用 ----

const RANGE_COLOR_ITEMS = [
  { key: "hueWidth", label: "色相半宽", min: 0, max: 180, step: 1, default: 30, unit: "float" },
  { key: "softness", label: "颜色软过渡", min: 0, max: 180, step: 1, default: 10, unit: "float" },
];
const RANGE_LUMA_ITEMS = [
  { key: "low", label: "亮度下限", min: 0, max: 4, step: 0.01, default: 0.2, unit: "float" },
  { key: "high", label: "亮度上限", min: 0, max: 4, step: 0.01, default: 0.8, unit: "float" },
  { key: "softLow", label: "下限软过渡", min: 0, max: 2, step: 0.01, default: 0.1, unit: "float" },
  { key: "softHigh", label: "上限软过渡", min: 0, max: 2, step: 0.01, default: 0.1, unit: "float" },
];

const rangeSampleSwatchEl = document.getElementById("range-sample-swatch");
let rangeParamRows = new Map();
let rangeSeq = 0;
const rangeFlow = {
  kind: null,
  requestId: "",
  candidate: null,
  targetComponentId: null,
  samplePoint: null,
  sample: null,
  busy: false,
  error: "",
  message: "",
  adoptedHint: "",
  pickSeq: 0,
  remoteCanceled: new Set(),
};

function srgbEncodeByte(value) {
  const v = Math.max(0, Math.min(1, Number(value) || 0));
  const encoded = v <= 0.0031308 ? 12.92 * v : 1.055 * Math.pow(v, 1 / 2.4) - 0.055;
  return Math.max(0, Math.min(255, Math.round(encoded * 255)));
}

function buildRangeParams() {
  if (!localRangeParamsEl || rangeParamRows.size) return;
  for (const item of [...RANGE_COLOR_ITEMS, ...RANGE_LUMA_ITEMS]) {
    const row = createParamRow(document, item, {
      onInput: () => {
        if (rangeFlow.busy) return;
        invalidateRangeCandidate("规则已更改，请重新生成候选。");
      },
      onInvalid: (_key, message) => {
        rangeFlow.error = message;
        syncRangeUi();
      },
      onBind: (input) => {
        const commit = () => {
          if (rangeFlow.busy) return;
          invalidateRangeCandidate("规则已更改，请重新生成候选。");
        };
        input.addEventListener("change", commit);
        return () => input.removeEventListener("change", commit);
      },
    });
    rangeParamRows.set(item.key, row);
    localRangeParamsEl.append(row.row);
  }
}
buildRangeParams();
showRangeKind("color");

function setRangeRow(key, value) {
  const row = rangeParamRows.get(key);
  if (row && Number.isFinite(Number(value))) row.setValue(Number(value));
}

function rangeRowValue(key) {
  const row = rangeParamRows.get(key);
  const value = Number(row?.input?.value);
  return Number.isFinite(value) ? value : Number(row?.item?.default ?? 0);
}

function showRangeKind(kind) {
  for (const item of RANGE_COLOR_ITEMS) {
    const row = rangeParamRows.get(item.key);
    if (row) row.row.hidden = kind !== "color";
  }
  for (const item of RANGE_LUMA_ITEMS) {
    const row = rangeParamRows.get(item.key);
    if (row) row.row.hidden = kind !== "luminance";
  }
}

function rangeErrorText(error) {
  const text = typeof error === "string" ? error : (error?.message ?? String(error ?? ""));
  if (text.includes("budget")) return "系统资源不足，未生成候选；原范围保留，可稍后重试。";
  if (text.includes("target_missing")) return "目标蒙版或组成区已不存在；请重新选择。";
  if (text.includes("target_kind")) return "所选组成区类型与范围种类不符；请改选同类型组成区或新建。";
  if (text.includes("component_limit")) return "此蒙版的组成区已达上限（16 项）。";
  if (text.includes("sample_outside") || text.includes("sample_transparent")) return "该处透明或没有有效像素，无法取样；请重新取点。";
  if (text.includes("sample_missing")) return "先在画面上点取颜色样本。";
  if (text.includes("rule_range") || text.includes("rule_not_finite")) return "当前行数值无效（需有限数值、0 ≤ 下限 ≤ 上限、软过渡非负）；请修正后再生成。";
  if (text.includes("stale") || text.includes("baseline") || text.includes("candidate")) {
    return "候选已过期（基线、显影或目标已变化）；请重新生成候选。";
  }
  if (text.includes("frozen")) return "当前处于对照或离页冻结，不能改动；退出后再试。";
  return text || "操作失败";
}

function selectedMaskSegment(maskId) {
  const seg = state.manualMaskSegment ?? current()?.manual_masks;
  const mask = (seg?.masks ?? []).find((m) => m.id === maskId) ?? null;
  return mask;
}

function selectedRangeComponent(maskId, geometryKind) {
  const mask = selectedMaskSegment(maskId);
  if (!mask || state.selectedComponentId == null) return null;
  const component = (mask.components ?? []).find((c) => c.id === state.selectedComponentId);
  if (!component || component.geometry?.kind !== geometryKind) return null;
  return component;
}

function prefillRangeFromComponent(component, kind) {
  const recipe = component?.geometry?.recipe;
  if (!recipe) return false;
  if (kind === "color" && recipe.kind === "color") {
    setRangeRow("hueWidth", recipe.hue_width);
    setRangeRow("softness", recipe.softness);
    if (Array.isArray(recipe.sample) && recipe.sample.length >= 2) {
      rangeFlow.samplePoint = { x: Number(recipe.sample[0]), y: Number(recipe.sample[1]) };
      const rgb = Array.isArray(recipe.sample_rgb) ? recipe.sample_rgb.map(Number) : null;
      if (rgb && rgb.every(Number.isFinite)) {
        rangeFlow.sample = {
          x: Math.floor(rangeFlow.samplePoint.x),
          y: Math.floor(rangeFlow.samplePoint.y),
          sampleRgb: rgb,
          displayRgb: rgb.map(srgbEncodeByte),
          nearGray: false,
        };
      }
    }
    return true;
  }
  if (kind === "luminance" && recipe.kind === "luminance") {
    setRangeRow("low", recipe.low);
    setRangeRow("high", recipe.high);
    setRangeRow("softLow", recipe.soft_low);
    setRangeRow("softHigh", recipe.soft_high);
    return true;
  }
  return false;
}

function buildRangeRule() {
  if (rangeFlow.kind === "luminance") {
    const low = rangeRowValue("low");
    const high = rangeRowValue("high");
    const softLow = rangeRowValue("softLow");
    const softHigh = rangeRowValue("softHigh");
    if (![low, high, softLow, softHigh].every(Number.isFinite)) {
      return { ok: false, error: "请输入有效的亮度数值。" };
    }
    if (softLow < 0 || softHigh < 0) return { ok: false, error: "两端软过渡不能为负。" };
    if (low < 0 || high < 0 || low > high) {
      return { ok: false, error: "亮度范围需满足 0 ≤ 下限 ≤ 上限；请调整。" };
    }
    return { ok: true, rule: { kind: "luminance", low, high, soft_low: softLow, soft_high: softHigh } };
  }
  const hueWidth = rangeRowValue("hueWidth");
  const softness = rangeRowValue("softness");
  if (![hueWidth, softness].every(Number.isFinite)) {
    return { ok: false, error: "请输入有效的色相半宽与软过渡。" };
  }
  if (hueWidth < 0 || hueWidth > 180 || softness < 0 || softness > 180) {
    return { ok: false, error: "色相半宽与颜色软过渡需在 0–180 度之间。" };
  }
  if (!rangeFlow.sample) return { ok: false, error: "先在画面上点取颜色样本。" };
  if (rangeFlow.sample.nearGray) {
    return { ok: false, error: "样本接近灰色：请改点或改用亮度范围；该次不能采用为颜色范围。" };
  }
  return {
    ok: true,
    rule: {
      kind: "color",
      sample_rgb: rangeFlow.sample.sampleRgb,
      hue_width: hueWidth,
      softness,
      chroma_gate: true,
    },
  };
}

function syncRangeUi() {
  const modes = canvasModes.snapshot();
  const locked = state.compare || state.serviceFrozen;
  const kind = rangeFlow.kind ?? "color";
  showRangeKind(kind);
  const candidate = rangeFlow.candidate;
  if (maskPanelEl.rangeColor) {
    maskPanelEl.rangeColor.setAttribute("aria-pressed", String(modes.rangeColorPick));
    maskPanelEl.rangeColor.textContent = modes.rangeColorPick ? "取消取点" : "颜色范围";
  }
  if (maskPanelEl.rangeLuma) {
    maskPanelEl.rangeLuma.setAttribute("aria-pressed", String(rangeFlow.kind === "luminance"));
  }
  if (maskPanelEl.rangeConfirm) {
    maskPanelEl.rangeConfirm.disabled = locked || rangeFlow.busy || !candidate || candidate.near_gray_sample;
  }
  if (maskPanelEl.rangeCancel) {
    maskPanelEl.rangeCancel.disabled = !(candidate || rangeFlow.busy || modes.rangeColorPick);
  }
  if (maskPanelEl.recompute) {
    maskPanelEl.recompute.disabled = locked || rangeFlow.busy || maskPanel.state.selectedMaskId == null;
    maskPanelEl.recompute.textContent = candidate ? "重算" : "生成候选";
  }
  if (rangeSampleSwatchEl) {
    const sample = rangeFlow.sample;
    rangeSampleSwatchEl.hidden = !sample;
    if (sample?.displayRgb) {
      rangeSampleSwatchEl.style.background = `rgb(${sample.displayRgb[0]}, ${sample.displayRgb[1]}, ${sample.displayRgb[2]})`;
    }
  }
  if (rangeSampleBasisEl) {
    const sample = rangeFlow.sample;
    if (sample) {
      rangeSampleBasisEl.hidden = false;
      const linear = sample.sampleRgb.map((v) => Number(v).toFixed(3)).join(", ");
      rangeSampleBasisEl.textContent = `按显影底图取样 · 源(${sample.x},${sample.y}) · 线性 [${linear}]${sample.nearGray ? " · 接近灰色" : ""}`;
    } else {
      rangeSampleBasisEl.hidden = true;
      rangeSampleBasisEl.textContent = "";
    }
  }
  if (maskPanelEl.rangeHint) {
    const text = rangeFlow.error || rangeFlow.message || rangeFlow.adoptedHint || "";
    maskPanelEl.rangeHint.hidden = !text;
    maskPanelEl.rangeHint.textContent = text;
    maskPanelEl.rangeHint.dataset.state = rangeFlow.error ? "error" : (candidate ? "candidate" : "");
  }
  syncOverlayNote();
  syncLocalContextBar();
}

function cancelRangeCandidateRemote(requestId) {
  if (!requestId || rangeFlow.remoteCanceled.has(requestId)) return;
  rangeFlow.remoteCanceled.add(requestId);
  void invoke("prod_cancel_range_candidate", { requestId, activation: state.activationId }).catch(() => {});
}

function invalidateRangeCandidate(message = "") {
  if (rangeFlow.requestId) cancelRangeCandidateRemote(rangeFlow.requestId);
  rangeFlow.requestId = "";
  rangeFlow.candidate = null;
  rangeFlow.targetComponentId = null;
  state.rangeCandidateOverlay = null;
  maskPanel.cancelRange?.();
  if (message) {
    rangeFlow.message = message;
    rangeFlow.error = "";
  }
  syncRangeUi();
  drawOverlay();
}

function clearRangeSample() {
  rangeFlow.sample = null;
  rangeFlow.samplePoint = null;
  state.colorSampleMark = null;
}

function resetRangeFlow({ clearSample = false } = {}) {
  if (rangeFlow.requestId) cancelRangeCandidateRemote(rangeFlow.requestId);
  rangeFlow.requestId = "";
  rangeFlow.candidate = null;
  rangeFlow.targetComponentId = null;
  rangeFlow.busy = false;
  rangeFlow.error = "";
  rangeFlow.message = "";
  rangeFlow.adoptedHint = "";
  if (clearSample) clearRangeSample();
  state.rangeCandidateOverlay = null;
  maskPanel.cancelRange?.();
  syncRangeUi();
  drawOverlay();
}

function cancelColorRangePick() {
  canvasModes.exitColorRangePick();
  rangeFlow.message = "已取消颜色取点，原覆盖保留。";
  syncRangeUi();
  syncCanvasCursor();
  drawOverlay();
}

async function ensureRangeBaseline() {
  const before = state.revision;
  await commitNewMaskBaseline();
  // 基线推进后先取新帧，候选覆盖与取色才能对齐最新呈现帧。
  if (state.revision !== before) {
    await requestPreview().catch(() => {});
  }
}

async function startColorRangePick() {
  const maskId = maskPanel.state.selectedMaskId;
  if (maskId == null) {
    rangeFlow.error = "";
    rangeFlow.message = "请先选择或新建蒙版，再取颜色范围。";
    syncRangeUi();
    return;
  }
  if (state.compare || state.serviceFrozen) return;
  if (canvasModes.snapshot().rangeColorPick) {
    cancelColorRangePick();
    return;
  }
  try {
    await ensureRangeBaseline();
  } catch (error) {
    fail(error?.message || String(error));
    return;
  }
  rangeFlow.kind = "color";
  state.rangeKind = "color";
  rangeFlow.error = "";
  rangeFlow.adoptedHint = "";
  const target = selectedRangeComponent(maskId, "color_range");
  if (target && target.geometry?.recipe) prefillRangeFromComponent(target, "color");
  else clearRangeSample();
  invalidateRangeCandidate(target
    ? "颜色范围：点击画面重新取样，或直接点「生成候选」用记录位置按当前显影重新取样。"
    : "颜色范围：点击画面上的目标颜色取样（按显影底图取样）。");
  const out = canvasModes.enterColorRangePick();
  if (!out.ok) {
    rangeFlow.message = out.reason ?? "无法进入取点";
    syncRangeUi();
    return;
  }
  syncRangeUi();
  syncCanvasCursor();
  drawOverlay();
}

async function startLumaRange() {
  const maskId = maskPanel.state.selectedMaskId;
  if (maskId == null) {
    rangeFlow.message = "请先选择或新建蒙版，再设置亮度范围。";
    rangeFlow.error = "";
    syncRangeUi();
    return;
  }
  if (state.compare || state.serviceFrozen) return;
  if (canvasModes.snapshot().rangeColorPick) canvasModes.exitColorRangePick();
  try {
    await ensureRangeBaseline();
  } catch (error) {
    fail(error?.message || String(error));
    return;
  }
  rangeFlow.kind = "luminance";
  state.rangeKind = "luminance";
  rangeFlow.error = "";
  rangeFlow.adoptedHint = "";
  const target = selectedRangeComponent(maskId, "luminance_range");
  const filled = target ? prefillRangeFromComponent(target, "luminance") : false;
  invalidateRangeCandidate(filled
    ? "亮度范围：调整上下限与软过渡后点「生成候选」。"
    : (target
      ? "所选亮度范围只有旧覆盖引用；修改规则将生成新候选并补录规则。"
      : "亮度范围：设置下限、上限与两端软过渡后点「生成候选」。"));
  syncRangeUi();
  syncCanvasCursor();
  drawOverlay();
}

async function refreshRangeCandidateOverlay(requestId) {
  const spec = currentFrameViewSpec();
  if (!requestId || !spec) {
    state.rangeCandidateOverlay = null;
    drawOverlay();
    return;
  }
  try {
    const out = await invoke("prod_range_candidate_view_overlay", {
      requestId,
      spec: { ...spec, mode: "color", maskId: null, componentId: null },
    });
    if (rangeFlow.requestId !== requestId) return;
    if (out?.requestId && out.requestId !== requestId) return;
    state.rangeCandidateOverlay = out && out.width ? out : null;
    drawOverlay();
  } catch {
    if (rangeFlow.requestId === requestId) {
      state.rangeCandidateOverlay = null;
      drawOverlay();
    }
  }
}

async function generateRangeCandidate() {
  if (rangeFlow.busy) return;
  const maskId = maskPanel.state.selectedMaskId;
  if (maskId == null) {
    rangeFlow.error = "请先选择或新建蒙版。";
    syncRangeUi();
    return;
  }
  const kind = rangeFlow.kind ?? "color";
  if (kind === "color" && !rangeFlow.samplePoint) {
    rangeFlow.error = "先在画面上点取颜色样本。";
    syncRangeUi();
    return;
  }
  try {
    await ensureRangeBaseline();
  } catch (error) {
    fail(error?.message || String(error));
    return;
  }
  const activation = state.activationId;
  if (kind === "color") {
    const point = rangeFlow.samplePoint;
    try {
      // 主动生成/重算时沿用源位置并以当前显影重新取样。
      const fresh = await invoke("prod_sample_range_color", {
        x: Math.floor(point.x),
        y: Math.floor(point.y),
        activation,
      });
      if (activation !== state.activationId) return;
      rangeFlow.sample = {
        x: fresh.x,
        y: fresh.y,
        sampleRgb: fresh.sampleRgb,
        displayRgb: fresh.displayRgb,
        nearGray: fresh.nearGray,
      };
      rangeFlow.samplePoint = { x: fresh.x + 0.5, y: fresh.y + 0.5 };
    } catch {
      if (activation !== state.activationId) return;
      rangeFlow.error = "该处透明或没有有效像素，无法取样；请重新取点（当前样本与覆盖未变）。";
      syncRangeUi();
      return;
    }
  }
  const built = buildRangeRule();
  if (!built.ok) {
    rangeFlow.error = built.error;
    syncRangeUi();
    return;
  }
  const target = sameKindTarget(maskId, kind);
  if (rangeFlow.requestId) cancelRangeCandidateRemote(rangeFlow.requestId);
  rangeSeq += 1;
  const requestId = `range-${activation}-${rangeSeq}`;
  rangeFlow.requestId = requestId;
  rangeFlow.candidate = null;
  rangeFlow.targetComponentId = target?.id ?? null;
  rangeFlow.busy = true;
  rangeFlow.error = "";
  rangeFlow.adoptedHint = "";
  rangeFlow.message = "正在生成候选…";
  state.rangeCandidateOverlay = null;
  syncRangeUi();
  drawOverlay();
  try {
    const candidate = await invoke("prod_request_range_candidate", {
      req: {
        ruleJson: JSON.stringify(built.rule),
        requestId,
        activation,
        revision: state.revision,
        maskId,
        componentId: target?.id ?? null,
        sample: kind === "color" ? [rangeFlow.samplePoint.x, rangeFlow.samplePoint.y] : null,
      },
    });
    if (requestId !== rangeFlow.requestId || activation !== state.activationId) return;
    rangeFlow.busy = false;
    rangeFlow.candidate = candidate;
    rangeFlow.targetComponentId = candidate.component_id ?? null;
    if (candidate.near_gray_sample) {
      rangeFlow.message = "样本接近灰色：请改点或改用亮度范围；该次不能采用为颜色范围，原覆盖保留。";
    } else {
      const precision = candidate.reduced
        ? "按源比例缩为可存上限覆盖格，覆盖精度随格采样"
        : "全源像素格";
      const destination = candidate.component_id != null
        ? `组成区 #${candidate.component_id}`
        : "新组成区";
      rangeFlow.message = `候选已生成（${candidate.width}×${candidate.height}，${precision}）；采用后写入${destination}。`;
    }
    syncRangeUi();
    await refreshRangeCandidateOverlay(requestId);
  } catch (error) {
    if (requestId !== rangeFlow.requestId) return;
    if (activation !== state.activationId) return;
    rangeFlow.busy = false;
    rangeFlow.candidate = null;
    rangeFlow.message = "";
    rangeFlow.error = rangeErrorText(error);
    syncRangeUi();
    drawOverlay();
  }
}

function sameKindTarget(maskId, kind) {
  return selectedRangeComponent(maskId, kind === "luminance" ? "luminance_range" : "color_range");
}

/** 目标蒙版或组成区改选后，用户所见候选不再对应当前目标：立即作废。 */
function invalidateRangeCandidateOnTargetChange() {
  const candidate = rangeFlow.candidate;
  const requestId = rangeFlow.requestId;
  if (!candidate && !requestId) return;
  const maskId = maskPanel.state.selectedMaskId;
  const kind = rangeFlow.kind ?? candidate?.kind ?? "color";
  const targetNow = sameKindTarget(maskId, kind);
  const sameTarget = candidate
    ? candidate.mask_id === maskId && (candidate.component_id ?? null) === (targetNow?.id ?? null)
    : false;
  if (!sameTarget) invalidateRangeCandidate("目标已改选，请重新生成候选。");
}

async function confirmRangeCandidate() {
  const candidate = rangeFlow.candidate;
  if (!candidate || rangeFlow.busy || state.compare || state.serviceFrozen) return;
  if (candidate.near_gray_sample) return;
  const maskId = maskPanel.state.selectedMaskId;
  if (maskId == null || maskId !== candidate.mask_id) {
    rangeFlow.error = "目标蒙版已改变；请重新生成候选。";
    syncRangeUi();
    return;
  }
  const activation = state.activationId;
  const requestId = rangeFlow.requestId;
  const kind = rangeFlow.kind;
  rangeFlow.busy = true;
  rangeFlow.error = "";
  rangeFlow.message = "正在应用候选…";
  syncRangeUi();
  try {
    let wire;
    try {
      wire = await invoke("prod_confirm_range_candidate", {
        req: {
          requestId,
          activation,
          revision: candidate.revision,
          maskId: candidate.mask_id,
          componentId: candidate.component_id ?? null,
        },
      });
    } catch (error) {
      // 确认回执丢失：按原意图核对已接纳修订，再决定是否重试。
      const queried = await invoke("prod_query_range_adopt", { requestId, activation }).catch(() => null);
      if (!queried) throw error;
      wire = queried;
    }
    if (activation !== state.activationId) return;
    rangeFlow.busy = false;
    rangeFlow.requestId = "";
    rangeFlow.candidate = null;
    rangeFlow.targetComponentId = wire.component_id ?? null;
    state.rangeCandidateOverlay = null;
    state.colorSampleMark = null;
    state.revision = wire.revision ?? state.revision;
    state.doc = (await invoke("prod_document").catch(() => null)) ?? state.doc;
    state.draft = null;
    state.manualMaskSegment = state.doc?.manual_masks ? structuredClone(state.doc.manual_masks) : null;
    state.selectedComponentId = wire.component_id ?? state.selectedComponentId;
    rangeFlow.adoptedHint = `已应用：${kind === "luminance" ? "亮度范围" : "颜色范围"}组件 #${wire.component_id}（修订 r${wire.revision}）。`;
    rangeFlow.message = "";
    rangeFlow.error = "";
    await refreshVariantIdentity();
    saveStatus.invalidate("confirmation");
    await refreshStatus();
    syncControlsFrom(state.doc);
    renderMaskPanel();
    syncRangeUi();
    void refreshMaskOverlay();
    drawOverlay();
    status(rangeFlow.adoptedHint);
    void requestPreview().catch((error) => fail(error?.message || String(error)));
  } catch (error) {
    if (activation !== state.activationId) return;
    rangeFlow.busy = false;
    rangeFlow.error = `应用失败（当前覆盖保持不变）：${rangeErrorText(error)}`;
    syncRangeUi();
  }
}

async function pickColorRangeAt(event) {
  const seq = ++rangeFlow.pickSeq;
  const frame = state.paintedEdit;
  const frameCurrent = Boolean(frame && frame.drawn && frame.observe === "after"
    && frame.frameActivation === state.activationId
    && frame.frameRevision === state.revision
    && frame.generation === state.editGeneration
    && frame.view === state.viewGeneration
    && !state.compare && !comparison.comparing && !state.serviceFrozen
    && !state.gesture && !state.draft && state.tool === "gradient");
  if (!frameCurrent || !frame.composition || !frame.mapping || !state.size?.width) {
    rangeFlow.message = "当前画面尚未更新到最新几何，请稍候再取点。";
    rangeFlow.error = "";
    syncRangeUi();
    return;
  }
  const rect = canvas.getBoundingClientRect();
  const composed = pointerToComposed(frame.mapping, rect, event.clientX, event.clientY);
  const lx = composed.x - frame.origin.x;
  const ly = composed.y - frame.origin.y;
  if (!(lx >= 0 && ly >= 0 && lx < frame.grid.width && ly < frame.grid.height)) {
    rangeFlow.message = "点在留白，无法取样；请点在照片内容上重新取点（当前样本与覆盖未变）。";
    rangeFlow.error = "";
    syncRangeUi();
    return;
  }
  let source = visibleToSource(frame.composition, composed, frame.mode);
  if (!Number.isFinite(source.x) || !Number.isFinite(source.y)) {
    rangeFlow.message = "点在留白或画面外，无法取样；请重新取点。";
    syncRangeUi();
    return;
  }
  if (warpActive(current()?.warp)) {
    const projected = await warpProjector.project(
      [source],
      "toSource",
      { activation: frame.frameActivation, revision: frame.frameRevision },
      warpActive(current()?.warp),
    );
    if (seq !== rangeFlow.pickSeq) return;
    if (!projected?.[0]) {
      rangeFlow.message = "形变映射尚未就绪，请稍候再取点。";
      syncRangeUi();
      return;
    }
    source = projected[0];
  }
  if (!(source.x >= 0 && source.y >= 0 && source.x < state.size.width && source.y < state.size.height)) {
    rangeFlow.message = "点在留白或画面外，无法取样；请重新取点（当前样本与覆盖未变）。";
    rangeFlow.error = "";
    syncRangeUi();
    return;
  }
  if (state.paintedEdit !== frame || state.activationId !== frame.frameActivation
    || state.revision !== frame.frameRevision || state.viewGeneration !== frame.view) {
    rangeFlow.message = "画面已更新，请重新取点。";
    syncRangeUi();
    return;
  }
  const x = Math.floor(source.x);
  const y = Math.floor(source.y);
  const activation = state.activationId;
  let sample;
  try {
    sample = await invoke("prod_sample_range_color", { x, y, activation });
  } catch {
    if (seq !== rangeFlow.pickSeq) return;
    rangeFlow.message = "该处透明或没有有效像素，无法取样；请重新取点（当前样本与覆盖未变）。";
    rangeFlow.error = "";
    syncRangeUi();
    return;
  }
  if (seq !== rangeFlow.pickSeq || activation !== state.activationId) return;
  rangeFlow.sample = {
    x: sample.x,
    y: sample.y,
    sampleRgb: sample.sampleRgb,
    displayRgb: sample.displayRgb,
    nearGray: sample.nearGray,
  };
  rangeFlow.samplePoint = { x: sample.x + 0.5, y: sample.y + 0.5 };
  const rectNow = canvas.getBoundingClientRect();
  const device = {
    x: (event.clientX - rectNow.left) * (canvas.width / (rectNow.width || 1)),
    y: (event.clientY - rectNow.top) * (canvas.height / (rectNow.height || 1)),
  };
  state.colorSampleMark = {
    device,
    source: { x: sample.x + 0.5, y: sample.y + 0.5 },
    key: `${frame.frameActivation}|${frame.frameRevision}|${frame.view}|${frame.generation}`,
    displayRgb: sample.displayRgb,
  };
  canvasModes.exitColorRangePick();
  rangeFlow.adoptedHint = "";
  if (sample.nearGray) {
    invalidateRangeCandidate("样本接近灰色：请改点或改用亮度范围；该次不能采用为颜色范围，原覆盖保留。");
    rangeFlow.message = "样本接近灰色：请改点或改用亮度范围；该次不能采用为颜色范围，原覆盖保留。";
    rangeFlow.error = "";
    syncRangeUi();
    drawOverlay();
    return;
  }
  rangeFlow.error = "";
  rangeFlow.message = "已取样；正在生成候选…";
  syncRangeUi();
  drawOverlay();
  await generateRangeCandidate();
}

maskPanelEl.rangeColor?.addEventListener("click", () => { void startColorRangePick(); });
maskPanelEl.rangeLuma?.addEventListener("click", () => { void startLumaRange(); });
maskPanelEl.recompute?.addEventListener("click", () => { void generateRangeCandidate(); });
maskPanelEl.rangeConfirm?.addEventListener("click", () => { void confirmRangeCandidate(); });
maskPanelEl.rangeCancel?.addEventListener("click", () => {
  if (canvasModes.snapshot().rangeColorPick) {
    cancelColorRangePick();
    return;
  }
  if (!rangeFlow.candidate && !rangeFlow.busy) return;
  if (rangeFlow.busy) {
    if (rangeFlow.requestId) cancelRangeCandidateRemote(rangeFlow.requestId);
    rangeFlow.busy = false;
  }
  invalidateRangeCandidate("已取消候选，原覆盖保留。");
  rangeFlow.message = "已取消候选，原覆盖保留。";
  syncRangeUi();
  drawOverlay();
});

// V3-11：蒙版笔刷预设与半径快捷键。预设存本机，不进照片历史。
function syncBrushUI() {
  const radius = maskPanel.state.brush.radius;
  if (maskPanelEl.brushRadius) maskPanelEl.brushRadius.value = String(radius);
  if (maskPanelEl.brushSize) maskPanelEl.brushSize.textContent = String(radius);
  if (maskPanelEl.presets) {
    const current = maskPanelEl.presets.value;
    maskPanelEl.presets.replaceChildren();
    const placeholder = document.createElement("option");
    placeholder.value = "";
    placeholder.textContent = "预设…";
    maskPanelEl.presets.append(placeholder);
    for (const preset of maskPanel.presets()) {
      const option = document.createElement("option");
      option.value = preset.name;
      option.textContent = preset.name;
      maskPanelEl.presets.append(option);
    }
    if (current) maskPanelEl.presets.value = current;
  }
}
maskPanelEl.brushRadius?.addEventListener("input", () => {
  maskPanel.setBrush({ radius: Math.max(1, Number(maskPanelEl.brushRadius.value)) });
  syncBrushUI();
});
maskPanelEl.presets?.addEventListener("change", () => {
  const name = maskPanelEl.presets?.value;
  if (name) { maskPanel.loadPreset(name); syncBrushUI(); }
});
maskPanelEl.presetSave?.addEventListener("click", () => {
  const name = window.prompt("预设名称", `笔刷 ${maskPanel.state.brush.radius}`);
  if (name) { maskPanel.savePreset(name); syncBrushUI(); }
});
maskPanelEl.presetDelete?.addEventListener("click", () => {
  const name = maskPanelEl.presets?.value;
  if (name) { maskPanel.deletePreset(name); syncBrushUI(); }
});
window.addEventListener("keydown", (event) => {
  const tag = event.target?.tagName;
  const typing = tag === "INPUT" || tag === "TEXTAREA" || event.target?.isContentEditable;
  if (typing || state.compare || state.tool !== "gradient") return;
  if (event.key === "[" || event.key === "]") {
    maskPanel.nudgeBrushSize(event.key === "[" ? -1 : 1);
    syncBrushUI();
    event.preventDefault();
  }
});
syncBrushUI();

function renderLayerTree() {
  if (!layerTreeEl.box) return;
  const tree = state.doc?.layer_composition ? treeFromWire(state.doc.layer_composition) : null;
  // 有树显示树面板、隐藏旧栈面板；无树显示旧栈面板，保证旧卡片行为不变。
  layerTreeEl.box.hidden = !tree;
  if (layerTreeEl.enterRow) layerTreeEl.enterRow.hidden = Boolean(tree);
  const layersBox = document.getElementById("layers-box");
  if (layersBox) layersBox.hidden = Boolean(tree);
  if (!tree || !layerTreeEl.list) return;
  layerTreeController.invalidate();
  const selected = layerTreeController.state.selected;
  layerTreeEl.list.replaceChildren();
  for (const row of flatRows(tree)) {
    const el = document.createElement("div");
    el.className = "layer-row";
    el.dataset.nodeId = String(row.node.id);
    el.style.paddingLeft = `${row.depth * 12}px`;
    el.setAttribute("role", "listitem");
    if (row.node.id === selected) el.dataset.selected = "1";
    const label = document.createElement("button");
    label.type = "button";
    label.textContent = row.node.name || `#${row.node.id}`;
    label.addEventListener("click", () => {
      layerTreeController.select(row.node.id);
      renderLayerTree();
    });
    el.append(label);
    const kind = document.createElement("span");
    kind.textContent = nodeKind(row.node);
    kind.className = "tool-hint";
    el.append(kind);
    layerTreeEl.list.append(el);
  }
  const sel = layerTreeController.selectedNode();
  layerTreeEl.props.hidden = !sel || sel.id === 1;
  if (sel && layerTreeEl.name) layerTreeEl.name.value = sel.name ?? "";
  if (sel && layerTreeEl.opacity) layerTreeEl.opacity.value = String(sel.opacity ?? 100);
  if (sel && layerTreeEl.visible) layerTreeEl.visible.checked = sel.visible !== false;
  if (sel && layerTreeEl.locked) layerTreeEl.locked.checked = Boolean(sel.locked);
  const canTransform = sel && nodeKind(sel) !== "solid" && sel.id !== 1;
  if (layerTreeEl.transform) layerTreeEl.transform.hidden = !canTransform;
  const canMask = sel && (nodeKind(sel) === "photo" || nodeKind(sel) === "group" || nodeKind(sel) === "solid");
  if (layerTreeEl.maskBox) layerTreeEl.maskBox.hidden = !canMask;
  const bgBox = document.getElementById("layer-tree-bg");
  if (bgBox) bgBox.hidden = !tree;
  if (layerTreeEl.bgCommit) layerTreeEl.bgCommit.disabled = !layerTreeController.state.draft;
  if (layerTreeEl.bgCancel) layerTreeEl.bgCancel.disabled = !layerTreeController.state.draft;
  if (canMask && layerTreeEl.maskInset) layerTreeEl.maskInset.value = String(sel.mask?.inset ?? 0);
  if (canMask && layerTreeEl.maskFeather) layerTreeEl.maskFeather.value = String(sel.mask?.feather ?? 0);
  if (canMask && layerTreeEl.maskSmooth) layerTreeEl.maskSmooth.value = String(sel.mask?.smooth ?? 0);
  if (canMask && layerTreeEl.defringe) layerTreeEl.defringe.checked = Boolean(sel.mask?.defringe);
  const sh = sel?.shadow;
  if (layerTreeEl.shadow) layerTreeEl.shadow.checked = Boolean(sh?.enabled);
  if (layerTreeEl.shadowX) layerTreeEl.shadowX.value = String(sh?.offset_x_permille ?? 0);
  if (layerTreeEl.shadowY) layerTreeEl.shadowY.value = String(sh?.offset_y_permille ?? 0);
  if (layerTreeEl.shadowBlur) layerTreeEl.shadowBlur.value = String(sh?.blur_permille ?? 0);
  if (canTransform && sel.transform) {
    const t = sel.transform;
    if (layerTreeEl.cx) layerTreeEl.cx.value = String(t.center_x_permille ?? 500);
    if (layerTreeEl.cy) layerTreeEl.cy.value = String(t.center_y_permille ?? 500);
    if (layerTreeEl.scale) layerTreeEl.scale.value = String(t.scale_percent ?? 100);
    if (layerTreeEl.angle) layerTreeEl.angle.value = String((t.angle_millideg ?? 0) / 1000);
    if (layerTreeEl.flipH) layerTreeEl.flipH.checked = Boolean(t.flip_h);
    if (layerTreeEl.flipV) layerTreeEl.flipV.checked = Boolean(t.flip_v);
  }
}

function renderLayers() {
  renderLayerTree();
  if (!layersEl.list) return;
  const stack = state.doc?.composition ? stackFromWire(state.doc.composition) : null;
  const layers = stack?.layers ?? [];
  layersEl.enabled.checked = Boolean(stack?.enabled);
  // 无栈时「添加图片层」仍可用：D1 第一次实际编辑用原照片层初始化。
  layersEl.addImage.disabled = false;
  layersEl.list.replaceChildren();
  for (const layer of layers) {
    const row = document.createElement("div");
    row.className = "layer-row";
    row.dataset.layerId = String(layer.id);
    const kind = contentKind(layer);
    const label = document.createElement("span");
    label.textContent = `#${layer.id} ${kind}${layer.background ? " · 背景" : ""}`;
    const vis = document.createElement("input");
    vis.type = "checkbox";
    vis.checked = Boolean(layer.visible);
    vis.title = "显隐";
    vis.addEventListener("change", () => layerController.setVisible(layer.id, vis.checked));
    const opacity = document.createElement("input");
    opacity.type = "range";
    opacity.min = "0";
    opacity.max = "100";
    opacity.value = String(layer.opacity ?? 100);
    opacity.title = "透明度";
    opacity.addEventListener("change", () => layerController.setOpacity(layer.id, Number(opacity.value)));
    const bg = document.createElement("button");
    bg.type = "button";
    bg.textContent = "设为背景";
    bg.disabled = Boolean(layer.background);
    bg.addEventListener("click", () => layerController.setBackground(layer.id));
    row.append(label, vis, opacity, bg);
    if (kind !== "solid") {
      // 层水平位置（千分比）：真实编辑能力，也是 R03「变换照片层后返回修边」的 GUI 入口。
      const posX = document.createElement("input");
      posX.type = "number";
      posX.min = "0";
      posX.max = "1000";
      posX.step = "50";
      posX.value = String(layer.transform?.center_x_permille ?? 500);
      posX.title = "水平位置";
      posX.setAttribute("aria-label", `层${layer.id}水平位置`);
      posX.addEventListener("change", () =>
        layerController.setTransform(layer.id, { center_x_permille: Number(posX.value) }));
      row.append(posX);
    }
    if (kind === "image") {
      const relink = document.createElement("button");
      relink.type = "button";
      relink.textContent = "重新定位…";
      relink.addEventListener("click", () => {
        void layersPickFile({ kind: "relink", layerId: layer.id });
      });
      const replace = document.createElement("button");
      replace.type = "button";
      replace.textContent = "替换素材…";
      replace.addEventListener("click", () => {
        void layersPickFile({ kind: "replace", layerId: layer.id });
      });
      row.append(relink, replace);
    }
    layersEl.list.append(row);
  }
}

const skinController = createSkinController({
  document,
  invoke,
  readContext: readEditorContext,
  status: (text) => status(text),
  clearError: () => clearError(),
  fail: (message) => fail(message),
  applyRevision: (out, activation) => {
    if (state.activationId !== activation || out.revision < state.revision) return false;
    // 精修确认与槽编辑都回传同一修订的权威文档。仅回填修订号会让
    // 下一次 setVisible/syncFromDocument 用旧文档把已确认的槽清空。
    state.revision = out.revision;
    state.editGeneration = out.renderGeneration;
    state.doc = out.document;
    state.draft = null;
    void refreshVariantIdentity();
    syncControlsFrom(state.doc);
    return true;
  },
  requestPreview: () => requestPreview(),
  refreshStatus: () => refreshStatus(),
  drawOverlay: () => scheduleOverlay(),
});

const portraitController = createPortraitController({
  document,
  invoke,
  readContext: readEditorContext,
  status: (text) => status(text),
  clearError: () => clearError(),
  fail: (message) => fail(message),
  applyRevision: (out, activation) => {
    if (state.activationId !== activation || out.revision < state.revision) return false;
    state.revision = out.revision;
    state.editGeneration = out.renderGeneration;
    state.doc = out.document;
    state.draft = null;
    void refreshVariantIdentity();
    syncControlsFrom(state.doc);
    return true;
  },
  requestPreview: () => requestPreview(),
  refreshStatus: () => refreshStatus(),
  drawOverlay: () => scheduleOverlay(),
  // V3-15 补齐：瑕疵候选勾选后走既有取样段提交路径（不另开命令）。
  applyPatches: (patches, options) => applyPatches(patches, options),
  readSampledItems: () => segmentItems(current()),
  // V3-15 补齐 · 人像单项/整人对照与 100% 检查（只改观察配方，不写档库）。
  readPortraitCompare: () => state.portraitCompare ?? "",
  setPortraitCompare: (group) => {
    state.portraitCompare = group;
    void requestPreview();
  },
  setFull100: () => { void setView("full100"); },
});

// V3-16 · 五官/头发/妆容控制器：复用 V3-15 整段手势与 revision 结算。
const portraitFeaturesController = createPortraitFeaturesController({
  document,
  invoke,
  readContext: readEditorContext,
  status: (text) => status(text),
  fail: (message) => fail(message),
  applyRevision: (out, activation) => {
    if (state.activationId !== activation || out.revision < state.revision) return false;
    state.revision = out.revision;
    state.editGeneration = out.renderGeneration;
    state.doc = out.document;
    state.draft = null;
    void refreshVariantIdentity();
    syncControlsFrom(state.doc);
    return true;
  },
  requestPreview: () => requestPreview(),
  readCompare: () => state.featureCompare ?? "",
  setCompare: (group) => {
    state.featureCompare = group;
    void requestPreview();
  },
  readSelectedId: () => portraitController.selectedId(),
  openRepairTool: () => { selectToolCategory("repair").catch((error) => fail(error?.message || String(error))); },
});

const makeupController = createMakeupController({
  document,
  invoke,
  readContext: readEditorContext,
  status: (text) => status(text),
  clearError: () => clearError(),
  fail: (message) => fail(message),
  applyRevision: (out, activation) => {
    if (state.activationId !== activation || out.revision < state.revision) return false;
    state.revision = out.revision;
    state.editGeneration = out.renderGeneration;
    state.doc = out.document;
    state.draft = null;
    void refreshVariantIdentity();
    syncControlsFrom(state.doc);
    return true;
  },
  requestPreview: () => requestPreview(),
  refreshStatus: () => refreshStatus(),
  drawOverlay: () => scheduleOverlay(),
});

const warpController = createWarpController({
  document,
  invoke,
  readContext: readEditorContext,
  status: (text) => status(text),
  clearError: () => clearError(),
  fail: (message) => fail(message),
  applyRevision: (out, activation) => {
    if (state.activationId !== activation || out.revision < state.revision) return false;
    state.revision = out.revision;
    state.editGeneration = out.renderGeneration;
    state.doc = out.document;
    state.draft = null;
    void refreshVariantIdentity();
    syncControlsFrom(state.doc);
    return true;
  },
  requestPreview: () => requestPreview(),
  refreshStatus: () => refreshStatus(),
});

// V3-17：自由液化与脸形身形控制器，与旧 warp 控制器各自独立。
const refineController = createRefineController({
  document,
  invoke,
  status: (text) => status(text),
  fail: (message) => fail(message),
  applyRevision: (out, activation) => {
    if (state.activationId !== activation || out.revision < state.revision) return false;
    state.revision = out.revision;
    state.editGeneration = out.renderGeneration;
    state.doc = out.document;
    state.draft = null;
    saveStatus.invalidate("confirmation");
    void refreshVariantIdentity();
    void refreshStatus();
    syncControlsFrom(state.doc);
    return true;
  },
  requestPreview: () => requestPreview(),
  applyDraft: (segment) => applyPatches([refinePatch(segment)]),
  finishDraft: () => finishGesture(),
  cancelDraft: () => cancelGesture(),
  onCompare: (group) => { state.refineCompare = group; },
  requestOverlay: () => scheduleOverlay(),
  requestMarking: (candidate, entryId) => {
    state.refineMarking = { candidate, entryId, points: [], activation: state.activationId, revision: state.revision };
    status("在照片上依次点选部位的固定端和移动端，按 Esc 取消");
  },
  readActivation: () => state.activationId,
  readRevision: () => state.revision,
  readSegment: () => state.doc?.refine ?? null,
  selectedCandidate: () => state.refinePerson?.activation === state.activationId ? state.refinePerson : null,
});

// V4-17/1：正式「人像」页控制器（严格 TS）：八类入口、人物/范围/参数行与只读对照。
portraitWorkspace = createPortraitWorkspace({
  document,
  invoke,
  readContext: readEditorContext,
  status: (text) => status(text),
  clearError: () => clearError(),
  fail: (message) => fail(message),
  applyRevision: (out, activation) => {
    if (state.activationId !== activation || out.revision < state.revision) return false;
    state.revision = out.revision;
    state.editGeneration = out.renderGeneration;
    state.doc = out.document;
    // 若已有下一笔手势在途，保留它的草稿；仅无活跃手势时清空。
    if (!gestureController.activeGesture) state.draft = null;
    void refreshVariantIdentity();
    syncControlsFrom(state.doc);
    return true;
  },
  requestPreview: () => requestPreview(),
  refreshStatus: () => refreshStatus(),
  drawOverlay: () => scheduleOverlay(),
  applyPatches: (patches, options) => applyPatches(patches, options),
  // V4-17/14：人像滑杆/部位参数/形变笔迹复用同一手势意图与结算查询。
  ensureGesture: () => ensureGesture(),
  finishGesture: () => finishGesture(),
  cancelGesture: () => cancelGesture(),
  awaitSettleDecision: () => gestureController.awaitSettleDecision(),
  readSampledItems: () => segmentItems(current()),
  setObserve: (observe) => {
    state.portraitCompare = "";
    state.featureCompare = "";
    state.refineCompare = "";
    state.repairCompare = "";
    if (observe.startsWith("portrait:")) state.portraitCompare = observe.slice("portrait:".length);
    else if (observe.startsWith("features:")) state.featureCompare = observe.slice("features:".length);
    else if (observe.startsWith("refine:")) state.refineCompare = observe.slice("refine:".length);
    else if (observe.startsWith("repair:")) state.repairCompare = observe.slice("repair:".length);
    void requestPreview();
  },
  readObserve: () => {
    if (state.compare) return "before";
    if (state.portraitCompare) return `portrait:${state.portraitCompare}`;
    if (state.featureCompare) return `features:${state.featureCompare}`;
    if (state.repairCompare) return `repair:${state.repairCompare}`;
    if (state.refineCompare) return `refine:${state.refineCompare}`;
    return "";
  },
  setWholeCompare: async () => {
    const button = document.getElementById("compare");
    button?.click?.();
  },
  setFull100: () => { void setView("full100"); },
  // V4-17/2：从当前呈现帧裁出人物框缩略图；映射不可用时退回文字标签。
  drawPersonThumb: (thumb, box) => {
    if (!state.mapping || !state.composition || !canvas || !thumb?.getContext) return false;
    const a = composedToDevice(state.mapping, overlayPoint({ x: box.x0, y: box.y0 }));
    const b = composedToDevice(state.mapping, overlayPoint({ x: box.x1, y: box.y1 }));
    const dx = Math.min(a.x, b.x);
    const dy = Math.min(a.y, b.y);
    const dw = Math.abs(b.x - a.x);
    const dh = Math.abs(b.y - a.y);
    if (!(dw > 1 && dh > 1)) return false;
    const ctx = thumb.getContext("2d");
    if (!ctx) return false;
    try {
      ctx.drawImage(canvas, dx, dy, dw, dh, 0, 0, thumb.width, thumb.height);
      return true;
    } catch {
      return false;
    }
  },
  noteCoverage: (personObjectId, contentId) => {
    if (!personObjectId || !contentId) return;
    state.personCoverage = { ...(state.personCoverage ?? {}), [personObjectId]: contentId };
  },
  // V4-17/3：缺自动结果时切到手工范围/标定入口（沿用已有局部子工具，不新增控制器）。
  manualFallback: (category) => {
    const localTool = {
      texture: "portrait",
      tone: "portrait",
      blemish: "portrait",
      facial: "portrait",
      hair: "portrait",
      makeup: "makeup",
      faceShape: "bodyShape",
      bodyShape: "bodyShape",
    }[category] ?? "portrait";
    selectToolCategory("gradient", localTool).catch((error) => fail(error?.message || String(error)));
  },
  // V4-17/5：有效覆盖视图与重算/补擦刷新（按当前呈现帧对齐）。
  setCoverageOverlay: (target) => {
    state.portraitOverlayTarget = target;
    state.portraitOverlay = null;
    if (target) void refreshPortraitOverlay();
    else drawOverlay();
  },
  refreshCoverageOverlay: () => {
    if (state.portraitOverlayTarget) void refreshPortraitOverlay();
  },
});

// ---- FIX02 只观测探针：与成像共用一个单调时钟，fire-and-forget，不串行阻塞调度 ----
// detail 只写身份、序号与计数，不写像素、路径；像素是否变化由下面的固定区摘要表达。
let fix02LastInputT = 0;
let fix02OverlayPending = 0;

function fix02(event, fields = {}) {
  if (!state.traceFrontend) return;
  const detail = {
    source: state.sourceId,
    tool: state.tool,
    localTool: state.localTool,
    view: state.view,
    ...fields,
  };
  invoke("prod_fix02_trace", {
    req: {
      event,
      intent: fields.intent ?? state.intent ?? 0,
      seq: fields.seq ?? state.seq ?? 0,
      generation: fields.generation ?? state.editGeneration ?? 0,
      t: Math.round(performance.now() * 1000),
      detail: JSON.stringify(detail),
    },
  }).catch(() => {});
}

// V4-5.5/1.2：JS 单调钟（performance.now）→ 墙钟纳秒锚点（诊断）。外部输入驱动与
// 屏幕采集探针用同一墙钟；invoke 前后各记一次 JS 时间，偏移误差 ≤ 半个往返。
async function anchorClock() {
  const jsT0 = Math.round(performance.now() * 1000);
  try {
    const res = await invoke("prod_clock_anchor", {});
    const jsT1 = Math.round(performance.now() * 1000);
    fix02("clock", { wallNs: String(res?.wallNs ?? ""), jsT0, jsT1, rttUs: jsT1 - jsT0 });
  } catch {
    // 诊断锚点失败不影响业务。
  }
}

const drawAlignedOverlay = (ctx, overlay, mode) => {
  if (!state.mapping || !overlay?.width || !overlay?.viewKey) return false;
  const spec = currentFrameViewSpec();
  if (!spec || overlay.viewKey !== spec.viewKey) return false;
  const scratch = document.createElement("canvas");
  scratch.width = overlay.width;
  scratch.height = overlay.height;
  const sctx = scratch.getContext("2d");
  const image = sctx.createImageData(overlay.width, overlay.height);
  image.data.set(overlay.rgba);
  sctx.putImageData(image, 0, 0);
  const a = composedToDevice(state.mapping, { x: overlay.originX, y: overlay.originY });
  const b = composedToDevice(state.mapping, {
    x: overlay.originX + overlay.regionWidth,
    y: overlay.originY + overlay.regionHeight,
  });
  ctx.save();
  ctx.globalAlpha = mode === "color" ? 0.55 : 0.85;
  ctx.drawImage(scratch, 0, 0, overlay.width, overlay.height, a.x, a.y, b.x - a.x, b.y - a.y);
  ctx.restore();
  return true;
};
const overlayRenderer = createOverlayRenderer({
  canvas: overlay,
  ctx: octx,
  drawMaskOverlay: (ctx, overlay, mode) => {
    if (overlay?.viewKey) return drawAlignedOverlay(ctx, overlay, mode);
    // 权重网格是源图的等比缩略网格；先把网格像素坐标放大回源像素 S，
    // 再用与手柄一致的 S→可见→设备映射贴到画布。
    if (!state.mapping || !state.size?.width || !state.size?.height) return false;
    const mapPoint = (p) => {
      const source = {
        x: p.x / overlay.width * state.size.width,
        y: p.y / overlay.height * state.size.height,
      };
      const visible = overlayPoint(source);
      return composedToDevice(state.mapping, visible);
    };
    return drawMaskOverlay(ctx, overlay, mapPoint, mode);
  },
  drawRangeCandidateOverlay: (ctx, overlay) => {
    if (overlay?.viewKey) return drawAlignedOverlay(ctx, overlay, "color");
    if (!state.mapping || !overlay.width) return false;
    // 候选网格覆盖源矩形 rect：网格 (0,0)→(x0,y0)，(w,h)→(x1,y1)。
    const mapPoint = (p) => {
      const source = {
        x: overlay.rect[0] + p.x / overlay.width * (overlay.rect[2] - overlay.rect[0]),
        y: overlay.rect[1] + p.y / overlay.height * (overlay.rect[3] - overlay.rect[1]),
      };
      return composedToDevice(state.mapping, overlayPoint(source));
    };
    return drawMaskOverlay(ctx, overlay, mapPoint, "color");
  },
  geometrySourceToVisible,
  selectedRegion,
  repairSpots,
  radialHandles,
  warpMarkPoint,
  fix02,
  // V4-14/3：风格工具下绘制定位光效手柄（构图后归一坐标，翻转裁剪后与数值一致）。
  drawDiagnosticOverlay: (ctx, fn) => {
    if (fn) fn(ctx);
    if (stylePanelActive() && state.mapping && state.composition && !state.compare) {
      drawCreativeEffectHandles(
        ctx,
        creativeStyleController.shapeTargets(),
        state.composition,
        state.mapping,
        state.creativeHandlePreview,
      );
    }
  },
});

function fail(message) {
  errorEl.textContent = String(message);
}

function clearError() {
  errorEl.textContent = "";
}

function status(text) {
  statusEl.textContent = text;
}

// V3-23 · 排版面板。命令只收发版式意图与稳定 ID，迟到回执由状态机丢弃。
const layoutPanel = createLayoutPanel({
  invoke, status, fail,
  // 从当前工作区生成带内容身份的「放入排版」候选；无工作区时返回空。
  readCuration: async () => {
    try {
      const entries = await invoke("prod_layout_curation_candidates");
      return Array.isArray(entries) ? { entries } : { entries: [] };
    } catch {
      return { entries: [] };
    }
  },
});
const layoutPanelEl = document.getElementById("layout-panel");
const layoutStatusEl = document.getElementById("layout-status");
const layoutCurrentEl = document.getElementById("layout-current");
let layoutSetHandoff = null;
function syncLayoutBringSet() {
  const btn = document.getElementById("layout-bring-set");
  if (!btn) return;
  btn.hidden = !layoutSetHandoff;
  btn.disabled = !layoutSetHandoff;
}
let layoutSelectedFrame = null;
let layoutSelectionAsset = null;
let layoutCanvasDisposer = null;
function layoutStatus(text) {
  layoutStatusEl.textContent = text;
  status(text);
}
function layoutRenderCurrent() {
  const s = layoutPanel.state;
  if (layoutSelectionAsset !== s.assetId
      || !s.document?.root?.children?.some((node) => node.node_id === layoutSelectedFrame && node.kind?.Frame)) {
    layoutSelectedFrame = null;
  }
  layoutSelectionAsset = s.assetId;
  layoutRenderTickets();
  layoutCurrentEl.textContent = s.assetId
    ? `${s.displayName || "未命名"} · 修订 ${s.revision}${s.dirty ? " · 有未提交改动" : ""}`
    : "尚未新建或打开作品";
  // V3-24 · 画布：渲染画框并接拖动/缩放手势；一次手势一步历史。
  const canvasEl = document.getElementById("layout-canvas");
  if (canvasEl) {
    layoutCanvasDisposer?.();
    layoutCanvasDisposer = renderCanvas(canvasEl, s.document, {
      selectedId: layoutSelectedFrame,
      onSelect: (nodeId) => {
        layoutSelectedFrame = nodeId;
        const note = document.getElementById("layout-frame-note");
        if (note) note.textContent = `已选画框 ${nodeId}`;
      },
      onCommit: (nodeId, transform) => {
        void layoutPanel.editFrame(nodeId, { transform }).then((ok) => {
          layoutStatus(ok ? `画框 ${nodeId} 已更新` : "变换提交失败");
          if (ok) layoutRenderCurrent();
        });
      },
    });
  }
  // 待放栏逐行显示身份修订；点击按内容身份从工作区解析确切绑定后放入画框。
  const list = document.getElementById("layout-pending-list");
  if (!list) return;
  list.replaceChildren();
  const pending = s.document?.pending ?? [];
  if (!pending.length) {
    const empty = document.createElement("div");
    empty.textContent = "（空）从选片带入照片后显示";
    list.appendChild(empty);
    return;
  }
  pending.forEach((p, idx) => {
    const row = document.createElement("button");
    row.type = "button";
    row.setAttribute("role", "listitem");
    row.textContent = `${idx + 1}. ${p.display_name || p.content_id?.slice(0, 8) || "未命名"} · r${p.revision ?? 0}`;
    row.title = "按内容身份解析确切确认文档后放入画框";
    row.addEventListener("click", () => {
      void layoutPanel.placePendingByContent(idx, null).then((ok) => {
        layoutStatus(ok ? `已放入第 ${idx + 1} 条` : "放入失败：来源未验或无确认文档");
        if (ok) layoutRenderCurrent();
      });
    });
    list.appendChild(row);
  });
}
// 展示切片预检计划：逐行显示序号、网格位置、像素尺寸与文件名。
function showSlicePlan(plan) {
  let panel = document.getElementById("layout-slice-plan-list");
  if (!panel) {
    panel = document.createElement("div");
    panel.id = "layout-slice-plan-list";
    panel.setAttribute("role", "list");
    document.getElementById("layout-slice-tools")?.after(panel);
  }
  if (!panel) return;
  panel.replaceChildren();
  const title = document.createElement("div");
  title.textContent = `整幅 ${plan.targetWidth}×${plan.targetHeight} · 固定 JPEG 质量 ${plan.jpegQuality}`;
  panel.appendChild(title);
  const order = (plan.lines || []).map((l) => l.index);
  const move = (pos, delta) => {
    const to = pos + delta;
    if (to < 0 || to >= order.length) return;
    [order[pos], order[to]] = [order[to], order[pos]];
    void layoutPanel.setSliceOrder(order.slice()).then((ok) => {
      if (ok) {
        layoutStatus("出片顺序已更新");
        const edge = Math.max(1, Number(document.getElementById("layout-slice-edge").value) || 1600);
        void layoutPanel.slicePlan(edge, "拼图").then(showSlicePlan);
      }
    });
  };
  (plan.lines || []).forEach((line, pos) => {
    const row = document.createElement("div");
    row.setAttribute("role", "listitem");
    const up = document.createElement("button");
    up.type = "button";
    up.textContent = "↑";
    up.title = "上移出片顺序";
    up.addEventListener("click", () => move(pos, -1));
    const down = document.createElement("button");
    down.type = "button";
    down.textContent = "↓";
    down.title = "下移出片顺序";
    down.addEventListener("click", () => move(pos, 1));
    row.append(up, down, document.createTextNode(
      ` ${line.ordinal}. [${line.row},${line.column}] ${line.width}×${line.height}px · ${line.fileName}`
    ));
    panel.appendChild(row);
  });
}

// 展示未结算排版工作票：逐行状态与取消/续跑入口。
function layoutRenderTickets() {
  const list = document.getElementById("layout-ticket-list");
  if (!list) return;
  void layoutPanel.tickets().then((tickets) => {
    list.replaceChildren();
    if (!tickets.length) {
      const empty = document.createElement("div");
      empty.textContent = "（无未结算任务）";
      list.appendChild(empty);
      return;
    }
    for (const t of tickets) {
      const box = document.createElement("div");
      box.setAttribute("role", "listitem");
      const head = document.createElement("div");
      head.textContent = `${t.batchId} · 修订 ${t.frozenRevision}${t.stopped ? " · 已停止" : ""}`;
      box.appendChild(head);
      for (const row of t.rows || []) {
        const line = document.createElement("div");
        line.textContent = `  ${row.ordinal}. ${row.fileName} · ${row.state}${row.reason ? ` (${row.reason})` : ""}`;
        box.appendChild(line);
      }
      const ops = document.createElement("div");
      const resume = document.createElement("button");
      resume.type = "button";
      resume.textContent = "核对并续跑";
      resume.title = "核对已写出文件（已发布行只补结算），其余按冻结行继续";
      resume.addEventListener("click", () => {
        // V3-27：正式续跑入口——先按冻结摘要核对文件再执行未完成行。
        void layoutPanel.exportContinue(t.batchId).then((latest) => {
          layoutRenderTickets();
          const note = document.getElementById("layout-export-note");
          const row = latest?.rows?.[0];
          if (note && row) {
            note.textContent = row.state === "published"
              ? `整幅成片已写出：${latest.targetDir}/${row.fileName}（${row.bytes ?? 0} 字节）`
              : `续跑未完成：${row.state}${row.reason ? `（${row.reason}）` : ""}`;
          }
        });
      });
      const cancel = document.createElement("button");
      cancel.type = "button";
      cancel.textContent = "取消";
      cancel.title = "取消未发布行，已发布文件不动";
      cancel.addEventListener("click", () => {
        void layoutPanel.advanceTicket(t.batchId, "cancel").then(() => layoutRenderTickets());
      });
      ops.append(resume, cancel);
      box.appendChild(ops);
      list.appendChild(box);
    }
  });
}

function layoutRenderLists() {
  const build = (list, kind) => {
    list.replaceChildren();
    for (const entry of layoutPanel.listCache()[kind]) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.setAttribute("role", "listitem");
      btn.textContent = entry.displayName || entry.assetId;
      btn.addEventListener("click", () => {
        if (kind === "template") {
          // 模板不直接编辑：从模板新建独立作品，再带入照片。
          const name = `套用 ${entry.displayName || "模板"}`;
          void layoutPanel.createFromTemplate(entry.assetId, name).then((doc) => {
            if (doc) {
              layoutStatus(`已从模板新建「${name}」`);
              layoutRenderCurrent();
            }
          });
        } else {
          void layoutPanel.open(entry.assetId).then((doc) => {
            if (doc) layoutRenderCurrent();
          });
        }
      });
      list.appendChild(btn);
    }
  };
  build(document.getElementById("layout-work-list"), "work");
  build(document.getElementById("layout-template-list"), "template");
}

function openLayoutPanel() {
  layoutPanelEl.hidden = false;
  document.body.dataset.layout = "1";
  document.getElementById("ws-layout").setAttribute("aria-pressed", "true");
  layoutRenderCurrent();
  syncLayoutBringSet();
  void layoutPanel.refreshList("work").then(layoutRenderLists);
  void layoutPanel.refreshList("template").then(layoutRenderLists);
}
function closeLayoutPanel() {
  const pending = layoutSetHandoff;
  layoutSetHandoff = null;
  syncLayoutBringSet();
  layoutPanelEl.hidden = true;
  delete document.body.dataset.layout;
  document.getElementById("ws-layout").setAttribute("aria-pressed", "false");
  document.getElementById("ws-edit").focus();
  if (pending?.onCancel) pending.onCancel();
}

function wireLayoutPanel() {
  document.getElementById("layout-close").addEventListener("click", closeLayoutPanel);
  document.getElementById("layout-new").addEventListener("click", () => {
    const width = Math.max(1, Number(document.getElementById("layout-width").value) || 1920);
    const height = Math.max(1, Number(document.getElementById("layout-height").value) || 1080);
    void layoutPanel.createBlank(width, height, `排版 ${new Date().toLocaleDateString()}`).then((doc) => {
      if (doc) {
        layoutRenderCurrent();
        layoutStatus(`已新建 ${width}×${height} 画布`);
        void layoutPanel.refreshList("work").then(layoutRenderLists);
      }
    });
  });
  document.getElementById("layout-open").addEventListener("click", () => {
    const first = layoutPanel.listCache().work[0];
    if (first) void layoutPanel.open(first.assetId).then((doc) => { if (doc) layoutRenderCurrent(); });
    else layoutStatus("还没有排版作品，请先新建空白");
  });
  document.getElementById("layout-add-frame").addEventListener("click", () => {
    void layoutPanel.addFrame().then((ok) => {
      if (ok) {
        const nodes = layoutPanel.state.document?.root?.children ?? [];
        layoutSelectionAsset = layoutPanel.state.assetId;
        layoutSelectedFrame = nodes.at(-1)?.node_id ?? null;
        layoutRenderCurrent();
      }
      else layoutStatus("先新建或打开一件作品");
    });
  });
  document.getElementById("layout-bring").addEventListener("click", () => {
    void layoutPanel.bringFromCuration().then((ok) => {
      if (ok) layoutRenderCurrent();
      else layoutStatus("带入失败：确认已打开选片范围且照片已验源");
    });
  });
  document.getElementById("layout-bring-set")?.addEventListener("click", () => {
    const pending = layoutSetHandoff;
    if (!pending) return;
    const target = {
      assetId: layoutPanel.state.assetId,
      revision: layoutPanel.state.revision,
      name: layoutPanel.state.displayName,
    };
    if (!target.assetId || !target.revision) {
      layoutStatus("先在排版中新建或打开一件作品，再带入组图");
      return;
    }
    layoutSetHandoff = null;
    syncLayoutBringSet();
    // 核对清单在组图对话框内完成：先收起排版工作区，避免双层模态遮挡与焦点竞争。
    closeLayoutPanel();
    pending.onReady?.(target);
  });
  document.getElementById("layout-add-text").addEventListener("click", () => {
    const text = document.getElementById("layout-text-input").value || "文字";
    const fontFamily = document.getElementById("layout-text-font").value || "system";
    const fontSize = Math.max(1, Number(document.getElementById("layout-text-size").value) || 24);
    const note = document.getElementById("layout-font-note");
    void layoutPanel.addTextLayer({
      text,
      fontFamily,
      fontSize,
      x: 40,
      y: 40,
      width: 640,
      height: 80,
    }).then((result) => {
      if (!result) {
        note.textContent = "字形装配器未就绪：请先运行 npm run glyphs";
        return;
      }
      if (result.ok === false) {
        note.textContent = `缺字 ${result.layout.missingGlyphs} 个，请更换字体或检查回退`;
        return;
      }
      note.textContent = result.layout.fontsUsed?.length
        ? `使用字体：${result.layout.fontsUsed.join("、")}`
        : "文字已加入";
      layoutRenderCurrent();
    });
  });
  document.getElementById("layout-save-template").addEventListener("click", () => {
    const name = window.prompt("模板名称", "我的摄影边框");
    if (!name) return;
    // 先预览清理结果：展示被清除的私人引用与保留的布局/切片，用户确认后再写盘。
    void layoutPanel.previewTemplate().then((preview) => {
      if (!preview) { layoutStatus("模板清理预览失败"); return; }
      const clearedFrames = preview.emptiedFrames?.length ?? 0;
      const clearedPending = preview.clearedPending ?? 0;
      const keptSlices = preview.document?.slices ? "保留切片几何与出片顺序" : "无切片设置";
      const summary = `将清除 ${clearedFrames} 个照片绑定、${clearedPending} 条待放项；${keptSlices}。确认另存？`;
      if (!window.confirm(summary)) return;
      void layoutPanel.saveTemplate(name).then(() => layoutRenderCurrent());
    });
  });
  document.getElementById("layout-build-grid").addEventListener("click", () => {
    const note = document.getElementById("layout-grid-note");
    const rows = Math.max(1, Number(document.getElementById("layout-grid-rows").value) || 3);
    const columns = Math.max(1, Number(document.getElementById("layout-grid-cols").value) || 3);
    const margin = Math.max(0, Number(document.getElementById("layout-grid-margin").value) || 0);
    const gutter = Math.max(0, Number(document.getElementById("layout-grid-gutter").value) || 0);
    void layoutPanel.buildGrid({ rows, columns, margin, gutter }).then((report) => {
      if (!report) {
        note.textContent = "先新建作品并从选片带入待放照片";
        return;
      }
      const empty = Array.isArray(report.emptySlots) ? report.emptySlots.length : 0;
      note.textContent = `已生成网格${empty ? `，${empty} 格留空待补` : ""}`;
      layoutRenderCurrent();
    });
  });
  document.getElementById("layout-rearrange").addEventListener("click", () => {
    const note = document.getElementById("layout-grid-note");
    const doc = layoutPanel.state.document;
    if (!doc) { note.textContent = "先打开作品"; return; }
    const rows = Math.max(1, Number(document.getElementById("layout-grid-rows").value) || 3);
    const columns = Math.max(1, Number(document.getElementById("layout-grid-cols").value) || 3);
    const margin = Math.max(0, Number(document.getElementById("layout-grid-margin").value) || 0);
    const gutter = Math.max(0, Number(document.getElementById("layout-grid-gutter").value) || 0);
    // 收集未锁定的照片框（按层序），按当前网格几何生成槽位。
    const frames = [];
    const walk = (node) => {
      if (!node) return;
      if (node.kind && typeof node.kind === "object" && "Frame" in node.kind && !node.locked) {
        frames.push(node.node_id ?? node.nodeId);
      }
      for (const child of node.children || []) walk(child);
    };
    walk(doc.root);
    if (frames.length === 0) { note.textContent = "没有可重排的画框"; return; }
    const iw = Math.max(0, (doc.canvasWidth ?? doc.canvas_width ?? 1920) - 2 * margin);
    const ih = Math.max(0, (doc.canvasHeight ?? doc.canvas_height ?? 1080) - 2 * margin);
    const aw = Math.max(0, iw - gutter * (columns - 1));
    const ah = Math.max(0, ih - gutter * (rows - 1));
    const cw = Math.floor(aw / columns);
    const ch = Math.floor(ah / rows);
    const slots = frames.map((_, i) => ({
      x: margin + (i % columns) * (cw + gutter),
      y: margin + Math.floor(i / columns) * (ch + gutter),
      width: cw,
      height: ch,
      angle_millideg: 0,
      flip_h: false,
      flip_v: false,
    }));
    void layoutPanel.rearrange(frames, slots).then((ok) => {
      note.textContent = ok ? `已重排 ${frames.length} 个画框` : "重排未成功";
      if (ok) layoutRenderCurrent();
    });
  });
  const moveLayer = (targetOffset) => {
    const note = document.getElementById("layout-grid-note");
    if (!layoutSelectedFrame) { note.textContent = "先在画布上选中一个画框"; return; }
    const doc = layoutPanel.state.document;
    const ids = (doc?.root?.children || []).map((n) => n.node_id ?? n.nodeId);
    const from = ids.indexOf(layoutSelectedFrame);
    const to = from + targetOffset;
    if (from < 0 || to < 0 || to >= ids.length) { note.textContent = "已到边界"; return; }
    const reordered = reorderLayoutFrames(doc, layoutSelectedFrame, ids[to], targetOffset > 0 ? "after" : "before");
    if (!reordered) { note.textContent = "锁定框不能移动"; return; }
    void layoutPanel.moveLayer(layoutSelectedFrame, reordered).then((ok) => {
      note.textContent = ok ? "层序已更新" : "层序提交失败";
      if (ok) layoutRenderCurrent();
    });
  };
  document.getElementById("layout-layer-up").addEventListener("click", () => moveLayer(1));
  document.getElementById("layout-layer-down").addEventListener("click", () => moveLayer(-1));
  document.getElementById("layout-add-foreground").addEventListener("click", () => {
    const note = document.getElementById("layout-grid-note");
    if (!layoutSelectedFrame) { note.textContent = "先在画布选中一个已绑定照片的画框"; return; }
    const doc = layoutPanel.state.document;
    const frame = (doc?.root?.children || []).find((n) => (n.node_id ?? n.nodeId) === layoutSelectedFrame);
    const kindObj = frame?.kind;
    const binding = kindObj && typeof kindObj === "object" && kindObj.Frame ? kindObj.Frame.binding : null;
    if (!binding) { note.textContent = "选中画框还没有绑定照片"; return; }
    void layoutPanel.foregroundCandidates(layoutSelectedFrame).then((candidates) => {
      if (!Array.isArray(candidates) || candidates.length === 0) {
        note.textContent = "来源照片暂无可用命名蒙版：请回「局部」画选区后再添加";
        return;
      }
      const names = candidates.map((c, i) => `${i + 1}. ${c.name || c.id}`).join("\n");
      const pick = window.prompt(`选择要采用的蒙版（输入序号）：\n${names}`, "1");
      const idx = (Number(pick) || 1) - 1;
      const chosen = candidates[idx];
      if (!chosen) { note.textContent = "未选择有效蒙版"; return; }
      // 覆盖对象引用用档库已核验的真实对象身份（objectId/contentId），不自行拼造。
      const mask = {
        object_id: chosen.objectId,
        content_id: chosen.contentId,
        enabled: true,
        inset: 0,
        feather: 0,
      };
      void layoutPanel.adoptForeground(layoutSelectedFrame, binding, mask, null).then((receipt) => {
        note.textContent = receipt ? "已添加跨格主体" : "添加失败：来源或覆盖未核验";
        if (receipt) layoutRenderCurrent();
      });
    });
  });
  document.getElementById("layout-slice-apply").addEventListener("click", () => {
    const note = document.getElementById("layout-slice-note");
    const rows = Math.max(1, Number(document.getElementById("layout-slice-rows").value) || 3);
    const columns = Math.max(1, Number(document.getElementById("layout-slice-cols").value) || 3);
    const gutter = Math.max(0, Number(document.getElementById("layout-slice-gutter").value) || 0);
    void layoutPanel.setSlices(rows, columns, gutter).then((ok) => {
      note.textContent = ok ? `已设置 ${rows}×${columns} 切片` : "设置失败：先打开作品";
      if (ok) layoutRenderCurrent();
    });
  });
  document.getElementById("layout-slice-plan").addEventListener("click", () => {
    const note = document.getElementById("layout-slice-note");
    const edge = Math.max(1, Number(document.getElementById("layout-slice-edge").value) || 1600);
    void layoutPanel.slicePlan(edge, "拼图").then((plan) => {
      if (!plan) { note.textContent = "预检失败：先设置切片"; return; }
      const first = plan.lines?.[0];
      note.textContent = `整幅 ${plan.targetWidth}×${plan.targetHeight}，${plan.lines?.length ?? 0} 片；首片 ${first?.width}×${first?.height} → ${first?.fileName}`;
      showSlicePlan(plan);
    });
  });
  // V3-27：整幅出片：先选输出目录，再冻结当前作品并逐行发布（无覆盖、可核对续跑）。
  async function pickLayoutExportDir() {
    const hint = await invoke("prod_boot_hint").catch(() => ({}));
    if (hint?.layoutExportDir) return hint.layoutExportDir;
    const remembered = await invoke("prod_export_directory_default").catch(() => null);
    let defaultPath;
    if (remembered?.path) {
      defaultPath = remembered.path;
      if (!remembered.available) {
        const note = document.getElementById("layout-export-note") || document.getElementById("layout-slice-note");
        if (note) note.textContent = "上次确认的输出目录当前不可用，请重新选择";
      }
    }
    const chosen = await invoke("plugin:dialog|open", {
      options: { title: "选择整幅成片输出目录", directory: true, multiple: false, defaultPath },
    }).catch(() => null);
    if (!chosen) return null;
    return Array.isArray(chosen) ? chosen[0] : chosen;
  }
  document.getElementById("layout-export-whole")?.addEventListener("click", async () => {
    const note = document.getElementById("layout-export-note") || document.getElementById("layout-slice-note");
    const dir = await pickLayoutExportDir();
    if (!dir) {
      note.textContent = "已取消：未选择输出目录";
      return;
    }
    const edge = Math.max(1, Number(document.getElementById("layout-slice-edge").value) || 1600);
    const format = document.getElementById("layout-export-format")?.value || "png";
    const baseName = layoutPanel.state.displayName || "作品";
    note.textContent = "正在冻结作品、素材与字形并出片…";
    const ticket = await layoutPanel.exportWhole(dir, edge, format, baseName);
    const row = ticket?.rows?.[0];
    if (!ticket || !row) {
      note.textContent = "整幅出片失败：先打开作品并确认素材与字形可用";
    } else if (row.state === "published") {
      note.textContent = `整幅成片已写出：${ticket.targetDir}/${row.fileName}（${row.width}×${row.height}，${row.bytes ?? 0} 字节）`;
    } else {
      note.textContent = `整幅出片未完成：${row.state}${row.reason ? `（${row.reason}）` : ""}；可在“排版出片任务”中核对并续跑`;
    }
    layoutRenderTickets();
  });
  document.getElementById("layout-undo").addEventListener("click", () => {
    void layoutPanel.navigate("undo").then((ok) => {
      layoutStatus(ok ? "已撤销一步" : "没有可撤销的历史");
      if (ok) layoutRenderCurrent();
    });
  });
  document.getElementById("layout-redo").addEventListener("click", () => {
    void layoutPanel.navigate("redo").then((ok) => {
      layoutStatus(ok ? "已重做一步" : "没有可重做的历史");
      if (ok) layoutRenderCurrent();
    });
  });
  // 取景与换片：框内取景（fit/中心）、框外位置分开的部分更新；换片用当前确认修法冻结。
  document.getElementById("layout-apply-framing").addEventListener("click", () => {
    const fit = document.getElementById("layout-fit").value || "Fill";
    const cx = Math.max(0, Math.min(1000, Number(document.getElementById("layout-center-x").value) || 500));
    const cy = Math.max(0, Math.min(1000, Number(document.getElementById("layout-center-y").value) || 500));
    const note = document.getElementById("layout-frame-note");
    void layoutPanel.editFrame(layoutSelectedFrame, {
      framing: { fit, center_x_permille: cx, center_y_permille: cy },
    }).then((ok) => {
      note.textContent = ok ? "取景已应用" : "先新建或打开作品并加入画框";
      if (ok) layoutRenderCurrent();
    });
  });
  document.getElementById("layout-bind-current").addEventListener("click", () => {
    const note = document.getElementById("layout-frame-note");
    const { assetId, revision } = layoutPanel.state;
    const frame = layoutSelectedFrame;
    // 从当前修图确认修法冻结确切来源；无会话时给出可处理提示。
    void invoke("prod_layout_freeze_current").then((binding) => {
      if (!binding) {
        note.textContent = "当前没有已确认的照片可换片";
        return;
      }
      if (assetId !== layoutPanel.state.assetId || revision !== layoutPanel.state.revision) return;
      return layoutPanel.replaceBinding(frame, binding).then((ok) => {
        note.textContent = ok ? "已换片" : "换片未成功";
        if (ok) layoutRenderCurrent();
      });
    }).catch((error) => {
      note.textContent = "换片失败：请先在修图页确认一张照片";
      fail(error);
    });
  });
  document.getElementById("layout-clear-binding").addEventListener("click", () => {
    const note = document.getElementById("layout-frame-note");
    void layoutPanel.replaceBinding(layoutSelectedFrame, null).then((ok) => {
      note.textContent = ok ? "已清空绑定（可撤销）" : "清空未成功";
      if (ok) layoutRenderCurrent();
    });
  });
  document.getElementById("layout-canvas").addEventListener("wheel", (event) => {
    if (!layoutPanel.state.assetId) return;
    void layoutPanel.touchView(serializeView(layoutPanel.state, { zoom: event.deltaY > 0 ? 1 : 2 }));
  }, { passive: true });
}

const current = () => state.draft ?? state.doc;
/** 当前文档的取样修复项（纯函数模块的无参调用不会自动取当前文档）。 */
const currentSampledItems = () => segmentItems(current());

/** typed JSON 的参数值形如 {"f32": 1.5}；这里只取数值，不做第二套默认值规则。 */
function paramNumber(value) {
  if (typeof value === "number") return value;
  return value?.f32 ?? 0;
}

function localRegions(doc) {
  return doc?.local_regions ?? [];
}

/**
 * V3-11：蒙版绘制目标里所有组件的 region 视图（供手势命中/覆盖层复用旧局部区逻辑）。
 * 没有目标蒙版时返回 null，调用方继续走既有 local_regions。
 */
function maskDrawRegions(doc) {
  const target = canvasModes.snapshot().maskDrawTarget;
  if (target == null) return null;
  // 优先用前端权威镜像（服务隐式草稿可能被切工具取消）；文档投影仅作兜底。
  const seg = state.manualMaskSegment ?? (doc ?? current())?.manual_masks;
  const mask = (seg?.masks ?? []).find((m) => m.id === target);
  if (!mask) return null;
  return (mask.components ?? []).map(regionViewFromComponent).filter(Boolean);
}

/** 当前绘制目标下的 region 集合：蒙版模式取组件，否则取旧局部区。 */
function drawRegions(doc) {
  return maskDrawRegions(doc) ?? localRegions(doc);
}

function selectedRegion(doc) {
  // 参数滑杆与停用/删除按钮都不带文档调用：缺省读当前候选
  const target = doc ?? current();
  return drawRegions(target).find((region) => region.id === state.selectedRegionId) ?? null;
}

/**
 * V3-11：把一个画布 region 补丁翻译成提交补丁。
 * 有蒙版绘制目标时读当前段、把几何写进目标蒙版组件，发 manualMasks 整段补丁；
 * 否则原样返回 localRegion 补丁（旧链不变）。
 */
function commitRegionPatch(region) {
  const target = canvasModes.snapshot().maskDrawTarget;
  if (target == null) return regionPatch(region);
  const base = state.manualMaskSegment ?? current()?.manual_masks ?? { version: 1, masks: [] };
  const applied = applyRegionToSegment(base, target, region, region.id);
  if (!applied) return null;
  // 每次提交同步镜像：后续 pointermove 基于最新组件追加/更新，松手整段一致。
  state.manualMaskSegment = applied.segment;
  void refreshMaskOverlay();
  return maskPatch(applied.segment);
}

/** 为当前绘制目标分配组件/选区 ID：蒙版目标用段内组件 ID，否则用旧局部区 ID。 */
function drawRegionId(doc) {
  const target = canvasModes.snapshot().maskDrawTarget;
  if (target != null) {
    const seg = state.manualMaskSegment ?? doc?.manual_masks;
    const mask = (seg?.masks ?? []).find((m) => m.id === target);
    const id = (mask?.components ?? []).reduce((max, c) => Math.max(max, c.id), 0) + 1;
    return id;
  }
  return newLocalRegionId();
}

/** 滑杆填充与「已修改」标记只是显示派生：按控件当前值算，不参与参数反算。 */
function syncSliderVisuals() {
  for (const input of document.querySelectorAll("#panel input[type='range']")) {
    const min = Number(input.min);
    const max = Number(input.max);
    const value = Number(input.value);
    const span = max - min;
    const position = span > 0 ? ((value - min) / span) * 100 : 0;
    // 双向参数从中点（0）起填，单向参数从起点起填
    const zero = min < 0 && max > 0 ? ((0 - min) / span) * 100 : 0;
    input.style.setProperty("--fill-from", `${Math.min(zero, position)}%`);
    input.style.setProperty("--fill-to", `${Math.max(zero, position)}%`);
    const row = input.closest(".param-row, .mix-row, #local-row");
    if (row) {
      const baseline = Number(input.dataset.defaultValue ?? 0);
      const step = Number(input.step);
      // WebKit 有时将正中格序列化成微小的非零数，半个步长内仍是同一格。
      const changed = Math.abs(value - baseline) >= (step > 0 ? step / 2 : 1e-9);
      row.dataset.modified = changed ? "1" : "0";
    }
  }
}

/** 「前／后」是开关态：文案与按下态一起回显。 */
function syncCompareButton() {
  const button = document.getElementById("compare");
  button.textContent = state.compare ? "看编辑后" : "看原图";
  button.dataset.active = state.compare ? "1" : "0";
  button.setAttribute("aria-pressed", String(state.compare));
}

function syncControlsFrom(doc) {
  const global = doc?.global ?? {};
  if (state.panel) {
    const values = {};
    for (const group of state.panelModel.groups) {
      for (const item of group.items) {
        values[item.key] = global[item.key] == null ? item.default : paramNumber(global[item.key]);
      }
    }
    state.panel.setValues(values);
  }
  state.curveEditor?.setDocument(doc);
  state.colorMixPanel?.setDocument(doc);
  state.lightColorControls?.setDocument(doc);
  state.hdrControls?.setDocument(doc);
  // V3-19：HDR 折叠组与查看切换条只在 HDR 版本出现；非 HDR 源不暴露 HDR 入口。
  const isHdrDoc = Boolean(doc?.hdr);
  if (hdrFold) hdrFold.hidden = !isHdrDoc;
  if (hdrViewBar) hdrViewBar.hidden = !isHdrDoc;
  syncProjectFolds();
  if (isHdrDoc) {
    void syncHdrViewPresentation();
  } else {
    void hideNativeHdr();
  }
  syncSliderVisuals();
  applyEditLock(doc);
  syncCropBar(doc);
  syncLocalPanel(doc);
  syncRepairPanel(doc);
  filmController?.syncFromContext();
  creativeStyleController?.syncFromContext();
  rawDevelopController?.syncFromContext();
  // FIX08：图层面板可见时随确认文档刷新（按 state.doc，不受草稿影响）。
  if (styleController?.mode === "layers" && typeof renderLayers === "function") renderLayers();
}

/** 文档里的构图角是 snake_case（存档形态），线上补丁是 camelCase：只在边界换算一次。 */
function framingOf(doc) {
  const framing = doc?.framing ?? {};
  return {
    quarterTurns: framing.quarterTurns ?? framing.quarter_turns ?? 0,
    angleTenths: framing.angleTenths ?? framing.angle_tenths ?? 0,
  };
}

/** 工具切换：同一右栏容器在「调整 / 裁剪 / 局部」间切换（D2），画布覆盖与取景随 state.tool 走。
    切换是新的编辑上下文：先作废在途手势与迟到回执，再让服务推进上下文（C07 D4）。 */
async function setTool(tool) {
  if (state.tool === tool) return;
  const opId = state.switchDiagnostics.beginOperation({
    kind: "tool-switch", photoId: state.sourceId, activation: state.activationId,
    sessionId: state.sessionToken, timeoutMs: 5000,
  });
  state.switchOpId = opId;
  const previous = state.tool;
  const active = document.activeElement;
  if (styleController.isOpen) await styleController.closeStyleBrowser();
  // V4-14/1 / V4-16/2：离开局部或修复面板进入风格等工具时，退出所有画布模式与捕获。
  canvasModes.setTool(tool);
  if (previous === "gradient" || previous === "repair") {
    state.selectedRegionId = null;
    if (previous !== tool) {
      syncMaskDrawButton();
      renderMaskPanel();
      drawOverlay();
    }
  }
  if (state.canvasPointerId != null) {
    try { canvas.releasePointerCapture?.(state.canvasPointerId); } catch { /* 已释放/无捕获 */ }
    state.canvasPointerId = null;
  }
  state.creativeHandleDrag = null;
  state.creativeHandlePreview = null;
  if (state.blurCompare) {
    const held = state.blurCompare;
    state.blurCompare = null;
    setBlurHoldNote(held, "");
  }
  state.blurCandidateActive = false;
  state.blurCanvasOp = null;
  state.blurPaint = null;
  state.blurCenterDrag = null;
  state.blurPreviewCenter = null;
  state.blurDepthOverlay = null;
  photoBlurController?.clearCanvasOp?.();
  // V3-07：离开裁剪工具时，未完成的构图草稿按"放弃"处理（R1：切工具须先有草稿决策；
  // 这里先落定再让 invalidateContext 冻结上下文，避免旧守门把活跃手势直接清掉）。
  if (previous === "crop" && state.cropDraft) await abandonCropDraft();
  await invalidateContext();
  state.tool = tool;
  state.tempHand = false;
  if (state.panDrag) endPanDrag(true);
  if (previous === "crop" && tool !== "crop") restoreSavedViewAfterCrop();
  if (tool === "crop" && !state.cropDraft) enterCropDraft();
  exitLevelMode();
  state.lastFrameSeq = 0;
  stageWrap.dataset.tool = tool;
  const home = document.getElementById("panel-home");
  const toolPane = document.getElementById("panel-tool");
  const inTool = tool !== "view";
  // 只在离开全图栏时记位置；专用栏始终从顶部进入，返回同一调整子模式再接续。
  if (previous === "view" && inTool) state.panelScrollTop = panelBody.scrollTop;
  home.hidden = inTool;
  document.getElementById("panel-develop").hidden = true;
  toolPane.hidden = !inTool;
  cropControlsEl.hidden = tool !== "crop";
  localControlsEl.hidden = tool !== "gradient";
  portraitControlsEl.hidden = tool !== "portrait";
  repairControlsEl.hidden = tool !== "repair";
  panelBody.scrollTop = !inTool ? state.panelScrollTop : 0;
  // 焦点：已有可见导航焦点不抢；被隐藏的「返回调整」交还给顶栏「调整」。
  const hiddenActive = active && active !== document.body
    && (active.hidden || active.closest?.("[hidden]"));
  if (hiddenActive) {
    const target = active === toolBackBtn
      ? document.querySelector('[data-tool-tab="view"]')
      : document.querySelector(`[data-tool-tab="${tool}"]`);
    if (target && !target.hidden) target.focus({ preventScroll: true });
  }
  // V4-08/2.2：改框与裁后检查都支持适窗/100%/自定倍率与抓手。
  for (const btn of document.querySelectorAll("[data-view-tab]")) btn.disabled = false;
  syncControlsFrom(current());
  syncPanUi();
  if (tool === "style") void creativeStyleController.refreshRangeOptions?.().catch(() => {});
  state.switchDiagnostics.markPanelReady(opId);
  // V4-08/5.2：面板可操作后即返回；预览异步请求并合并，不阻塞后续工具选择。
  void requestPreview()
    .then(() => state.switchDiagnostics.finish(opId, "ok"))
    .catch((error) => {
      state.switchDiagnostics.finish(opId, "failed");
      fail(error?.message || String(error));
    });
}

// ---- V4-12/7：观察点、几何核对与会话内记忆 ----
function rawDevelopSegment(doc) {
  return doc?.raw_develop ?? doc?.rawDevelop ?? null;
}

/** 当前确认文档的镜头畸变校正是否生效（像素内容呈非线性位移，映射无法按几何核实）。 */
function effectiveDistortion(doc) {
  const lens = rawDevelopSegment(doc)?.lens ?? {};
  return (lens.distortion_correction ?? lens.distortionCorrection) === true;
}

function currentObservationContext() {
  return {
    workspaceId: state.workspaceState?.workspaceId ?? "",
    photoId: state.currentPhotoId ?? "",
    sourcePath: state.sourcePath ?? "",
    sourceSha256: state.sourceSha256 ?? "",
    sourceId: state.sourceId ?? "",
    variantId: state.variant?.variantId ?? "",
  };
}

/** V4-12/8：交给导出预览的裁后观察点与几何身份；未结算的构图/草稿不交接。 */
function editorObservationHandoff() {
  const composition = state.geometryReport?.after;
  if (!state.sourceId || !composition) return null;
  const ctx = currentObservationContext();
  const draftOpen = state.tool === "crop" || Boolean(state.cropDraft) || state.checkingFinal;
  return {
    photoId: state.currentPhotoId ?? "",
    bindingSha256: ctx.sourceSha256,
    variantId: ctx.variantId,
    revision: state.revision,
    compositionId: composition.compositionId ?? "",
    crop: [composition.output.width, composition.output.height],
    anchor: draftOpen || !state.viewAnchor
      ? null
      : [state.viewAnchor.x, state.viewAnchor.y],
    draftOpen,
  };
}

/** V4-12/9：原生呈现层的编辑器所有者与显示代次。 */
function editorLayerOwner() {
  return `editor:${state.activationId}:${state.sessionToken}`;
}

function currentDisplayGeneration() {
  return state.displayMode.snapshot().generation;
}

async function ensureEditorEdrClaim(force = false) {
  if (!state.sourceId) return;
  const owner = editorLayerOwner();
  const generation = currentDisplayGeneration();
  if (!force && editorEdrClaim.owner === owner && editorEdrClaim.generation === generation) return;
  editorEdrClaim = { owner, generation };
  await invoke("prod_edr_claim", { owner, displayGeneration: generation }).catch(() => {});
}

function invalidateEditorEdrClaim() {
  editorEdrClaim = { owner: "", generation: -1 };
}

function canRememberObservation() {
  // 构图工具（改框 G / 未确认草稿）与「前」对照不改写成片观察点记忆。
  return Boolean(state.sourceId && !state.compare && state.tool !== "crop");
}

function announceObservation(reason) {
  const text = observationReasonText(reason);
  if (text) status(text);
}

function rememberCurrentObservation() {
  if (!canRememberObservation()) return;
  const composition = state.geometryReport?.after;
  if (!composition || !state.viewAnchor) return;
  const ctx = currentObservationContext();
  const key = observationSlot(ctx);
  const saved = observationMemory.remember({
    key,
    binding: observationBinding(ctx),
    anchor: { x: state.viewAnchor.x, y: state.viewAnchor.y },
    compositionId: composition.compositionId ?? "",
    composition,
    distortion: effectiveDistortion(state.doc),
  });
  if (saved) state.observationSlot = key;
}

/** 按目标锚点重算当前视口 pan（保留目标锚点本身；实际区域随帧回执记入 viewActual）。 */
function applyObservationToView(vp, composition, cropview) {
  if (!state.viewAnchor) return null;
  const z = viewZoom(state.view, state.zoom);
  const applied = viewFromObservation({
    anchor: state.viewAnchor,
    composition,
    canvas: vp,
    zoom: z,
    mode: cropview ? "cropview" : "output",
  });
  state.pan = applied.pan;
  return applied;
}

/** 每次几何报告到达后核对目标观察点：跨构图投影、裁掉/畸变/绑定变化回中心并提示。 */
function reconcileViewForReport(report, vp) {
  if (!state.sourceId || state.compare) return;
  const cropview = state.tool === "crop" && !state.checkingFinal;
  const composition = cropview ? report.cropView : report.after;
  if (!composition) return;
  const mode = cropview ? "cropview" : "output";
  const binding = state.sourceSha256 || "";
  const distortion = cropview ? false : effectiveDistortion(state.doc);
  const current = {
    mode,
    composition,
    compositionId: composition.compositionId ?? "",
    distortion,
    binding,
  };
  if (state.pendingObservation && mode === "output") {
    const entry = state.pendingObservation.entry;
    state.pendingObservation = null;
    const resolved = resolveObservation({
      entry,
      binding,
      composition,
      compositionId: current.compositionId,
      distortion,
      mode: "output",
    });
    state.viewAnchor = resolved.anchor;
    if (resolved.reason) announceObservation(resolved.reason);
    if (state.view !== "fit") applyObservationToView(vp, composition, false);
    state.viewGeometry = current;
    rememberCurrentObservation();
    return;
  }
  const previous = state.viewGeometry;
  if (cropview) {
    if (previous?.mode === "cropview") {
      if (previous.compositionId !== current.compositionId && state.viewAnchor) {
        const rec = reconcileObservation({
          anchor: state.viewAnchor, previous, current, mode: "cropview",
        });
        state.viewAnchor = rec.anchor;
        if (rec.reason) announceObservation(rec.reason);
        if (state.view !== "fit") applyObservationToView(vp, composition, true);
      } else if (state.view !== "fit" && state.viewAnchor) {
        applyObservationToView(vp, composition, true);
      }
    }
    state.viewGeometry = current;
    return;
  }
  if (!previous || previous.mode !== "output") {
    state.viewGeometry = current;
    if (state.view !== "fit") {
      if (!state.viewAnchor) state.viewAnchor = observationCenter(composition, "output");
      applyObservationToView(vp, composition, false);
      rememberCurrentObservation();
    } else if (state.viewAnchor) {
      rememberCurrentObservation();
    }
    return;
  }
  const geometryChanged = previous.compositionId !== current.compositionId;
  const distortionChanged = Boolean(previous.distortion) !== Boolean(current.distortion);
  const bindingChanged = Boolean(
    previous.binding && current.binding && previous.binding !== current.binding,
  );
  if (geometryChanged || distortionChanged || bindingChanged) {
    if (state.viewAnchor) {
      const rec = reconcileObservation({
        anchor: state.viewAnchor, previous, current, mode: "output",
      });
      state.viewAnchor = rec.anchor;
      if (rec.changed) {
        if (rec.reason) announceObservation(rec.reason);
        if (state.view !== "fit") applyObservationToView(vp, composition, false);
        rememberCurrentObservation();
      }
    } else if (state.view !== "fit") {
      state.viewAnchor = observationCenter(composition, "output");
      applyObservationToView(vp, composition, false);
      rememberCurrentObservation();
    }
  }
  state.viewGeometry = current;
}

/** 视图切换：画布边缘适窗/100%。同值点击也刷新——工具视图（如裁剪的棋盘格示意）
    占着画面时，用户点「适窗」的期待是回到成片视图，不能因为状态相同而静默无动作。
    取景变化同样是新的编辑上下文（C07 D4）。 */
async function setView(view) {
  // V4-08/2.2：改框与裁后检查都可显式切换适窗/100%/自定倍率，分别作用于 G / O 网格。
  // 裁剪草稿内的视图切换只是观察方式，不推进编辑上下文、不打断构图草稿手势。
  if (state.tool !== "crop") await invalidateContext();
  state.view = view;
  const active = activeViewGrid();
  // V3-03/2.1：切到固定档时同步 zoom 读数；V4-08/2.1：100% 保留观察锚点，布局变化后仍在该处。
  if (view === "full100" && active) {
    state.zoom = 1;
    const vp = resizeSurfaces();
    const grid = active.grid;
    const anchor = state.viewAnchor ?? { x: grid.width / 2, y: grid.height / 2 };
    // V4-12/7：保留目标锚点，只按视口夹紧实际 pan。
    const applied = viewFromObservation({
      anchor,
      composition: active.composition,
      canvas: vp,
      zoom: 1,
      mode: active.cropMode ? "cropview" : "output",
    });
    state.pan = applied.pan;
    state.viewAnchor = applied.anchor;
    rememberCurrentObservation();
  } else if (view === "fit" && active) {
    const vp = resizeSurfaces();
    state.zoom = computeFitZoom(active.grid, vp);
  }
  syncViewTabs();
  syncPanUi();
  state.lastFrameSeq = 0;
  clearError();
  await requestPreview();
}

function syncViewTabs() {
  for (const btn of document.querySelectorAll("[data-view-tab]")) {
    const active = btn.dataset.viewTab === state.view;
    btn.dataset.active = active ? "1" : "0";
    btn.setAttribute("aria-pressed", String(active));
  }
  const zoomEl = document.getElementById("zoom-input");
  if (zoomEl && document.activeElement !== zoomEl) {
    zoomEl.value = `${Math.round(state.zoom * 100)}%`;
  }
}

/** V3-03/2.1：设置中间倍率（view=custom），以画布中心或指针为锚点保持成片位置。 */
async function setZoom(nextZoom, anchor = null) {
  if (!state.sourceId) return;
  const active = activeViewGrid();
  if (!active) return;
  const vp = resizeSurfaces();
  const output = active.grid;
  const minZ = computeFitZoom(output, vp);
  const z = clampZoom(nextZoom, minZ);
  const before = state.view === "fit" ? minZ : state.zoom;
  // 从 fit 进入时 pan 可能是整幅左上(0,0)，先把可见中心对到画布中心再缩放。
  const pan = state.view === "fit"
    ? { x: Math.max(0, (output.width - vp.width / Math.max(before, 1e-6)) / 2),
        y: Math.max(0, (output.height - vp.height / Math.max(before, 1e-6)) / 2) }
    : state.pan;
  const nextPan = panAfterZoom(pan, before, z, vp, anchor);
  // V4-12/7：目标观察点取未夹紧视图的中心，实际 pan 再按视口夹紧；临时夹紧不覆盖目标。
  const intended = anchorFromPan(nextPan, vp, z, output);
  const target = {
    x: Math.max(0, Math.min(output.width, intended.x)),
    y: Math.max(0, Math.min(output.height, intended.y)),
  };
  const applied = viewFromObservation({
    anchor: target,
    composition: active.composition,
    canvas: vp,
    zoom: z,
    mode: active.cropMode ? "cropview" : "output",
  });
  state.pan = applied.pan;
  state.zoom = z;
  state.view = "custom";
  state.viewAnchor = applied.anchor;
  rememberCurrentObservation();
  syncViewTabs();
  syncPanUi();
  state.lastFrameSeq = 0;
  await requestPreview();
}

// ---- V4-08/1.2：右栏项目展开与固定 ----
const projectFolds = new Map([
  ["curve", curveFold],
  ["mix", mixFold],
  ["lightColor", lightColorFold],
  ["hdr", hdrFold],
]);

function persistWorkspacePrefs() {
  state.prefs.pinnedProjects = [...state.projects.pinned];
  saveWorkspacePrefs(workspaceStorage(), state.prefs);
}

function persistProjects() {
  persistWorkspacePrefs();
}

/** 把项目状态同步到折叠组：固定项靠前且保持展开，默认仅展开当前项目。 */
function syncProjectFolds() {
  const openMap = projectOpenMap(state.projects);
  for (const [id, fold] of projectFolds) {
    if (!fold) continue;
    const open = Boolean(openMap[id]) && !fold.hidden;
    if (fold.open !== open) fold.open = open;
    fold.dataset.pinned = state.projects.pinned.includes(id) ? "1" : "0";
    const pin = fold.querySelector?.("[data-project-pin]");
    if (pin) {
      const pinned = state.projects.pinned.includes(id);
      pin.setAttribute("aria-pressed", pinned ? "true" : "false");
      pin.textContent = pinned ? "已固定" : "固定";
      const title = pinned ? `取消固定${PROJECT_TITLES[id]}` : `固定${PROJECT_TITLES[id]}：靠前并在切换时保持展开`;
      pin.title = title;
      pin.setAttribute("aria-label", title);
    }
  }
  const container = curveFold?.parentElement;
  if (container) {
    const desired = projectOrder(state.projects)
      .map((id) => projectFolds.get(id))
      .filter((fold) => fold && fold.parentElement === container);
    const current = Array.from(container.children).filter((child) => {
      for (const fold of projectFolds.values()) {
        if (fold && fold === child) return true;
      }
      return false;
    });
    // V4-08：仅在顺序确实变化时移动节点；草稿同步期间重排会把正在拖动/取景的输入捕获打断。
    const alreadyOrdered = current.length === desired.length
      && current.every((child, index) => child === desired[index]);
    if (!alreadyOrdered) {
      for (const fold of desired) container.appendChild(fold);
    }
  }
}

/** 展开指定项目并（可选）聚焦其首个实际控件；供分类、固定、查找与 dock 共用。 */
function openPanelProject(projectId, { focus = true } = {}) {
  if (!PANEL_PROJECTS.includes(projectId)) return false;
  const fold = projectFolds.get(projectId);
  if (!fold || fold.hidden) return false;
  state.projects = activateProject(state.projects, projectId);
  syncProjectFolds();
  const target = projectId === "curve"
    ? fold.querySelector(".curve-tabs button")
    : projectId === "mix"
      ? fold.querySelector(".mix-tabs button")
      : projectId === "lightColor"
        ? (document.getElementById("lc-mono-switch") ?? fold.querySelector("input:not([disabled])"))
        : fold.querySelector("input:not([disabled]), button:not([disabled])");
  fold.scrollIntoView({ block: "center" });
  if (focus) target?.focus?.({ preventScroll: true });
  return true;
}

function initPanelProjects() {
  for (const [id, fold] of projectFolds) {
    if (!fold) continue;
    fold.dataset.project = id;
    const summary = fold.querySelector("summary");
    if (!summary) continue;
    let pin = summary.querySelector("[data-project-pin]");
    if (!pin) {
      pin = document.createElement("button");
      pin.type = "button";
      pin.className = "project-pin";
      pin.dataset.projectPin = id;
      summary.appendChild(pin);
    }
    pin.addEventListener("click", (event) => {
      event.preventDefault();
      event.stopPropagation();
      state.projects = togglePinnedProject(state.projects, id);
      persistProjects();
      syncProjectFolds();
    });
    summary.addEventListener("click", (event) => {
      if (event.target?.closest?.("[data-project-pin]")) return;
      event.preventDefault();
      state.projects = setProjectOpen(state.projects, id, !fold.open);
      syncProjectFolds();
    });
  }
  syncProjectFolds();
}

// ---- V4-08/1.3：工作区栏宽与显隐偏好 ----
function historyPanelOpen() {
  const panel = document.getElementById("history-panel");
  return Boolean(panel && !panel.hidden);
}

function currentPanelWidthPx() {
  const el = document.getElementById("panel");
  const rect = el?.getBoundingClientRect?.();
  return rect && rect.width > 0 ? Math.round(rect.width) : (state.prefs.panelWidth || 296);
}

function currentHistoryWidthPx() {
  const el = document.getElementById("history-panel");
  const rect = el?.getBoundingClientRect?.();
  return rect && rect.width > 0 ? Math.round(rect.width) : (state.prefs.historyWidth || 250);
}

/** 把偏好宽度按当前窗口夹到可操作范围并写入两栏；窗口放宽后自动回到首选宽度。 */
function applyWorkspaceWidths() {
  if (typeof window === "undefined" || !window.innerWidth) return;
  const win = window.innerWidth;
  const historyOpen = historyPanelOpen();
  const historyPref = effectiveHistoryWidth(
    state.prefs.historyWidth, win, state.prefs.panelWidth || currentPanelWidthPx(), state.layout.panelCollapsed,
  );
  const panelPref = effectivePanelWidth(
    state.prefs.panelWidth, win, historyPref || currentHistoryWidthPx(), historyOpen,
  );
  const panel = document.getElementById("panel");
  if (panel) {
    if (panelPref) panel.style.width = `${panelPref}px`;
    else panel.style.removeProperty("width");
  }
  const history = document.getElementById("history-panel");
  if (history) {
    if (historyPref) history.style.width = `${historyPref}px`;
    else history.style.removeProperty("width");
  }
  const panelHandle = document.getElementById("panel-resizer");
  if (panelHandle) {
    const histReserved = historyOpen ? (historyPref || currentHistoryWidthPx()) : 0;
    panelHandle.setAttribute("aria-valuemin", "240");
    panelHandle.setAttribute("aria-valuemax", String(Math.max(240, win - histReserved - 320)));
    panelHandle.setAttribute("aria-valuenow", String(panelPref || currentPanelWidthPx()));
  }
  const historyHandle = document.getElementById("history-resizer");
  if (historyHandle) {
    const panelReserved = state.layout.panelCollapsed ? 0 : (panelPref || currentPanelWidthPx());
    historyHandle.setAttribute("aria-valuemin", "180");
    historyHandle.setAttribute("aria-valuemax", String(Math.max(180, win - panelReserved - 320)));
    historyHandle.setAttribute("aria-valuenow", String(historyPref || currentHistoryWidthPx()));
  }
}

function wireResizers() {
  const bind = (handle, { setFromPointer, adjust }) => {
    if (!handle) return;
    let drag = null;
    handle.addEventListener("pointerdown", (event) => {
      if (event.button != null && event.button !== 0) return;
      event.preventDefault();
      drag = event.pointerId;
      try { handle.setPointerCapture?.(event.pointerId); } catch { /* 忽略无捕获能力 */ }
      handle.dataset.dragging = "1";
    });
    handle.addEventListener("pointermove", (event) => {
      if (drag === null || event.pointerId !== drag) return;
      setFromPointer(event.clientX);
    });
    const end = (event) => {
      if (drag === null) return;
      if (event?.pointerId != null && event.pointerId !== drag) return;
      drag = null;
      handle.dataset.dragging = "0";
      persistWorkspacePrefs();
    };
    handle.addEventListener("pointerup", end);
    handle.addEventListener("pointercancel", end);
    handle.addEventListener("lostpointercapture", end);
    handle.addEventListener("keydown", (event) => {
      const dir = event.key === "ArrowLeft" || event.key === "ArrowDown" ? -1
        : event.key === "ArrowRight" || event.key === "ArrowUp" ? 1 : 0;
      if (!dir) return;
      event.preventDefault();
      adjust(dir * WIDTH_STEP);
      persistWorkspacePrefs();
    });
  };
  bind(document.getElementById("panel-resizer"), {
    setFromPointer: (clientX) => {
      const historyWidth = effectiveHistoryWidth(
        state.prefs.historyWidth, window.innerWidth, state.prefs.panelWidth || currentPanelWidthPx(), state.layout.panelCollapsed,
      ) || currentHistoryWidthPx();
      state.prefs.panelWidth = clampPanelWidth(
        window.innerWidth - clientX, window.innerWidth, historyWidth, historyPanelOpen(),
      );
      applyWorkspaceWidths();
      scheduleViewportRefresh();
    },
    adjust: (delta) => {
      state.prefs.panelWidth = clampPanelWidth(
        currentPanelWidthPx() + delta, window.innerWidth, currentHistoryWidthPx(), historyPanelOpen(),
      );
      applyWorkspaceWidths();
      scheduleViewportRefresh();
    },
  });
  bind(document.getElementById("history-resizer"), {
    setFromPointer: (clientX) => {
      const panel = document.getElementById("history-panel");
      const left = panel?.getBoundingClientRect?.().left ?? 0;
      state.prefs.historyWidth = clampHistoryWidth(
        clientX - left, window.innerWidth, currentPanelWidthPx(), state.layout.panelCollapsed,
      );
      applyWorkspaceWidths();
      scheduleViewportRefresh();
    },
    adjust: (delta) => {
      state.prefs.historyWidth = clampHistoryWidth(
        currentHistoryWidthPx() + delta, window.innerWidth, currentPanelWidthPx(), state.layout.panelCollapsed,
      );
      applyWorkspaceWidths();
      scheduleViewportRefresh();
    },
  });
}

/** 恢复默认布局：尺寸、显隐与工具展开位置复位；已固定项目由各自取消固定入口管理。 */
function resetWorkspaceLayout() {
  state.prefs = { ...defaultWorkspacePrefs(), pinnedProjects: [...state.projects.pinned] };
  state.projects = { ...state.projects, active: null };
  state.layout = applyNarrowRules(
    { ...initialLayout(), panelCollapsed: false, stripCollapsed: false }, window.innerWidth,
  );
  versions?.setHistoryOpen?.(false, { focus: false });
  syncProjectFolds();
  applyHistogramHeight();
  applyLayout();
  applyWorkspaceWidths();
  persistWorkspacePrefs();
  scheduleViewportRefresh();
  status("已恢复默认工作区布局");
}

// ---- V3-03/1.2：窄窗收纳与专注查看 ----
function applyLayout() {
  const l = state.layout;
  // 收起用 body 属性驱动 CSS display:none，不改控件自己的 hidden（后者由
  // setBlank / workspaceView / panel 各自管理），避免两处显隐互相打架。
  document.body.dataset.focus = l.focus ? "1" : "0";
  document.body.dataset.panelCollapsed = l.panelCollapsed ? "1" : "0";
  document.body.dataset.stripCollapsed = l.stripCollapsed ? "1" : "0";
  const panelExpand = document.getElementById("panel-expand");
  const stripExpand = document.getElementById("strip-expand");
  panelExpand.title = l.panelCollapsed ? "展开调整" : "收起调整";
  panelExpand.setAttribute("aria-label", panelExpand.title);
  panelExpand.setAttribute("aria-expanded", String(!l.panelCollapsed));
  stripExpand.hidden = !isGroup(state.workspaceState);
  stripExpand.textContent = l.stripCollapsed ? "展开照片带" : "收起照片带";
  stripExpand.setAttribute("aria-expanded", String(!l.stripCollapsed));
  const focusBtn = document.getElementById("focus-toggle");
  if (focusBtn) {
    focusBtn.setAttribute("aria-pressed", l.focus ? "true" : "false");
    // aria-label 必须与可见文字同步，否则 AX 读到的还是旧标签（可访问性 + 自动化契约）。
    focusBtn.setAttribute("aria-label", l.focus ? "退出专注" : "专注查看");
    focusBtn.title = l.focus ? "退出专注查看" : "专注查看（隐藏面板，保留退出入口）";
  }
  applyWorkspaceWidths();
  syncPanUi();
}

function toggleFocus() {
  const wasFocus = state.layout.focus;
  state.layout = wasFocus
    ? exitFocus(state.layout, window.innerWidth)
    : enterFocus(state.layout);
  applyLayout();
  status(wasFocus ? "已退出专注查看" : "专注查看：按「退出专注」或点顶栏返回");
  scheduleViewportRefresh();
}

let viewportRefresh = 0;
// V4-08/4.3：进入对照先推进展示代次并隐藏原生照片/EDR；退出后按当前身份恢复主画布。
function setCompareOverlayActive(active) {
  const next = Boolean(active);
  if (state.compareOverlay === next) return;
  state.compareOverlay = next;
  if (next) {
    state.displayMode.onEnvironmentChange(state.displayMode.target, true);
    if (state.nativePhoto) void invoke("prod_photo_hide", {
      owner: editorLayerOwner(),
      displayGeneration: currentDisplayGeneration(),
    }).catch(() => {});
    void hideNativeHdr();
  } else {
    state.lastFrameSeq = 0;
    if (!state.gridOpen) void requestPreview().catch((error) => fail(error?.message || String(error)));
  }
}

function scheduleViewportRefresh() {
  cancelAnimationFrame(viewportRefresh);
  viewportRefresh = requestAnimationFrame(() => {
    refreshDisplayEnvironment();
    syncPanForViewport();
    syncPanUi();
    if (comparison.comparing) {
      void comparison.refreshCompareFrames().catch(() => {});
    } else if (!state.gridOpen) {
      if (comparison.splitActive) {
        // 分割对照期间暂停主预览/原生呈现，只重取对照帧。
        void comparison.refreshSplitFrames().catch(() => {});
      } else {
        void requestPreview().catch((error) => fail(error?.message || String(error)));
      }
    }
  });
}

/** V4-08/2.1：实际视口变化后按锚点重算手动倍率取景；临时夹紧不改锚点。 */
function syncPanForViewport() {
  if (state.view === "fit" || !state.viewAnchor || !state.sourceId) return false;
  const active = activeViewGrid();
  if (!active) return false;
  const vp = resizeSurfaces();
  const z = viewZoom(state.view, state.zoom);
  const pan = panFromAnchor(state.viewAnchor, active.grid, vp, z);
  if (pan.x === state.pan.x && pan.y === state.pan.y) return false;
  state.pan = pan;
  state.lastFrameSeq = 0;
  return true;
}

/** 有意平移或缩放后记录新的观察锚点（当前画布中心下的成片点）。 */
function captureViewAnchor() {
  if (state.view === "fit" || !state.sourceId) return;
  const active = activeViewGrid();
  if (!active) return;
  const vp = resizeSurfaces();
  const z = viewZoom(state.view, state.zoom);
  const pan = clampPan(active.grid, vp, state.pan, z);
  state.pan = pan;
  state.viewAnchor = anchorFromPan(pan, vp, z, active.grid);
  rememberCurrentObservation();
}

function onLayoutResize() {
  const width = window.innerWidth;
  const previous = previousWindowWidth;
  previousWindowWidth = width;
  if (state.layout.focus) return;
  const crossedStrip = (previous < NARROW_WIDTH) !== (width < NARROW_WIDTH);
  const crossedPanel = (previous < VERY_NARROW_WIDTH) !== (width < VERY_NARROW_WIDTH);
  const next = {
    ...state.layout,
    // 窗口放宽时恢复用户首选显隐，而不是一律展开。
    stripCollapsed: crossedStrip ? (width < NARROW_WIDTH ? true : state.prefs.stripCollapsed) : state.layout.stripCollapsed,
    panelCollapsed: crossedPanel ? (width < VERY_NARROW_WIDTH ? true : state.prefs.panelCollapsed) : state.layout.panelCollapsed,
  };
  if (next.panelCollapsed !== state.layout.panelCollapsed
      || next.stripCollapsed !== state.layout.stripCollapsed) {
    state.layout = next;
    applyLayout();
  } else {
    applyWorkspaceWidths();
  }
}

/**
 * 未确认的构图草稿先给「完成/放弃/继续编辑」决策；返回 true 表示可以继续。
 * V4-10：查找定位与修图发起的同步共用同一草稿处理规则。
 */
function resolveCropDraftDecision() {
  if (!state.cropDraft || !cropDraftChanged(state.cropDraft)) return Promise.resolve(true);
  return new Promise((resolve) => {
    const dialog = document.getElementById("crop-leave-dialog");
    const finish = document.getElementById("crop-leave-finish");
    const discard = document.getElementById("crop-leave-discard");
    const stay = document.getElementById("crop-leave-stay");
    const settle = (decision) => {
      dialog?.removeEventListener("cancel", onCancel);
      dialog?.close();
      finish?.removeEventListener("click", onFinish);
      discard?.removeEventListener("click", onDiscard);
      stay?.removeEventListener("click", onStay);
      resolve(decision);
    };
    let pending = false;
    const applyAndLeave = async (action) => {
      if (pending) return;
      pending = true;
      try {
        exitLevelMode();
        await action();
        settle(true);
      } catch (error) {
        fail(error?.message || String(error));
        settle(false);
      }
    };
    const onFinish = () => void applyAndLeave(completeCropDraft);
    const onDiscard = () => void applyAndLeave(abandonCropDraft);
    const onStay = () => { if (!pending) settle(false); };
    const onCancel = (event) => { event.preventDefault(); onStay(); };
    dialog?.addEventListener("cancel", onCancel);
    finish?.addEventListener("click", onFinish);
    discard?.addEventListener("click", onDiscard);
    stay?.addEventListener("click", onStay);
    if (dialog?.showModal) dialog.showModal();
    else resolve(true); // 无 dialog 支持时不阻塞
  });
}

/** V3-08/R1：查找定位若发生在裁剪草稿未确认时，先给「完成/放弃/继续编辑」决策。 */
function resolveCropBeforeLocate() {
  if (state.tool !== "crop") return Promise.resolve(true);
  return resolveCropDraftDecision();
}

/** 选中结果：只展开/滚动/聚焦控件，不应用任何效果（design 1.3）。 */
async function locateTool(loc) {
  // V4-08/1.2：项目入口（曲线/混色）与分类、固定、查找共用同一实际控件。
  if (loc.project === "curve" || loc.project === "mix") {
    if (!(await selectToolCategory("view"))) return;
    openPanelProject(loc.project, { focus: false });
    const fold = projectFolds.get(loc.project);
    const target = loc.project === "curve" && loc.channel
      ? fold?.querySelector(`.curve-tabs button[data-channel="${loc.channel}"]`)
      : loc.project === "curve"
        ? fold?.querySelector(".curve-tabs button")
        : fold?.querySelector(".mix-tabs button");
    if (loc.project === "curve" && loc.channel && target) target.click?.();
    target?.scrollIntoView?.({ block: "center" });
    target?.focus?.({ preventScroll: true });
    return;
  }
  if (loc.kind === "tool") {
    if (loc.tool === "colorInfo") {
      document.getElementById("color-info-open")?.click();
    } else if (loc.tool === "lightColor") {
      if (!(await selectToolCategory("view"))) return;
      openPanelProject("lightColor", { focus: false });
      const target = loc.key?.startsWith("light.mono")
        ? document.getElementById("lc-mono-switch")
        : lightColorSlot.querySelector("input:not([disabled])");
      target?.scrollIntoView({ block: "center" });
      target?.focus({ preventScroll: true });
    } else if (loc.tool === "rawDevelop") {
      if (await selectToolCategory("develop")) document.getElementById("tool-develop").focus();
    } else {
      if (await selectToolCategory(loc.tool, loc.localTool)) {
        if (loc.tool === "portrait") {
          // V4-17/1：人像八类入口定位到对应类别按钮，不应用任何效果。
          const category = loc.localTool ?? "texture";
          const target = document.querySelector(`[data-portrait-category="${category}"]`);
          target?.scrollIntoView({ block: "nearest" });
          target?.focus({ preventScroll: true });
          return;
        }
        if (loc.tool === "style" && loc.control) {
          // V4-14/1：稳定效果键只定位到对应控件，不启用、不改写任何参数。
          const key = loc.control.startsWith("effect:") ? loc.control.slice(7) : loc.control;
          if (styleController.locateEffect?.(key)) return;
        }
        const target = loc.localTool === "refineLiquify" ? document.querySelector('[data-refine-brush="push"]')
          : loc.localTool === "bodyShape" ? document.getElementById("refine-add-entry") : null;
        target?.scrollIntoView({ block: "nearest" });
        target?.focus({ preventScroll: true });
      }
    }
    return;
  }
  // V3-14/3.1：蒙版参数与旧选区参数都在「局部」页，scope 决定定位到哪组控件。
  const mask = loc.scope === "mask";
  const local = loc.scope === "local";
  if (!(await selectToolCategory(local || mask ? "gradient" : "view"))) return;
  if (local && !selectedRegion()) {
    document.getElementById("mask-new").focus();
    status("先建立一个局部选区，再调整局部参数");
    return;
  }
  if (mask && paramMaskId() == null) {
    document.getElementById("mask-new").focus();
    status("先选中一个命名蒙版，再调整蒙版光色");
    return;
  }
  const target = mask ? document.querySelector(`[data-mask-param="${loc.key}"]`)
    : local ? panelEl.querySelector(`[data-local-param="${loc.key}"]`)
      : panelEl.querySelector(`input[data-param="${loc.key}"]`);
  const fold = target?.closest("details");
  if (fold) fold.open = true;
  target?.scrollIntoView({ block: "center" });
  target?.focus({ preventScroll: true });
}

/** 构图工具条：角度值始终从候选文档回读（不另存一份）；可用性由锁与工具态共同决定。 */
function syncCropBar(doc) {
  // V3-07：草稿期间控件回显草稿候选；否则回显确认文档。
  const draft = state.cropDraft?.candidate;
  const target = doc ?? current();
  const tenths = draft ? draft.framing.angleTenths : framingOf(target).angleTenths;
  const extras = draft?.frameExtras ?? normalizeDocExtras(target);
  const values = cropParamValues({ angleTenths: tenths }, extras);
  const active = document.activeElement;
  for (const [key, row] of cropRows) {
    // 拖动中的滑杆与编辑中的数值框不回拨；其余按候选值回显。
    if (active === row.input || active === row.number) continue;
    row.setValue(values[key]);
  }
  const blankSelect = document.getElementById("blank-policy");
  if (blankSelect && active !== blankSelect) blankSelect.value = extras?.blank ?? "crop";
  const locked = state.compare || state.serviceFrozen;
  for (const id of [
    "rotate-left", "rotate-right", "level", "crop-reset", "crop-cancel", "clear-crop",
    "flip-h", "flip-v", "blank-policy", "check-final", "crop-done",
  ]) {
    const el = document.getElementById(id);
    if (el) el.disabled = locked;
  }
  for (const row of cropRows.values()) row.setDisabled(locked);
  aspectEl.disabled = locked;
  levelBtn.textContent = state.levelling ? "拉水平中…（在画面上画一条水平线）" : "拉水平";
  document.body.dataset.levelling = state.levelling ? "1" : "0";
}

/** 当前构图候选（草稿优先）的内部值上下文，供参数行操作与复位使用。 */
function cropParamContext() {
  const draft = state.cropDraft?.candidate;
  const target = current();
  const tenths = draft ? draft.framing.angleTenths : framingOf(target).angleTenths;
  const extras = draft?.frameExtras ?? normalizeDocExtras(target);
  return { angleTenths: tenths, extras: normalizeCropExtras(extras) };
}

function applyCropParam(key, value) {
  const ctx = cropParamContext();
  const op = composeOpForParam(key, value, ctx.extras);
  if (!op) return;
  scheduleCropCompose(op);
}

let composeEpoch = 0;
let composeQueue = Promise.resolve();
let sliderComposeNext = null;
let sliderComposeRun = null;

/** 所有构图求解串行执行，按草稿身份与代次接纳；已取消/已完成的草稿不再被迟到回执改写。 */
function enqueueCompose(op) {
  const epoch = composeEpoch;
  const run = composeQueue.catch(() => {}).then(() => {
    if (epoch !== composeEpoch || state.tool !== "crop") return null;
    return composeAndApply(op);
  });
  composeQueue = run.catch(() => {});
  return run;
}

function cropComposeIdle() {
  return composeQueue.catch(() => {});
}

function resetCropComposeQueue() {
  composeEpoch += 1;
  sliderComposeNext = null;
}

/** 滑杆连续输入只保留最新目标；结果按序回填草稿。 */
function scheduleCropCompose(op) {
  sliderComposeNext = op;
  if (sliderComposeRun) return sliderComposeRun;
  sliderComposeRun = (async () => {
    try {
      while (sliderComposeNext) {
        const next = sliderComposeNext;
        sliderComposeNext = null;
        await enqueueCompose(next);
      }
    } catch (error) {
      fail(error?.message || String(error));
    } finally {
      sliderComposeRun = null;
    }
  })();
  return sliderComposeRun;
}

function normalizeDocExtras(doc) {
  const e = doc?.frame_extras ?? doc?.frameExtras;
  if (!e) return null;
  return {
    perspectivePMilli: e.perspective_p_milli ?? e.perspectivePMilli ?? 0,
    perspectiveQMilli: e.perspective_q_milli ?? e.perspectiveQMilli ?? 0,
    aspectMilli: e.aspect_milli ?? e.aspectMilli ?? 1000,
    zoomMilli: e.zoom_milli ?? e.zoomMilli ?? 1000,
    offsetXMilli: e.offset_x_milli ?? e.offsetXMilli ?? 0,
    offsetYMilli: e.offset_y_milli ?? e.offsetYMilli ?? 0,
    blank: e.blank === "keep" || e.blank === "keep_blank" ? "keep" : "crop",
  };
}

/**
 * V3-07 构图工具的一次操作。
 *
 * 整个工具会话是一份草稿：进工具取基线（见 enterCropDraft），每次操作由 Rust 几何层
 * 解出新构图，更新草稿候选并把补丁送进**同一个常开手势**（不提交）。只有点「完成」
 * 才一次确认成一步历史；点「取消」取消整份手势回到进工具前的取景。这样连续试几种
 * 构图不会写入中间修订，撤销/重做一次即可切换整组结果。
 */
async function composeAndApply(op) {
  if (state.compare || state.serviceFrozen) throw new Error("当前不可编辑");
  if (!state.cropDraft) enterCropDraft();
  const draft = state.cropDraft;
  const req = cropComposeRequest(draft, op.kind, {
    clockwise: Boolean(op.clockwise),
    tenths: op.tenths ?? null,
    from: op.from ?? null,
    to: op.to ?? null,
    aspect: state.cropAspect || null,
    p_milli: op.p_milli ?? null,
    q_milli: op.q_milli ?? null,
    zoom_milli: op.zoom_milli ?? null,
    aspect_milli: op.aspect_milli ?? null,
    offset_x_milli: op.offset_x_milli ?? null,
    offset_y_milli: op.offset_y_milli ?? null,
    blank: op.blank ?? null,
  });
  const out = await invoke("prod_compose", { req });
  // 迟到回执：草稿已取消/完成或换图后不改写新状态。
  if (state.cropDraft !== draft || state.tool !== "crop") return;
  clearError();
  // 草稿旧编辑上下文与在途手势保持稳定：几何变化仍落在同一手势里。
  state.cropDraft = applyComposeResult(draft, out);
  // 构图角与为它收回的裁框同批落地；扩展段一并进同一批。草稿模式不提交。
  const patches = composePatches(out);
  if (out.frameExtras) {
    const extras = out.frameExtras;
    patches.push({
      kind: "frameExtras",
      frameExtras: {
        flipH: extras.flipH, flipV: extras.flipV,
        perspectivePMilli: extras.perspectivePMilli, perspectiveQMilli: extras.perspectiveQMilli,
        aspectMilli: extras.aspectMilli, zoomMilli: extras.zoomMilli,
        offsetXMilli: extras.offsetXMilli, offsetYMilli: extras.offsetYMilli,
        blank: extras.blank,
      },
    });
  } else {
    patches.push({ kind: "frameExtras", clear: true });
  }
  await applyPatches(patches);
  syncCropBar(current());
  updateCropSize();
  await requestPreview();
}

// V4-08/2.3：进入构图前保存普通查看取景；取消恢复原取景，完成后按新构图映射并夹紧。
function snapshotView() {
  return {
    view: state.view,
    zoom: state.zoom,
    pan: { ...state.pan },
    viewAnchor: state.viewAnchor ? { ...state.viewAnchor } : null,
  };
}

function restoreView(snapshot) {
  if (!snapshot) return;
  state.view = snapshot.view;
  state.zoom = snapshot.zoom;
  state.pan = { ...snapshot.pan };
  state.viewAnchor = snapshot.viewAnchor ? { ...snapshot.viewAnchor } : null;
}

function syncFitZoomNow() {
  if (state.view !== "fit") return;
  const active = activeViewGrid();
  if (active) state.zoom = computeFitZoom(active.grid, resizeSurfaces());
}

/** 旧构图锚点 → 新构图；越界或无法映射时取新成片中心。 */
function mapAnchorAcross(oldAnchor, oldComposition, newComposition, oldDistortion = false) {
  if (!oldAnchor || !oldComposition || !newComposition) return null;
  const binding = observationBinding(currentObservationContext());
  const current = {
    composition: newComposition,
    compositionId: newComposition.compositionId ?? "",
    distortion: effectiveDistortion(state.doc),
    binding,
  };
  const previous = {
    composition: oldComposition,
    compositionId: oldComposition.compositionId ?? "",
    distortion: Boolean(oldDistortion),
    binding,
  };
  return reconcileObservation({ anchor: oldAnchor, previous, current, mode: "output" });
}

/** 离开裁剪工具时恢复普通查看取景；完成后的新构图按映射夹紧。 */
function restoreSavedViewAfterCrop() {
  const saved = state.cropSavedView;
  const oldComp = state.cropSavedComposition ?? state.cropBaseComposition;
  const oldDistortion = state.cropSavedComposition
    ? state.cropSavedDistortion
    : state.cropBaseDistortion;
  state.cropSavedView = null;
  state.cropOriginView = null;
  state.cropBaseComposition = null;
  state.cropBaseDistortion = false;
  state.cropSavedComposition = null;
  state.cropSavedDistortion = false;
  state.cropGView = null;
  state.checkingFinal = false;
  document.body.dataset.checkingFinal = "0";
  if (!saved) {
    state.viewGeometry = null;
    return;
  }
  restoreView(saved);
  const composition = state.geometryReport?.after;
  if (!composition) {
    state.viewGeometry = null;
    syncFitZoomNow();
    syncViewTabs();
    syncPanUi();
    return;
  }
  const ctx = currentObservationContext();
  const current = {
    mode: "output",
    composition,
    compositionId: composition.compositionId ?? "",
    distortion: effectiveDistortion(state.doc),
    binding: observationBinding(ctx),
  };
  if (saved.viewAnchor) {
    const rec = mapAnchorAcross(saved.viewAnchor, oldComp, composition, oldDistortion);
    if (rec) {
      if (rec.changed && rec.reason) announceObservation(rec.reason);
      state.viewAnchor = rec.anchor;
    } else {
      state.viewAnchor = state.view !== "fit"
        ? observationCenter(composition, "output")
        : saved.viewAnchor;
    }
  } else if (state.view !== "fit") {
    state.viewAnchor = observationCenter(composition, "output");
  }
  if (state.view !== "fit" && state.viewAnchor) {
    applyObservationToView(resizeSurfaces(), composition, false);
  }
  state.viewGeometry = current;
  rememberCurrentObservation();
  syncFitZoomNow();
  syncViewTabs();
  syncPanUi();
}

/** 从裁后检查回到改框：保留下次检查的 O 取景并恢复 G 取景。 */
function exitCheckingFinal() {
  if (!state.checkingFinal) return;
  if (state.cropDraft) {
    state.cropSavedView = snapshotView();
    state.cropSavedComposition = state.viewGeometry?.mode === "output"
      ? state.viewGeometry.composition
      : state.geometryReport?.after ?? null;
    state.cropSavedDistortion = state.viewGeometry?.mode === "output"
      ? Boolean(state.viewGeometry.distortion)
      : effectiveDistortion(state.doc);
    if (state.cropGView) restoreView(state.cropGView);
  }
  state.cropGView = null;
  state.checkingFinal = false;
  document.body.dataset.checkingFinal = "0";
  syncFitZoomNow();
  syncViewTabs();
  syncPanUi();
  for (const btn of document.querySelectorAll("[data-view-tab]")) btn.disabled = false;
}

/** 进裁剪工具时建立构图草稿；离开时（完成/取消/切工具）清掉。 */
function enterCropDraft() {
  if (!state.cropDraft) {
    resetCropComposeQueue();
    state.cropSavedView = snapshotView();
    state.cropOriginView = snapshotView();
    state.cropBaseComposition = state.geometryReport?.after ?? null;
    state.cropBaseDistortion = effectiveDistortion(state.doc);
    state.cropSavedComposition = state.cropBaseComposition;
    state.cropSavedDistortion = state.cropBaseDistortion;
    state.cropGView = null;
    state.view = "fit";
    state.pan = { x: 0, y: 0 };
    state.viewAnchor = null;
    state.tempHand = false;
    state.panDrag = null;
    state.viewGeometry = null;
    state.viewActual = null;
    syncFitZoomNow();
    syncViewTabs();
    syncPanUi();
  }
  state.cropDraft = createCropDraft(current());
  state.checkingFinal = false;
}

/** 完成整次构图：一次确认（手势只提交一次），随后退出草稿态。 */
async function completeCropDraft() {
  if (!state.cropDraft) return;
  const draft = state.cropDraft;
  const changed = cropDraftChanged(draft);
  if (!changed) {
    exitCheckingFinal();
    state.cropDraft = null;
    resetCropComposeQueue();
    // 没有实际变化：取消多余的空手势，回到确认文档。
    await cancelGesture().catch(() => {});
    return;
  }
  // 完成等待末次合法编辑与在途求解结算再记一步；被拒时保留可修正草稿。
  if (sliderComposeRun) await sliderComposeRun.catch(() => {});
  await cropComposeIdle();
  if (state.cropDraft !== draft) return;
  const result = await finishGesture();
  if (result && result.status === "rejected") return;
  exitCheckingFinal();
  state.cropDraft = null;
  resetCropComposeQueue();
}

/** 取消整份构图草稿：恢复基线取景。 */
async function abandonCropDraft() {
  if (!state.cropDraft) return;
  exitCheckingFinal();
  // 取消恢复进入构图前的普通查看取景（裁后检查期间的临时取景不保留）。
  if (state.cropOriginView) state.cropSavedView = state.cropOriginView;
  state.cropDraft = null;
  resetCropComposeQueue();
  // 取消恢复进入构图前的普通查看取景（裁后检查期间的临时取景不保留）。
  if (state.cropOriginView) {
    state.cropSavedView = state.cropOriginView;
    state.cropSavedComposition = state.cropBaseComposition;
    state.cropSavedDistortion = state.cropBaseDistortion;
  }
  await cancelGesture().catch(() => {});
  await requestPreviewFinal();
}

function updateCropSize() {
  const el = document.getElementById("crop-size");
  if (!el || !state.geometryReport?.after) return;
  const size = outputSize(state.geometryReport.after);
  el.textContent = `成片 ${size.width} × ${size.height}`;
}

/** `"16:9"` → 16/9；空串／非法 → null（自由框）。 */
function ratioOf(text) {
  if (!text) return null;
  const [width, height] = String(text).split(":").map(Number);
  return width > 0 && height > 0 ? width / height : null;
}

function exitLevelMode() {
  if (!state.levelling && !state.levelLine) return;
  state.levelling = false;
  state.levelLine = null;
  syncCropBar(current());
  drawOverlay();
}

async function runCompose(op) {
  try {
    await enqueueCompose(op);
  } catch (error) {
    fail(error?.message || String(error));
  }
}

/**
 * 所有编辑入口共用一把锁（B04）：「前」对比与离页冻结是两种独立成因，任一成立都锁住
 * 面板、局部选区、清除裁剪，以及撤销／重做。历史按钮同样产生新修订，
 * 不能因为"只是走历史"就留在可点状态。
 */
function applyEditLock(doc) {
  const locked = state.compare || state.serviceFrozen;
  const target = doc ?? current();
  if (state.panel) state.panel.setDisabled(locked);
  document.getElementById("clear-crop").disabled = locked || !target?.crop;
  const on = state.historyOn ?? { undo: false, redo: false };
  undoBtn.disabled = locked || !on.undo;
  redoBtn.disabled = locked || !on.redo;
  state.curveEditor?.setDisabled(locked);
  state.colorMixPanel?.setDisabled(locked);
  state.lightColorControls?.setDisabled(locked);
  syncCropBar(target);
  syncLocalPanel(target);
  syncRepairPanel(target);
}

// ---- C07 局部选区：右栏列表、作用域控件与画布手势 ----

/** typed JSON 的局部参数 → 线上补丁的普通数值表。 */
function plainParams(params) {
  const out = {};
  for (const [key, value] of Object.entries(params ?? {})) {
    out[key] = typeof value === "number" ? value : (value?.f32 ?? 0);
  }
  return out;
}

/** 一个完整选区补丁：按 ID 新建或整区替换，几何与参数一次带上。 */
function regionPatch(region) {
  return {
    kind: "localRegion",
    id: region.id,
    enabled: region.enabled !== false,
    geometry: region.geometry,
    params: plainParams(region.params),
  };
}

/** 选区变化＝新编辑上下文：作废在途手势与迟到回执，再让服务推进上下文。 */
async function invalidateContext() {
  if (!state.sourceId) return;
  // V3-07（审阅 R1）：上下文即将失效（切照片/版本、撤销、导出、历史、对照、关窗前置等）
  // 会清掉活跃手势。构图草稿若未完成，先把整次构图作为一步确认，避免丢掉用户改动。
  // 工具切换与「检查成片」视图切换已在各自入口先处理，不走到这里。
  if (state.cropDraft) {
    await completeCropDraft();
    if (state.cropDraft) return;
  }
  state.paintedEdit = null;
  // V4-16/2：上下文推进先解除局部/修复的旧画布意图与捕获，再换提示与指针。
  canvasModes.resetTransient();
  syncCanvasCursor();
  if (rangeFlow.requestId || rangeFlow.candidate || rangeFlow.sample || rangeFlow.busy) {
    resetRangeFlow({ clearSample: true });
  }
  // V4-16/8–11：上下文推进取消未采用的修复候选与保护画笔；已确认修复保留。
  state.repairProtectPaint = null;
  state.portraitPaint = null;
  state.portraitOverlay = null;
  state.portraitOverlayTarget = null;
  if (state.sampledRepair.pendingCandidate) {
    state.sampledRepair.pendingCandidate = null;
    state.sampledRepair.candidateBusy = false;
    canvasModes.setStatus("idle");
  }
  state.sampledRepair.relocateRequest = null;
  if (state.canvasPointerId != null) {
    try { canvas.releasePointerCapture?.(state.canvasPointerId); } catch { /* 已释放/无捕获 */ }
    state.canvasPointerId = null;
  }
  state.blurCandidateActive = false;
  state.blurCanvasOp = null;
  state.blurPaint = null;
  state.blurCenterDrag = null;
  state.blurPreviewCenter = null;
  state.blurDepthOverlay = null;
  photoBlurController?.clearCanvasOp?.();
  if (state.blurCompare) {
    const held = state.blurCompare;
    state.blurCompare = null;
    setBlurHoldNote(held, "");
  }
  if (state.refineStroke) state.refineStroke.cancelled = true;
  state.warpStroke = null;
  state.refineStroke = null;
  state.refineMarking = null;
  refineController.cancelStroke();
  state.liquifyHover = null;
  // V3-08/R2：编辑/视图/对照身份变化，作废在途取样请求与未采用的候选。
  state.sampleGuard.reset();
  state.splitDraft = null;
  state.curveSampleTick = null;
  state.curveEditor?.setSampleTick(null);
  state.splitOverlay = null;
  state.sampleMark = null;
  state.sampleMode = null;
  state.lightColorControls?.setSampleCandidate(null, false);
  // UI02：上下文推进前先按原身份取消试用；无 token 也发更高意图的取消。
  await styleController.notifyTrialInvalidated();
  state.localDrag = null;
  state.pendingPointer = null;
  // V3-01 / R1：若刚松手、确认仍在途，先等末值落档再清理上下文。
  await settleBeforeContextChange();
  await cancelGesture().catch(() => {});
  try {
    const out = await invoke("prod_edit_context_bump");
    state.editContext = out.context ?? state.editContext;
    state.editGeneration = out.renderGeneration ?? state.editGeneration;
  } catch {
    // 没有会话或服务不可用时只影响失效判据的严格度，不阻断界面
  }
  state.draft = null;
  syncControlsFrom(state.doc);
}

function selectRegion(id) {
  if (state.selectedRegionId === id) return;
  invalidateContext()
    .then(() => {
      state.selectedRegionId = id;
      syncLocalPanel(current());
      drawOverlay();
      return requestPreview();
    })
    .catch((error) => fail(error?.message || String(error)));
}

/** 右栏：选区列表、当前区数值与三个局部参数；全部从候选文档回读。 */
function syncLocalPanel(doc) {
  const target = doc ?? current();
  // V3-11：手动蒙版列表随文档刷新（面板状态与段替换分离）。
  if (typeof renderMaskPanel === "function") renderMaskPanel();
  const regions = localRegions(target);
  if (!regions.some((region) => region.id === state.selectedRegionId)) {
    state.selectedRegionId = regions.length ? regions[0].id : null;
  }
  regionListEl.replaceChildren(
    ...regions.map((region) => {
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = regionLabel(region, regions.indexOf(region));
      button.dataset.active = region.id === state.selectedRegionId ? "1" : "0";
      button.dataset.enabled = region.enabled === false ? "0" : "1";
      button.addEventListener("click", () => selectRegion(region.id));
      return button;
    }),
  );
  const region = selectedRegion(target);
  const locked = state.compare || state.serviceFrozen;
  const kind = region?.geometry?.kind;
  const has = Boolean(region);
  radialControlsEl.hidden = kind !== "radial";
  brushControlsEl.hidden = state.localTool !== "brush" && kind !== "brush";
  personControlsEl.hidden = state.localTool !== "person";
  // V3-14/2.2：点选物体面板随工具显隐；按钮可用性随候选/命中状态走。
  objectControlsEl.hidden = state.localTool !== "object";
  if (objectControlsEl.hidden === false) {
    const locked = state.compare || state.serviceFrozen;
    const obj = autoController.object;
    const hasDetection = Boolean(obj.detection);
    objectApplyEl.disabled = locked || obj.hit == null;
    objectCancelEl.disabled = locked || !hasDetection;
    objectStatusEl.textContent = obj.detection
      ? `分离出 ${obj.detection.instances.length} 件；已选 ${obj.hit == null ? "无" : `第 ${obj.hit + 1} 件`}。`
      : "点「分离前景实例」后在画面点选；重复点同一处改选。";
  }
  syncAutoPanel();
  skinController.setVisible(state.tool === "gradient" && state.localTool === "skin");
  // V4-17/1：正式「人像」页与旧局部子工具并存；进入正式页时同步当前人物、类别与参数。
  // V4-17/14：手势草稿回执只更新工作副本，不重建人像页控件（避免拖动中丢指针捕获）；确认后再同步。
  if (state.tool === "portrait") {
    if (!state.draft && !state.gesture && !state.gesturePending) portraitWorkspace?.setVisible(true);
  } else {
    portraitWorkspace?.setVisible(false);
  }
  portraitController.setVisible(state.tool === "gradient" && state.localTool === "portrait");
  portraitFeaturesController.setVisible(state.tool === "gradient" && state.localTool === "portrait");
  makeupController.setVisible(state.tool === "gradient" && state.localTool === "makeup");
  refreshDepthBandPanel();
  const warpMode = state.tool === "gradient" && ["warp", "liquify"].includes(state.localTool)
    ? state.localTool : null;
  warpController.setMode(warpMode);
  // V3-17：新自由液化与脸形身形各有独立入口；旧「手动液化」仍指向 warp 控制器。
  const refineTool = state.tool !== "gradient" ? null
    : state.localTool === "refineLiquify" ? "liquify"
      : state.localTool === "bodyShape" ? "shaping" : null;
  panelEl.dataset.refineTool = refineTool ?? "";
  document.getElementById("refine-back-to-crop").hidden = refineTool !== "liquify";
  if (refineTool) refineController.setTab(refineTool);
  refineController.setVisible(!!refineTool);
  for (const btn of document.querySelectorAll("[data-local-tool]")) {
    btn.dataset.active = btn.dataset.localTool === state.localTool ? "1" : "0";
  }
  if (kind === "radial") {
    if (document.activeElement !== radialFeatherEl) {
      radialFeatherEl.value = String(region.geometry.feather ?? 0.5);
    }
    radialFeatherOut.textContent = Number(region.geometry.feather ?? 0.5).toFixed(2);
    radialFeatherEl.disabled = locked || !has;
  }
  regionToggleBtn.disabled = locked || !has;
  regionDeleteBtn.disabled = locked || !has;
  regionResetBtn.disabled = locked || !has;
  regionToggleBtn.textContent = region?.enabled === false ? "启用" : "停用";
  const hints = {
    linear: "在画面上拖出一条渐变；已有线性选区时可拖动两端。",
    radial: "从中心拖出椭圆；拖动轴端点改形状，羽化在下方。",
    brush: "在画面上涂抹；勾选擦除可修边，一次松手是一笔。",
    person: "单人照离线检测；查看覆盖后点「应用」，只改当前方案的人物区。",
    subject: "本机离线选主体。已有区时只查看或修边；重新识别后需明确「替换」。",
    sky: "本机离线选可见天空。可用「反选」把调整转到补集，再在画布加减修边。",
    skin: "先识别皮肤并显式应用；画布点击落祛瑕点，拖动移动，Alt+点击删除。",
    portrait: "选中一人后分别调整肤质、肤色与光影；快速精修需明确采用。",
  };
  localHintEl.textContent = hints[state.localTool] ?? "";
  syncPersonPanel();
  if (localParamControls) {
    for (const control of localParamControls) {
      const value = regionParam(region, control.spec.key);
      if (document.activeElement !== control.input) control.input.value = String(value);
      control.out.textContent = Number(value).toFixed(2);
      control.input.disabled = locked || !has;
    }
  }
  syncSliderVisuals();
  syncLocalContextBar();
  syncCanvasCursor();
}

// ---- C14 人物候选：检测、点选与确认只走服务，不上传蒙版样点 ----

let personDetection = null;
let personMaskBuild = null;

function syncPersonPanel() {
  const locked = state.compare || state.serviceFrozen;
  const detecting = personDetection?.activation === state.activationId;
  const building = personMaskBuild?.activation === state.activationId;
  const candidates = state.person.candidates ?? [];
  const selected = state.person.selected ?? 0;
  const candidate = candidates[selected] ?? null;
  personDetectEl.disabled = locked || detecting || building;
  personApplyEl.disabled = locked || detecting || building || candidates.length !== 1;
  if (!candidates.length) {
    personCandidatesEl.replaceChildren();
  } else {
    // V3-14/2.6：多人候选逐个列出，点选其一作为逐人分区目标。
    personCandidatesEl.replaceChildren(
      ...candidates.map((c, index) => {
        const row = document.createElement("button");
        row.type = "button";
        row.className = "person-candidate";
        row.dataset.active = index === selected ? "1" : "0";
        row.textContent = `人物 ${index + 1} · ${Math.round(c.coverage * 100)}%`;
        row.setAttribute("aria-pressed", String(index === selected));
        row.disabled = detecting || building;
        row.addEventListener("click", () => selectPersonCandidate(index));
        return row;
      }),
    );
  }
  if (personBuildMaskEl) personBuildMaskEl.disabled = locked || detecting || building || !candidate;
  personStatusEl.textContent =
    state.person.status || "检测在设备上离线进行；查看覆盖后点「应用」才会改动照片。";
}

function selectPersonCandidate(index) {
  if (personDetection?.activation === state.activationId || personMaskBuild?.activation === state.activationId) return;
  if (!state.person.candidates?.[index]) return;
  state.person.selected = index;
  syncPersonPanel();
  drawOverlay();
}

async function detectPerson(previous = null) {
  const activation = state.activationId;
  const revision = state.revision;
  const request = { activation };
  personDetection = request;
  const isCurrent = () => personDetection === request && activation === state.activationId && revision === state.revision;
  syncPersonPanel();
  personStatusEl.textContent = "正在本机检测人物候选…";
  try {
    const detected = await invoke("prod_person_detect", { activation });
    if (!isCurrent()) return;
    const candidates = detected?.candidates ?? [];
    const unchanged = previous ? candidates.findIndex((candidate) =>
      ["x0", "y0", "x1", "y1", "coverage"].every((key) => candidate[key] === previous[key])) : -1;
    state.person = {
      candidates,
      key: detected.key,
      revision,
      selected: unchanged >= 0 ? unchanged : 0,
      handle: candidates.length === 1 ? candidates[0].handle : null,
      status: candidates.length === 1
        ? "已找到唯一人物覆盖；查看后点「应用」，或选部位建独立蒙版。"
        : candidates.length > 1
          ? `检出 ${candidates.length} 人；点选一人后选部位建独立蒙版。`
          : "没有可确认的人物覆盖；手工局部工具仍可使用。",
    };
    syncPersonPanel();
    drawOverlay();
  } catch (error) {
    if (!isCurrent()) return;
    const code = String(error?.message ?? error ?? "");
    const messages = {
      "person.no_person": "没有检出人物；可用手工局部工具。",
      "person.multiple_people": "这张照片检出多个人；首版只支持单人照，不自动挑人。",
      "person.invalid_mask": "人物覆盖不可用；请换一张更清晰的单人照或重试。",
      "person.provider_unavailable": "当前系统不支持离线人物检测；手工局部工具仍可用。",
    };
    state.person = { candidates: [], selected: 0, handle: null, status: messages[code] ?? code };
    syncPersonPanel();
  } finally {
    if (personDetection === request) {
      personDetection = null;
      if (activation === state.activationId) syncPersonPanel();
    }
  }
}

async function applyPerson() {
  if (!state.person.handle) return;
  const activation = state.activationId;
  personApplyEl.disabled = true;
  try {
    const confirmed = await invoke("prod_person_confirm", {
      req: {
        handle: state.person.handle,
        exposureEv: 1,
        activation,
      },
    });
    if (activation !== state.activationId || confirmed.revision < state.revision) return;
    state.revision = confirmed.revision;
    state.paintedEdit = null;
    saveStatus.invalidate("confirmation");
    await refreshVariantIdentity();
    const doc = await invoke("prod_document");
    if (activation !== state.activationId || confirmed.revision !== state.revision) return;
    state.doc = doc;
    state.draft = null;
    state.selectedRegionId = confirmed?.region_id ?? null;
    syncControlsFrom(doc);
    status(`已确认人物区（修订 ${confirmed?.revision ?? "?"}）`);
    await refreshStatus();
    await requestPreviewFinal();
    drawOverlay();
  } catch (error) {
    state.person.status = error?.message || String(error);
    syncPersonPanel();
  }
}

/**
 * V3-14/2.6：为选中人物按部位建独立命名蒙版。
 * 服务写出 auto_* 范围对象（只含引用），前端挂 automaticComponent 到新蒙版并提交。
 */
async function buildPersonMask() {
  if (personDetection?.activation === state.activationId || personMaskBuild?.activation === state.activationId) return;
  const index = state.person.selected ?? 0;
  const candidate = state.person.candidates?.[index];
  const part = personPartEl?.value ?? "person";
  if (!candidate) return;
  const activation = state.activationId;
  const pick = state.person;
  if (pick.revision !== state.revision) {
    await detectPerson(candidate);
    status("人物候选已刷新，请核对后建蒙版。");
    return;
  }
  const build = { activation };
  personMaskBuild = build;
  const stillSelected = () => state.activationId === activation
    && state.person === pick && (state.person.selected ?? 0) === index && personPartEl?.value === part;
  syncPersonPanel();
  try {
    let confirmed;
    if (part === "person") {
      confirmed = await invoke("prod_person_range", { req: { handle: candidate.handle, activation }, seen: pick.key });
    } else if (part === "skin") {
      // 先确认该人成 auto_person 对象，拿到稳定 person object_id 再求皮肤。
      const personRef = await invoke("prod_person_range", { req: { handle: candidate.handle, activation }, seen: pick.key });
      if (!stillSelected()) return;
      const skin = await invoke("prod_skin_detect_for", { personId: personRef.object_id });
      if (!stillSelected()) return;
      if (!skin?.key || !skin.candidates?.length) throw new Error(skin?.reason || "没有找到皮肤范围");
      confirmed = await invoke("prod_skin_range", { req: { activation }, seen: skin.key });
    } else {
      // 面部/头发/身体：脸观测自动映射到 S（2.5），按人物候选索引派生。
      confirmed = await invoke("prod_person_part_range", { part, personIndex: index, activation, seen: pick.key });
    }
    if (!stillSelected()) return;
    if (!confirmed?.object_id) throw new Error("没有生成范围对象");
    // V3-17：已确认的人物范围供「脸形与身形」选人建档复用（同一人稳定 entry_id）。
    if (part === "person") state.refinePerson = { activation, personObjectId: confirmed.object_id };

    // 构造新蒙版 + automatic 组件，挂到段（只存引用与规则，不复制轮廓）。
    const seg = state.manualMaskSegment ?? current()?.manual_masks ?? { version: 1, masks: [] };
    const attached = attachAutoMask(seg, confirmed, {
      name: `人物 ${index + 1} · ${part}`,
      selection: part,
      personId: `person-${index + 1}`,
    });
    if (!attached) throw new Error("没有生成范围对象");
    const ctx = readEditorContext();
    await invoke("prod_set_manual_masks", { segmentJson: JSON.stringify(attached.segment), activation: ctx.activationId });
    state.manualMaskSegment = attached.segment;
    await commitNewMaskBaseline();
    if (!stillSelected()) return;
    maskPanel.selectMask(attached.maskId);
    canvasModes.enterMaskDraw(attached.maskId);
    renderMaskPanel();
    status(`已为人物 ${index + 1} 建立「${part}」蒙版。`);
    refreshMaskOverlay();
    requestPreview();
    // 提交会使服务的人物候选代次失效。刷新同图候选后才能继续选下一人。
    if (state.tool === "gradient" && state.localTool === "person") await detectPerson(candidate);
  } catch (error) {
    if (stillSelected()) status(error?.message ?? String(error));
  } finally {
    if (personMaskBuild === build) {
      personMaskBuild = null;
      if (activation === state.activationId) syncPersonPanel();
    }
  }
}

personBuildMaskEl?.addEventListener("click", () => {
  buildPersonMask().catch((error) => status(error?.message ?? String(error)));
});

const autoController = createAutoMaskController({
  invoke,
  current,
  status: (text) => status(text),
  applyPatches: (patches, options) => applyPatches(patches, options),
});

// V3-14/2.4：深度区间选择。刷新函数在此处定义，controller 回调引用它。
function refreshDepthBandPanel() {
  const active = state.tool === "gradient" && state.localTool === "depth";
  if (depthBandBoxEl) depthBandBoxEl.hidden = !active;
  if (!active) return;
  const rule = depthBandController.rule();
  const target = depthMaskTarget();
  const locked = state.compare || state.serviceFrozen || depthBandController.state.busy;
  if (depthBandHintEl) depthBandHintEl.textContent = depthBandController.hint();
  if (depthBandRuleEl) depthBandRuleEl.hidden = !rule;
  if (depthBandEstimateEl) depthBandEstimateEl.disabled = locked;
  if (depthBandApplyEl) depthBandApplyEl.disabled = locked || !depthBandUsable(rule) || !target;
  const stored = storedDepthRule();
  depthBandRestoreEl.hidden = !stored;
  depthBandRestoreEl.disabled = locked || !depthBandController.state.candidate;
  if (depthBandCancelEl) depthBandCancelEl.disabled = !depthBandController.state.busy && !depthBandController.state.candidate;
  if (rule) {
    for (const input of depthBandInputs) {
      const value = rule[input.dataset.depthRule];
      input.value = String(value);
      input.nextElementSibling.value = value.toFixed(2);
      input.disabled = locked;
    }
    depthBandActionEl.disabled = locked;
    if (!target) depthBandHintEl.textContent = "先在命名蒙版列表选择可用的目标；重算要求有一个深度组成区。";
    else if (!depthBandUsable(rule)) depthBandHintEl.textContent = "请拉开远端和近端的距离。";
  }
}

function depthMaskTarget() {
  const action = depthBandActionEl?.value ?? "new";
  if (action === "new") return { action };
  const targetMaskId = maskPanel.state.selectedMaskId;
  const segment = state.manualMaskSegment ?? current()?.manual_masks;
  const mask = segment?.masks.find((item) => item.id === targetMaskId);
  if (!mask) return null;
  if (action !== "replace") return { action, targetMaskId, blend: action };
  // V4-16/7：重算按稳定组成区 ID 定位（仅用户明确选中的深度组成区）。
  const chosen = state.selectedComponentId != null
    ? mask.components.find((item) => item.id === state.selectedComponentId && item.geometry?.selection === "depth")
    : null;
  return chosen ? { action, targetMaskId, replaceComponentId: chosen.id } : null;
}

function storedDepthRule() {
  const segment = state.manualMaskSegment ?? current()?.manual_masks;
  const mask = segment?.masks.find((item) => item.id === maskPanel.state.selectedMaskId);
  if (!mask) return null;
  const chosen = state.selectedComponentId != null
    ? mask.components.find((item) => item.id === state.selectedComponentId && item.geometry?.selection === "depth")
    : null;
  const fallback = mask.components.filter((item) => item.geometry?.selection === "depth");
  const depth = chosen ?? (fallback.length === 1 ? fallback[0] : null);
  if (!depth) return null;
  try {
    const rule = JSON.parse(depth.geometry.rule);
    return depthBandUsable(rule) ? rule : null;
  } catch {
    return null;
  }
}

const depthBandController = createDepthBandController({
  invoke,
  activation: () => readEditorContext().activationId,
  status: (text) => status(text),
  refresh: () => refreshDepthBandPanel(),
});

depthBandEstimateEl?.addEventListener("click", () => {
  void depthBandController.estimate().catch((error) => fail(error?.message ?? String(error)));
});
depthBandActionEl?.addEventListener("change", refreshDepthBandPanel);
depthBandRestoreEl.addEventListener("click", () => {
  depthBandActionEl.value = "replace";
  depthBandController.restore(storedDepthRule());
});
for (const input of depthBandInputs) {
  input.addEventListener("input", () => depthBandController.setRuleValue(input.dataset.depthRule, input.valueAsNumber));
}
let reviewingDepth = false;
depthBandApplyEl?.addEventListener("click", async () => {
  if (reviewingDepth) return;
  const activation = state.activationId;
  const revision = state.revision;
  const target = depthMaskTarget();
  const rule = depthBandController.rule();
  const seen = depthBandController.state.candidate?.key;
  if (!target || !depthBandUsable(rule) || !seen) return;
  reviewingDepth = true;
  depthBandApplyEl.disabled = true;
  try {
    const segmentNow = () => state.manualMaskSegment ?? current()?.manual_masks;
    const baseline = segmentNow();
    const seg = baseline ?? { version: 1, masks: [] };
    const { low, high, soft_low, soft_high } = rule;
    const options = { ...target, name: "深度区间", selection: "depth", rule: JSON.stringify({ low, high, soft_low, soft_high }) };
    const preview = attachAutoMask(seg, { object_id: "preview-auto-range" }, options);
    if (!preview) throw new Error("无法生成深度覆盖");
    const stillCurrent = () => activation === state.activationId && revision === state.revision
      && depthBandActionEl.value === target.action && baseline === segmentNow()
      && state.tool === "gradient" && state.localTool === "depth"
      && (target.targetMaskId == null || target.targetMaskId === maskPanel.state.selectedMaskId);
    const mask = preview.segment.masks.find((entry) => entry.id === preview.maskId);
    const pair = await invoke("prod_auto_depth_preview", {
      req: depthRangeRequest(rule, seen), mask, activation, revision,
    });
    if (!stillCurrent() || depthBandController.rule() !== rule || !(await reviewAutoCoverage(pair))
        || !stillCurrent() || depthBandController.rule() !== rule) return;
    const confirmed = await depthBandController.confirm();
    if (!confirmed?.object_id || activation !== state.activationId || revision !== state.revision
        || state.tool !== "gradient" || state.localTool !== "depth"
        || (target.targetMaskId != null && target.targetMaskId !== maskPanel.state.selectedMaskId)) return;
    const attached = attachAutoMask(seg, confirmed, options);
    if (!attached) throw new Error("没有生成深度范围");
    const ctx = readEditorContext();
    await invoke("prod_set_manual_masks", {
      segmentJson: JSON.stringify(attached.segment),
      activation: ctx.activationId,
    });
    state.manualMaskSegment = attached.segment;
    const depthMask = attached.segment.masks.find((maskEntry) => maskEntry.id === attached.maskId);
    const depthComponent = options.replaceComponentId ?? depthMask?.components.at(-1)?.id ?? null;
    if (depthComponent != null) state.selectedComponentId = depthComponent;
    await commitNewMaskBaseline();
    maskPanel.selectMask(attached.maskId);
    canvasModes.enterMaskDraw(attached.maskId);
    renderMaskPanel();
    refreshMaskOverlay();
    requestPreview();
    syncLocalPanel(current());
    status(target.action === "new" ? "已建立「深度区间」蒙版。" : "已将深度区间应用到所选蒙版。");
  } catch (error) {
    fail(error?.message ?? String(error));
  } finally {
    reviewingDepth = false;
    refreshDepthBandPanel();
  }
});
depthBandCancelEl?.addEventListener("click", () => {
  void depthBandController.cancel().catch((error) => fail(error?.message ?? String(error)));
});

// V3-14/3.3：双覆盖对照。两个小 canvas 直接按服务网格尺寸画 RGBA，不仿射到原画布。
function drawCompareOverlay(slot, out) {
  const canvas = slot === 0 ? maskCompareLeftCanvas : maskCompareRightCanvas;
  drawCoverageCanvas(canvas, out);
}

function drawCoverageCanvas(canvas, out) {
  if (!canvas) return;
  const data = imageDataFromOverlay(canvas.getContext("2d"), out);
  canvas.width = data?.width ?? 1;
  canvas.height = data?.height ?? 1;
  const ctx = canvas.getContext("2d");
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  if (data) ctx.putImageData(data, 0, 0);
}

const autoCoverageDialog = document.getElementById("auto-coverage-dialog");
const autoCoverageAdopt = document.getElementById("auto-coverage-adopt");
const autoCoverageClose = document.getElementById("auto-coverage-close");

function reviewAutoCoverage(pair) {
  drawCoverageCanvas(document.getElementById("auto-coverage-before"), pair.before);
  drawCoverageCanvas(document.getElementById("auto-coverage-after"), pair.after);
  return new Promise((resolve) => {
    const finish = (adopt) => {
      autoCoverageAdopt.onclick = null;
      autoCoverageClose.onclick = null;
      autoCoverageDialog.hidden = true;
      closeTopLayer(autoCoverageDialog);
      resolve(adopt);
    };
    autoCoverageClose.onclick = () => finish(false);
    autoCoverageAdopt.onclick = () => finish(true);
    autoCoverageDialog.hidden = false;
    openTopLayer(autoCoverageDialog, autoCoverageClose, () => finish(false));
  });
}

function renderCompareOptions(controller) {
  const fill = (select, chosen) => {
    if (!select) return;
    select.replaceChildren(...controller.state.options.map((m) => {
      const opt = document.createElement("option");
      opt.value = String(m.id);
      opt.textContent = m.name;
      return opt;
    }));
    if (chosen != null) select.value = String(chosen);
  };
  fill(maskCompareLeftEl, controller.state.left);
  fill(maskCompareRightEl, controller.state.right);
}

const maskCompareController = createMaskCompareController({
  invoke,
  document,
  getMasks: () => state.manualMaskSegment?.masks ?? current()?.manual_masks?.masks ?? [],
  onOverlay: (slot, out) => drawCompareOverlay(slot, out),
  onStatus: (text) => { if (maskCompareStatusEl) maskCompareStatusEl.textContent = text; },
  onOpen: (vm) => {
    renderCompareOptions(maskCompareController);
    if (maskCompareStatusEl) maskCompareStatusEl.textContent = "";
    maskCompareDialogEl.hidden = false;
    openTopLayer(maskCompareDialogEl, maskCompareLeftEl, () => maskCompareClose());
  },
  onClose: () => { maskCompareDialogEl.hidden = true; closeTopLayer(maskCompareDialogEl); },
});

function maskCompareClose() { maskCompareController.close(); }
maskCompareOpenEl?.addEventListener("click", () => maskCompareController.open());
document.getElementById("mask-compare-close")?.addEventListener("click", maskCompareClose);
maskCompareLeftEl?.addEventListener("change", () => {
  maskCompareController.setSlot(0, Number(maskCompareLeftEl.value));
});
maskCompareRightEl?.addEventListener("change", () => {
  maskCompareController.setSlot(1, Number(maskCompareRightEl.value));
});

async function refreshAutoStatus(kind) {
  if (!isAutoKind(kind)) return;
  try {
    const statuses = await invoke("prod_auto_status");
    const found = statuses.find((entry) => entry.kind === kind);
    if (found && found.reason !== "ok" && found.reason !== "inactive") {
      autoStatusEl.textContent = `选区附件不可用（${found.reason}）：可停用，或用「本机识别」后明确替换；不等待准确帧。`;
      autoInvertEl.disabled = false;
    }
  } catch {
    // 状态是提示，不能拦住停用／重选入口。
  }
}

function namedAutoKind() {
  return state.localTool === "background" ? "subject" : state.localTool;
}

async function detectAuto() {
  const kind = namedAutoKind();
  if (!isAutoKind(kind)) return;
  autoController.setKind(kind);
  status(`${kind === "subject" ? "主体" : "天空"}识别在本机进行…`);
  await autoController.detect(kind);
  syncAutoPanel();
}

async function applyAuto(replace) {
  if (!replace) {
    await applyNamedAuto();
    return;
  }
  const confirmed = await autoController.apply(true);
  if (!confirmed) return;
  state.revision = confirmed.revision;
  state.doc = await invoke("prod_document");
  state.draft = null;
  state.selectedRegionId = confirmed.region_id;
  syncLocalPanel(current());
  scheduleOverlay();
  requestPreview();
}

/** V4-16/7：只认用户明确点选的同类自动组成区；不再猜「唯一同类项」。 */
function selectedAutoComponent(selection, segment = null) {
  const maskId = maskPanel.state.selectedMaskId;
  const seg = segment ?? state.manualMaskSegment ?? current()?.manual_masks;
  const mask = (seg?.masks ?? []).find((m) => m.id === maskId);
  if (!mask || state.selectedComponentId == null) return null;
  const component = (mask.components ?? []).find((c) => c.id === state.selectedComponentId);
  if (!component || component.geometry?.kind !== "automatic") return null;
  if (component.geometry.selection !== selection) return null;
  return component;
}

async function applyNamedAuto() {
  const selection = state.localTool;
  const activation = state.activationId;
  const revision = state.revision;
  const candidate = autoController.candidate();
  if (!candidate) return;
  const action = document.getElementById("auto-mask-action").value;
  const targetMaskId = action === "new" ? null : maskPanel.state.selectedMaskId;
  const currentSegment = () => state.manualMaskSegment ?? current()?.manual_masks;
  const baseline = currentSegment();
  const segment = baseline ?? { version: 1, masks: [] };
  const target = segment.masks.find((mask) => mask.id === targetMaskId);
  if (action !== "new" && !target) throw new Error("请先选中一张蒙版");
  const targetComponent = action === "replace" ? selectedAutoComponent(selection, segment) : null;
  if (action === "replace" && !targetComponent) {
    throw new Error("先在蒙版列表点选要重算的同类自动组成区（无选中项时不猜默认项）");
  }
  const options = {
    name: ({ subject: "主体", background: "背景", sky: "天空" })[selection],
    selection, targetMaskId, blend: action === "subtract" || action === "intersect" ? action : "add",
    replaceComponentId: targetComponent?.id,
  };
  const stillCurrent = () => activation === state.activationId && revision === state.revision
    && state.tool === "gradient" && selection === state.localTool && baseline === currentSegment()
    && autoController.candidate() === candidate
    && action === document.getElementById("auto-mask-action").value
    && (targetMaskId == null || targetMaskId === maskPanel.state.selectedMaskId)
    && (action !== "replace" || selectedAutoComponent(selection, currentSegment())?.id === targetComponent.id);
  const preview = attachAutoMask(segment, { object_id: "preview-auto-range" }, options);
  if (!preview) throw new Error("无法生成候选覆盖");
  const mask = preview.segment.masks.find((item) => item.id === preview.maskId);
  const pair = await invoke("prod_auto_range_preview", {
    req: { selection, candidateId: candidate.candidate_id, activation, revision, mask },
  });
  if (!stillCurrent() || !(await reviewAutoCoverage(pair)) || !stillCurrent()) return;
  const confirmed = await invoke("prod_auto_range_confirm", {
    selection, candidateId: candidate.candidate_id, activation,
  });
  if (!stillCurrent()) return;
  const attached = attachAutoMask(segment, confirmed, options);
  if (!attached) throw new Error("无法应用候选范围");
  await invoke("prod_set_manual_masks", { segmentJson: JSON.stringify(attached.segment), activation });
  if (activation !== state.activationId) return;
  state.manualMaskSegment = attached.segment;
  const attachedMask = attached.segment.masks.find((mask) => mask.id === attached.maskId);
  const adoptedComponent = options.replaceComponentId != null
    ? options.replaceComponentId
    : attachedMask?.components.at(-1)?.id ?? null;
  if (adoptedComponent != null) state.selectedComponentId = adoptedComponent;
  await commitNewMaskBaseline();
  maskPanel.selectMask(attached.maskId);
  canvasModes.enterMaskDraw(attached.maskId);
  await autoController.cancel();
  syncLocalPanel(current());
  refreshMaskOverlay();
  void requestPreview().catch((error) => fail(error?.message || String(error)));
  status(options.replaceComponentId != null
    ? `已重算组成区 #${options.replaceComponentId}；保留原修正、保护与局部参数（可一步撤销）。`
    : `已加入自动选区到蒙版 #${attached.maskId}（可一步撤销）。`);
}

function syncAutoPanel() {
  const visible = state.tool === "gradient" && isAutoKind(namedAutoKind());
  autoControlsEl.hidden = !visible;
  if (!visible) return;
  const kind = namedAutoKind();
  autoController.setKind(kind);
  const candidate = autoController.candidate();
  const existing = autoController.existingRegion();
  const locked = state.compare || state.serviceFrozen;
  autoDetectEl.disabled = locked;
  autoDetectEl.textContent = state.localTool === "background" ? "识别背景" : kind === "subject" ? "识别主体" : "识别天空";
  const action = document.getElementById("auto-mask-action")?.value ?? "new";
  const replaceReady = action !== "replace" || Boolean(selectedAutoComponent(state.localTool));
  autoApplyEl.disabled = locked || !candidate || autoController.state.busy || !replaceReady;
  autoApplyEl.title = replaceReady ? "" : "先在蒙版列表点选要重算的同类自动组成区";
  autoReplaceEl.hidden = state.localTool === "background" || !existing;
  autoReplaceEl.disabled = locked || !candidate || !existing;
  autoCancelEl.disabled = locked || !candidate;
  autoInvertEl.hidden = state.localTool === "background" || !existing;
  autoInvertEl.disabled = locked || !existing;
  paintCandidatePreview(autoPreviewEl, candidate);
  autoStatusEl.textContent = autoController.message();
  brushControlsEl.hidden = !existing;
  void refreshAutoStatus(kind);
}

document.getElementById("auto-mask-action")?.addEventListener("change", () => syncAutoPanel());
autoDetectEl.addEventListener("click", () => detectAuto().catch((error) => fail(error?.message || String(error))));
autoApplyEl.addEventListener("click", async () => {
  autoApplyEl.disabled = true;
  try {
    await applyAuto(false);
  } catch (error) {
    fail(error?.message || String(error));
  } finally {
    syncAutoPanel();
  }
});
autoReplaceEl.addEventListener("click", () => applyAuto(true).catch((error) => fail(error?.message || String(error))));
autoCancelEl.addEventListener("click", () => { autoController.cancel().finally(syncAutoPanel); });
autoInvertEl.addEventListener("click", () => autoController.invert()
  .then(() => { syncLocalPanel(current()); requestPreview(); })
  .catch((error) => fail(error?.message || String(error))));

// V3-14/2.2 点选物体按钮。
objectDetectEl?.addEventListener("click", () => {
  void autoController.detectObjects().finally(() => syncLocalPanel(current()));
});
/**
 * V3-14/2.2：确认点选物体后把 auto_object 范围对象挂到新命名蒙版
 * （与 buildPersonMask 共用 attachAutoMask，只存引用不复制轮廓）。
 */
async function buildObjectMask() {
  const confirmed = await autoController.confirmObject();
  if (!confirmed?.object_id) return;
  const seg = state.manualMaskSegment ?? current()?.manual_masks ?? { version: 1, masks: [] };
  const attached = attachAutoMask(seg, confirmed, { name: "点选物体", selection: "object" });
  if (!attached) return;
  const ctx = readEditorContext();
  await invoke("prod_set_manual_masks", { segmentJson: JSON.stringify(attached.segment), activation: ctx.activationId });
  state.manualMaskSegment = attached.segment;
  const objectMask = attached.segment.masks.find((mask) => mask.id === attached.maskId);
  const objectComponent = objectMask?.components.at(-1)?.id ?? null;
  if (objectComponent != null) state.selectedComponentId = objectComponent;
  await commitNewMaskBaseline();
  maskPanel.selectMask(attached.maskId);
  canvasModes.enterMaskDraw(attached.maskId);
  renderMaskPanel();
  status("已为点选物体建立命名蒙版。");
  refreshMaskOverlay();
  requestPreview();
}

objectApplyEl?.addEventListener("click", () => {
  void refreshVariantIdentity()
    .then(() => buildObjectMask())
    .then(() => { syncLocalPanel(current()); })
    .catch((error) => fail(error?.message || String(error)));
});
objectCancelEl?.addEventListener("click", () => {
  autoController.cancelObjects();
  syncLocalPanel(current());
});

personDetectEl.addEventListener("click", () => { void detectPerson(); });
personApplyEl.addEventListener("click", applyPerson);

// ---- C08 修补工具：标记、选中、半径与删除；几何一律存 S 坐标 ----

/** 当前选中的修补点（没有则 `null`）。 */
function selectedSpot(doc) {
  const spots = repairSpots(doc ?? current());
  return spots.find((spot) => spot.id === state.repair.selectedId) ?? null;
}

/** 选中一个修补点；只改界面状态，不产生修订。 */
function selectSpot(id) {
  // V4-16：选中旧圆点即把「指定取样／重新查找」目标切到该项。
  state.repair.selectedId = id;
  state.sampledRepair.pickTarget = id;
  state.sampledRepair.selectedId = null;
  if (state.sampledRepair.pendingCandidate) void cancelRepairCandidate(false);
  syncRepairPanel(current());
  syncRepairCandidateUi();
  drawOverlay();
}

// ---- V4-16/1：修复面板共用参数行（半径、强度） ----
let repairParamRows = new Map();

const REPAIR_PARAM_ITEMS = [
  { key: "radius", label: "半径", min: 3, max: 64, step: 1, default: 12, unit: "raw" },
  { key: "strength", label: "强度", min: 0, max: 1000, step: 10, default: 1000, unit: "percent" },
];

function buildRepairParams() {
  if (!repairParamsEl || repairParamRows.size) return;
  for (const item of REPAIR_PARAM_ITEMS) {
    const row = createParamRow(document, item, {
      onInput: (key, value) => {
        if (key === "radius") state.sampledRepair.radius = clampBrushRadius(value);
        else if (key === "strength") state.sampledRepair.strength = clampStrength(value / 1000);
        syncRepairContextBar();
      },
      onInvalid: (_key, message) => {
        if (repairHintEl) repairHintEl.textContent = message;
      },
      onBind: (input) => {
        const commit = () => {
          const key = input.dataset.param;
          const value = Number(input.value);
          if (key === "radius") {
            state.sampledRepair.radius = clampBrushRadius(value);
            void applyRepairRadius(value).catch((error) => fail(error?.message || String(error)));
          } else if (key === "strength") {
            void applySampledStrength(value / 10).catch((error) => fail(error?.message || String(error)));
          }
        };
        input.addEventListener("change", commit);
        return () => input.removeEventListener("change", commit);
      },
    });
    repairParamRows.set(item.key, row);
    repairParamsEl.append(row.row);
  }
}
buildRepairParams();

/**
 * 修补工具的面板同步：列表、选中、半径与删除。
 *
 * 半径一处两用：选中点时改该点，未选中时只改**下一个**点的默认值。
 */
function syncRepairPanel(doc) {
  const target = doc ?? current();
  const spots = repairSpots(target);
  if (!spots.some((spot) => spot.id === state.repair.selectedId)) {
    state.repair.selectedId = spots.length ? spots[0].id : null;
  }
  repairListEl.replaceChildren(
    ...spots.map((spot, index) => {
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = spotLabel(spot, index);
      button.dataset.active = spot.id === state.repair.selectedId ? "1" : "0";
      button.addEventListener("click", () => selectSpot(spot.id));
      return button;
    }),
  );
  const spot = selectedSpot(target);
  const locked = state.compare || state.serviceFrozen;
  const sampled = selectedSampledItem(target);
  const radius = spot
    ? clampRadius(spot.radius)
    : (sampled && sampled.entry !== "legacy" ? clampBrushRadius(state.sampledRepair.radius) : state.repair.radius);
  const radiusRow = repairParamRows.get("radius");
  if (radiusRow) {
    if (document.activeElement !== radiusRow.input && document.activeElement !== radiusRow.number) {
      radiusRow.setValue(radius);
    }
    radiusRow.setDisabled(locked);
    radiusRow.input.title = spot ? `修改 #${spot.id} 的半径` : "下一笔修复的半径";
  }
  repairDeleteBtn.disabled = locked || !spot;
  repairHintEl.textContent = spot
    ? `已选 #${spot.id}：拖动标记可移点，右侧改半径，删除按钮移除该点。`
    : repairToolHint(state.sampledRepair.tool);
  // V3-12：同步四种工具、取样修复列表与选中项控件。
  syncSampledRepairPanel(target);
}

/** 半径改动：选中点改该点，否则改下一个点的默认值。 */
async function applyRepairRadius(value) {
  const radius = clampRadius(value);
  state.repair.radius = radius;
  state.sampledRepair.radius = clampBrushRadius(value);
  const spot = selectedSpot();
  if (!spot) {
    syncRepairPanel(current());
    return;
  }
  await applyPatches([spotPatch({ ...spot, radius })], { commit: true });
}

/** 删除选中的修补点。 */
async function deleteSelectedSpot() {
  const spot = selectedSpot();
  if (!spot) return;
  await applyPatches([spotRemovePatch(spot.id)], { commit: true });
  state.repair.selectedId = null;
}

repairDeleteBtn.addEventListener("click", async () => {
  try {
    await deleteSelectedSpot();
  } catch (error) {
    fail(error?.message || String(error));
  }
});

// ---------- V3-12 取样修复面板 ----------

/** 当前选中的取样修复项。兼容项（legacy）也进列表，但不可换源。 */
function selectedSampledItem(doc = current()) {
  const items = segmentItems(doc);
  return items.find((item) => Number(item.id) === Number(state.sampledRepair.selectedId)) ?? null;
}

/** 把整段经账本提交（一次手势一步）；`null` 表示移除整段。 */
async function commitSampledSegment(segment) {
  await applyPatches([segmentPatch(segment)], { commit: true });
  state.sampledRepair.selectedId = null;
  syncRepairPanel(current());
}

/** 同步四种工具按钮、修复列表与选中项控件。 */
function syncSampledRepairPanel(doc) {
  const items = segmentItems(doc ?? current());
  const sr = state.sampledRepair;
  if (!items.some((item) => Number(item.id) === Number(sr.selectedId))) {
    sr.selectedId = items.length ? Number(items[0].id) : null;
  }
  // 改选后到达的候选或未采用换源不再适用：先取消旧候选动作。
  if (sr.pendingCandidate && Number(sr.pendingCandidate.targetId) !== Number(sr.selectedId)
    && !sr.candidateBusy) {
    void cancelRepairCandidate(false);
  }
  // V4-16/2：选中项变化立即反映到画布模式，等待中的取源在改选后作废。
  canvasModes.setRepairSelection(sr.selectedId ?? null);
  // V3-14/3.4：借用按钮仅在选中修复项且有选中蒙版时可用。
  if (sampledBorrowBtn) {
    sampledBorrowBtn.disabled = !sr.selectedId || maskPanel.state.selectedMaskId == null
      || state.compare || state.serviceFrozen;
  }
  if (repairToolsEl) {
    for (const btn of repairToolsEl.querySelectorAll("[data-repair-tool]")) {
      btn.setAttribute("aria-pressed", btn.dataset.repairTool === sr.tool ? "true" : "false");
    }
  }
  if (sampledListEl) {
    sampledListEl.replaceChildren(
      ...items.map((item, index) => {
        const button = document.createElement("button");
        button.type = "button";
        button.textContent = repairLabel(item, index);
        button.dataset.active = Number(item.id) === Number(sr.selectedId) ? "1" : "0";
        button.addEventListener("click", () => {
          sr.selectedId = Number(item.id);
          sr.pickTarget = Number(item.id);
          state.repair.selectedId = null;
          syncRepairPanel(current());
          syncCanvasCursor();
          syncRepairCandidateUi();
          drawOverlay();
        });
        return button;
      }),
    );
  }
  const selected = selectedSampledItem(doc ?? current());
  const locked = state.compare || state.serviceFrozen;
  const editable = Boolean(selected && selected.entry !== "legacy" && !locked);
  const strength = clampStrength(selected && selected.entry !== "legacy" ? selected.strength : sr.strength);
  const strengthRow = repairParamRows.get("strength");
  if (strengthRow) {
    if (document.activeElement !== strengthRow.input && document.activeElement !== strengthRow.number) {
      strengthRow.setValue(Math.round(strength * 1000));
    }
    strengthRow.setDisabled(!selected || selected.entry === "legacy" || locked);
    strengthRow.input.title = selected && selected.entry !== "legacy" ? `修改 #${selected.id} 的强度` : "下一处修复的强度";
  }
  if (sampledToggleBtn) sampledToggleBtn.disabled = !editable;
  if (sampledDeleteBtn) sampledDeleteBtn.disabled = !editable;
  const modes = canvasModes.snapshot();
  const pickTarget = repairPickTargetItem(doc ?? current());
  const pickLabel = pickTarget
    ? (pickTarget.item ? repairLabel(pickTarget.item, 0) : (pickTarget.spot ? spotLabel(pickTarget.spot, 0) : `#${pickTarget.id}`))
    : null;
  if (sampledSourceBtn) {
    sampledSourceBtn.disabled = locked;
    sampledSourceBtn.setAttribute("aria-pressed", modes.repairSourcePick != null ? "true" : "false");
    sampledSourceBtn.textContent = modes.repairSourcePick != null ? "取消取源" : "指定取样";
    sampledSourceBtn.title = pickLabel
      ? `为 ${pickLabel} 指定/更换取样来源`
      : "为下一处修复指定取样（也可按住 Option 在画面点取）";
  }
  const canRelocate = Boolean(pickTarget && !locked);
  if (sampledRelocateBtn) {
    sampledRelocateBtn.disabled = !canRelocate;
    sampledRelocateBtn.title = canRelocate
      ? `为 ${pickLabel} 重新查找来源`
      : "先选中一处修复（含旧圆点）再重新查找";
  }
  if (sampledProtectBtn) {
    const canProtect = Boolean(selected && selected.entry !== "legacy" && pickTarget && pickTarget.id === Number(selected.id) && !locked);
    sampledProtectBtn.disabled = !canProtect;
    sampledProtectBtn.setAttribute("aria-pressed", String(modes.repairProtection));
    sampledProtectBtn.textContent = modes.repairProtection ? "退出保护画笔" : "绘制保护";
    sampledProtectBtn.title = canProtect
      ? "在画面上补画或擦除所选修复的保护范围"
      : "先选中一处可编辑的取样修复（旧圆点需先换源）";
  }
  syncRepairCandidateUi();
  syncRepairContextBar();
}

/** 修复工具的就近指引：仿制仅在缺源时要求先取源。 */
function repairToolHint(kind, sr = state.sampledRepair) {
  if (kind === TOOL_KINDS.clone) {
    return sr.cloneSource || sr.cloneOffset
      ? "仿制：在目标处落笔，来源随偏移成对移动；重新指定取样可更新偏移。"
      : "先「指定取样」（或按住 Option 点取），再在目标处落笔；未取源不会生成修复。";
  }
  const hints = {
    point: "在瑕疵上点一下：默认就近选源，也可先「指定取样」。",
    brush: "沿杂线绘制：一笔共用一个偏移，松手确认。",
    area: "在画面圈选区域，松手后自动找源；可再换源或重新查找。",
  };
  return hints[kind] ?? "";
}

/** 选中工具：只改界面状态，不修改照片；从「下一处」开始并清掉旧取源/候选。 */
function selectRepairTool(kind) {
  if (!TOOL_KINDS[kind]) return;
  const sr = state.sampledRepair;
  if (sr.pendingCandidate) void cancelRepairCandidate(false);
  canvasModes.setRepairTool(kind);
  sr.tool = kind;
  sr.pickTarget = "next";
  sr.pendingSource = null;
  sr.cloneSource = null;
  sr.cloneOffset = null;
  if (repairHintEl) repairHintEl.textContent = repairToolHint(kind, sr);
  syncRepairPanel(current());
  syncCanvasCursor();
  drawOverlay();
}

if (repairToolsEl) {
  repairToolsEl.addEventListener("click", (event) => {
    const btn = event.target.closest("[data-repair-tool]");
    if (btn) selectRepairTool(btn.dataset.repairTool);
  });
}

/** 强度改动：选中项改该项强度，否则改下一处的默认值。 */
async function applySampledStrength(value) {
  const strength = clampStrength(Number(value) / 100);
  const sr = state.sampledRepair;
  sr.strength = strength;
  const selected = selectedSampledItem();
  if (!selected || selected.entry === "legacy") {
    syncRepairPanel(current());
    return;
  }
  const items = currentSampledItems();
  const next = { ...selected, strength };
  replaceItemMut(items, next);
  await commitSampledSegment(makeSegment(items));
}

/** 就地替换（复用纯函数语义，但避免再导入 replaceItem 的不可变约定）。 */
function replaceItemMut(items, item) {
  const index = items.findIndex((entry) => Number(entry?.id) === Number(item.id));
  if (index >= 0) items[index] = item;
}

/** 暂停／恢复选中修复。 */
async function toggleSelectedSampled() {
  const selected = selectedSampledItem();
  if (!selected || selected.entry === "legacy") return;
  const items = currentSampledItems();
  toggleItem(items, selected.id, selected.enabled === false);
  await commitSampledSegment(makeSegment(items));
}

/** 删除选中修复。 */
async function deleteSelectedSampled() {
  const selected = selectedSampledItem();
  if (!selected) return;
  const items = currentSampledItems();
  removeItem(items, selected.id);
  await commitSampledSegment(items.length ? makeSegment(items) : null);
}

if (sampledToggleBtn) {
  sampledToggleBtn.addEventListener("click", async () => {
    try {
      await toggleSelectedSampled();
    } catch (error) {
      fail(error?.message || String(error));
    }
  });
}
if (sampledMarkersBtn) {
  sampledMarkersBtn.addEventListener("click", () => {
    const hidden = !state.sampledRepair.markersHidden;
    state.sampledRepair.markersHidden = hidden;
    sampledMarkersBtn.setAttribute("aria-pressed", hidden ? "true" : "false");
    sampledMarkersBtn.textContent = hidden ? "显示标记" : "隐藏标记";
    drawOverlay();
  });
}
// V3-14/3.4：从选中命名蒙版借用范围到当前修复项（复制引用，不改原蒙版）。
if (sampledBorrowBtn) {
  sampledBorrowBtn.addEventListener("click", async () => {
    const repairId = state.sampledRepair.selectedId;
    const maskId = maskPanel.state.selectedMaskId;
    if (repairId == null || maskId == null) {
      status("先选中一处修复和一个命名蒙版");
      return;
    }
    const seg = state.manualMaskSegment ?? current()?.manual_masks;
    const mask = (seg?.masks ?? []).find((m) => m.id === maskId);
    const items = currentSampledItems();
    const index = items.findIndex((item) => item.id === repairId);
    if (!mask || index < 0) {
      status("修复项或蒙版已不存在");
      return;
    }
    const activation = state.activationId;
    try {
      const reference = await invoke("prod_freeze_mask_for_repair", { maskId, activation });
      if (activation !== state.activationId || repairId !== state.sampledRepair.selectedId) return;
      const cover = { object_id: reference.object_id, develop_prefix: reference.develop_prefix };
      const property = document.getElementById("sampled-borrow-mode")?.value === "protection"
        ? "protection_cover" : "boundary";
      const next = currentSampledItems();
      const activeIndex = next.findIndex((item) => item.id === repairId);
      if (activeIndex < 0) return;
      next[activeIndex] = { ...next[activeIndex], [property]: cover };
      await commitSampledSegment(makeSegment(next));
      status(`已从蒙版「${mask.name}」借用范围到修复项。`);
    } catch (error) {
      fail(error?.message ?? String(error));
    }
  });
}
if (sampledDeleteBtn) {
  sampledDeleteBtn.addEventListener("click", async () => {
    try {
      await deleteSelectedSampled();
    } catch (error) {
      fail(error?.message || String(error));
    }
  });
}

// ---------- V4-16/8–11：修复来源、候选预览、保护画笔与按序队列 ----------

const MAX_PENDING_REPAIR_STROKES = 8;

function stripRepairEntry(item) {
  const { entry, ...rest } = item ?? {};
  return rest;
}

function legacySpotFromEntry(item) {
  return { id: Number(item.id), center: { x: item.center.x, y: item.center.y }, radius: item.radius };
}

function legacyTemplateItem(spot) {
  const center = { x: spot.center.x, y: spot.center.y };
  return {
    id: Number(spot.id),
    kind: "point",
    enabled: true,
    strength: 1,
    algorithm_version: 1,
    target: { kind: "circle", center: { ...center }, radius: Math.max(1, Number(spot.radius) || 12), feather: 0.4 },
    target_refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] },
    protection: null,
    target_anchor: { ...center },
    source_anchor: { ...center },
    source_mode: "manual",
    range_refs: [],
  };
}

/** 当前「指定取样／重新查找」目标：下一处或既有项（含旧圆点）。 */
function repairPickTargetItem(doc = current()) {
  const target = state.sampledRepair.pickTarget ?? "next";
  if (target === "next") return null;
  const item = segmentItems(doc).find((entry) => Number(entry.id) === Number(target));
  if (item) {
    return { kind: item.entry === "legacy" ? "legacy-entry" : "sampled", id: Number(item.id), item };
  }
  const spot = repairSpots(doc).find((entry) => Number(entry.id) === Number(target));
  if (spot) return { kind: "legacy-array", id: Number(spot.id), spot };
  return null;
}

function matchesRepairSource(entry, expectedAnchor) {
  if (!entry?.source_anchor || !expectedAnchor) return false;
  return Math.abs(Number(entry.source_anchor.x) - Number(expectedAnchor.x)) < 0.75
    && Math.abs(Number(entry.source_anchor.y) - Number(expectedAnchor.y)) < 0.75;
}

/** 同步候选/失败队首/保护画笔行（只读投影）。 */
function syncRepairCandidateUi() {
  const sr = state.sampledRepair;
  const pending = sr.pendingCandidate;
  const failed = sr.failedHead;
  const locked = state.compare || state.serviceFrozen;
  if (repairCandidateRowEl) {
    if (pending) {
      repairCandidateRowEl.hidden = false;
      repairCandidateTextEl.textContent = pending.text;
      repairCandidateAdoptEl.hidden = false;
      repairCandidateAdoptEl.textContent = sr.candidateBusy ? "采用中…" : "采用";
      repairCandidateAdoptEl.disabled = locked || sr.candidateBusy;
      repairCandidateCancelEl.hidden = false;
      repairCandidateCancelEl.textContent = "取消";
      repairCandidateCancelEl.disabled = locked || sr.candidateBusy;
    } else if (failed) {
      repairCandidateRowEl.hidden = false;
      repairCandidateTextEl.textContent = failed.error === "confirm_unknown"
        ? `确认状态未明：#${failed.id} 未写入；请核对后重试或放弃。`
        : `首笔 #${failed.id} 未找到可靠来源：请指定取样重试，或放弃后继续下一笔。`;
      repairCandidateAdoptEl.hidden = false;
      repairCandidateAdoptEl.textContent = failed.error === "confirm_unknown" ? "重试" : "指定取样";
      repairCandidateAdoptEl.disabled = locked || sr.queueBusy;
      repairCandidateCancelEl.hidden = false;
      repairCandidateCancelEl.textContent = "放弃";
      repairCandidateCancelEl.disabled = locked || sr.queueBusy;
    } else {
      repairCandidateRowEl.hidden = true;
      repairCandidateTextEl.textContent = "";
    }
  }
  const modes = canvasModes.snapshot();
  if (repairProtectToolsEl) {
    repairProtectToolsEl.hidden = !modes.repairProtection;
    for (const btn of repairProtectToolsEl.querySelectorAll("[data-protect-brush]")) {
      btn.setAttribute("aria-pressed", String(btn.dataset.protectBrush === sr.protectBrush));
    }
  }
}

async function bakeItemProtection(bare, activation, revision) {
  const cover = await invoke("prod_repair_bake_protection", {
    req: { item: bare, activation, revision },
  });
  if (!cover?.object_id) throw new Error("repair.bake_protection");
  return {
    ...bare,
    algorithm_version: 2,
    protection: null,
    protection_cover: { object_id: cover.object_id, develop_prefix: cover.develop_prefix ?? "" },
  };
}

/** 把旧解释修复项迁到 v2：旧双层保护先冻结有效权重为底，再迁入单层解释。 */
async function prepareRepairItemV2(bare, activation, revision) {
  const version = Number(bare.algorithm_version ?? 1);
  const shape = bare.protection?.shape;
  if (version < 2 && bare.protection && bare.protection_cover) {
    return bakeItemProtection({ ...bare, algorithm_version: 1 }, activation, revision);
  }
  if (shape && shape.kind !== "brush") {
    return bakeItemProtection({ ...bare, algorithm_version: version < 2 ? 1 : 2 }, activation, revision);
  }
  return { ...bare, algorithm_version: 2 };
}

function syncRepairQueueView() {
  syncRepairCandidateUi();
  syncRepairContextBar();
}

async function previewRepairCandidate({ kind, targetId, item, partial = false, anchor = null }) {
  const sr = state.sampledRepair;
  if (state.compare || state.serviceFrozen) return;
  if (sr.pendingCandidate) await cancelRepairCandidate(false);
  const activation = state.activationId;
  const items = currentSampledItems().map((entry) => structuredClone(entry));
  const index = items.findIndex((entry) => Number(entry.id) === Number(targetId));
  if (index < 0) {
    status("修复项已不存在，无法预览候选");
    return;
  }
  const wrapped = { entry: "sampled", ...item };
  items[index] = wrapped;
  const sourceAnchor = anchor ?? item.source_anchor ?? null;
  sr.pendingCandidate = {
    kind,
    targetId: Number(targetId),
    activation,
    revision: state.revision,
    sourceAnchor: sourceAnchor ? [sourceAnchor.x, sourceAnchor.y] : null,
    expectedAnchor: item.source_anchor ? { ...item.source_anchor } : null,
    item,
    partial,
    text: kind === "relocate"
      ? `查找结果：来源 (${Math.round(sourceAnchor?.x ?? 0)}, ${Math.round(sourceAnchor?.y ?? 0)})${partial ? "（部分供体无效，该处保留目标像素）" : ""}。查看效果后采用或取消。`
      : `换源候选：来源 (${Math.round(sourceAnchor?.x ?? 0)}, ${Math.round(sourceAnchor?.y ?? 0)})。确认后只更新 #${targetId}。`,
  };
  canvasModes.setStatus("candidate");
  try {
    await applyPatches([segmentPatch(makeSegment(items))]);
  } catch (error) {
    sr.pendingCandidate = null;
    canvasModes.setStatus("failed");
    syncRepairPanel(current());
    fail(error?.message || String(error));
    return;
  }
  if (activation !== state.activationId) return;
  syncRepairPanel(current());
  drawOverlay();
  status(sr.pendingCandidate?.text ?? "候选已生成");
}

async function cancelRepairCandidate(notify = true) {
  const sr = state.sampledRepair;
  const pending = sr.pendingCandidate;
  if (!pending) return;
  sr.pendingCandidate = null;
  sr.candidateBusy = false;
  await cancelGesture().catch(() => {});
  canvasModes.setStatus("idle");
  syncRepairPanel(current());
  drawOverlay();
  if (notify) status("已取消候选，保留原修复与历史。");
}

async function adoptRepairCandidate() {
  const sr = state.sampledRepair;
  const pending = sr.pendingCandidate;
  if (!pending || sr.candidateBusy) return;
  if (pending.activation !== state.activationId) {
    await cancelRepairCandidate(false);
    return;
  }
  sr.candidateBusy = true;
  syncRepairCandidateUi();
  try {
    let result;
    try {
      result = await gestureController.finish();
    } catch {
      // 回执异常：按原意图核对当前文档是否已写入所采用的来源。
      await refreshStatus().catch(() => {});
      const doc = await invoke("prod_document").catch(() => null);
      if (doc) state.doc = doc;
      const written = Boolean(doc && segmentItems(doc).some((entry) => Number(entry.id) === pending.targetId
        && entry.entry === "sampled" && matchesRepairSource(entry, pending.expectedAnchor)));
      if (!written) {
        sr.candidateBusy = false;
        sr.pendingCandidate = null;
        canvasModes.setStatus("failed");
        await cancelGesture().catch(() => {});
        syncRepairPanel(current());
        drawOverlay();
        fail("确认状态未明：已按原意图核对，未写入新来源；可重试。");
        return;
      }
      result = { status: "confirmed" };
    }
    sr.candidateBusy = false;
    if (result?.status === "confirmed" || result?.status === "unchanged") {
      sr.pendingCandidate = null;
      sr.selectedId = pending.targetId;
      canvasModes.setStatus("idle");
      syncRepairPanel(current());
      drawOverlay();
      status(pending.kind === "relocate" ? `已采用重新查找到的来源：#${pending.targetId}` : `已更新 #${pending.targetId} 的来源`);
      void requestPreview().catch((error) => fail(error?.message || String(error)));
    } else if (result?.status === "unknown" || result?.status === "unsettled") {
      sr.pendingCandidate = null;
      canvasModes.setStatus("failed");
      syncRepairPanel(current());
      drawOverlay();
      fail("末值确认状态未明；请核对当前修复来源后再继续。");
    } else {
      sr.pendingCandidate = null;
      canvasModes.setStatus("idle");
      syncRepairPanel(current());
      drawOverlay();
    }
  } catch (error) {
    sr.candidateBusy = false;
    syncRepairPanel(current());
    fail(error?.message || String(error));
  }
}

async function convertLegacyRepairSource(spot, anchor) {
  const sr = state.sampledRepair;
  const activation = state.activationId;
  const revision = state.revision;
  try {
    const wire = await invoke("prod_repair_convert_legacy_source", {
      req: { spotId: Number(spot.id), sourceAnchor: [anchor.x, anchor.y], activation, revision },
    });
    if (activation !== state.activationId) return;
    state.revision = wire.revision ?? state.revision;
    state.doc = (await invoke("prod_document").catch(() => null)) ?? state.doc;
    state.draft = null;
    sr.selectedId = Number(wire.repairId ?? spot.id);
    sr.pickTarget = sr.selectedId;
    state.repair.selectedId = null;
    await refreshVariantIdentity();
    saveStatus.invalidate("confirmation");
    await refreshStatus();
    syncControlsFrom(state.doc);
    syncRepairPanel(current());
    drawOverlay();
    status(`旧圆点 #${sr.selectedId} 已原位转换为取样修复并固定来源（可一步撤销）。`);
    void requestPreview().catch((error) => fail(error?.message || String(error)));
  } catch (error) {
    status(`旧圆点换源失败，保留原项：${rangeErrorText(error)}`);
    syncRepairPanel(current());
  }
}

async function pickRepairSourceAt(event) {
  const sr = state.sampledRepair;
  const modes = canvasModes.snapshot();
  const target = modes.repairSourcePick ?? (event.altKey ? (sr.pickTarget ?? "next") : null);
  if (target == null) return;
  const point = await toolSource(event);
  if (!point || !Number.isFinite(point.x) || !Number.isFinite(point.y)
    || point.x < 0 || point.y < 0 || point.x >= state.size.width || point.y >= state.size.height) {
    status("取源点需落在照片内，请重新取点（当前来源未变）。");
    return;
  }
  const anchor = anchorCenter(point);
  canvasModes.endRepairSourcePick();
  if (target === "next") {
    if (sr.failedHead) {
      const head = sr.failedHead;
      head.manualSource = anchor;
      head.item = { ...head.item, source_anchor: { ...anchor } };
      head.state = "pending";
      head.error = "";
      sr.failedHead = null;
      syncRepairPanel(current());
      drawOverlay();
      status(`已为首笔 #${head.id} 指定来源；重试中…`);
      void pumpRepairQueue();
      return;
    }
    sr.pendingSource = anchor;
    if (sr.tool === TOOL_KINDS.clone) {
      sr.cloneSource = anchor;
      sr.cloneOffset = null;
    }
    syncRepairPanel(current());
    syncCanvasCursor();
    drawOverlay();
    status(sr.tool === TOOL_KINDS.clone
      ? `已指定仿制来源 (${Math.round(anchor.x)}, ${Math.round(anchor.y)})；在目标处落笔建立偏移。`
      : `已指定来源 (${Math.round(anchor.x)}, ${Math.round(anchor.y)})；下一处修复将使用该来源。`);
    return;
  }
  if (sr.queueBusy || sr.queue.length) {
    status("等待当前修复笔迹完成后再换源。");
    syncRepairPanel(current());
    return;
  }
  const resolved = repairPickTargetItem();
  if (!resolved) {
    status("所选修复项已不存在");
    syncRepairPanel(current());
    return;
  }
  await commitNewMaskBaseline().catch(() => {});
  const activation = state.activationId;
  const revision = state.revision;
  try {
    if (resolved.kind !== "sampled") {
      const spot = resolved.spot ?? legacySpotFromEntry(resolved.item);
      await convertLegacyRepairSource(spot, anchor);
      return;
    }
    let bare = await prepareRepairItemV2(stripRepairEntry(resolved.item), activation, revision);
    if (activation !== state.activationId) return;
    const candidate = { ...bare, source_anchor: anchor, source_mode: "manual", algorithm_version: 2 };
    await previewRepairCandidate({ kind: "resource", targetId: resolved.id, item: candidate, anchor });
  } catch (error) {
    canvasModes.setStatus("failed");
    status(`换源预览失败，保留原项：${rangeErrorText(error)}`);
    syncRepairPanel(current());
  }
}

function cancelRepairSourcePick() {
  canvasModes.endRepairSourcePick();
  syncRepairPanel(current());
  syncCanvasCursor();
  drawOverlay();
  status("已取消取源");
}

async function relocateSelectedRepair() {
  const sr = state.sampledRepair;
  if (state.compare || state.serviceFrozen) return;
  if (sr.pendingCandidate) await cancelRepairCandidate(false);
  if (sr.queueBusy || sr.queue.length) {
    status("等待当前修复笔迹完成后再重新查找。");
    return;
  }
  const resolved = repairPickTargetItem();
  if (!resolved) {
    status("先选中一处修复再重新查找");
    return;
  }
  await commitNewMaskBaseline().catch(() => {});
  const activation = state.activationId;
  const revision = state.revision;
  sr.relocateSeq += 1;
  const requestId = `relocate-${activation}-${sr.relocateSeq}`;
  sr.relocateRequest = { requestId, targetId: resolved.id, activation, revision };
  const template = resolved.kind === "sampled"
    ? stripRepairEntry(resolved.item)
    : legacyTemplateItem(resolved.spot ?? legacySpotFromEntry(resolved.item));
  try {
    const suggestion = await invoke("prod_repair_find_source", {
      req: { item: template, activation, revision, requestId },
    });
    if (sr.relocateRequest?.requestId !== requestId
      || activation !== state.activationId || revision !== state.revision) return;
    if (suggestion.sameAsCurrent) {
      status("找到的来源与当前相同（未变），保留原项。");
      syncRepairPanel(current());
      return;
    }
    const anchor = anchorCenter({ x: suggestion.sourceAnchor[0], y: suggestion.sourceAnchor[1] });
    if (resolved.kind !== "sampled") {
      await convertLegacyRepairSource(resolved.spot ?? legacySpotFromEntry(resolved.item), anchor);
      return;
    }
    let bare = await prepareRepairItemV2(template, activation, revision);
    if (activation !== state.activationId) return;
    const candidate = { ...bare, source_anchor: anchor, source_mode: "auto", algorithm_version: 2 };
    await previewRepairCandidate({
      kind: "relocate",
      targetId: resolved.id,
      item: candidate,
      partial: Boolean(suggestion.partial),
      anchor,
    });
  } catch (error) {
    if (sr.relocateRequest?.requestId !== requestId) return;
    const text = String(error?.message ?? error ?? "");
    status(text.includes("no_source")
      ? "没有找到可靠来源：可手动「指定取样」或缩小目标范围后重试；原项保留。"
      : `重新查找失败，原项保留：${rangeErrorText(error)}`);
    syncRepairPanel(current());
  }
}

async function commitRepairProtectionStroke(stroke) {
  const sr = state.sampledRepair;
  const id = sr.selectedId;
  if (id == null) return;
  const item = segmentItems(current()).find((entry) => Number(entry.id) === Number(id));
  if (!item || item.entry === "legacy") {
    status("先选中一处可编辑的取样修复");
    return;
  }
  await commitNewMaskBaseline().catch(() => {});
  const activation = state.activationId;
  const revision = state.revision;
  try {
    let bare = await prepareRepairItemV2(stripRepairEntry(item), activation, revision);
    if (activation !== state.activationId) return;
    const existingStrokes = bare.protection?.shape?.kind === "brush"
      ? bare.protection.shape.strokes ?? [] : [];
    const protection = {
      shape: { kind: "brush", strokes: [...existingStrokes, stroke] },
      refine: bare.protection?.refine ?? { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] },
    };
    const nextBare = { ...bare, algorithm_version: 2, protection };
    const items = currentSampledItems().map((entry) => structuredClone(entry));
    const index = items.findIndex((entry) => Number(entry.id) === Number(id));
    if (index < 0) return;
    items[index] = { entry: "sampled", ...nextBare };
    await applyPatches([segmentPatch(makeSegment(items))], { commit: true });
    if (activation !== state.activationId) return;
    sr.selectedId = Number(id);
    syncRepairPanel(current());
    drawOverlay();
    status(`已更新 #${id} 的保护范围（${stroke.erase ? "擦除" : "补画"}，可一步撤销）。`);
  } catch (error) {
    status(`保护笔迹提交失败，保留原保护：${rangeErrorText(error)}`);
    syncRepairPanel(current());
    drawOverlay();
  }
}

/** 为新笔迹预留稳定 ID（含队列中与旧圆点）。 */
function reserveRepairId() {
  const sr = state.sampledRepair;
  let max = Number(state.nextSpotId) || 0;
  for (const entry of currentSampledItems()) max = Math.max(max, Number(entry?.id ?? 0));
  for (const spot of repairSpots(current())) max = Math.max(max, Number(spot?.id ?? 0));
  for (const queued of sr.queue) max = Math.max(max, Number(queued.id ?? 0));
  for (const spot of repairSpots(state.doc)) max = Math.max(max, Number(spot?.id ?? 0));
  state.nextSpotId = max + 1;
  return state.nextSpotId;
}

function enqueueRepairStroke(spec) {
  const sr = state.sampledRepair;
  const pending = sr.queue.length + (sr.queueBusy ? 1 : 0);
  if (pending >= MAX_PENDING_REPAIR_STROKES) {
    status("待处理修复笔迹已达上限，请等待当前修复完成。");
    return false;
  }
  const id = reserveRepairId();
  const bare = {
    id,
    kind: spec.tool,
    enabled: true,
    strength: clampStrength(spec.strength ?? sr.strength),
    algorithm_version: 2,
    target: spec.shape,
    target_refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] },
    protection: null,
    target_anchor: spec.targetAnchor,
    source_anchor: spec.sourceAnchor ?? spec.targetAnchor,
    source_mode: spec.manual ? "manual" : "auto",
    range_refs: [],
  };
  sr.queue.push({
    id,
    item: bare,
    manual: Boolean(spec.manual),
    manualSource: spec.manual && spec.sourceAnchor ? { ...spec.sourceAnchor } : null,
    state: "pending",
    error: "",
    activation: state.activationId,
  });
  syncRepairQueueView();
  void pumpRepairQueue();
  return true;
}

async function pumpRepairQueue() {
  const sr = state.sampledRepair;
  if (sr.queueBusy) return;
  sr.queueBusy = true;
  try {
    for (;;) {
      const head = sr.queue[0];
      if (!head || head.state !== "pending") break;
      const activation = state.activationId;
      if (head.activation !== activation) {
        sr.queue.length = 0;
        sr.failedHead = null;
        break;
      }
      await commitNewMaskBaseline().catch(() => {});
      let bare = { ...head.item, id: head.id };
      if (head.manualSource) {
        bare = {
          ...bare,
          source_anchor: { x: head.manualSource.x, y: head.manualSource.y },
          source_mode: "manual",
          algorithm_version: 2,
        };
      } else if (!head.manual) {
        try {
          const suggestion = await invoke("prod_repair_find_source", {
            req: {
              item: bare,
              activation: state.activationId,
              revision: state.revision,
              requestId: `queue-${head.id}`,
            },
          });
          if (activation !== state.activationId) { sr.queue.length = 0; break; }
          const anchor = anchorCenter({ x: suggestion.sourceAnchor[0], y: suggestion.sourceAnchor[1] });
          bare = { ...bare, source_anchor: anchor, source_mode: "auto", algorithm_version: 2 };
        } catch (error) {
          if (activation !== state.activationId) { sr.queue.length = 0; break; }
          head.state = "failed";
          head.error = String(error?.message ?? error ?? "no_source");
          sr.failedHead = head;
          canvasModes.setStatus("failed");
          syncRepairPanel(current());
          drawOverlay();
          break;
        }
      } else {
        bare = { ...bare, source_mode: "manual", algorithm_version: 2 };
      }
      const items = currentSampledItems().map((entry) => structuredClone(entry));
      items.push({ entry: "sampled", ...bare });
      try {
        await applyPatches([segmentPatch(makeSegment(items))], { commit: true });
      } catch {
        if (activation !== state.activationId) { sr.queue.length = 0; break; }
        await refreshStatus().catch(() => {});
        const doc = await invoke("prod_document").catch(() => null);
        if (doc) state.doc = doc;
        const written = Boolean(doc && segmentItems(doc).some((entry) => Number(entry.id) === Number(bare.id)
          && entry.entry === "sampled"));
        if (!written) {
          head.state = "failed";
          head.error = "confirm_unknown";
          sr.failedHead = head;
          canvasModes.setStatus("failed");
          syncRepairPanel(current());
          drawOverlay();
          break;
        }
      }
      sr.queue.shift();
      sr.failedHead = null;
      sr.selectedId = Number(bare.id);
      sr.pickTarget = Number(bare.id);
      state.repair.selectedId = null;
      sr.lastSource = { x: bare.source_anchor.x, y: bare.source_anchor.y };
      canvasModes.setStatus("idle");
      await refreshVariantIdentity();
      saveStatus.invalidate("confirmation");
      await refreshStatus();
      syncRepairPanel(current());
      drawOverlay();
      status(`已加入 #${bare.id} ${repairToolName(bare.kind)}修复（可逐笔撤销）。`);
      void requestPreview().catch((error) => fail(error?.message || String(error)));
    }
  } finally {
    sr.queueBusy = false;
    syncRepairQueueView();
    if (sr.queue[0]?.state === "pending") void pumpRepairQueue();
  }
}

async function abandonRepairHead() {
  const sr = state.sampledRepair;
  const head = sr.queue[0];
  if (!head || head.state !== "failed") return;
  sr.queue.shift();
  sr.failedHead = null;
  canvasModes.setStatus("idle");
  syncRepairPanel(current());
  drawOverlay();
  status(`已放弃首笔 #${head.id}，继续后续笔迹。`);
  void pumpRepairQueue();
}

async function retryRepairHead() {
  const sr = state.sampledRepair;
  const head = sr.failedHead;
  if (!head) return;
  if (head.error === "confirm_unknown") {
    // 回执丢失核对：已写入则视为完成，否则按原笔迹重试一次。
    await refreshStatus().catch(() => {});
    const doc = await invoke("prod_document").catch(() => null);
    if (doc) state.doc = doc;
    const written = Boolean(doc && segmentItems(doc).some((entry) => Number(entry.id) === Number(head.id)
      && entry.entry === "sampled"));
    if (written) {
      sr.queue.shift();
      sr.failedHead = null;
      sr.selectedId = Number(head.id);
      canvasModes.setStatus("idle");
      syncRepairPanel(current());
      drawOverlay();
      status(`已核对：#${head.id} 已写入。`);
      void pumpRepairQueue();
      return;
    }
  }
  if (head.manualSource || head.manual) {
    head.state = "pending";
    head.error = "";
    sr.failedHead = null;
    syncRepairPanel(current());
    void pumpRepairQueue();
    return;
  }
  // 找源失败：进入画布取源（原位改源重试）
  canvasModes.endRepairSourcePick();
  const out = canvasModes.beginRepairSourcePick("next");
  if (!out.ok) { status(out.reason ?? "无法进入取源"); return; }
  syncRepairPanel(current());
  syncCanvasCursor();
  status(`点击画面为 #${head.id} 指定来源（取源后自动重试本笔）。`);
}

// 取源 / 重新查找 / 绘制保护 / 候选采用取消 按钮接线（V4-16/8–11）。
sampledSourceBtn?.addEventListener("click", async () => {
  if (state.compare || state.serviceFrozen) return;
  const sr = state.sampledRepair;
  const modes = canvasModes.snapshot();
  if (modes.repairSourcePick != null) {
    cancelRepairSourcePick();
    return;
  }
  if (sr.pendingCandidate) await cancelRepairCandidate(false);
  if (sr.queueBusy) {
    status("等待当前修复笔迹完成后再取源。");
    return;
  }
  await commitNewMaskBaseline().catch(() => {});
  let target = sr.pickTarget ?? "next";
  if (target !== "next" && !repairPickTargetItem()) {
    target = "next";
    sr.pickTarget = "next";
  }
  const out = canvasModes.beginRepairSourcePick(target);
  if (!out.ok) {
    status(out.reason ?? "无法进入取源");
    return;
  }
  syncRepairPanel(current());
  syncCanvasCursor();
  drawOverlay();
  const info = target === "next" ? null : repairPickTargetItem();
  const label = info?.item ? repairLabel(info.item, 0) : (info?.spot ? spotLabel(info.spot, 0) : `#${target}`);
  status(target === "next"
    ? (sr.tool === TOOL_KINDS.clone
      ? "取源：点击画面指定仿制来源（按住 Option 或点取；取源不写历史）"
      : "取源：点击画面指定下一处修复的来源（取源不写历史）")
    : `取源：点击画面为 ${label} 换源；预览后可采用或取消`);
});

sampledRelocateBtn?.addEventListener("click", () => { void relocateSelectedRepair(); });

sampledProtectBtn?.addEventListener("click", async () => {
  if (state.compare || state.serviceFrozen) return;
  const sr = state.sampledRepair;
  const modes = canvasModes.snapshot();
  if (modes.repairProtection) {
    canvasModes.setRepairProtection(false);
    state.repairProtectPaint = null;
    syncRepairPanel(current());
    syncCanvasCursor();
    drawOverlay();
    status("已退出保护画笔，保护范围保持不变。");
    return;
  }
  const resolved = repairPickTargetItem();
  if (!resolved || resolved.kind !== "sampled" || Number(resolved.id) !== Number(sr.selectedId)) {
    status("先选中一处可编辑的取样修复再绘制保护");
    return;
  }
  if (sr.pendingCandidate) await cancelRepairCandidate(false);
  if (sr.queueBusy || sr.queue.length) {
    status("等待当前修复笔迹完成后再绘制保护。");
    return;
  }
  await commitNewMaskBaseline().catch(() => {});
  const out = canvasModes.setRepairProtection(true);
  if (!out.ok) { status(out.reason ?? "无法进入保护画笔"); return; }
  syncRepairPanel(current());
  syncCanvasCursor();
  drawOverlay();
  status("保护画笔：在画面补画保护或切换擦除；全保护处保留该项之前像素。");
});

sampledProtectBtn && repairProtectToolsEl?.addEventListener("click", (event) => {
  const btn = event.target.closest("[data-protect-brush]");
  if (!btn) return;
  state.sampledRepair.protectBrush = btn.dataset.protectBrush === "erase" ? "erase" : "paint";
  syncRepairCandidateUi();
  status(state.sampledRepair.protectBrush === "erase" ? "保护画笔：擦除模式" : "保护画笔：补画模式");
});

repairCandidateAdoptEl?.addEventListener("click", () => {
  void (async () => {
    const sr = state.sampledRepair;
    if (sr.pendingCandidate) await adoptRepairCandidate();
    else if (sr.failedHead) {
      if (sr.failedHead.error === "confirm_unknown") await retryRepairHead();
      else {
        const out = canvasModes.beginRepairSourcePick("next");
        if (!out.ok) { status(out.reason ?? "无法进入取源"); return; }
        syncRepairPanel(current());
        syncCanvasCursor();
        status(`点击画面为 #${sr.failedHead.id} 指定来源（取源后自动重试）。`);
      }
    }
  })();
});

repairCandidateCancelEl?.addEventListener("click", () => {
  void (async () => {
    const sr = state.sampledRepair;
    if (sr.pendingCandidate) await cancelRepairCandidate();
    else if (sr.failedHead) await abandonRepairHead();
  })();
});

/** 光标点/画笔/仿制/区域套索的按下：收齐落点与断点后再入队。 */
async function repairDown(event) {
  const point = await toolSource(event);
  if (!point || !Number.isFinite(point.x) || !Number.isFinite(point.y)) {
    status("修补换算失败：画面映射未就绪或形变映射失配");
    return null;
  }
  const tool = state.sampledRepair.tool;
  if (!TOOL_KINDS[tool]) return null;
  if (!(point.x >= 0 && point.y >= 0 && point.x < state.size.width && point.y < state.size.height)) {
    status("落点需在照片内；留白不会写入修复。");
    return null;
  }
  const sr = state.sampledRepair;
  if (sr.pendingCandidate) await cancelRepairCandidate(false);
  if (tool === TOOL_KINDS.clone && !sr.cloneSource && sr.cloneOffset == null) {
    status("仿制图章需先指定取样：点「指定取样」或在画面按住 Option 点取，再落笔。");
    return null;
  }
  const pending = sr.queue.length + (sr.queueBusy ? 1 : 0);
  if (pending >= MAX_PENDING_REPAIR_STROKES) {
    status("待处理修复笔迹已达上限，请等待当前修复完成。");
    return null;
  }
  const anchored = anchorCenter(point);
  return {
    mode: "repairStroke",
    tool,
    pointerId: event.pointerId,
    paths: [[anchored]],
    radius: clampBrushRadius(sr.radius),
    outside: false,
    overflow: false,
    activation: state.activationId,
  };
}

async function repairStrokeMove(event, drag) {
  const sr = state.sampledRepair;
  if (drag.pointerId != null && event.pointerId !== drag.pointerId) return;
  if (drag.tool === TOOL_KINDS.point) return;
  const raw = await toolSource(event);
  const inside = raw && Number.isFinite(raw.x) && Number.isFinite(raw.y)
    && raw.x >= 0 && raw.y >= 0 && raw.x < state.size.width && raw.y < state.size.height;
  if (!inside) {
    if (drag.tool !== TOOL_KINDS.area) drag.outside = true;
    scheduleOverlay();
    return;
  }
  const anchored = anchorCenter(raw);
  const total = drag.paths.reduce((sum, path) => sum + path.length, 0);
  if (total >= MAX_STROKE_POINTS) {
    drag.overflow = true;
    status("单笔已达 512 点上限：请缩短笔迹（本笔松手后不提交）");
    return;
  }
  if (drag.outside) {
    drag.paths.push([anchored]);
    drag.outside = false;
  } else {
    const last = drag.paths.at(-1)?.at(-1);
    if (last && Math.hypot(anchored.x - last.x, anchored.y - last.y) < 0.5) return;
    drag.paths.at(-1).push(anchored);
  }
  scheduleOverlay();
}

async function finishRepairStroke(drag) {
  const sr = state.sampledRepair;
  if (drag.overflow) {
    status("单笔笔迹过长，已取消本笔；请缩短后再画。");
    scheduleOverlay();
    return;
  }
  const paths = drag.paths.filter((path) => path.length > 0);
  if (!paths.length) return;
  const start = paths[0][0];
  const targetAnchor = { x: start.x, y: start.y };
  let shape;
  if (drag.tool === TOOL_KINDS.point) {
    shape = { kind: "circle", center: { ...targetAnchor }, radius: drag.radius, feather: 0.4 };
  } else if (drag.tool === TOOL_KINDS.area) {
    const polygon = paths.flat();
    if (polygon.length >= 3) {
      shape = lassoShape(polygon, 0.25, 1);
    } else {
      const r = drag.radius;
      shape = lassoShape([
        { x: targetAnchor.x - r, y: targetAnchor.y - r },
        { x: targetAnchor.x + r, y: targetAnchor.y - r },
        { x: targetAnchor.x, y: targetAnchor.y + r },
      ], 0.25, 1);
    }
  } else {
    shape = {
      kind: "brush",
      strokes: [{ erase: false, radius: drag.radius, feather: 0.5, paths }],
    };
  }
  let sourceAnchor = null;
  let manual = false;
  if (drag.tool === TOOL_KINDS.clone) {
    if (sr.cloneOffset == null) {
      if (!sr.cloneSource) {
        status("仿制图章需先指定取样，再落笔。");
        scheduleOverlay();
        return;
      }
      sr.cloneOffset = { x: sr.cloneSource.x - targetAnchor.x, y: sr.cloneSource.y - targetAnchor.y };
    }
    sourceAnchor = { x: targetAnchor.x + sr.cloneOffset.x, y: targetAnchor.y + sr.cloneOffset.y };
    manual = true;
  } else if (sr.pendingSource) {
    sourceAnchor = { ...sr.pendingSource };
    manual = true;
    sr.pendingSource = null;
  }
  const queued = enqueueRepairStroke({
    tool: drag.tool,
    shape,
    targetAnchor,
    sourceAnchor,
    manual,
    strength: sr.strength,
  });
  if (queued && drag.tool === TOOL_KINDS.point && sr.cloneSource && drag.tool !== TOOL_KINDS.clone) {
    // 非仿制工具的待用来源只消费一次；仿制偏移保持到重新取源。
  }
  scheduleOverlay();
}

let localParamControls = null;

/** 三个局部参数控件由 Rust 规格生成一次，切换选区只回填数值。 */
function buildLocalParams() {
  if (!state.panelModel?.local || localParamControls) return;
  localParamControls = state.panelModel.local.map((spec) => {
    const row = document.createElement("div");
    row.className = "param-row";
    // V3-08/R1：局部控件打独立标记，查找按 scope 定位，避免误命中同名全局控件。
    row.dataset.localParam = spec.key;
    const name = document.createElement("span");
    name.className = "param-name";
    name.textContent = spec.label;
    const input = document.createElement("input");
    input.type = "range";
    input.min = String(spec.min);
    input.max = String(spec.max);
    input.step = String(spec.step);
    input.value = "0";
    input.disabled = true;
    const out = document.createElement("output");
    out.textContent = "0.00";
    row.append(name, input, out);
    localParamsEl.append(row);
    bindSlider(
      input,
      (value) => {
        const region = selectedRegion();
        if (!region) throw new Error("先选一个局部选区");
        return { kind: "localParam", id: region.id, key: spec.key, value: Number(value) };
      },
      out,
      (value) => Number(value).toFixed(2),
    );
    return { spec, input, out };
  });
}

// V3-14/3.1：命名蒙版的六项局部光色控件。与旧选区三项分容器，按蒙版 ID 读写。
// 写入走 maskPatch（手势账本，一笔一撤销），只用段构造纯函数，不在 DOM 里算成像。
let maskParamControls = null;

/** 当前参数目标：选中的蒙版 ID；没有则 null。与绘制目标独立，避免误改旧选区。 */
function paramMaskId() {
  return maskPanel.state.selectedMaskId ?? null;
}

/** 把蒙版段按选中蒙版改一项参数，包成可撤销补丁；无选中蒙版返回 null。 */
function maskParamPatch(key, value) {
  const maskId = paramMaskId();
  if (maskId == null) return null;
  const seg = state.manualMaskSegment ?? current()?.manual_masks ?? { version: 1, masks: [] };
  // V3-14/3.1：共同调节——一次补丁把同名参数写到所有启用蒙版，一笔可撤销；
  // 之后仍可单独选中某个蒙版调自己的参数（撤销共同调节回到各自原值）。
  let next = seg;
  const linked = (seg.masks ?? []).filter((mask) => mask.enabled !== false && linkedMaskIds.has(mask.id));
  if (maskSharedEl?.checked && linked.length) {
    for (const mask of linked) next = setMaskParam(next, mask.id, key, value);
  } else {
    next = setMaskParam(seg, maskId, key, value);
  }
  state.manualMaskSegment = next;
  void refreshMaskOverlay();
  return maskPatch(next);
}

/** 从规格生成六项控件，一次生成、切换蒙版只回填数值。 */
function buildMaskParams() {
  if (!state.panelModel?.maskParams || maskParamControls || !maskParamsEl) return;
  maskParamControls = state.panelModel.maskParams.map((spec) => {
    const row = document.createElement("div");
    row.className = "param-row";
    // 查找按 scope=mask 定位到这里，与全局/旧选区同名控件区分。
    row.dataset.maskParam = spec.key;
    const name = document.createElement("span");
    name.className = "param-name";
    name.textContent = spec.label;
    const input = document.createElement("input");
    input.type = "range";
    input.min = String(spec.min);
    input.max = String(spec.max);
    input.step = String(spec.step);
    input.value = "0";
    input.disabled = true;
    // V3-14/3.1：可访问名称带「蒙版」前缀，AX 与查找都能与全局/旧选区同名控件区分。
    input.setAttribute("aria-label", `蒙版${spec.label}`);
    const out = document.createElement("output");
    out.textContent = "0.00";
    row.append(name, input, out);
    maskParamsEl.append(row);
    bindSlider(
      input,
      (value) => {
        const patch = maskParamPatch(spec.key, Number(value));
        if (!patch) throw new Error("先选中一个蒙版");
        return patch;
      },
      out,
      (value) => Number(value).toFixed(2),
    );
    return { spec, input, out };
  });
  syncMaskParams();
}

/** 选中蒙版变化后回填六项数值；没有蒙版或只读态时禁用。 */
function syncMaskParams() {
  if (!maskParamControls) return;
  const seg = state.manualMaskSegment ?? current()?.manual_masks;
  const maskId = paramMaskId();
  const mask = (seg?.masks ?? []).find((m) => m.id === maskId) ?? null;
  const locked = state.compare || state.serviceFrozen;
  const shared = Boolean(maskSharedEl?.checked);
  const enabledMasks = shared ? (seg?.masks ?? []).filter((m) => m.enabled !== false && linkedMaskIds.has(m.id)) : [];
  for (const control of maskParamControls) {
    const value = maskParam(mask, control.spec.key);
    // 混合值：共同调节下各蒙版同名参数不同，显示"混合"而非任一值。
    let mixed = false;
    if (shared && enabledMasks.length > 1) {
      const first = maskParam(enabledMasks[0], control.spec.key);
      mixed = enabledMasks.some((m) => maskParam(m, control.spec.key) !== first);
    }
    if (mixed) {
      control.out.textContent = "混合";
    } else {
      if (document.activeElement !== control.input) control.input.value = String(value);
      control.out.textContent = Number(value).toFixed(2);
    }
    control.input.disabled = locked || !mask;
  }
}

maskSharedEl?.addEventListener("change", () => syncMaskParams());

async function selectLocalTool(tool) {
  if (state.localTool === tool) return;
  state.localTool = tool;
  canvasModes.setLocalTool(tool);
  await invalidateContext();
  syncLocalPanel(current());
  drawOverlay();
  // V3-14/2.2：进入点选物体工具即请求前景分离实例（只传意图）。
  if (tool === "object") {
    void autoController.detectObjects();
  } else {
    autoController.cancelObjects();
  }
  // V3-14/2.4：离开深度区间工具时放弃未确认候选，避免旧 seen 留到下次。
  if (tool !== "depth" && (depthBandController.state.candidate || depthBandController.state.busy)) {
    void depthBandController.cancel();
  }
  syncLocalContextBar();
  void requestPreview().catch((error) => fail(error?.message || String(error)));
}
for (const btn of document.querySelectorAll("[data-local-tool]")) {
  btn.addEventListener("click", () => {
    // V4-08/5.2：局部子工具与主分类共用同一守门与最新意图队列。
    selectToolCategory("gradient", btn.dataset.localTool).catch((error) => fail(error?.message || String(error)));
  });
}

regionToggleBtn.addEventListener("click", async () => {
  const region = selectedRegion();
  if (!region) return;
  try {
    await applyPatches(
      [{ kind: "localEnabled", id: region.id, enabled: region.enabled === false }],
      { commit: true },
    );
  } catch (error) {
    fail(error?.message || String(error));
  }
});

regionDeleteBtn.addEventListener("click", async () => {
  const region = selectedRegion();
  if (!region) return;
  try {
    await applyPatches([{ kind: "localRemove", id: region.id }], { commit: true });
    state.selectedRegionId = null;
    syncLocalPanel(current());
    drawOverlay();
  } catch (error) {
    fail(error?.message || String(error));
  }
});

regionResetBtn.addEventListener("click", async () => {
  const region = selectedRegion();
  if (!region) return;
  try {
    await applyPatches(
      ["exposure.ev", "tone.highlights", "tone.shadows"].map((key) => ({
        kind: "localParam",
        id: region.id,
        key,
        value: 0,
      })),
      { commit: true },
    );
  } catch (error) {
    fail(error?.message || String(error));
  }
});

radialFeatherEl.addEventListener("input", () => {
  radialFeatherOut.textContent = Number(radialFeatherEl.value).toFixed(2);
});
radialFeatherEl.addEventListener("change", async () => {
  const region = selectedRegion();
  if (!region || region.geometry?.kind !== "radial") return;
  try {
    await applyPatches(
      [
        commitRegionPatch({
          ...region,
          geometry: { ...region.geometry, feather: Number(radialFeatherEl.value) },
        }),
      ],
      { commit: true },
    );
  } catch (error) {
    fail(error?.message || String(error));
  }
});

for (const [el, out] of [
  [brushSizeEl, brushSizeOut],
  [brushFeatherEl, brushFeatherOut],
]) {
  el.addEventListener("input", () => {
    out.textContent = el === brushSizeEl ? el.value : Number(el.value).toFixed(2);
  });
}
brushSizeEl.addEventListener("change", () => {
  state.brush.radius = Math.max(1, Number(brushSizeEl.value));
});
brushFeatherEl.addEventListener("change", () => {
  state.brush.feather = Math.max(0, Math.min(1, Number(brushFeatherEl.value)));
});
brushEraseEl.addEventListener("change", () => {
  state.brush.erase = brushEraseEl.checked;
});

// 保存落库是后台线程的事，回执不会自己推给页面：不盯一下，角标会一直停在「保存中」，
// 用户看到的状态与库里真实版本脱节（真 GUI 复跑发现，W02／W03 判据依赖这个角标）。
let saveWatch = null;

function watchSave() {
  if (saveWatch) return;
  saveWatch = setTimeout(async () => {
    const result = await saveStatus.refresh();
    saveWatch = null;
    if (savePending(state.save) && state.sourceId && (!result || result.saveWork)) watchSave();
  }, 300);
}

function setSave(save, detail) {
  if (!save) return;
  state.save = save.state;
  saveChip.dataset.state = save.state;
  const label = {
    detached: "未接入存档",
    saved: `已保存 r${save.revision ?? "-"}`,
    unsaved: `未保存 r${save.revision ?? "-"}`,
    saving: `保存中 r${save.revision ?? "-"}`,
    // 失败也要带版本号：用户需要知道"哪一版没写进去"，
    // 否则与「未保存 rN」对不上，重试按钮的目标也不明确。
    failed: `保存失败 r${save.revision ?? "-"}${save.code ? ` · ${save.code}` : ""}`,
  }[save.state];
  saveChip.textContent = label ?? save.state;
  saveChip.title = save.state === "failed" && detail?.failureReason ? detail.failureReason : "";
  if (savePending(save.state)) watchSave();
}

/** UI04：保存区只认同一快照的投影；没有有效失败凭据就不显示就地动作。 */
function applySaveProjection(save, retry, detail) {
  if (save) setSave(save, detail);
  if (saveDetailEl) {
    const parts = [];
    if (detail?.failureReason && save?.state === "failed") parts.push(detail.failureReason);
    else if (detail?.lastSavedAt != null) {
      const when = new Date(detail.lastSavedAt * 1000);
      parts.push(`最近保存 ${Number.isNaN(when.getTime()) ? "时间未知" : when.toLocaleString()}`);
    }
    if (detail?.archivePath) parts.push(`档库 ${detail.archivePath}`);
    saveDetailEl.textContent = parts.join(" · ");
    saveDetailEl.title = parts.join("\n");
    saveDetailEl.hidden = !parts.length;
  }
  state.saveRetry = retry && retry.available ? retry : null;
  saveRetryBtn.hidden = !state.saveRetry;
  saveRetryBtn.disabled = !state.saveRetry;
  // 另存副本在任何已打开会话都可用：磁盘满等失败时把内存编辑带到其他可写卷。
  document.getElementById("save-copy").hidden = !state.sourcePath;
  // V3-02：落盘成功后机会式安排当天自动副本；服务按日去重、忙时跳过，不打断编辑。
  if (save?.state === "saved") void maybeAutoBackup();
}

let autoBackupInFlight = false;
async function maybeAutoBackup() {
  if (autoBackupInFlight) return;
  autoBackupInFlight = true;
  try {
    await invoke("prod_auto_backup_now");
  } catch {
    // 自动副本失败只提示一次、不影响已保存编辑；下次保存日再试。
  } finally {
    autoBackupInFlight = false;
  }
}

// ---- 手势：严格 TS 控制器（V4-05）：绑定激活身份、合并草稿、冲刷末值、确认或取消 ----
// 松手确认结算与清晰帧等待拆开；慢 begin/apply 回执不回拨更新的本地输入。
const gestureController = createGestureController({
  invoke,
  readActivation: () => state.activationId,
  readSourceId: () => state.sourceId,
  readEditContext: () => state.editContext,
  requestPreview: () => requestPreview(),
  requestClearFrame: () => requestPreviewFinal(),
  trace: (event, fields = {}) => fix02(event, fields),
  onGestureChange: (view) => {
    state.gesture = view;
    state.gesturePending = view && view.session == null ? gestureController.pendingPromise : null;
    if (view) state.intent = Math.max(state.intent ?? 0, view.intent);
  },
  onDraft: (receipt) => {
    if (receipt.draft != null) state.draft = receipt.draft;
    if (receipt.renderGeneration != null) state.editGeneration = receipt.renderGeneration;
    // 较慢的 begin/apply 回执不会回拨新输入：只有仍对应当前最新输入时才回写控件。
    if (receipt.latest) syncControlsFrom(state.draft);
    void refreshStatus();
  },
  onConfirmed: (result) => {
    if (result.activation !== state.activationId) return;
    if (result.revision != null) state.revision = result.revision;
    if (result.imagingId != null) state.imagingId = result.imagingId;
    void refreshVariantIdentity();
    if (result.document != null) state.doc = result.document;
    state.draft = null;
    state.editGeneration = result.renderGeneration ?? state.editGeneration + 1;
    saveStatus.invalidate("confirmation");
    // 确认值回读：仅在当前没有更新的手势在途时按确认文档重画控件，避免回拨新输入。
    if (!gestureController.activeGesture) syncControlsFrom(state.doc);
    void refreshStatus();
    clearError();
    // V4-04/3.2：确认保存配对文件上的编辑后记下实际续修侧。
    void recordEditSideForPhoto(state.currentPhotoId);
  },
  onSettled: (result) => {
    // 取消/被拒后回到已确认显示；未明由 onUnknown 提示并可回原片核对。
    if (result.status === "cancelled" || result.status === "rejected") {
      state.draft = null;
      syncControlsFrom(state.doc);
    }
  },
  onUnknown: (result) => {
    fail(result.status === "unsettled"
      ? "末值已写入但确认快照尚未完成；请核对当前版本后再继续"
      : "末值确认状态未明；请回到原片核对当前版本后再继续");
  },
  onSealed: (promise) => {
    settleGuard.track(promise);
  },
});
// V3-01 / R1：松手确认在途时，上下文清理/导出先等它落档（可判别结果）。
const settleGuard = createSettleGuard();

// V4-14/2：13 项创意风格与参考匹配统一经共享意图手势写入（creativeStyle 补丁）。
const creativeStyleController = createCreativeStyleController({
  document,
  invoke,
  readContext: readEditorContext,
  sharedIntent: gestureController,
  readRangeOptions: async () => {
    try { return (await invoke("prod_creative_range_options")) ?? []; } catch { return []; }
  },
  isTrialActive: () => Boolean(styleController.trialActive) || Boolean(styleController.trialToken),
  status: (text) => status(text),
  fail: (message) => fail(message),
  applyRevision: (out) => {
    if (out?.document) state.doc = out.document;
    if (out?.revision != null) state.revision = out.revision;
    if (out?.renderGeneration != null) state.editGeneration = out.renderGeneration;
    syncControlsFrom(state.doc);
    void refreshVariantIdentity();
  },
  refreshStatus: () => refreshStatus(),
  refreshPanel: () => refreshPanel(),
  requestPreview: () => requestPreview(),
});

// V4-14/12：参考取色 → 显式赋色目标（渐变指定色标 / 双色调暗亮部）的独立候选。
const sampleAssignEls = {
  box: document.getElementById("sample-assign"),
  swatch: document.getElementById("sample-swatch"),
  target: document.getElementById("sample-target"),
  trial: document.getElementById("sample-trial"),
  adopt: document.getElementById("sample-adopt"),
  cancel: document.getElementById("sample-cancel"),
};
const colorAssignment = createColorAssignment({
  readBaseline: () => ({ revision: state.revision, segment: state.doc?.creative_style ?? null }),
  previewDraft: async (segment) => {
    if (matchCandidate?.active) matchCandidate.invalidate();
    await gestureController.apply([{
      kind: "creativeStyle", clear: false, segmentJson: JSON.stringify(segment),
    }]);
    await requestPreview();
  },
  commitDraft: async () => {
    const result = await gestureController.finish();
    if (result && result.status !== "confirmed" && result.status !== "unchanged") {
      throw new Error(result.reason || `gesture.${result.status}`);
    }
  },
  cancelDraft: async () => { await gestureController.cancel(); await requestPreview(); },
  status: (text) => status(text),
});
function syncSampleAssignUi() {
  if (!sampleAssignEls.box) return;
  const s = colorAssignment.sample;
  sampleAssignEls.box.hidden = !s;
  if (!s) return;
  sampleAssignEls.swatch.textContent = `已取色 ${s.r},${s.g},${s.b}（${s.space}${s.converted ? " · 已转换" : ""}）`;
  sampleAssignEls.swatch.style.background = `rgb(${s.r}, ${s.g}, ${s.b})`;
  const options = targetOptions(state.doc?.creative_style);
  sampleAssignEls.target.replaceChildren(
    ...options.map((opt) => {
      const node = document.createElement("option");
      node.value = opt.value;
      node.textContent = opt.label;
      return node;
    }),
  );
  if (!colorAssignment.target || !options.some((o) => o.value === (
    colorAssignment.target.kind === "gradient"
      ? `gradient:${colorAssignment.target.index}` : `duotone:${colorAssignment.target.part}`
  ))) {
    const first = options[0]?.value ?? "";
    colorAssignment.chooseTarget(first);
    sampleAssignEls.target.value = first;
  } else {
    sampleAssignEls.target.value = colorAssignment.target.kind === "gradient"
      ? `gradient:${colorAssignment.target.index}` : `duotone:${colorAssignment.target.part}`;
  }
  sampleAssignEls.trial.disabled = !colorAssignment.canTrial && !colorAssignment.active;
  sampleAssignEls.adopt.disabled = !colorAssignment.canAdopt;
  sampleAssignEls.cancel.disabled = false;
}
applySampledColor = (sample) => {
  colorAssignment.setSample(sample, state.revision);
  syncSampleAssignUi();
};
sampleAssignEls.target?.addEventListener("change", (event) => {
  colorAssignment.chooseTarget(event.target.value);
  syncSampleAssignUi();
});
sampleAssignEls.trial?.addEventListener("click", () => {
  void colorAssignment.trial().then(syncSampleAssignUi).catch((error) => fail(error?.message || String(error)));
});
sampleAssignEls.adopt?.addEventListener("click", () => {
  void colorAssignment.adopt().then((ok) => {
    if (ok) colorAssignment.setSample(null, state.revision);
    syncSampleAssignUi();
  }).catch((error) => fail(error?.message || String(error)));
});
sampleAssignEls.cancel?.addEventListener("click", () => {
  void colorAssignment.cancel().then(syncSampleAssignUi).catch((error) => fail(error?.message || String(error)));
});

// V4-14/14：参考匹配独立候选（逐项试用/强度/临时对照/一步采用），与赋色候选互斥。
const matchCandidate = createMatchCandidate({
  readBaseline: () => ({
    revision: state.revision,
    segment: state.doc?.creative_style ?? null,
    referenceId: referenceView.sessionId,
  }),
  previewDraft: async (segment) => {
    if (colorAssignment.active) colorAssignment.invalidate();
    await gestureController.apply([{
      kind: "creativeStyle", clear: false, segmentJson: JSON.stringify(segment),
    }]);
    await requestPreview();
  },
  commitDraft: async () => {
    const result = await gestureController.finish();
    if (result && result.status !== "confirmed" && result.status !== "unchanged") {
      throw new Error(result.reason || `gesture.${result.status}`);
    }
  },
  cancelDraft: async () => { await gestureController.cancel(); await requestPreview(); },
  status: (text) => status(text),
});

async function settleBeforeContextChange() {
  // 切照片/版本/离页/导出前废弃未采纳的赋色与匹配候选（不写历史）。
  colorAssignment.invalidate();
  matchCandidate.invalidate();
  syncSampleAssignUi();
  syncMatchCandidateUi();
  // 等必要的确认结算；未明时按原结算返回，不无限阻塞上下文切换。
  return gestureController.awaitSettleDecision();
}

/** V4-05/2.3：换片/切版/退出前先等末值确认结算（不含清晰帧），再按既有保存策略离页。 */
async function mayLeaveWithSettle(kind, resume, onStay = null) {
  await settleBeforeContextChange();
  return leaveController.mayLeave(kind, resume, onStay);
}

async function ensureGesture() {
  if (state.compare || state.serviceFrozen) {
    throw new Error(state.compare ? "「前」对比下不可编辑" : "离页处理中不可编辑");
  }
  return gestureController.ensure();
}
// V3-04/1.3（R1）：单张打开的回执序号。快速连续打开时只有最后一次能接替会话，
// 先发出的慢回执即使晚到也不得把路径／激活代次改回旧图。
const openSequence = createOpenSequence();
// V4-04/3.2：来源代次——换目录/换来源后旧激活与排队导航不得接管新来源。
let browseEpoch = 0;

/** 最多一个在途补丁、一个可替换的待办目标；松手优先冲刷最新目标再确认。 */
/**
 * FIX09/5.1：新建蒙版（人物/物体/深度）后把隐式草稿提交成确认基线。
 * 否则紧接着拖参数会被手势账本判 GestureOwned，切工具还会丢掉刚建的蒙版。
 * 与「进入绘制模式」「应用范围候选」两处的提交口径一致。
 */
async function commitNewMaskBaseline() {
  const activation = state.activationId;
  const out = await invoke("prod_commit_draft");
  if (activation !== state.activationId) return null;
  if (out?.document) {
    state.doc = out.document;
    state.draft = null;
    state.revision = out.revision ?? state.revision;
    state.manualMaskSegment = structuredClone(out.document.manual_masks ?? null);
    await refreshVariantIdentity();
    saveStatus.invalidate("confirmation");
    await refreshStatus();
  }
  return out;
}

function applyPatches(patches, options = {}) {
  return gestureController.apply(patches, options);
}

/** 松手先冲刷最新目标，再确认一次；确认结算不等待清晰帧（清晰帧独立请求）。 */
async function finishGesture() {
  const result = await gestureController.finish();
  if (result && result.status === "rejected") {
    fail(`末值确认被拒绝：${result.reason || "请核对当前确认值"}`);
  }
  return result;
}

async function cancelGesture() {
  await gestureController.cancel();
}

/** 撤销／重做的可用性由服务侧历史深度与禁编辑成因共同决定。 */
function syncHistory(history) {
  state.historyOn = historyEnabled(history);
  applyEditLock(current());
}

async function refreshStatus() {
  const st = await saveStatus.refresh();
  if (!st) return;
  syncHistory(st.history);
  setServiceFrozen(st.freeze);
  state.revision = st.revision ?? state.revision;
  state.editGeneration = st.renderGeneration ?? state.editGeneration;
  state.editContext = st.editContext ?? state.editContext;
}

/** 服务侧的禁编辑成因是权威值：UI 自己那份只是乐观镜像（取消离页不回解开「前」）。 */
function setServiceFrozen(freeze) {
  if (!freeze) return;
  const next = Boolean(freeze.leave);
  if (next === state.serviceFrozen) return;
  state.serviceFrozen = next;
  applyEditLock(current());
}

// ---- 覆盖层：裁剪框与渐变端点 ----
function composedToDevice(mapping, point) {
  return overlayRenderer.composedToDevice(mapping, point);
}

/** 源坐标 → 当前画面网格坐标；覆盖层与画布手势命中测试共用同一投影。 */
function overlayPoint(point) {
  if (!state.composition) return point;
  return geometrySourceToVisible(state.composition, point, state.compositionMode);
}

// ---- V4-15/5-7：景深/动态模糊的画布操作、命中、涂画与覆盖标记 ----
// 照片层放置（含缩放/位移）：把 P 格坐标映射到最终画面 O' 坐标；中性时返回 null。
function blurPhotoPlacement(composition = state.composition) {
  const stack = (state.draft ?? state.doc)?.composition;
  if (!stack?.enabled || !composition) return null;
  const photo = (stack.layers ?? []).find((layer) => contentKind(layer) === "photo");
  const t = photo?.transform;
  if (!t) return null;
  const cx = Number(t.center_x_permille ?? 500);
  const cy = Number(t.center_y_permille ?? 500);
  const scale = Number(t.scale_percent ?? 100) / 100;
  if (!Number.isFinite(scale) || scale <= 0) return null;
  if (cx === 500 && cy === 500 && scale === 1) return null;
  const out = outputSize(composition);
  return {
    left: (cx / 1000) * out.width - (out.width * scale) / 2,
    top: (cy / 1000) * out.height - (out.height * scale) / 2,
    scale,
  };
}
function photoToDisplayed(point, composition = state.composition) {
  const placement = blurPhotoPlacement(composition);
  if (!placement) return point;
  return { x: placement.left + point.x * placement.scale, y: placement.top + point.y * placement.scale };
}
function displayedToPhoto(point, composition = state.composition) {
  const placement = blurPhotoPlacement(composition);
  if (!placement) return point;
  return { x: (point.x - placement.left) / placement.scale, y: (point.y - placement.top) / placement.scale };
}
function blurSourceToDevice(source) {
  const visible = overlayPoint(source);
  return composedToDevice(state.mapping, photoToDisplayed(visible));
}
function blurPhotoNormToDevice(nx, ny) {
  const out = outputSize(state.composition);
  const displayed = photoToDisplayed({ x: nx * out.width, y: ny * out.height });
  return composedToDevice(state.mapping, displayed);
}
function blurHandleDevicePoint() {
  const view = photoBlurController?.overlayState?.();
  const center = state.blurPreviewCenter ?? {
    x: view?.motion?.center_x ?? 0.5,
    y: view?.motion?.center_y ?? 0.5,
  };
  return blurPhotoNormToDevice(center.x, center.y);
}
function blurPointerSource(event) {
  if (!state.composition || !state.mapping) return null;
  const p = displayedToPhoto(pointerPoint(event), state.composition);
  const w = visibleToSource(state.composition, p, state.compositionMode);
  if (!Number.isFinite(w.x) || !Number.isFinite(w.y)) return null;
  return w;
}
/** 画布指针 → 源图 S 像素坐标（逆转照片层放置、构图与形变）；留白或反投失效返回 null。 */
async function blurSourcePixel(event) {
  const w = blurPointerSource(event);
  if (!w) return null;
  const comp = state.composition;
  const sw = comp?.source?.width ?? state.size?.width ?? 0;
  const sh = comp?.source?.height ?? state.size?.height ?? 0;
  if (!sw || !sh) return null;
  let s = w;
  const identity = toolWarpIdentity();
  if (identity) {
    const projected = await warpProjector.project([w], "toSource", identity, warpActive(current()?.warp));
    s = projected?.[0] ?? w;
  }
  if (!(s.x >= 0 && s.y >= 0 && s.x < sw && s.y < sh)) return null;
  return { x: s.x, y: s.y, nx: s.x / sw, ny: s.y / sh, sw, sh };
}
function blurHandleHit(event) {
  if (!state.mapping) return false;
  const handle = blurHandleDevicePoint();
  const p = eventPoint(event);
  const backing = state.mapping.backing || 1;
  return Math.hypot(handle.x - p.x * backing, handle.y - p.y * backing) <= 14 * backing;
}
function applyBlurCenterFromPointer(event) {
  if (!state.composition) return;
  const p = displayedToPhoto(pointerPoint(event), state.composition);
  const out = outputSize(state.composition);
  const nx = Math.max(0, Math.min(1, p.x / Math.max(1, out.width)));
  const ny = Math.max(0, Math.min(1, p.y / Math.max(1, out.height)));
  state.blurPreviewCenter = { x: nx, y: ny };
  photoBlurController.draftMotionCenter(nx, ny);
  scheduleOverlay();
}
async function handleBlurPointerDown(event) {
  if (!state.mapping || !state.composition) return false;
  const op = state.blurCanvasOp;
  const view = photoBlurController?.overlayState?.();
  if (!view) return false;
  // 1) 径向中心手柄命中，或当前操作是移动中心：优先拖中心，不触发点焦。
  if (view.motion.mode === "radial" && (op === "center" || blurHandleHit(event))) {
    event.preventDefault();
    state.blurCenterDrag = { pointerId: event.pointerId, armed: op === "center" };
    try { canvas.setPointerCapture?.(event.pointerId); } catch { /* 无捕获 */ }
    if (op === "center") {
      applyBlurCenterFromPointer(event);
    } else {
      state.blurPreviewCenter = { x: view.motion.center_x, y: view.motion.center_y };
      scheduleOverlay();
    }
    return true;
  }
  // 2) 手工修正涂画。
  if (op === "paint" && photoBlurController.brushKind) {
    event.preventDefault();
    state.blurPaint = {
      pointerId: event.pointerId,
      kind: photoBlurController.brushKind,
      paths: [],
      current: [],
    };
    try { canvas.setPointerCapture?.(event.pointerId); } catch { /* 无捕获 */ }
    const src = await blurSourcePixel(event);
    if (state.blurPaint && state.blurPaint.pointerId === event.pointerId && src) {
      state.blurPaint.current.push({ x: src.x, y: src.y });
    }
    scheduleOverlay();
    return true;
  }
  // 3) 点焦：只在明确的点焦操作下。
  if (op === "focus") {
    event.preventDefault();
    const src = await blurSourcePixel(event);
    if (!src) {
      status("该处没有照片内容，无法点焦；保留上次焦点");
      return true;
    }
    photoBlurController.setFocusFromCanvas(src.nx, src.ny);
    return true;
  }
  return false;
}
async function handleBlurPointerMove(event) {
  if (state.blurCenterDrag && state.blurCenterDrag.pointerId === event.pointerId) {
    applyBlurCenterFromPointer(event);
    return true;
  }
  if (state.blurPaint && state.blurPaint.pointerId === event.pointerId) {
    const src = await blurSourcePixel(event);
    const paint = state.blurPaint;
    if (!paint || paint.pointerId !== event.pointerId) return true;
    if (!src) {
      // 反投失效或越出画面：断笔，重入画面另起一段。
      if (paint.current.length) {
        paint.paths.push(paint.current);
        paint.current = [];
      }
      return true;
    }
    const last = paint.current.at(-1);
    if (!last || Math.hypot(src.x - last.x, src.y - last.y) >= 1) {
      paint.current.push({ x: src.x, y: src.y });
      scheduleOverlay();
    }
    return true;
  }
  return false;
}
async function finishBlurPointer(event) {
  if (state.blurCenterDrag && state.blurCenterDrag.pointerId === event.pointerId) {
    state.blurCenterDrag = null;
    state.blurPreviewCenter = null;
    try { canvas.releasePointerCapture?.(event.pointerId); } catch { /* 无捕获 */ }
    photoBlurController.finishCanvasDraft();
    scheduleOverlay();
    return true;
  }
  if (state.blurPaint && state.blurPaint.pointerId === event.pointerId) {
    const paint = state.blurPaint;
    state.blurPaint = null;
    try { canvas.releasePointerCapture?.(event.pointerId); } catch { /* 无捕获 */ }
    if (paint.current.length) paint.paths.push(paint.current);
    const paths = paint.paths.filter((path) => path.length);
    if (!paths.length) {
      scheduleOverlay();
      return true;
    }
    const out = outputSize(state.composition);
    const radius = Math.max(4, Math.round(0.02 * Math.min(out.width, out.height)));
    photoBlurController.commitCorrection(paint.kind, {
      erase: paint.kind === "erase",
      radius,
      feather: 0.5,
      paths,
    });
    scheduleOverlay();
    return true;
  }
  return false;
}
function cancelBlurPointer() {
  if (state.blurCenterDrag) {
    const pointerId = state.blurCenterDrag.pointerId;
    state.blurCenterDrag = null;
    state.blurPreviewCenter = null;
    try { canvas.releasePointerCapture?.(pointerId); } catch { /* 无捕获 */ }
    photoBlurController.cancelCanvasDraft();
  }
  if (state.blurPaint) {
    const pointerId = state.blurPaint.pointerId;
    state.blurPaint = null;
    try { canvas.releasePointerCapture?.(pointerId); } catch { /* 无捕获 */ }
  }
  scheduleOverlay();
}
function drawBlurToolOverlay(ctx) {
  if (!stylePanelActive() || !state.mapping || !state.composition) return;
  const view = photoBlurController?.overlayState?.();
  if (!view) return;
  const comp = state.composition;
  const sw = comp.source?.width ?? 0;
  const sh = comp.source?.height ?? 0;
  // 清晰区间 / 过渡 / 无深度覆盖（服务只读网格，源图等比缩略）。
  if (state.blurDepthOverlay && state.blurDepthOverlay.width && sw && sh) {
    const overlay = state.blurDepthOverlay;
    const mapPoint = (p) => blurSourceToDevice({
      x: (p.x / overlay.width) * sw,
      y: (p.y / overlay.height) * sh,
    });
    drawMaskOverlay(ctx, overlay, mapPoint, "color");
  }
  const dof = view.dof;
  if (view.auto && sw && sh && (view.candidate || dof.enabled || dof.depth_ref)) {
    const p = blurSourceToDevice({ x: dof.focus_x * sw, y: dof.focus_y * sh });
    ctx.save();
    ctx.strokeStyle = "#e3ae65";
    ctx.lineWidth = 1.6;
    const r = 10;
    ctx.beginPath();
    ctx.moveTo(p.x - r, p.y);
    ctx.lineTo(p.x + r, p.y);
    ctx.moveTo(p.x, p.y - r);
    ctx.lineTo(p.x, p.y + r);
    ctx.stroke();
    ctx.beginPath();
    ctx.arc(p.x, p.y, 5, 0, Math.PI * 2);
    ctx.stroke();
    ctx.restore();
  }
  const motion = view.motion;
  if (motion.mode === "radial") {
    const p = blurHandleDevicePoint();
    ctx.save();
    ctx.strokeStyle = "#4ea8f2";
    ctx.fillStyle = "rgba(78,168,242,0.25)";
    ctx.lineWidth = 1.6;
    ctx.beginPath();
    ctx.arc(p.x, p.y, 9, 0, Math.PI * 2);
    ctx.fill();
    ctx.stroke();
    ctx.beginPath();
    ctx.arc(p.x, p.y, 2.5, 0, Math.PI * 2);
    ctx.fillStyle = "#4ea8f2";
    ctx.fill();
    ctx.restore();
  } else if (motion.enabled) {
    const out = outputSize(comp);
    const angle = (Number(motion.angle_degrees) || 0) * Math.PI / 180;
    const axisLen = Math.min(out.width, out.height) * 0.18;
    const dx = Math.cos(angle) * axisLen;
    const dy = Math.sin(angle) * axisLen;
    const a = composedToDevice(state.mapping, photoToDisplayed({
      x: out.width / 2 - dx, y: out.height / 2 - dy,
    }));
    const b = composedToDevice(state.mapping, photoToDisplayed({
      x: out.width / 2 + dx, y: out.height / 2 + dy,
    }));
    ctx.save();
    ctx.strokeStyle = "#4ea8f2";
    ctx.fillStyle = "#4ea8f2";
    ctx.lineWidth = 1.6;
    ctx.beginPath();
    ctx.moveTo(a.x, a.y);
    ctx.lineTo(b.x, b.y);
    ctx.stroke();
    const theta = Math.atan2(b.y - a.y, b.x - a.x);
    ctx.beginPath();
    ctx.moveTo(b.x, b.y);
    ctx.lineTo(b.x - 9 * Math.cos(theta - 0.4), b.y - 9 * Math.sin(theta - 0.4));
    ctx.moveTo(b.x, b.y);
    ctx.lineTo(b.x - 9 * Math.cos(theta + 0.4), b.y - 9 * Math.sin(theta + 0.4));
    ctx.stroke();
    ctx.restore();
  }
}

function repairPendingSourceMark() {
  const sr = state.sampledRepair;
  if (sr.tool === TOOL_KINDS.clone) {
    return sr.cloneSource && sr.cloneOffset == null ? sr.cloneSource : null;
  }
  return sr.pendingSource ?? null;
}

function repairStrokePreview() {
  const drag = state.pendingPointer;
  if (!drag || drag.mode !== "repairStroke") return null;
  const sr = state.sampledRepair;
  const start = drag.paths?.[0]?.[0] ?? null;
  let sourceAnchor = null;
  if (drag.tool === TOOL_KINDS.clone && start) {
    if (sr.cloneOffset) sourceAnchor = { x: start.x + sr.cloneOffset.x, y: start.y + sr.cloneOffset.y };
    else if (sr.cloneSource) sourceAnchor = sr.cloneSource;
  } else if (sr.pendingSource) {
    sourceAnchor = sr.pendingSource;
  }
  return { tool: drag.tool, paths: drag.paths, radius: drag.radius, sourceAnchor };
}

function colorSampleMarkCurrent() {
  const mark = state.colorSampleMark;
  const frame = state.paintedEdit;
  if (!mark || !frame) return null;
  const key = `${frame.frameActivation}|${frame.frameRevision}|${frame.view}|${frame.generation}`;
  return key === mark.key ? mark : null;
}

function drawOverlay() {
  overlayRenderer.render({
    mapping: state.mapping,
    compare: state.compare,
    composition: state.composition,
    compositionMode: state.compositionMode,
    tool: state.tool,
    localTool: state.localTool,
    levelLine: state.levelLine,
    repair: state.repair,
    sampledRepairs: segmentItems(current()),
    sampledSelectedId: state.sampledRepair.selectedId,
    markersHidden: state.sampledRepair.markersHidden ?? false,
    pendingRepairSource: state.tool === "repair" && !state.compare ? repairPendingSourceMark() : null,
    repairStroke: state.tool === "repair" && !state.compare ? repairStrokePreview() : null,
    repairProtectPaint: state.tool === "repair" && !state.compare ? state.repairProtectPaint : null,
    portraitPaint: state.tool === "portrait" && !state.compare ? state.portraitPaint : null,
    portraitOverlay: state.tool === "portrait" && !state.compare ? state.portraitOverlay : null,
    shapePart: state.tool === "portrait" && !state.compare ? portraitWorkspace?.shapePartView?.() ?? null : null,
    shapeCalibrationStart: state.tool === "portrait" && !state.compare
      ? portraitWorkspace?.shapeCalibrationStart?.() ?? null
      : null,
    person: state.person,
    liquifyHover: state.liquifyHover,
    refinePart: refineController.selectedPart(),
    gesture: state.gesture,
    fix02Pending: fix02OverlayPending,
    fix02LastInputT,
    doc: current(),
    maskOverlay: state.tool !== "gradient" || state.compare
      || ["refineLiquify", "bodyShape"].includes(state.localTool)
      ? null : objectCoverageOnCanvas() ?? state.maskOverlay,
    maskOverlayMode: objectCoverageOnCanvas() ? "color" : maskPanel.state.overlay,
    rangeCandidateOverlay: state.tool === "gradient" && !state.compare ? state.rangeCandidateOverlay : null,
    colorSampleMark: state.tool === "gradient" && !state.compare ? colorSampleMarkCurrent() : null,
    sampleMark: state.sampleMark,
    makeupOverlay: makeupController.overlay(),
    skinSpots: skinController.spots(),
    skinActive: skinController.activeSpot(),
    diagnosticOverlay: (ctx) => drawWorkDiagnosticOverlay(ctx),
  });
}

// ---- V4-12/10–11：工作图曝光/色域警示、统计与只读取样 ----
function diagnosticScopeLabel(scope) {
  if (scope === "fit") return "适窗抽样";
  if (scope === "full100") return "100% 实际区域";
  if (scope === "scaled") return "自定倍率区域";
  if (scope === "cropview") return "裁剪工具视图";
  return "当前视图";
}

function workDiagnosticSelection() {
  return {
    exposure: Boolean(state.diagnostics.exposure),
    gamut: Boolean(state.diagnostics.gamut),
  };
}

function diagnosticCheckActive() {
  return Boolean(state.doc?.hdr && !state.doc.hdr.blocked)
    && hdrViewState.selected === VIEW_HDR
    && selectionAny(state.diagnostics);
}

function syncWorkDiagnosticsLegend(selection) {
  if (!diagLegendEl) return;
  if (!selectionAny(selection)) {
    diagLegendEl.hidden = true;
    diagLegendEl.replaceChildren?.();
    return;
  }
  diagLegendEl.hidden = false;
  const items = legendItems(selection).map((item) => {
    const span = document.createElement("span");
    const swatch = document.createElement("i");
    swatch.className = "diag-swatch";
    if (swatch.style) swatch.style.background = item.color;
    const label = document.createElement("span");
    label.textContent = item.label;
    span.append(swatch, label);
    return span;
  });
  diagLegendEl.replaceChildren?.(...items);
}

function syncWorkDiagnosticsUi() {
  const selection = workDiagnosticSelection();
  if (diagExposureEl) diagExposureEl.checked = selection.exposure;
  if (diagGamutEl) diagGamutEl.checked = selection.gamut;
  if (diagPickEl) {
    diagPickEl.disabled = !state.sourceId;
    diagPickEl.setAttribute("aria-pressed", String(state.workDiagnosticPick));
    diagPickEl.textContent = state.workDiagnosticPick ? "取色中…点画面" : "取色";
  }
  syncWorkDiagnosticsLegend(selection);
  if (diagStatsEl) {
    if (!selectionAny(selection)) {
      diagStatsEl.textContent = "";
    } else if (state.workDiagnosticsPending) {
      diagStatsEl.textContent = "检查更新中…";
    } else if (state.workDiagnosticsFailed) {
      diagStatsEl.textContent = "检查失败，可调整视图后重试";
    } else if (
      state.workDiagnostics
      && selectionKey(state.workDiagnostics.selection) === selectionKey(selection)
    ) {
      diagStatsEl.textContent = formatWorkStats(
        state.workDiagnostics.stats,
        selection,
        diagnosticScopeLabel(state.workDiagnostics.scope),
      );
    } else {
      diagStatsEl.textContent = "等待当前视图检查结果";
    }
  }
  if (diagSampleEl) {
    diagSampleEl.textContent = state.workDiagnosticSample
      || (state.workDiagnosticPick ? "取色中：点击画面查看工作图取样（只读，不改编辑）" : "");
  }
}

function clearWorkDiagnostics({ exitPick = false } = {}) {
  state.workDiagnostics = null;
  state.workDiagnosticsPending = false;
  state.workDiagnosticsFailed = false;
  state.workDiagnosticSample = "";
  state.workDiagnosticMark = null;
  state.workDiagnosticOverlayCanvas = null;
  state.workDiagnosticOverlayKey = "";
  if (exitPick) state.workDiagnosticPick = false;
  syncWorkDiagnosticsUi();
}

function handleWorkDiagnosticsUpdated(update) {
  const current = workDiagnosticSelection();
  if (update.pending) {
    if (selectionKey(update.selection) !== selectionKey(current)) return;
    // 新请求入队即作废旧叠层：避免新画面到达时还按旧帧掩码绘制。
    state.workDiagnostics = null;
    state.workDiagnosticsPending = true;
    state.workDiagnosticsFailed = false;
    state.workDiagnosticSample = "";
    state.workDiagnosticMark = null;
    state.workDiagnosticOverlayCanvas = null;
    state.workDiagnosticOverlayKey = "";
    syncWorkDiagnosticsUi();
    drawOverlay();
    return;
  }
  if (update.failed) {
    if (update.selection && selectionKey(update.selection) !== selectionKey(current)) return;
    state.workDiagnostics = null;
    state.workDiagnosticsPending = false;
    state.workDiagnosticsFailed = true;
    state.workDiagnosticSample = "";
    state.workDiagnosticMark = null;
    state.workDiagnosticOverlayCanvas = null;
    state.workDiagnosticOverlayKey = "";
    syncWorkDiagnosticsUi();
    drawOverlay();
    return;
  }
  const diagnostics = update.diagnostics;
  if (!diagnostics || selectionKey(diagnostics.selection) !== selectionKey(current)) return;
  state.workDiagnostics = diagnostics;
  state.workDiagnosticsPending = false;
  state.workDiagnosticsFailed = false;
  state.workDiagnosticOverlayCanvas = null;
  state.workDiagnosticOverlayKey = "";
  syncWorkDiagnosticsUi();
  drawOverlay();
}

function workDiagnosticOverlaySurface(diagnostics, selection) {
  const width = Number(diagnostics.width) || Number(diagnostics.stats?.width) || 0;
  const height = Number(diagnostics.height) || Number(diagnostics.stats?.height) || 0;
  if (!(width > 0 && height > 0) || !diagnostics.mask?.length) return null;
  const key = `${diagnostics.seq}|${selectionKey(selection)}|${width}x${height}`;
  if (state.workDiagnosticOverlayCanvas && state.workDiagnosticOverlayKey === key) {
    return state.workDiagnosticOverlayCanvas;
  }
  const pixels = overlayPixels(diagnostics.mask, width, height, selection);
  const surface = document.createElement("canvas");
  surface.width = width;
  surface.height = height;
  const ctx = surface.getContext("2d");
  if (!ctx) return null;
  const imageData = typeof ImageData === "function"
    ? new ImageData(pixels, width, height)
    : { data: pixels, width, height };
  ctx.putImageData?.(imageData, 0, 0);
  state.workDiagnosticOverlayCanvas = surface;
  state.workDiagnosticOverlayKey = key;
  return surface;
}

function drawWorkDiagnosticOverlay(ctx) {
  if (!ctx || !state.mapping || state.compare || state.compareOverlay) return;
  drawBlurToolOverlay(ctx);
  const selection = workDiagnosticSelection();
  const diagnostics = state.workDiagnostics;
  if (selectionAny(selection) && diagnostics
    && selectionKey(diagnostics.selection) === selectionKey(selection)) {
    const surface = workDiagnosticOverlaySurface(diagnostics, selection);
    if (surface) {
      const destW = Number(diagnostics.frameWidth) || surface.width;
      const destH = Number(diagnostics.frameHeight) || surface.height;
      ctx.drawImage(surface, 0, 0, surface.width, surface.height,
        state.mapping.dx, state.mapping.dy, destW, destH);
    }
  }
  const mark = state.workDiagnosticMark;
  if (mark?.source && state.mapping && typeof overlayPoint === "function") {
    const point = composedToDevice(state.mapping, overlayPoint(mark.source));
    ctx.strokeStyle = "#f2c14e";
    ctx.lineWidth = 1.5;
    const r = 8;
    ctx.beginPath();
    ctx.moveTo(point.x - r, point.y);
    ctx.lineTo(point.x + r, point.y);
    ctx.moveTo(point.x, point.y - r);
    ctx.lineTo(point.x, point.y + r);
    ctx.stroke();
    ctx.beginPath();
    ctx.arc(point.x, point.y, 4, 0, Math.PI * 2);
    ctx.stroke();
  }
}

function setWorkDiagnosticSelection(next) {
  state.diagnostics = {
    exposure: Boolean(next.exposure),
    gamut: Boolean(next.gamut),
  };
  clearWorkDiagnostics();
  syncWorkDiagnosticsUi();
  drawOverlay();
  if (state.sourceId) {
    if (state.doc?.hdr && hdrViewState.selected === VIEW_HDR) {
      void syncHdrViewPresentation().catch((error) => fail(error?.message || String(error)));
    }
    void requestPreview().catch((error) => fail(error?.message || String(error)));
  }
}

async function sampleWorkDiagnosticAt(event) {
  if (!state.workDiagnosticPick || !state.sourceId || state.compare || !state.mapping) return;
  const rect = canvas.getBoundingClientRect();
  const px = Math.round((event.clientX - rect.left) * (canvas.width / (rect.width || 1)));
  const py = Math.round((event.clientY - rect.top) * (canvas.height / (rect.height || 1)));
  if (px < 0 || py < 0 || px >= canvas.width || py >= canvas.height) return;
  let rgba = null;
  let colorSpace = state.presentationReceipt?.frameColorSpace || state.displayMode.target || "sRGB";
  if (state.nativePhoto) {
    const presented = state.presentedFrame;
    if (!presented) {
      status("当前画面尚未就绪，请稍后再取色");
      return;
    }
    const ox = Math.round((canvas.width - presented.width) / 2);
    const oy = Math.round((canvas.height - presented.height) / 2);
    const fx = px - ox;
    const fy = py - oy;
    if (fx < 0 || fy < 0 || fx >= presented.width || fy >= presented.height) {
      status("该处没有照片像素，无法取色");
      return;
    }
    const sample = await invoke("prod_photo_sample", {
      req: { key: presented.key, x: fx, y: fy, width: 1, height: 1 },
    }).catch(() => null);
    if (!sample || sample.stale || sample.presentedKey !== presented.key
      || state.presentedFrame?.key !== presented.key
      || !Array.isArray(sample.rgba) || sample.rgba.length < 4) {
      status("当前画面正在更新，请稍后再取色");
      return;
    }
    rgba = sample.rgba;
    colorSpace = sample.colorSpace || colorSpace;
  } else {
    const ctx = canvas.getContext("2d");
    const data = ctx?.getImageData?.(px, py, 1, 1)?.data;
    if (!data || data.length < 4) {
      status("当前画面尚未就绪，请稍后再取色");
      return;
    }
    rgba = Array.from(data);
  }
  const source = composedToSource(pointerPoint(event), current()?.crop);
  state.workDiagnosticMark = { source };
  state.workDiagnosticSample = formatWorkSample(
    rgba.map((value) => Number(value)),
    source,
    colorSpace,
  );
  syncWorkDiagnosticsUi();
  drawOverlay();
  status("已读取工作图取样（只读，不改编辑）");
}

diagExposureEl?.addEventListener("change", () => {
  setWorkDiagnosticSelection({ ...state.diagnostics, exposure: Boolean(diagExposureEl.checked) });
});
diagGamutEl?.addEventListener("change", () => {
  setWorkDiagnosticSelection({ ...state.diagnostics, gamut: Boolean(diagGamutEl.checked) });
});
diagPickEl?.addEventListener("click", () => {
  state.workDiagnosticPick = !state.workDiagnosticPick;
  if (!state.workDiagnosticPick) state.workDiagnosticMark = null;
  syncWorkDiagnosticsUi();
  drawOverlay();
  status(state.workDiagnosticPick
    ? "取色模式：点击画面查看工作图取样（只读，不改编辑）"
    : "已退出工作图取色");
});

function objectCoverageOnCanvas() {
  if (state.tool === "gradient" && state.localTool === "object") return autoController.object.overlay;
  return null;
}

// ---- 画布指针：裁剪框与渐变端点 ----
function pointerPoint(event) {
  const rect = canvas.getBoundingClientRect();
  return pointerToComposed(pointerMapping(), rect, event.clientX, event.clientY);
}

/** V4-08/2.2：反投按当前取景换算，平移/缩放后即使新帧未到，下一次按下也落在正确内容上。 */
function pointerMapping() {
  const base = state.mapping;
  if (!base || state.compare || !state.sourceId) return base;
  if (state.view === "fit") return base;
  const active = activeViewGrid();
  if (!active) return base;
  const { grid } = active;
  const vp = resizeSurfaces();
  const z = viewZoom(state.view, state.zoom);
  const region = regionForZoom(grid, vp, state.pan, z);
  const regionW = Math.max(1, Math.min(Math.round(vp.width / z), grid.width));
  const regionH = Math.max(1, Math.min(Math.round(vp.height / z), grid.height));
  const backing = canvas.width / (canvas.clientWidth || canvas.width || 1);
  return {
    scale: z,
    scaleY: z,
    backing: Number.isFinite(backing) && backing > 0 ? backing : (window.devicePixelRatio || 1),
    dx: Math.round((canvas.width - regionW) / 2),
    dy: Math.round((canvas.height - regionH) / 2),
    originX: region.x,
    originY: region.y,
  };
}

function pointerSource(event) {
  if (!state.composition) return { x: Number.NaN, y: Number.NaN };
  return visibleToSource(state.composition, pointerPoint(event), state.compositionMode);
}

/**
 * C16-02 · 当帧形变是否作用于源坐标工具。
 * 形变只在「后」帧、非比较、非草稿、槽有生效形变时接线；此时画面显示 W，
 * 工具锚点必须回投到 S。返回当帧身份供核心查询核对，否则 null 走恒等。
 */
function toolWarpIdentity() {
  if (state.compare || comparison.comparing || state.draft) return null;
  if (state.compositionMode === "cropview") return null;
  if (!warpActive(current()?.warp)) return null;
  return { activation: state.activationId, revision: state.revision };
}

/**
 * C16-02 · 源坐标工具的落点：先在画面几何逆变换到构图前坐标（形变后 W），
 * 再按当帧形变回投到 S。失配返回 null，调用方不得写入。
 */
async function toolSource(event) {
  const point = pointerSource(event);
  if (!Number.isFinite(point.x) || !Number.isFinite(point.y)) return null;
  // V4-17/11：新形变段生效时按完整形变（旧槽 + 新段 + 范围）回投源网格，
  // 使形变后再补绘人物范围、局部蒙版或修复位置与呈现帧对齐。
  const refine = current()?.refine;
  if (refine && !state.compare && !comparison.comparing && !state.draft) {
    try {
      const out = await invoke("prod_refine_project", {
        req: {
          activation: state.activationId,
          revision: state.revision,
          direction: "toSource",
          points: [[point.x, point.y]],
        },
      });
      const q = out?.points?.[0];
      if (Array.isArray(q) && Number.isFinite(q[0]) && Number.isFinite(q[1])) {
        return { x: q[0], y: q[1] };
      }
    } catch {
      // 形变映射失配或核心拒绝：不接该落点。
    }
    return null;
  }
  const projected = await warpProjector.project(
    [point], "toSource", toolWarpIdentity(), warpActive(current()?.warp),
  );
  return projected?.[0] ?? null;
}

/** V4-17/10：形变标定/支撑笔迹的源坐标落点（与 toolSource 同一完整形变口径）。 */
async function shapeToolSource(event) {
  return toolSource(event);
}

/**
 * C16-02 · 标记显示的投影：把 S 锚点投到形变后 W，供覆盖层定位。
 * 批量且失配时保留原点（只影响标记，不影响已存数据）。
 */
function refineProjectionIdentity() {
  if (state.compare || comparison.comparing || state.draft) return null;
  if (!current()?.refine) return null;
  return { activation: state.activationId, revision: state.revision };
}

async function projectMarksToView(points) {
  if (!points.length) return points;
  const refine = refineProjectionIdentity();
  if (refine) {
    try {
      const out = await invoke("prod_refine_project", {
        req: {
          activation: refine.activation,
          revision: refine.revision,
          direction: "toView",
          points: points.map((p) => [p.x, p.y]),
        },
      });
      const projected = (out?.points ?? []).map(([x, y]) => ({ x, y }));
      if (projected.length === points.length
          && projected.every((p) => Number.isFinite(p.x) && Number.isFinite(p.y))) {
        return projected;
      }
    } catch {
      // 映射失配时退回原坐标，不阻断覆盖显示。
    }
    return points;
  }
  const projected = await warpProjector.project(
    points, "toWarp", toolWarpIdentity(), warpActive(current()?.warp),
  );
  return projected ?? points;
}

async function marksToWarp(points) {
  return projectMarksToView(points);
}

// 显示侧投影缓存：覆盖层同步绘制，不能 await。异步投影后写缓存再重绘。
// key 含当帧身份与所有标记坐标，任一变化即整批失效。
let warpMarkCache = { key: "", map: new Map() };
let warpMarkPending = false;
async function refreshWarpMarks() {
  if (warpMarkPending) return;
  warpMarkPending = true;
  try {
    const refine = refineProjectionIdentity();
    const identity = refine ?? toolWarpIdentity();
    if (!identity) {
      if (warpMarkCache.key !== "") {
        warpMarkCache = { key: "", map: new Map() };
        scheduleOverlay();
      }
      return;
    }
    const doc = current();
    const marks = [];
    if (state.tool === "repair") {
      for (const spot of repairSpots(doc)) marks.push(spot.center);
    } else if (state.tool === "gradient" && state.localTool === "skin") {
      for (const spot of skinController.spots()) marks.push({ x: spot.x, y: spot.y });
    }
    const key = `${refine ? "r" : "w"}|${identity.activation}|${identity.revision}|${marks.map((p) => `${p.x},${p.y}`).join(";")}`;
    if (key === warpMarkCache.key) return;
    const projected = refine
      ? await projectMarksToView(marks)
      : await warpProjector.project(marks, "toWarp", identity, true);
    if (!projected) return;
    const map = new Map();
    marks.forEach((p, i) => map.set(`${p.x},${p.y}`, projected[i]));
    warpMarkCache = { key, map };
    scheduleOverlay();
  } finally {
    warpMarkPending = false;
  }
}

/** 同步读取标记的显示坐标：形变生效时取投影缓存，未就绪时退化为原坐标。 */
function warpMarkPoint(point) {
  return warpMarkCache.map.get(`${point.x},${point.y}`) ?? point;
}

function eventPoint(event) {
  const rect = canvas.getBoundingClientRect();
  return { x: event.clientX - rect.left, y: event.clientY - rect.top };
}

function nearHandle(event, point) {
  const m = state.mapping;
  const device = composedToDevice(m, overlayPoint(point));
  const p = eventPoint(event);
  const backing = m.backing || 1;
  const tolerance = 14 * backing;
  return Math.hypot(device.x - p.x * backing, device.y - p.y * backing) <= tolerance;
}

canvas.style.touchAction = "none";

// ---- 局部画布手势：线性／径向／画笔；候选节流替换，松手整笔确认 ----

function newLocalRegionId() {
  const id = allocateRegionId(localRegions(current()), state.nextRegionId);
  state.nextRegionId = id;
  return id;
}

function linearDown(event, point, region) {
  if (region?.geometry?.kind === "linear") {
    const g = region.geometry;
    if (nearHandle(event, g.end)) return { mode: "linearEnd", regionId: region.id, which: "end" };
    if (nearHandle(event, g.start)) return { mode: "linearEnd", regionId: region.id, which: "start" };
  }
  if (!insideSource(point, state.size)) {
    status("开始局部手势要先落在图像内");
    return null;
  }
  return { mode: "linearNew", start: point, end: point };
}

function radialDown(event, point, region) {
  if (region?.geometry?.kind === "radial") {
    for (const handle of radialHandles(region)) {
      if (!nearHandle(event, handle)) continue;
      if (handle.which === "center") {
        return { mode: "radialMove", regionId: region.id, grab: point, center: { ...region.geometry.center } };
      }
      return { mode: "radialAxis", regionId: region.id, which: handle.which };
    }
  }
  if (!insideSource(point, state.size)) {
    status("开始局部手势要先落在图像内");
    return null;
  }
  return {
    mode: "radialNew",
    center: clampSourcePoint(point, state.size),
    feather: region?.geometry?.feather ?? 0.5,
  };
}

function brushDown(event, point, region) {
  if (!insideSource(point, state.size)) {
    status("开始局部手势要先落在图像内");
    return null;
  }
  // FIX08/R03：照片层变换后返回修边，旧/未就绪的合成帧不接源落点；
  // 只有同激活同修订、未叠层变换的 c18-tool 帧才允许落笔到正确 S 坐标。
  if (photoLayerTransformed() && !edgeStrokeAllowed()) {
    status("当前是叠加了层变换的合成帧，不能在此修边；请在未变换的工具帧上落笔。");
    return null;
  }
  const drag = {
    mode: "brush",
    base: [],
    params: {},
    enabled: true,
    stroke: {
      erase: false,
      radius: state.brush.radius,
      feather: state.brush.feather,
      paths: [[clampSourcePoint(point, state.size)]],
    },
    outside: false,
    sent: false,
  };
  if (region?.geometry?.kind === "brush" || isAutoKind(region?.geometry?.kind)) {
    drag.regionId = region.id;
    drag.params = region.params ?? {};
    drag.enabled = region.enabled !== false;
    if (isAutoKind(region.geometry.kind)) {
      drag.autoKind = region.geometry.kind;
      drag.autoInverted = Boolean(region.geometry.inverted);
      drag.objectId = region.geometry.object_id;
      drag.base = region.geometry.strokes ?? [];
      drag.stroke.erase = state.brush.erase;
    } else {
      drag.base = region.geometry.strokes ?? [];
      // 首笔必须是加画：没有加画笔画时勾了擦除也先画一笔
      drag.stroke.erase = state.brush.erase && drag.base.some((stroke) => !stroke.erase);
    }
  } else {
    drag.regionId = drawRegionId(current());
    state.selectedRegionId = drag.regionId;
    drag.stroke.erase = false;
  }
  const modes = canvasModes.snapshot();
  if ((modes.paintMaskProtection || modes.refineMode) && modes.maskDrawTarget != null) {
    drag.stroke.erase = state.brush.erase;
  }
  if (modes.paintMaskProtection && modes.maskDrawTarget != null) {
    drag.protection = { id: modes.maskDrawTarget, activation: state.activationId, context: state.editContext };
  }
  return drag;
}

function brushPatch(drag) {
  // V3-14/3.3：补擦模式——画布笔画写选中蒙版的 refine（蒙版级人工补擦），
  // 与组件几何分开；走 maskPatch 手势账本，一笔一撤销。
  const modes = canvasModes.snapshot();
  if (modes.refineMode && modes.maskDrawTarget != null) {
    const base = state.manualMaskSegment ?? current()?.manual_masks ?? { version: 1, masks: [] };
    const next = addRefineStroke(base, modes.maskDrawTarget, drag.stroke);
    state.manualMaskSegment = next;
    void refreshMaskOverlay();
    return maskPatch(next);
  }
  const geometry = drag.autoKind
    ? {
        kind: drag.autoKind,
        object_id: drag.objectId,
        inverted: drag.autoInverted,
        strokes: [...drag.base, autoStroke(drag.stroke, drag.autoInverted)],
      }
    : { kind: "brush", strokes: [...drag.base, drag.stroke] };
  return commitRegionPatch({
    id: drag.regionId,
    enabled: drag.enabled,
    geometry,
    params: drag.params,
  });
}

function lastPathPoint(paths) {
  const path = paths.at(-1);
  return path?.at(-1) ?? null;
}

/** 屏幕点击余量折算成源像素：14 设备像素，与局部手柄同一容差。 */
function repairHitTolerance() {
  const m = state.mapping;
  const scale = (m?.scale || 1) * (m?.backing || 1);
  return scale > 0 ? 14 / scale : 0;
}

/** 拖动已有标记：只改中心，半径不动。 */
async function repairMove(event, drag) {
  const raw = await toolSource(event);
  if (!raw || !Number.isFinite(raw.x) || !Number.isFinite(raw.y)) return;
  const point = clampSourcePoint(raw, state.size);
  const spot = repairSpots(current()).find((item) => item.id === drag.id);
  if (!spot) return;
  const center = spotCenter(point);
  if (center.x === spot.center.x && center.y === spot.center.y) return;
  drag.sent = true;
  await applyPatches([spotPatch({ ...spot, center })]);
}

async function localMove(event, drag) {
  const raw = await toolSource(event);
  if (!raw || !Number.isFinite(raw.x) || !Number.isFinite(raw.y)) {
    fail("局部换算失败：画面映射未就绪或形变映射失配");
    return;
  }
  const point = clampSourcePoint(raw, state.size);
  if (drag.mode === "linearNew") {
    drag.end = point;
    if (!gradientUsable(drag.start, drag.end, state.size)) return;
    drag.regionId = drawRegionId(current());
    state.selectedRegionId = drag.regionId;
    drag.mode = "linearEnd";
    drag.which = "end";
    drag.sent = true;
    await applyPatches([
      commitRegionPatch({ id: drag.regionId, enabled: true, geometry: { kind: "linear", start: drag.start, end: drag.end }, params: {} }),
    ]);
    return;
  }
  if (drag.mode === "linearEnd") {
    const region = drawRegions(current()).find((r) => r.id === drag.regionId);
    if (!region || region.geometry?.kind !== "linear") return;
    const g = region.geometry;
    const start = drag.which === "start" ? point : g.start;
    const end = drag.which === "end" ? point : g.end;
    if (!gradientUsable(start, end, state.size)) return;
    drag.sent = true;
    await applyPatches([commitRegionPatch({ ...region, geometry: { kind: "linear", start, end } })]);
    return;
  }
  if (drag.mode === "radialNew") {
    const geometry = radialFromDrag(drag.center, point, state.size, drag.feather);
    if (geometry.radius_x <= 1 && geometry.radius_y <= 1) return;
    if (!drag.regionId) {
      drag.regionId = drawRegionId(current());
      state.selectedRegionId = drag.regionId;
    }
    drag.sent = true;
    await applyPatches([commitRegionPatch({ id: drag.regionId, enabled: true, geometry, params: {} })]);
    return;
  }
  if (drag.mode === "radialAxis") {
    const region = drawRegions(current()).find((r) => r.id === drag.regionId);
    if (!region || region.geometry?.kind !== "radial") return;
    const g = region.geometry;
    const geometry =
      drag.which.startsWith("x")
        ? { ...g, radius_x: Math.max(1, Math.min(state.size.width, Math.abs(point.x - g.center.x))) }
        : { ...g, radius_y: Math.max(1, Math.min(state.size.height, Math.abs(point.y - g.center.y))) };
    drag.sent = true;
    await applyPatches([commitRegionPatch({ ...region, geometry })]);
    return;
  }
  if (drag.mode === "radialMove") {
    const region = drawRegions(current()).find((r) => r.id === drag.regionId);
    if (!region || region.geometry?.kind !== "radial") return;
    const g = region.geometry;
    const center = clampSourcePoint(
      { x: drag.center.x + (raw.x - drag.grab.x), y: drag.center.y + (raw.y - drag.grab.y) },
      state.size,
    );
    drag.sent = true;
    await applyPatches([commitRegionPatch({ ...region, geometry: { ...g, center } })]);
    return;
  }
  if (drag.mode === "brush") {
    if (!insideSource(raw, state.size)) {
      // 出图的笔迹不入档：进入时另起子路径，避免沿边连线
      drag.outside = true;
      return;
    }
    if (drag.outside) {
      drag.stroke.paths.push([point]);
      drag.outside = false;
    } else {
      const last = lastPathPoint(drag.stroke.paths);
      if (last && Math.hypot(point.x - last.x, point.y - last.y) < 0.5) return;
      if (strokePointCount(drag.stroke) >= MAX_STROKE_POINTS) {
        status("笔画已达 512 点上限：松手确认后再画下一笔");
        return;
      }
      drag.stroke.paths.at(-1).push(point);
    }
    if (!drag.protection) {
      drag.sent = true;
      await applyPatches([brushPatch(drag)]);
    }
  }
}

// 手推动的是 W，不沿已变形像素回投。本次映射固定在按下时实际绘制的帧。
function matchesLiquifyPaint(paint) {
  return paint && paint.activation === state.activationId && paint.context === state.editContext
    && paint.revision === state.revision && paint.view === state.publishedView?.generation
    && paint.observe === "after" && paint.tool === state.tool && paint.localTool === "liquify"
    && state.tool === "gradient" && state.localTool === "liquify"
    && paint.width === canvas.width && paint.height === canvas.height
    && !state.compare && !comparison.comparing && !state.serviceFrozen;
}

function liquifyPoint(event, paint) {
  if (!matchesLiquifyPaint(paint)) return null;
  const rect = canvas.getBoundingClientRect();
  const x = event.clientX - rect.left;
  const y = event.clientY - rect.top;
  if (x < 0 || y < 0 || x >= rect.width || y >= rect.height) return null;
  const o = pointerToComposed(paint.mapping, rect, event.clientX, event.clientY);
  if (o.x < paint.origin.x || o.y < paint.origin.y
    || o.x >= paint.origin.x + paint.grid.width || o.y >= paint.origin.y + paint.grid.height) return null;
  const w = visibleToSource(paint.composition, o, paint.mode);
  return insideSource(w, state.size) ? { o, w } : null;
}

// V3-17：自由液化/脸形身形共用 liquifyPoint 的映射，只在工具与帧校验上区分。
function matchesRefinePaint(paint) {
  const tool = state.localTool === "refineLiquify" || state.localTool === "bodyShape";
  return tool && paint && paint.activation === state.activationId && paint.context === state.editContext
    && paint.revision === state.revision && paint.view === state.publishedView?.generation
    && paint.observe === "after" && paint.tool === state.tool && paint.localTool === state.localTool
    && state.tool === "gradient"
    && paint.width === canvas.width && paint.height === canvas.height
    && !state.compare && !comparison.comparing && !state.serviceFrozen;
}

function refinePoint(event, paint) {
  if (!matchesRefinePaint(paint)) return null;
  const rect = canvas.getBoundingClientRect();
  const x = event.clientX - rect.left;
  const y = event.clientY - rect.top;
  if (x < 0 || y < 0 || x >= rect.width || y >= rect.height) return null;
  const o = pointerToComposed(paint.mapping, rect, event.clientX, event.clientY);
  if (o.x < paint.origin.x || o.y < paint.origin.y
    || o.x >= paint.origin.x + paint.grid.width || o.y >= paint.origin.y + paint.grid.height) return null;
  const w = visibleToSource(paint.composition, o, paint.mode);
  return insideSource(w, state.size) ? { o, w } : null;
}

function queueLiquify(stroke) {
  return applyPatches([{
    kind: "liquify", strokeIndex: stroke.index,
    liquify: { points: stroke.points.slice(), radius: stroke.radius, strength: stroke.strength },
  }]);
}

function refinePatch(segment) {
  return { kind: "refine", segmentJson: JSON.stringify(segment) };
}

// V4-17/14：等手势登记（含前一结算）后再取基线与当前帧映射，避免下一笔覆盖刚确认的修改。
async function refreshRefineStroke(stroke) {
  try {
    await stroke.ready;
  } catch {
    return false;
  }
  if (stroke.cancelled) return false;
  if (state.activationId !== stroke.paint.activation || state.editContext !== stroke.paint.context) return false;
  if (state.tool !== "gradient" || state.localTool !== "refineLiquify") return false;
  const fresh = state.paintedEdit && matchesRefinePaint(state.paintedEdit)
    ? state.paintedEdit
    : { ...stroke.paint, revision: state.revision };
  if (!matchesRefinePaint(fresh)) return false;
  stroke.paint = fresh;
  stroke.baseline = state.doc?.refine ?? null;
  refineController.beginStroke();
  return true;
}

// 用起笔帧的确认修订投影，画面草稿变化后仍沿用同一份基线。
async function refineStrokeDraft(stroke) {
  const sequence = ++stroke.sequence;
  const { paint, brush, baseline, options } = stroke;
  if (!matchesRefinePaint(paint)) return null;
  const out = await invoke("prod_refine_project", {
    req: {
      activation: paint.activation, revision: paint.revision,
      direction: "toSource", points: stroke.points.map((p) => [p.x, p.y]),
    },
  });
  if (sequence !== stroke.sequence || !matchesRefinePaint(paint)) return null;
  const mapped = out.points.map(([x, y]) => ({ x, y }));
  if (brush === "freeze") return refineController.freezeDraft(mapped, baseline, options.size);
  if (brush === "restore") {
    const targets = baseline?.liquify?.strokes.map((item) => item.id) ?? [];
    return refineController.restoreDraft(targets, mapped.at(-1), baseline, options.size, options.strength);
  }
  return refineController.previewStroke(mapped, baseline, { ...options, breaks: stroke.breaks }, brush);
}

function queueRefineStroke(stroke) {
  const updating = refineStrokeDraft(stroke);
  return updating.then((draft) => draft && applyPatches([refinePatch(draft)]));
}

async function abortLiquify(error) {
  if (state.refineStroke) state.refineStroke.cancelled = true;
  state.warpStroke = null;
  state.refineStroke = null;
  await cancelGesture();
  if (error) fail(error?.message || String(error));
}

/**
 * V3-08：画布取样。读当前帧在点击处的显示像素，反投到源网格，生成曲线标记或分色候选。
 * 取样是查看状态、不写历史；请求序号守卫让同帧乱序回包只有最新一份生效。
 */
async function handleCanvasSample(event) {
  const mode = state.sampleMode;
  const seq = state.sampleGuard.request();
  const gen = state.sampleGuard.generation();
  try {
    const rect = canvas.getBoundingClientRect();
    const px = Math.round((event.clientX - rect.left) * (canvas.width / rect.width));
    const py = Math.round((event.clientY - rect.top) * (canvas.height / rect.height));
    if (px < 0 || py < 0 || px >= canvas.width || py >= canvas.height) return;
    let rgba = null;
    let alpha = 0;
    if (state.nativePhoto) {
      const presented = state.presentedFrame;
      if (!presented) {
        status("当前画面尚未就绪，请稍后再取样");
        return;
      }
      const ox = Math.round((canvas.width - presented.width) / 2);
      const oy = Math.round((canvas.height - presented.height) / 2);
      const fx = px - ox;
      const fy = py - oy;
      if (fx < 0 || fy < 0 || fx >= presented.width || fy >= presented.height) {
        status("该处透明或构图空白，无法取样；请用手动输入");
        return;
      }
      // V4-08：原生照片层模式下网页画布照片区透明，从当前呈现纹理按帧身份取像素。
      const sample = await invoke("prod_photo_sample", {
        req: { key: presented.key, x: fx, y: fy, width: 1, height: 1 },
      }).catch(() => null);
      if (!state.sampleGuard.isCurrent(seq, gen)) return;
      if (!sample || sample.stale || sample.presentedKey !== presented.key
          || state.presentedFrame?.key !== presented.key
          || !Array.isArray(sample.rgba) || sample.rgba.length < 4) {
        status("当前画面正在更新，请稍后再取样");
        return;
      }
      rgba = sample.rgba;
      alpha = rgba[3] / 255;
    } else {
      const ctx = canvas.getContext("2d");
      // 可能有独立 display-p3 上下文，getImageData 返回的是解码后的 RGB（0..255）。
      const data = ctx.getImageData(px, py, 1, 1).data;
      // 异步边界后校验：切图/切版本/切对照会 reset 守卫，作废旧回包。
      await Promise.resolve();
      if (!state.sampleGuard.isCurrent(seq, gen)) return;
      rgba = data;
      alpha = data[3] / 255;
    }
    if (!isSampleable(alpha)) {
      status("该处透明或构图空白，无法取样；请用手动输入");
      return;
    }
    const rgb = [rgba[0] / 255, rgba[1] / 255, rgba[2] / 255];
    const composed = pointerPoint(event);
    const src = composedToSource(composed, current()?.crop);
    state.sampleMark = { source: src, kind: mode };
    if (mode === "curve") {
      state.curveSampleTick = curveTick(rgb, state.sampleChannel);
      // 标记画在曲线编辑器的输入轴上；取样通道需与当前显示的通道一致才可见。
      if (state.sampleChannel === state.curveEditor?.channel()) {
        state.curveEditor?.setSampleTick(state.curveSampleTick);
      }
      showSampleMark(`取样 ${state.sampleChannel}：${state.curveSampleTick}/4096 · 源(${Math.round(src.x)},${Math.round(src.y)})`);
    } else if (mode === "split") {
      const hue = hueOf(rgb);
      if (hue === null) {
        status("该处色度不足（灰），分色范围保持原值；请用手动输入色相");
        return;
      }
      state.splitDraft = splitCandidate(hue);
      // 候选宽度/过渡沿用当前文档值，只更新中心色相。
      const currentSplit = splitParams(current());
      state.splitDraft.width_deg = currentSplit.width_deg || state.splitDraft.width_deg;
      state.splitDraft.softness_deg = currentSplit.softness_deg || state.splitDraft.softness_deg;
      state.lightColorControls?.setSampleCandidate(state.splitDraft, true);
      showSampleMark(`取样色相 ${Math.round(hue)}° · 源(${Math.round(src.x)},${Math.round(src.y)})`);
      showSplitOverlay(state.splitDraft);
    }
    drawOverlay();
  } catch (error) {
    fail(error?.message || String(error));
  }
}

/** 进入/退出取样模式：只改查看状态，取消当前候选与标记。 */
function toggleSampleMode(mode, button) {
  const picking = state.sampleMode !== mode;
  state.sampleMode = picking ? mode : null;
  if (mode === "curve") state.sampleChannel = document.getElementById("sample-channel")?.value ?? "luma";
  if (!picking) {
    state.curveSampleTick = null;
    state.curveEditor?.setSampleTick(null);
    state.splitDraft = null;
    state.splitOverlay = null;
    state.sampleMark = null;
  }
  // 同步两个入口的按钮 pressed 态。
  const curveBtn = document.getElementById("curve-sample-pick");
  if (curveBtn) {
    const on = state.sampleMode === "curve";
    curveBtn.setAttribute("aria-pressed", on ? "true" : "false");
    curveBtn.textContent = on ? "取色中…点画面" : "点画面取样";
  }
  state.lightColorControls?.setSampleCandidate(state.splitDraft, state.sampleMode === "split");
  drawOverlay();
  status(picking ? "取样模式：点击画面取色；再次点按钮或按 Esc 取消" : "已退出取样模式");
}

/** 采用分色候选：中心/宽度/过渡一次写入，只确认一步（审阅 R2）。 */
async function adoptSplitDraft() {
  const candidate = state.splitDraft;
  if (!candidate) return;
  try {
    await patchLightColor((doc) => withSplitFields(doc, candidate), { commit: true });
    state.splitDraft = null;
    state.sampleMode = null;
    state.splitOverlay = null;
    state.sampleMark = null;
    state.lightColorControls?.setSampleCandidate(null, false);
    drawOverlay();
    status(`已采用分色范围：中心 ${candidate.center_hue_deg}°`);
  } catch (error) {
    fail(error?.message || String(error));
  }
}

/** 取消取样：丢弃候选与标记，可重新取样。 */
function cancelSample() {
  state.splitDraft = null;
  state.curveSampleTick = null;
  state.curveEditor?.setSampleTick(null);
  state.splitOverlay = null;
  state.sampleMark = null;
  state.sampleMode = null;
  state.lightColorControls?.setSampleCandidate(null, false);
  const curveBtn = document.getElementById("curve-sample-pick");
  if (curveBtn) {
    curveBtn.setAttribute("aria-pressed", "false");
    curveBtn.textContent = "点画面取样";
  }
  drawOverlay();
  status("已取消取样，可重新取色");
}

// V3-08：曲线取样按钮与通道选择。取样模式互斥，进入一个会退出另一个。
document.getElementById("curve-sample-pick")?.addEventListener("click", (event) =>
  toggleSampleMode("curve", event.currentTarget),
);
document.getElementById("sample-channel")?.addEventListener("change", (event) => {
  state.sampleChannel = event.target.value;
});

/** 取样结果提示（查看状态，不写历史）。 */
function showSampleMark(text) {
  if (histogramNote) histogramNote.dataset.sample = text;
  status(text);
}

/** 分色影响范围浮层：在画面上叠加一个只读标记，采用/取消时清除。 */
function showSplitOverlay(candidate) {
  // 覆盖层由 overlayRenderer 统一绘制；这里只保存候选，采用/取消清空。
  state.splitOverlay = candidate;
  drawOverlay();
}

canvas.addEventListener("pointerdown", async (event) => {
  if (!state.sourceId || state.compare) return;
  state.canvasPointerId = event.pointerId;
  // V4-12/11：工作图只读取色优先于曲线取样；只读像素，不写编辑/历史。
  if (state.workDiagnosticPick && state.tool === "view" && state.mapping && !state.compareOverlay) {
    event.preventDefault();
    await sampleWorkDiagnosticAt(event);
    return;
  }
  // V3-08：取样模式优先——点击画面取色，反投源坐标，生成曲线标记/分色候选（不写历史）。
  if (state.sampleMode) {
    event.preventDefault();
    handleCanvasSample(event);
    return;
  }
  // V4-16/3：局部颜色范围取点（以实际呈现帧几何逆映射回源坐标）。
  if (state.tool === "gradient" && canvasModes.snapshot().rangeColorPick) {
    event.preventDefault();
    void pickColorRangeAt(event);
    return;
  }
  const doc = current();
  // C21：候选点焦态下，画布点击是选焦点（首版 O→深度栅格等比映射），不触发其他工具；
  // 同候选内可反复改点，应用前允许逐点检查。
  if (lensController.candidate) {
    const point = pointerPoint(event);
    const ow = Math.max(1, state.size.width);
    const oh = Math.max(1, state.size.height);
    if (lensController.setFocusFromCanvas(point.x / ow, point.y / oh)) {
      refreshPanel();
      return;
    }
  }
  // V4-15/7：风格工具下由当前明确的画布操作（焦点/中心/涂画）决定命中；不拦截普通取景。
  if (stylePanelActive() && await handleBlurPointerDown(event)) return;
  try {
    if (state.levelling && state.tool === "crop") {
      // 拉水平：一条两点线，松手时交给 Rust 求角度，预览中只画线
      canvas.setPointerCapture(event.pointerId);
      const start = pointerPoint(event);
      state.levelLine = { start, end: start };
      drawOverlay();
      return;
    }
    if (state.tool === "crop") {
      canvas.setPointerCapture(event.pointerId);
      // 裁框存在 G 上：工具视图里指针落点就是 G 坐标，不反投到源。
      // FIX07-03：框内＝移动、四角＝缩放、框外＝新建，三种意图在按下时定死。
      const start = pointerPoint(event);
      const grid = state.geometryReport?.cropView
        ? { width: state.geometryReport.cropView.grid.width, height: state.geometryReport.cropView.grid.height }
        : state.size;
      const quad = state.geometryReport?.cropView?.quad ?? null;
      const tolerance = 10 / Math.max(state.mapping?.scale || 1, 0.001);
      const hit = doc.crop && state.composition
        ? cropHitTest(doc.crop, start, tolerance)
        : null;
      state.pendingPointer = {
        kind: "crop",
        mode: hit?.mode ?? "new",
        corner: hit?.corner ?? null,
        startCrop: doc.crop ? { ...doc.crop } : null,
        grid,
        quad,
        ratio: ratioOf(state.cropAspect),
        context: state.editContext,
        start,
        end: start,
        lastRect: null,
        sent: false,
      };
      await ensureGesture();
    } else if (state.tool === "gradient" && state.localTool === "person" && state.person.candidates?.length) {
      const person = state.person;
      const activation = state.activationId;
      const source = await toolSource(event);
      if (!source || activation !== state.activationId || person !== state.person
          || state.tool !== "gradient" || state.localTool !== "person") return;
      const hits = person.candidates.flatMap((candidate, index) =>
        source.x >= candidate.x0 && source.x <= candidate.x1
        && source.y >= candidate.y0 && source.y <= candidate.y1 ? [index] : []);
      if (hits.length) selectPersonCandidate(hits[(hits.indexOf(person.selected) + 1) % hits.length]);
    } else if (state.tool === "gradient" && state.localTool === "object") {
      // V3-14/2.2：点选物体——把已绘制帧的落点回投到 S，在所见实例上命中；
      // 重复点同一处循环改选，只命中背景不改选。不写历史，确认时才建对象。
      event.preventDefault();
      const source = await toolSource(event);
      if (!source) return;
      await autoController.hitObject(source.x, source.y);
      syncLocalPanel(current());
      drawOverlay();
    } else if (state.tool === "gradient" && state.localTool === "depth") {
      // V3-14/2.4：把画面落点回投到 S、归一后按所见候选采样深度，取近/远两点。
      event.preventDefault();
      const source = await toolSource(event);
      if (!source || !state.size?.width || !state.size?.height) return;
      const nx = source.x / state.size.width;
      const ny = source.y / state.size.height;
      if (nx < 0 || nx > 1 || ny < 0 || ny > 1) return;
      await depthBandController.pick(nx, ny);
      drawOverlay();
    } else if (state.tool === "gradient" && state.localTool === "skin") {
      // FIX07：肤质点位先于通用局部选区分支；否则这个分支永不可达，
      // 100% 画布的落点/移点/半径手势都进不了 skinController。
      // C16-02：形变生效时把画面落点回投到 S 再交给皮肤工具。
      const source = await toolSource(event);
      if (source && skinController.onPointerDown(source, event)) {
        canvas.setPointerCapture(event.pointerId);
      }
    } else if (state.tool === "gradient" && state.localTool === "liquify") {
      const paint = state.paintedEdit;
      if (event.button !== 0 || !event.isPrimary || state.gesture || state.gesturePending
        || paint?.generation !== state.editGeneration) return;
      const point = liquifyPoint(event, paint);
      const strength = Number(document.getElementById("warp-strength").value);
      if (!point || !(strength > 0)) return;
      canvas.setPointerCapture(event.pointerId);
      state.warpStroke = {
        paint, strength, index: state.doc.warp?.strokes.length ?? 0,
        pointerId: event.pointerId, points: [point.w],
        radius: Number(document.getElementById("warp-radius").value),
      };
      await ensureGesture();
    } else if (state.tool === "gradient" && state.localTool === "refineLiquify") {
      // V3-17：新形变笔刷按下，映射固定在起笔帧；一个按下到松手合成一笔。
      const paint = state.paintedEdit;
      if (event.button !== 0 || !event.isPrimary || state.gesture || state.gesturePending
        || !matchesRefinePaint(paint)) return;
      const point = refinePoint(event, paint);
      const strength = Number(document.getElementById("refine-strength").value);
      if (!point || !(strength > 0)) return;
      canvas.setPointerCapture(event.pointerId);
      refineController.cancelStroke();
      refineController.beginStroke();
      const stroke = {
        paint, pointerId: event.pointerId, points: [point.w], breaks: [], sequence: 0,
        brush: refineController.brush(), baseline: state.doc?.refine ?? null,
        options: refineController.brushOptions(), cancelled: false,
      };
      state.refineStroke = stroke;
      stroke.ready = ensureGesture().catch(() => undefined);
      await stroke.ready;
      if (state.refineStroke === stroke && !(await refreshRefineStroke(stroke))) {
        if (state.refineStroke === stroke) {
          state.refineStroke = null;
          await cancelGesture().catch(() => {});
        }
      }
    } else if (state.tool === "gradient" && state.localTool === "bodyShape") {
      const marking = state.refineMarking;
      const point = refinePoint(event, state.paintedEdit);
      if (!marking || !point || event.button !== 0) return;
      const out = await invoke("prod_refine_project", { req: {
        activation: marking.activation, revision: marking.revision, direction: "toSource",
        points: [[point.w.x, point.w.y]],
      } });
      if (state.refineMarking !== marking || marking.activation !== state.activationId
          || marking.revision !== state.revision) return;
      const [x, y] = out.points[0];
      marking.points.push({ x, y });
      if (marking.points.length === 1) {
        status("已设置固定端，请点选移动端");
        return;
      }
      state.refineMarking = null;
      if (!(await refineController.markPart(marking.candidate, marking.entryId, marking.points))) {
        status("未保存标定，请重新选择部位和两个端点");
      }
      return;
    } else if (state.tool === "gradient" && state.localTool === "warp") {
      return; // 自动工具只在右栏编辑，不落通用局部选区。
    } else if (state.tool === "portrait") {
      // V4-17/10：脸形/身形手工标定点选（起点 → 移动端；Esc 取消保留原标定）。
      if (portraitWorkspace?.shapeCalibrationActive?.()) {
        event.preventDefault();
        const source = await shapeToolSource(event);
        if (source && state.tool === "portrait") await portraitWorkspace.pickShapeCalibrationAt(source);
        drawOverlay();
        return;
      }
      // V4-17/7：逐人祛瑕手工取样 / 按 ID 换源点选。
      if (portraitWorkspace?.blemishPickActive?.()) {
        event.preventDefault();
        const source = await toolSource(event);
        if (source && state.tool === "portrait") await portraitWorkspace.pickBlemishAt(source);
        drawOverlay();
        return;
      }
      if (portraitWorkspace?.blemishSourcePickActive?.()) {
        event.preventDefault();
        const source = await toolSource(event);
        if (source && state.tool === "portrait") await portraitWorkspace.pickBlemishSourceAt(source);
        drawOverlay();
        return;
      }
      // V4-17/4：手工建人时在画面涂抹范围；松手后暂存到服务，不写当前修订。
      const paintRole = portraitWorkspace?.paintRole?.() ?? "";
      if (paintRole) {
        event.preventDefault();
        const point = paintRole.startsWith("shape-")
          ? await shapeToolSource(event)
          : await toolSource(event);
        if (!point || !Number.isFinite(point.x) || !Number.isFinite(point.y)) return;
        canvas.setPointerCapture(event.pointerId);
        const edge = Math.min(state.size?.width ?? 64, state.size?.height ?? 64);
        state.portraitPaint = {
          pointerId: event.pointerId,
          role: paintRole,
          paths: [[{ x: point.x, y: point.y }]],
          radius: Math.max(2, Math.round(edge * 0.08)),
          feather: 0.35,
        };
        scheduleOverlay();
        return;
      }
      // V4-17/2：画布点击只选择明确人物，不写编辑；重叠处提示从人物列表选。
      event.preventDefault();
      const source = await toolSource(event);
      if (source && state.tool === "portrait") portraitWorkspace?.pickAtSource(source);
      drawOverlay();
    } else if (state.tool === "gradient") {
      canvas.setPointerCapture(event.pointerId);
      const point = await toolSource(event);
      if (!point) return;
      const region = selectedRegion(doc);
      const drag =
        state.localTool === "brush"
          ? brushDown(event, point, region)
          : state.localTool === "radial"
            ? radialDown(event, point, region)
            : linearDown(event, point, region);
      if (!drag) return;
      state.pendingPointer = drag;
      if (drag.protection) return;
      await ensureGesture();
      // 点按即成一笔：画笔先发首个点的候选，松手时整笔确认
      if (drag.mode === "brush") {
        drag.sent = true;
        await applyPatches([brushPatch(drag)]);
      }
    } else if (state.tool === "repair") {
      const modes = canvasModes.snapshot();
      if (modes.repairSourcePick != null || event.altKey) {
        event.preventDefault();
        await pickRepairSourceAt(event);
        return;
      }
      if (modes.repairProtection) {
        event.preventDefault();
        const point = await toolSource(event);
        if (!point || !Number.isFinite(point.x) || !Number.isFinite(point.y)
          || point.x < 0 || point.y < 0 || point.x >= state.size.width || point.y >= state.size.height) {
          status("保护笔迹需落在照片内");
          return;
        }
        const anchored = anchorCenter(point);
        state.repairProtectPaint = {
          pointerId: event.pointerId,
          erase: state.sampledRepair.protectBrush === "erase",
          radius: clampBrushRadius(state.sampledRepair.radius),
          feather: 0.5,
          paths: [[anchored]],
          outside: false,
        };
        canvas.setPointerCapture(event.pointerId);
        scheduleOverlay();
        return;
      }
      const drag = await repairDown(event);
      if (!drag) return;
      canvas.setPointerCapture(event.pointerId);
      state.pendingPointer = drag;
      scheduleOverlay();
    }
  } catch (error) {
    fail(error?.message || String(error));
  }
});

// FIX02：覆盖层不等补丁／预览的 await 链，也不等 WKWebView 的合成帧——
// 真机实测 rAF 会跟着慢渲染帧走（约 200 ms），失去定位反馈意义。
// 用微任务合并同一轮事件的重画：既不逐事件同步重画，也不被成像拖住。
let overlayScheduled = false;
function scheduleOverlay() {
  if (overlayScheduled) return;
  overlayScheduled = true;
  queueMicrotask(() => {
    overlayScheduled = false;
    drawOverlay();
    // C16-02：标记投影异步刷新，写缓存后自行触发一次重绘（key 未变即止）。
    void refreshWarpMarks();
  });
}

canvas.addEventListener("pointermove", async (event) => {
  if (state.portraitPaint) {
    const paint = state.portraitPaint;
    if (paint.pointerId === event.pointerId) {
      const point = String(paint.role ?? "").startsWith("shape-")
        ? await shapeToolSource(event)
        : await toolSource(event);
      if (point && Number.isFinite(point.x) && Number.isFinite(point.y)) {
        const last = paint.paths.at(-1)?.at(-1);
        if (!last || Math.hypot(point.x - last.x, point.y - last.y) >= 0.5) {
          paint.paths.at(-1).push({ x: point.x, y: point.y });
          scheduleOverlay();
        }
      }
    }
    return;
  }
  if (stylePanelActive() && (state.blurCenterDrag || state.blurPaint)) {
    if (await handleBlurPointerMove(event)) return;
  }
  if (state.levelLine) {
    state.levelLine.end = pointerPoint(event);
    scheduleOverlay();
    return;
  }
  if (state.repairProtectPaint) {
    const paint = state.repairProtectPaint;
    if (paint.pointerId === event.pointerId) {
      const raw = await toolSource(event);
      const inside = raw && Number.isFinite(raw.x) && Number.isFinite(raw.y)
        && raw.x >= 0 && raw.y >= 0 && raw.x < state.size.width && raw.y < state.size.height;
      if (!inside) { paint.outside = true; scheduleOverlay(); return; }
      const anchored = anchorCenter(raw);
      const total = paint.paths.reduce((sum, path) => sum + path.length, 0);
      if (total >= MAX_STROKE_POINTS) {
        status("保护笔迹已达 512 点上限：松手后再画下一笔");
        return;
      }
      if (paint.outside) {
        paint.paths.push([anchored]);
        paint.outside = false;
      } else {
        const last = paint.paths.at(-1)?.at(-1);
        if (!last || Math.hypot(anchored.x - last.x, anchored.y - last.y) >= 0.5) {
          paint.paths.at(-1).push(anchored);
        }
      }
      scheduleOverlay();
      return;
    }
  }
  if (state.localTool === "skin" && state.tool === "gradient") {
    const source = await toolSource(event);
    if (source && skinController.onPointerMove(source)) return;
  }
  if (state.tool === "gradient" && state.localTool === "liquify") {
    const stroke = state.warpStroke;
    const paint = stroke?.paint ?? state.paintedEdit;
    const point = liquifyPoint(event, paint);
    const radius = stroke?.radius ?? Number(document.getElementById("warp-radius").value);
    state.liquifyHover = point ? { ...composedToDevice(paint.mapping, point.o), radius } : null;
    scheduleOverlay();
    if (!stroke || stroke.pointerId !== event.pointerId) return;
    if (!point) { await abortLiquify(); return; }
    const last = stroke.points.at(-1);
    if (Math.hypot(point.w.x - last.x, point.w.y - last.y) >= 2) {
      if (stroke.points.length === 512) { await abortLiquify("这笔手推路径过长，请缩短笔迹"); return; }
      stroke.points.push(point.w);
      try { await queueLiquify(stroke); } catch (error) {
        if (state.warpStroke === stroke) await abortLiquify(error);
      }
    }
    return;
  }
  if (state.localTool === "refineLiquify" && state.tool === "gradient") {
    const stroke = state.refineStroke;
    const paint = stroke?.paint ?? state.paintedEdit;
    const point = refinePoint(event, paint);
    const radius = stroke?.options.size ?? refineController.brushOptions().size;
    state.liquifyHover = point ? { ...composedToDevice(paint.mapping, point.o), radius } : null;
    scheduleOverlay();
    if (!stroke || stroke.pointerId !== event.pointerId) return;
    if (!point) {
      stroke.outside = true;
      return;
    }
    const last = stroke.points.at(-1);
    if (stroke.outside && ["freeze", "restore"].includes(stroke.brush)) return;
    if ((stroke.outside || Math.hypot(point.w.x - last.x, point.w.y - last.y) >= 2) && stroke.points.length < 256) {
      if (stroke.outside) {
        stroke.breaks.push(stroke.points.length);
        stroke.outside = false;
      }
      stroke.points.push(point.w);
      if (stroke.brush === "push") {
        void queueRefineStroke(stroke).catch((error) => {
          if (state.refineStroke === stroke) fail(error?.message || String(error));
        });
      }
    }
    return;
  }
  if (!state.pendingPointer) return;
  const drag = state.pendingPointer;
  const doc = current();
  // 裁框拖拽用 G 坐标；局部手势用源坐标（几何永远存 S）
  const point = drag.kind === "crop" ? pointerPoint(event) : pointerSource(event);
  if (drag.mode && !drag.kind && Number.isFinite(point.x) && Number.isFinite(point.y)) {
    // 判据用 WebView 实际收到输入的时刻；CGEvent 投递时标只作诊断，不代替窗口事件。
    const receivedT = Math.round(performance.now() * 1000);
    fix02LastInputT = receivedT;
    fix02OverlayPending += 1;
    fix02("input", {
      intent: state.gesture?.intent ?? 0,
      kind: drag.mode,
      x: Math.round(point.x * 10) / 10,
      y: Math.round(point.y * 10) / 10,
      t: receivedT,
      deliveredT: Math.round(event.timeStamp * 1000),
    });
    scheduleOverlay();
  }
  const onError = (error) => fail(error?.message || String(error));
  if (drag.mode === "repairStroke") {
    void repairStrokeMove(event, drag).catch(onError);
    return;
  }
  if (drag.kind === "crop") {
    drag.end = point;
    // 松手时只认最后一次有效候选；中途合法、末态退化必须先记 null。
    const rect = cropDragCandidate(drag, point);
    drag.lastRect = rect;
    if (rect) {
      drag.sent = true;
      // V3-07：草稿模式下同步候选裁框，后续几何操作以它为基线；补丁仍落同一手势。
      if (state.cropDraft) {
        state.cropDraft = {
          ...state.cropDraft,
          candidate: { ...state.cropDraft.candidate, crop: { ...rect } },
        };
      }
      void applyPatches([{ kind: "crop", ...rect }]).catch(onError);
    }
  } else if (drag.mode === "repairMove") {
    void repairMove(event, drag).catch(onError);
  } else if (drag.mode) {
    // 本地笔迹继续收；补丁与预览各自有界排队，不阻塞下一个指针事件
    void localMove(event, drag).catch(onError);
  }
});

async function finishRepairProtectPointer(event) {
  const paint = state.repairProtectPaint;
  if (!paint || paint.pointerId !== event.pointerId) return false;
  state.repairProtectPaint = null;
  try { canvas.releasePointerCapture?.(event.pointerId); } catch { /* 无捕获 */ }
  const paths = paint.paths.filter((path) => path.length > 0);
  scheduleOverlay();
  if (!paths.length) return true;
  await commitRepairProtectionStroke({
    erase: paint.erase,
    radius: paint.radius,
    feather: paint.feather,
    paths,
  });
  return true;
}

async function endPointerDrag() {
  const drag = state.pendingPointer;
  state.pendingPointer = null;
  if (drag?.mode === "repairStroke") {
    await finishRepairStroke(drag);
    return;
  }
  if (drag?.protection) {
    const { id, activation, context } = drag.protection;
    const live = () => state.activationId === activation && state.editContext === context
      && canvasModes.snapshot().maskDrawTarget === id;
    try {
      const cover = await invoke("prod_paint_mask_protection", { maskId: id, activation, stroke: drag.stroke });
      if (!live()) return;
      if (await maskPanel.setProtection(id, cover)) {
        await commitNewMaskBaseline();
        renderMaskPanel();
        refreshMaskOverlay();
        requestPreview();
      }
    } catch (error) {
      if (live()) fail(error?.message ?? String(error));
    }
    return;
  }
  if (drag?.kind === "crop") {
    // FIX07-03：松手末态无效，或手势期间上下文已先失效，整手作废；
    // 不把中途合法草稿当作本次确认（审阅 E01），也不回显旧意图。
    if (!cropDragShouldCommit(drag, state.editContext)) {
      await cancelGesture();
      return;
    }
  } else if (drag?.mode && !drag.sent) {
    // 拖成退化形状（太短的线／零半径椭圆）或一笔没画成：整笔作废，不留草稿
    await cancelGesture();
    return;
  }
  // V3-07：裁剪工具里的拖框属于同一份构图草稿，松手只冲刷候选、不提交；
  // 真正确认由「完成」统一触发（整次构图一步历史）。
  if (state.cropDraft && state.tool === "crop") {
    await Promise.resolve(state.gesturePending).catch(() => {});
    await requestPreview();
    return;
  }
  // 松手＝冲刷最新完整候选后至多确认一次（review P1）：不直接 commit，
  // 补丁或预览在途时 finish() 会把确认意图排到冲刷之后（见 patch_queue.js）。
  await finishGesture();
}

canvas.addEventListener("pointerup", async (event) => {
  if (state.portraitPaint) {
    const paint = state.portraitPaint;
    if (paint.pointerId !== event.pointerId) return;
    state.portraitPaint = null;
    const point = String(paint.role ?? "").startsWith("shape-")
      ? await shapeToolSource(event)
      : await toolSource(event);
    if (point && Number.isFinite(point.x) && Number.isFinite(point.y)) {
      const last = paint.paths.at(-1)?.at(-1);
      if (!last || Math.hypot(point.x - last.x, point.y - last.y) >= 0.5) {
        paint.paths.at(-1).push({ x: point.x, y: point.y });
      }
    }
    scheduleOverlay();
    await portraitWorkspace?.commitPaintStroke?.({
      erase: false,
      radius: paint.radius,
      feather: paint.feather,
      paths: paint.paths,
    });
    return;
  }
  if (await finishBlurPointer(event)) return;
  if (await finishRepairProtectPointer(event)) return;
  if (state.warpStroke) {
    const stroke = state.warpStroke;
    if (stroke.pointerId !== event.pointerId) return;
    state.warpStroke = null;
    const point = liquifyPoint(event, stroke.paint);
    if (!point) { await abortLiquify(); return; }
    try {
      if (Math.hypot(point.w.x - stroke.points.at(-1).x, point.w.y - stroke.points.at(-1).y) >= 0.5) {
        if (stroke.points.length === 512) { await abortLiquify("这笔手推路径过长，请缩短笔迹"); return; }
        stroke.points.push(point.w);
      }
      await state.gesturePending;
      if (!matchesLiquifyPaint(stroke.paint)) return;
      if (stroke.points.length < 2) { await abortLiquify(); return; }
      const final = queueLiquify(stroke);
      await Promise.all([final, finishGesture()]);
    } catch (error) {
      if (matchesLiquifyPaint(stroke.paint)) await abortLiquify(error);
    }
    return;
  }
  if (state.refineStroke) {
    const stroke = state.refineStroke;
    if (stroke.pointerId !== event.pointerId) return;
    state.refineStroke = null;
    try {
      if (!(await refreshRefineStroke(stroke))) { await cancelGesture(); return; }
      const point = refinePoint(event, stroke.paint);
      if (!stroke.outside && point && Math.hypot(point.w.x - stroke.points.at(-1).x, point.w.y - stroke.points.at(-1).y) >= 0.5) {
        if (stroke.points.length < 257) stroke.points.push(point.w);
      }
      if (!matchesRefinePaint(stroke.paint)) { await cancelGesture(); return; }
      const draft = await refineStrokeDraft(stroke);
      if (!draft) { await cancelGesture(); return; }
      const final = applyPatches([refinePatch(draft)]);
      await Promise.all([final, finishGesture()]);
    } catch (error) {
      await cancelGesture();
      fail(error?.message || String(error));
    } finally {
      if (!state.refineStroke) refineController.cancelStroke();
    }
    return;
  }
  if (state.localTool === "skin" && skinController.onPointerUp()) return;
  if (state.levelLine) {
    const line = state.levelLine;
    state.levelLine = null;
    drawOverlay();
    const span = Math.hypot(line.end.x - line.start.x, line.end.y - line.start.y);
    if (span < 8) {
      status("拉水平：线太短，请沿画面里的水平方向画长一点");
      return;
    }
    try {
      await enqueueCompose({ kind: "level", from: line.start, to: line.end });
      exitLevelMode();
      const levelTenths = state.cropDraft?.candidate.framing.angleTenths ?? framingOf(current()).angleTenths;
      status(`拉水平：已校正到 ${(levelTenths / 10).toFixed(1)}°`);
    } catch (error) {
      fail(error?.message || String(error));
    }
    return;
  }
  await endPointerDrag();
});
canvas.addEventListener("pointerleave", () => {
  state.liquifyHover = null;
  scheduleOverlay();
});
canvas.addEventListener("pointercancel", async () => {
  if (state.portraitPaint) {
    state.portraitPaint = null;
    scheduleOverlay();
  }
  if (state.blurCenterDrag || state.blurPaint) cancelBlurPointer();
  if (state.repairProtectPaint) {
    state.repairProtectPaint = null;
    scheduleOverlay();
  }
  // V4-16/2：指针取消只释放未结算的取点/取源候选，不结束已确认的编辑。
  if (canvasModes.releaseUnsettled()) {
    syncLocalContextBar();
    syncRepairContextBar();
    syncCanvasCursor();
    drawOverlay();
  }
  // V4-17/2：人像页指针取消退出命中提示与未采用候选。
  if (state.tool === "portrait") portraitWorkspace?.resetInteraction();
  // 捕获丢失＝未完成的手势整笔作废并推进上下文，迟到回执不再呈现
  const had = state.pendingPointer || state.warpStroke || state.refineStroke;
  state.pendingPointer = null;
  if (state.levelLine) {
    state.levelLine = null;
    drawOverlay();
  }
  if (had) await invalidateContext();
});

// 设计 §1 的 Esc 入口：画布与滑杆的未完成手势都整笔丢弃，回到已确认显示。
// 此前只有 pointercancel 走这条路，键盘用户按 Esc 什么都不会发生。
// UI03 D3/T03：最上层（网格／同步窗／导出窗）独占 Tab/Esc 与背景编辑键。
// 捕获阶段先于画布手势、滑杆和全局撤销处理器，确保被盖住的操作收不到同一次按键。
window.addEventListener("keydown", (event) => {
  if (event.isComposing || event.keyCode === 229 || document.querySelector("dialog[open]")) return;
  if (dialogs.handleKey(event)) return;
  if (state.gridOpen && event.key === "Escape") {
    if (curation.comparing) curation.exitCompare();
    else if (!state.browseMode) setGridOpen(false);
    else return;
    event.preventDefault();
    event.stopPropagation();
    return;
  }
}, true);

window.addEventListener("keydown", async (event) => {
  if (event.key !== "Escape") return;
  // V4-08/1.2：取样提示里的取消方式——Esc 退出取样模式（输入控件内保留自身 Esc）。
  const escapeTag = event.target?.tagName;
  if (state.sampleMode && escapeTag !== "INPUT" && escapeTag !== "TEXTAREA" && escapeTag !== "SELECT") {
    cancelSample();
    event.preventDefault();
    return;
  }
  // V4-16/2：局部/修复的取点、取源与保护画笔优先由 Esc 退出当前未结算操作。
  if (escapeTag !== "INPUT" && escapeTag !== "TEXTAREA" && escapeTag !== "SELECT") {
    const modeEsc = canvasModes.escape();
    if (modeEsc.handled) {
      if (modeEsc.action === "rangePick") cancelColorRangePick();
      if (modeEsc.action === "repairSourcePick") cancelRepairSourcePick();
      syncMaskDrawButton();
      renderMaskPanel();
      syncRepairPanel(current());
      syncLocalContextBar();
      syncRepairContextBar();
      syncCanvasCursor();
      drawOverlay();
      status(modeEsc.message);
      event.preventDefault();
      return;
    }
  }
  if (state.refineMarking) {
    state.refineMarking = null;
    status("已取消部位标定");
    event.preventDefault();
    return;
  }
  // V4-17/2：人像页 Esc 退出画布命中提示与未采用候选（已确认编辑保持）。
  if (state.tool === "portrait" && portraitWorkspace?.handleEscape()) {
    state.portraitPaint = null;
    if (state.canvasPointerId != null) {
      try { canvas.releasePointerCapture?.(state.canvasPointerId); } catch { /* 已释放/无捕获 */ }
      state.canvasPointerId = null;
    }
    drawOverlay();
    event.preventDefault();
    return;
  }
  if (!state.gesture && !state.gesturePending) return;
  event.preventDefault();
  state.pendingPointer = null;
  await invalidateContext();
});

// V4-08/2.2：画布平移（普通查看直接拖动 + 可见临时抓手/空格），统一限位与取消语义。
// V4-16/2：spaceHeld 声明随画布模式控制器提前，指针形状同步见 syncCanvasCursor。

function tempHandActive() {
  return spaceHeld || state.tempHand;
}

/** 当前观察网格（G 改框 / O 成片）与是否裁剪改框视图。 */
function activeViewGrid() {
  const cropMode = state.tool === "crop" && !state.checkingFinal;
  const composition = cropMode ? state.geometryReport?.cropView : state.geometryReport?.after;
  if (!composition) return null;
  const grid = cropMode ? visibleGrid(composition, "cropview") : outputSize(composition);
  if (!grid || !grid.width || !grid.height) return null;
  return { composition, grid, cropMode };
}

function panContext() {
  const active = activeViewGrid();
  if (!active || !state.sourceId) return null;
  const vp = resizeSurfaces();
  const z = viewZoom(state.view, state.zoom);
  const range = panRange(active.grid, vp, z);
  return { ...active, vp, z, range };
}

function canvasToolBusy() {
  return Boolean(
    state.pendingPointer || state.localDrag || state.warpStroke || state.refineStroke
    || state.levelLine,
  );
}

/** 抓手/平移提示：至少一轴可移动才显示抓手；适窗或两轴都容纳时提示先放大。 */
function syncPanUi() {
  const handBtn = document.getElementById("hand-toggle");
  const hintEl = document.getElementById("pan-hint");
  const eligible = Boolean(state.sourceId) && !state.compare;
  const ctx = eligible && state.view !== "fit" ? panContext() : null;
  const canPan = Boolean(ctx?.range?.canPan);
  const temp = tempHandActive();
  document.body.dataset.panReady = canPan ? "1" : "0";
  document.body.dataset.tempHand = temp ? "1" : "0";
  document.body.dataset.panning = state.panDrag ? "1" : "0";
  if (handBtn) {
    // 至少一轴可移动才显示抓手；不可移动时由下方就近提示先放大。
    handBtn.hidden = !eligible || !canPan;
    handBtn.disabled = !canPan;
    handBtn.setAttribute("aria-pressed", temp ? "true" : "false");
    handBtn.title = canPan
      ? (temp ? "退出临时抓手（Esc）" : "临时抓手：拖动平移查看（也可按住空格）")
      : "先放大后再用抓手平移";
  }
  if (hintEl) {
    let text = "";
    if (eligible) {
      if (state.view === "fit") text = "适窗显示整幅 · 放大或 1:1 后可平移";
      else if (!canPan) text = "画面已完整容纳 · 先放大后可平移";
      else if (temp) text = "抓手已启用：拖动平移，不改变原工具设置";
      else if (state.tool === "view" && !state.sampleMode) text = "按住照片拖动平移 · 空格临时抓手";
      else text = "空格或抓手可临时平移查看";
    }
    hintEl.textContent = text;
  }
  syncCanvasCursor();
}

function endPanDrag(cancelled) {
  const drag = state.panDrag;
  if (!drag) return;
  state.panDrag = null;
  state.geometryStable = false;
  try { canvas.releasePointerCapture?.(drag.pointerId); } catch { /* 已释放/无捕获 */ }
  if (cancelled) {
    state.pan = { ...drag.startPan };
    state.lastFrameSeq = 0;
  } else {
    captureViewAnchor();
  }
  syncPanUi();
  void requestPreview().catch((error) => fail(error?.message || String(error)));
}

function beginPanDrag(event, source) {
  const ctx = panContext();
  if (!ctx) return false;
  state.panDrag = {
    pointerId: event.pointerId,
    startX: event.clientX,
    startY: event.clientY,
    startPan: { ...state.pan },
    source,
    vp: ctx.vp,
    grid: ctx.grid,
    z: ctx.z,
  };
  state.geometryStable = true;
  try { canvas.setPointerCapture?.(event.pointerId); } catch { /* 无捕获能力仍可拖动 */ }
  syncPanUi();
  return true;
}

window.addEventListener("keydown", (event) => {
  if (event.isComposing || event.keyCode === 229 || dialogs.active || state.gridOpen
      || document.querySelector("dialog[open]")) return;
  const target = event.target;
  const tag = target?.tagName;
  const typing = tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || target?.isContentEditable;
  // 空格保留聚焦按钮/折叠项的激活语义；输入控件与模态优先。
  const interactive = Boolean(target?.closest?.("button, summary, a, [role='button'], [role='separator']"));
  if (event.code === "Space" && !typing && !interactive && !state.compare) {
    if (!spaceHeld) {
      spaceHeld = true;
      syncPanUi();
    }
    event.preventDefault();
  }
  if (event.key === "Escape" && state.tempHand) {
    state.tempHand = false;
    if (state.panDrag) endPanDrag(true);
    syncPanUi();
  }
});
window.addEventListener("keyup", (event) => {
  if (event.code !== "Space") return;
  // 先松开空格时保留本次拖动到指针松手，只退出后续手形提示。
  spaceHeld = false;
  syncPanUi();
});
window.addEventListener("blur", () => {
  spaceHeld = false;
  // V4-16/2：窗口失焦只释放未结算的取点/取源候选与在途拖动，不结束已确认编辑。
  if (canvasModes.releaseUnsettled()) {
    if (typeof cancelColorRangePick === "function") cancelColorRangePick();
    if (typeof cancelRepairSourcePick === "function") cancelRepairSourcePick();
    syncLocalContextBar();
    syncRepairContextBar();
    drawOverlay();
  }
  // V4-17/2：窗口失焦退出人像画布命中提示与未采用候选，不结束已确认编辑。
  if (state.tool === "portrait") portraitWorkspace?.resetInteraction();
  if (state.panDrag) endPanDrag(true);
  else syncPanUi();
  syncCanvasCursor();
});

// 捕获阶段先于工具处理：决定这次按下是平移还是交给工具。
canvas.addEventListener("pointerdown", (event) => {
  if (!state.sourceId || state.compare || state.gridOpen || dialogs.active
      || document.querySelector("dialog[open]")) return;
  if (event.button != null && event.button !== 0) return;
  if (event.isPrimary === false) return;
  state.canvasPointerId = event.pointerId;
  if (state.panDrag) return;
  // V4-14/3：风格工具下先命中光效定位手柄，命中即接管拖动，不改画布平移或其他工具。
  if (stylePanelActive() && state.mapping && state.composition) {
    const rect = canvas.getBoundingClientRect();
    const point = {
      x: (event.clientX - rect.left) * (canvas.width / (rect.width || canvas.width)),
      y: (event.clientY - rect.top) * (canvas.height / (rect.height || canvas.height)),
    };
    for (const target of creativeStyleController.shapeTargets()) {
      const geo = handleGeometry(target.shape, state.composition, state.mapping);
      const mode = geo && hitTestHandle(geo, point);
      if (!mode) continue;
      event.preventDefault();
      event.stopImmediatePropagation();
      state.creativeHandleDrag = {
        key: target.key, mode, pointerId: event.pointerId, from: point, shape: target.shape,
      };
      state.creativeHandlePreview = { key: target.key, shape: target.shape };
      try { canvas.setPointerCapture(event.pointerId); } catch { /* 无捕获能力仍可拖动 */ }
      drawOverlay();
      return;
    }
  }
  if (canvasToolBusy()) return; // 进行中的笔迹/取样/变换不被中途接管
  const hand = tempHandActive();
  const direct = state.tool === "view" && !state.sampleMode;
  if (!hand && !direct) return;
  const ctx = panContext();
  if (!ctx) return;
  if (ctx.range.canPan) {
    event.preventDefault();
    event.stopImmediatePropagation();
    beginPanDrag(event, hand ? "hand" : "direct");
    return;
  }
  // 抓手模式下没有可移动范围：吃掉这次按下并提示先放大，避免误触原工具。
  if (hand) {
    event.preventDefault();
    event.stopImmediatePropagation();
    status("当前整幅画面已放得下，先放大或切到 1:1 后再用抓手平移");
  }
}, true);
// V4-14/3：光效手柄的指针拖动——预览随指针更新，松手走同一段参数与撤销链。
function creativeHandlePoint(event) {
  const rect = canvas.getBoundingClientRect();
  return {
    x: (event.clientX - rect.left) * (canvas.width / (rect.width || canvas.width)),
    y: (event.clientY - rect.top) * (canvas.height / (rect.height || canvas.height)),
  };
}
canvas.addEventListener("pointermove", (event) => {
  const drag = state.creativeHandleDrag;
  if (!drag || drag.pointerId !== event.pointerId) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  const shape = dragCreativeShape(
    drag.shape, drag.mode, drag.from, creativeHandlePoint(event), state.composition, state.mapping,
  );
  state.creativeHandlePreview = { key: drag.key, shape };
  drawOverlay();
}, true);
canvas.addEventListener("pointerup", (event) => {
  const drag = state.creativeHandleDrag;
  if (!drag || drag.pointerId !== event.pointerId) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  const shape = dragCreativeShape(
    drag.shape, drag.mode, drag.from, creativeHandlePoint(event), state.composition, state.mapping,
  );
  state.creativeHandleDrag = null;
  state.creativeHandlePreview = null;
  try { canvas.releasePointerCapture(event.pointerId); } catch { /* 已释放/无捕获 */ }
  void creativeStyleController.updateShapeFromCanvas(drag.key, shape)
    .catch((error) => fail(error?.message || String(error)));
  drawOverlay();
}, true);
canvas.addEventListener("pointercancel", (event) => {
  const drag = state.creativeHandleDrag;
  if (!drag || drag.pointerId !== event.pointerId) return;
  state.creativeHandleDrag = null;
  state.creativeHandlePreview = null;
  drawOverlay();
}, true);
canvas.addEventListener("pointermove", (event) => {
  const drag = state.panDrag;
  if (!drag || event.pointerId !== drag.pointerId) return;
  event.stopImmediatePropagation();
  event.preventDefault();
  const dpr = window.devicePixelRatio || 1;
  const dx = (event.clientX - drag.startX) * dpr;
  const dy = (event.clientY - drag.startY) * dpr;
  const want = {
    x: drag.startPan.x - dx / drag.z,
    y: drag.startPan.y - dy / drag.z,
  };
  const pan = clampPan(drag.grid, drag.vp, want, drag.z);
  if (pan.x === state.pan.x && pan.y === state.pan.y) return;
  state.pan = pan;
  void requestPreview().catch((error) => fail(error?.message || String(error)));
}, true);
canvas.addEventListener("pointerup", (event) => {
  const drag = state.panDrag;
  if (!drag || event.pointerId !== drag.pointerId) return;
  event.stopImmediatePropagation();
  event.preventDefault();
  endPanDrag(false);
}, true);
canvas.addEventListener("pointercancel", (event) => {
  const drag = state.panDrag;
  if (!drag || event.pointerId !== drag.pointerId) return;
  endPanDrag(true);
}, true);
canvas.addEventListener("lostpointercapture", (event) => {
  const drag = state.panDrag;
  if (!drag || event.pointerId !== drag.pointerId) return;
  endPanDrag(true);
}, true);

document.getElementById("hand-toggle")?.addEventListener("click", () => {
  state.tempHand = !state.tempHand;
  if (!state.tempHand && state.panDrag) endPanDrag(true);
  syncPanUi();
});

canvas.addEventListener("wheel", async (event) => {
  if (state.compare) return;
  if (state.view === "fit") return; // 适窗档轮子不动（要缩放先点倍率）
  const active = activeViewGrid();
  if (!active) return;
  event.preventDefault();
  // V3-03/2.1：触控板捏合/⌘+滚轮 = 以指针为锚点缩放；普通滚轮 = 平移。
  if (event.ctrlKey || event.metaKey) {
    const rect = canvas.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const anchor = pointerAnchor(canvas, rect, event.clientX, event.clientY, dpr);
    const factor = Math.exp(-event.deltaY * 0.002);
    await setZoom(state.zoom * factor, anchor);
    return;
  }
  // 平移：pan 是当前网格坐标，物理位移除以当前倍率；逐轴夹紧并更新观察锚点。
  const vp = resizeSurfaces();
  const z = viewZoom(state.view, state.zoom);
  const want = {
    x: state.pan.x + event.deltaX / z,
    y: state.pan.y + event.deltaY / z,
  };
  state.pan = clampPan(active.grid, vp, want, z);
  state.viewAnchor = anchorFromPan(state.pan, vp, z, active.grid);
  rememberCurrentObservation();
  state.lastFrameSeq = 0;
  await requestPreview();
}, { passive: false });

// ---- 滑杆：一段连续输入 = 一个手势（指针 pointerup / 键盘 keyup / 辅助功能 change）----
/** 读数兼容两种控件：普通 <output> 与混色面板的精调输入框（显示＋填写同一个）。 */
function setReadout(outEl, text) {
  if (!outEl) return;
  if (outEl.tagName === "INPUT") outEl.value = text;
  else outEl.textContent = text;
}

function bindSlider(el, patchOf, outEl, format = (v) => Number(v).toFixed(2)) {
  // V4-05/2.1：严格 TS 绑定（滑块手势 + 即时读数）；窗口级监听清理函数由右栏实例持有。
  return bindSliderControl(el, patchOf, {
    setReadout: () => setReadout(outEl, format(Number(el.value))),
    syncVisuals: () => syncSliderVisuals(),
    // C23 D3：滑杆原始末输入的目标值端点，与 gesture/candidate/finish/draw 按 intent 配对。
    // 只在手势在期内发：松手后到新手势 begin 前的 re-zero 输入没有活动 intent。
    traceTarget: (value) => {
      if (!state.gesture) return;
      fix02("target", {
        intent: state.gesture.intent,
        label: (el.getAttribute("aria-label") || el.id || "slider").slice(0, 24),
        value,
      });
    },
    apply: (patches) => applyPatches(patches),
    finish: () => finishGesture(),
    cancel: () => cancelGesture(),
    fail: (error) => fail(error?.message || String(error)),
    windowTarget: window,
  });
}

/** 右栏完全由 Rust 规格生成；没有会话就保持隐藏。 */
/**
 * 一条曲线的补丁：单位线发 `null`（与"不设置"同义），否则发完整控制点。
 * 图形与点值都从候选文档回读，前端不另存一份曲线状态。
 */
function curvePatch(channel, points, interpolation = "linear") {
  if (channel === "luma") {
    const segment = !points || isIdentity(points)
      ? withLumaCurve(current(), null)
      : withLumaCurve(current(), points, interpolation);
    if (!segment) return current()?.light_color ? { kind: "lightColor", clear: true } : null;
    return { kind: "lightColor", lightColor: segment };
  }
  if (!points || isIdentity(points)) return { kind: "curve", channel, curve: null };
  // V4-08/3.5：旧折线不写字段保持旧载荷；平滑曲线显式带 interpolation。
  const curve = interpolation === "smooth" ? { points, interpolation: "smooth" } : { points };
  return { kind: "curve", channel, curve };
}

async function applyCurves(patches, { commit }) {
  clearError();
  await applyPatches(patches, { commit });
}

/**
 * 一条颜色混合补丁：从候选文档回读该色域三轴，只替换目标轴。
 * 三轴全零发 null（与 Rust 的 NEUTRAL 同义）；只把某一轴归零而别轴非零时仍发完整三轴。
 */
function mixPatch(band, axis, value) {
  const adjust = adjustWithAxis(current(), band, axis, value);
  return isNeutral(adjust)
    ? { kind: "mix", band, adjust: null }
    : { kind: "mix", band, adjust };
}

function mixResetPatch(band) {
  return { kind: "mix", band, adjust: null };
}

async function applyMix(patches, { commit }) {
  clearError();
  await applyPatches(patches, { commit });
}

/**
 * V3-08：把光色段的候选构造发成补丁。每次操作重建完整段，避免多处状态分叉。
 * 控件拖动期间不 commit（commit:false），松手由手势收尾确认一步。
 */
async function applyLightColor(segment, { commit = false } = {}) {
  clearError();
  const patch = segment
    ? { kind: "lightColor", lightColor: segment }
    : { kind: "lightColor", clear: true };
  try {
    await applyPatches([patch], { commit });
  } catch (error) {
    fail(error?.message || String(error));
  }
}

/** 从候选文档当前光色段派生，调用纯逻辑改写一字段并提交。 */
async function patchLightColor(mutator, { commit = false } = {}) {
  const segment = mutator(current());
  await applyLightColor(segment, { commit });
}

/** V3-08：帧自带直方图统计；对照期间暂停，双开关独立控制显示。 */
function showHistogram(meta) {
  const stats = meta?.histogram;
  const showHist = histogramToggle.checked;
  const showEndpoints = endpointToggle.checked;
  histogramPlot.hidden = !showHist;
  histogramNote.hidden = !showHist && !showEndpoints;
  const dark = document.body.dataset.theme === "dark";
  if (!stats) {
    histogramNote.textContent = "统计更新中…";
    if (showHist) drawHistogramView(histogramCanvas, null, { dark });
    state.curveEditor?.setHistogram(null);
    return;
  }
  const framing = state.view === "fit" ? "适窗近似" : "当前视口";
  const label = state.compare ? `原图 · ${framing}` : framing;
  histogramNote.textContent = showEndpoints ? endpointText(stats, label) : `${label} · 工作图 sRGB SDR`;
  if (showHist) drawHistogramView(histogramCanvas, stats, { dark, endpoints: showEndpoints });
  // V4-08/3.3：曲线参考分布随有效帧到达；对照期间暂不统计，曲线仍可操作。
  state.curveEditor?.setHistogram(state.compare || comparison.comparing ? null : stats);
}

// V4-08/3.3：直方图高度与两开关的本机记忆；下沿拖动/键盘调整，提供复位。
const HISTOGRAM_HEIGHT_DEFAULT = 104;
const HISTOGRAM_HEIGHT_MIN = 56;
const HISTOGRAM_HEIGHT_MAX = 240;

function histogramHeightPx() {
  const pref = Number(state.prefs.histogramHeight) || 0;
  if (!(pref > 0)) return HISTOGRAM_HEIGHT_DEFAULT;
  return Math.max(HISTOGRAM_HEIGHT_MIN, Math.min(HISTOGRAM_HEIGHT_MAX, Math.round(pref)));
}

function applyHistogramHeight() {
  const height = histogramHeightPx();
  if (histogramCanvas) histogramCanvas.style.height = `${height}px`;
  const handle = document.getElementById("histogram-resize");
  if (handle) {
    handle.setAttribute("aria-valuemin", String(HISTOGRAM_HEIGHT_MIN));
    handle.setAttribute("aria-valuemax", String(HISTOGRAM_HEIGHT_MAX));
    handle.setAttribute("aria-valuenow", String(height));
  }
  if (histogramToggle) histogramToggle.checked = state.prefs.histogramVisible !== false;
  if (endpointToggle) endpointToggle.checked = state.prefs.endpointsVisible === true;
}

function wireHistogramControls() {
  const handle = document.getElementById("histogram-resize");
  if (handle) {
    let drag = null;
    handle.addEventListener("pointerdown", (event) => {
      if (event.button != null && event.button !== 0) return;
      event.preventDefault();
      drag = { pointerId: event.pointerId, startY: event.clientY, startHeight: histogramHeightPx() };
      try { handle.setPointerCapture?.(event.pointerId); } catch { /* 无捕获能力仍可拖动 */ }
      handle.dataset.dragging = "1";
    });
    handle.addEventListener("pointermove", (event) => {
      if (!drag || event.pointerId !== drag.pointerId) return;
      const next = Math.max(
        HISTOGRAM_HEIGHT_MIN,
        Math.min(HISTOGRAM_HEIGHT_MAX, Math.round(drag.startHeight + (event.clientY - drag.startY))),
      );
      state.prefs.histogramHeight = next;
      applyHistogramHeight();
      showHistogram({ histogram: state.lastHistogram });
    });
    const end = (event) => {
      if (!drag) return;
      if (event?.pointerId != null && event.pointerId !== drag.pointerId) return;
      drag = null;
      handle.dataset.dragging = "0";
      state.prefs.histogramHeight = histogramHeightPx() === HISTOGRAM_HEIGHT_DEFAULT ? 0 : histogramHeightPx();
      persistWorkspacePrefs();
    };
    handle.addEventListener("pointerup", end);
    handle.addEventListener("pointercancel", end);
    handle.addEventListener("lostpointercapture", end);
    handle.addEventListener("keydown", (event) => {
      let next = null;
      if (event.key === "ArrowUp" || event.key === "ArrowRight") {
        next = Math.min(HISTOGRAM_HEIGHT_MAX, histogramHeightPx() + 8);
      } else if (event.key === "ArrowDown" || event.key === "ArrowLeft") {
        next = Math.max(HISTOGRAM_HEIGHT_MIN, histogramHeightPx() - 8);
      } else if (event.key === "Home") {
        next = HISTOGRAM_HEIGHT_DEFAULT;
      }
      if (next === null) return;
      event.preventDefault();
      state.prefs.histogramHeight = next === HISTOGRAM_HEIGHT_DEFAULT ? 0 : next;
      applyHistogramHeight();
      persistWorkspacePrefs();
      showHistogram({ histogram: state.lastHistogram });
    });
  }
  document.getElementById("histogram-reset-height")?.addEventListener("click", () => {
    state.prefs.histogramHeight = 0;
    applyHistogramHeight();
    persistWorkspacePrefs();
    showHistogram({ histogram: state.lastHistogram });
  });
  // 双开关切换时立即重绘最近一帧并记住本机偏好。
  histogramToggle?.addEventListener("change", () => {
    state.prefs.histogramVisible = histogramToggle.checked;
    persistWorkspacePrefs();
    showHistogram({ histogram: state.lastHistogram });
  });
  endpointToggle?.addEventListener("change", () => {
    state.prefs.endpointsVisible = endpointToggle.checked;
    persistWorkspacePrefs();
    showHistogram({ histogram: state.lastHistogram });
  });
}

// V3-19/2.5：HDR/SDR 查看状态机 + 原生 EDR 呈现控制器。
// 查看模式不属于编辑身份：切换只改呈现，不改参数、不产生修订。
const hdrViewState = createHdrView(VIEW_SDR);
const EDR_VIEW_LABEL = {
  [VIEW_SDR]: "SDR 查看",
  [VIEW_HDR]: "HDR · 原生 EDR",
  [VIEW_SIMULATED]: "HDR · SDR 模拟",
};

let hdrPresentationIntent = 0;
let hdrScreenPoll = null;
let hdrProbing = false;
let hdrCheckViewMode = false;
let nativeEdrActive = false;
let hdrCapabilityReason = null;
let hdrNativeFallbackUntil = 0;
function hideNativeHdr(keepProbe = false) {
  nativeEdrActive = false;
  return invoke("prod_edr_hide", {
    keepProbe,
    owner: editorLayerOwner(),
    displayGeneration: currentDisplayGeneration(),
  }).catch(() => {});
}

function canvasHdrAllowed() {
  return Boolean(state.doc?.hdr && !state.doc.hdr.blocked && !state.gridOpen
    && !state.compare && !comparison.splitActive && !dialogs.active && canvas?.clientWidth);
}

function updateHdrLabel(view) {
  const sdr = hdrViewState.selected === VIEW_SDR;
  for (const [button, active] of [[hdrViewSdr, sdr], [hdrViewHdr, !sdr]]) {
    if (!button) continue;
    button.setAttribute("aria-pressed", String(active));
    if (active) button.dataset.active = "1"; else delete button.dataset.active;
  }
  const label = diagnosticCheckActive()
    ? "HDR · SDR 检查（原生 EDR 不可叠加警示）"
    : (EDR_VIEW_LABEL[view] ?? "");
  if (hdrViewNote) hdrViewNote.textContent = label;
  syncColorStatus();
}

async function syncHdrViewPresentation() {
  const intent = ++hdrPresentationIntent;
  if (!canvasHdrAllowed() || hdrViewState.selected !== VIEW_HDR) {
    hdrCheckViewMode = false;
    clearTimeout(hdrScreenPoll);
    hdrScreenPoll = null;
    if (!dialogs.active && (hdrProbing || nativeEdrActive)) await hideNativeHdr();
    hdrProbing = false;
    hdrCapabilityReason = null;
    hdrNativeFallbackUntil = 0;
    updateHdrLabel(hdrViewState.selected === VIEW_HDR ? VIEW_SIMULATED : VIEW_SDR);
    return;
  }
  if (diagnosticCheckActive()) {
    clearTimeout(hdrScreenPoll);
    hdrScreenPoll = null;
    const entering = !hdrCheckViewMode;
    hdrCheckViewMode = true;
    const previous = hdrViewState.snapshot();
    const hadNative = hdrProbing || nativeEdrActive || previous.edrAvailable;
    hdrProbing = false;
    if (hadNative) {
      await hideNativeHdr(false);
      if (intent !== hdrPresentationIntent || !canvasHdrAllowed()
        || hdrViewState.selected !== VIEW_HDR || !diagnosticCheckActive()) return;
    }
    hdrCapabilityReason = "原生 EDR 不可叠加警示，已切到 SDR 检查视图";
    hdrNativeFallbackUntil = 0;
    if (previous.edrAvailable || previous.headroom !== 1) {
      hdrViewState.onDisplayChange(false, 1);
    }
    updateHdrLabel(VIEW_SIMULATED);
    if (entering) void requestPreview();
    return;
  }
  const leavingCheck = hdrCheckViewMode;
  if (leavingCheck) {
    hdrCheckViewMode = false;
    hdrCapabilityReason = null;
  }
  hdrProbing = true;
  const caps = await invoke("prod_edr_capabilities", { probe: true }).catch(() => null);
  if (intent !== hdrPresentationIntent || !canvasHdrAllowed() || hdrViewState.selected !== VIEW_HDR) {
    if (intent === hdrPresentationIntent) hdrProbing = false;
    return;
  }
  hdrProbing = false;
  const previous = hdrViewState.snapshot();
  const inFallback = performance.now() < hdrNativeFallbackUntil;
  const rawAvailable = caps?.edrAvailable === true;
  const rawHeadroom = Number(caps?.currentHeadroom ?? 1);
  const available = rawAvailable && !inFallback;
  const headroom = available ? rawHeadroom : 1;
  if (!caps) hdrCapabilityReason = "EDR 能力未知，按 SDR 模拟查看";
  else if (inFallback) hdrCapabilityReason = "原生 EDR 暂未接纳，按 SDR 模拟查看";
  else if (!rawAvailable) hdrCapabilityReason = "当前显示未提供 EDR，按 SDR 模拟查看";
  else if (!(rawHeadroom > 1)) hdrCapabilityReason = "当前屏幕 headroom 不足，按 SDR 模拟查看";
  else hdrCapabilityReason = null;
  let requested = false;
  if (available !== previous.edrAvailable || Math.abs(headroom - previous.headroom) > 0.01) {
    hdrViewState.onDisplayChange(available, headroom);
    await ensureEditorEdrClaim();
    if (intent !== hdrPresentationIntent || !canvasHdrAllowed() || hdrViewState.selected !== VIEW_HDR) return;
    await hideNativeHdr(available);
    if (intent !== hdrPresentationIntent) return;
    void requestPreview();
    requested = true;
  }
  updateHdrLabel(nativeEdrActive ? VIEW_HDR : VIEW_SIMULATED);
  if (leavingCheck && !requested) void requestPreview();
  clearTimeout(hdrScreenPoll);
  hdrScreenPoll = setTimeout(() => void syncHdrViewPresentation(), 650);
}

/** V4-12/9：修图紧凑色彩状态与「文件与色彩」呈现回执明细。 */
function currentEditorColorStatus() {
  const receipt = state.presentationReceipt;
  return editorColorStatus({
    sourceKind: state.sourceKind ?? null,
    container: state.colorInfo?.container ?? null,
    fileName: document.getElementById("file-title")?.textContent
      || String(state.sourcePath ?? "").split(/[\\/]/).pop()
      || null,
    hdrDoc: Boolean(state.doc?.hdr),
    hdrSelected: hdrViewState.selected,
    hdrView: hdrViewState.view,
    hdrHeadroom: hdrViewState.headroom,
    nativeEdrActive,
    displayTarget: state.displayMode.target,
    displayGeneration: state.displayMode.generation,
    fallbackReason: state.displayEnvironment?.fallbackReason ?? null,
    hdrCapabilityReason,
    checkView: diagnosticCheckActive(),
    displaySnapshot: state.displayEnvironment?.snapshot ?? state.displaySnapshot ?? null,
    hasFrame: Boolean(receipt),
    frameColorSpace: receipt?.frameColorSpace ?? null,
    nativePhoto: state.nativePhoto,
    updating: Boolean(state.sourceId)
      && (state.presentationUpdating || (Boolean(state.doc?.hdr) && hdrProbing)),
  });
}

function syncColorStatus() {
  const model = currentEditorColorStatus();
  if (editorColorStatusEl && editorColorStatusEl.textContent !== model.text) {
    editorColorStatusEl.textContent = model.text;
  }
  if (typeof colorInfoPanel !== "undefined" && colorInfoPanel && !colorInfoPanel.hidden) {
    renderColorInfo();
  }
}

/** V4-12/9：显示代次推进：撤下/重领原生层，按所选 HDR 查看模式重新申请。 */
function handleDisplayEnvironmentChanged(env) {
  state.presentationUpdating = true;
  if (state.sourceId) {
    if (state.nativePhoto) {
      void invoke("prod_photo_claim", {
        owner: editorLayerOwner(),
        displayGeneration: env.generation,
      }).catch(() => {});
    }
    if (!dialogs.active) {
      invalidateEditorEdrClaim();
      if (canvasHdrAllowed() && hdrViewState.selected === VIEW_HDR) {
        // 同 DPR/同 headroom 的换屏/配置变化也推进 HDR 查看代次并重新申请所选模式。
        hdrViewState.onDisplayChange(false, 1);
        updateHdrLabel(VIEW_SIMULATED);
      }
      void syncHdrViewPresentation().catch(() => {});
    }
  }
  syncColorStatus();
  void scheduleViewportRefresh();
}

hdrViewSdr?.addEventListener("click", () => {
  if (!state.doc?.hdr) return;
  hdrViewState.select(VIEW_SDR);
  syncHdrViewPresentation().catch((error) => fail(error?.message || String(error)));
});
hdrViewHdr?.addEventListener("click", () => {
  if (!state.doc?.hdr) return;
  hdrViewState.select(VIEW_HDR);
  syncHdrViewPresentation().catch((error) => fail(error?.message || String(error)));
});
window.addEventListener("resize", () => {
  if (state.doc?.hdr) syncHdrViewPresentation().catch(() => {});
});

async function refreshPanel() {
  // V4-01/3.1：候选在确认激活、照片身份与重建代次前只持有本地资源。
  // 旧栏在候选被接纳并挂载之后才释放；过期候选与失败候选均只清理自身。
  const identity = { activation: state.activationId, sourceId: state.sourceId };
  const expectCanvas = state.switchExpectCanvas;
  const opId = state.switchDiagnostics.beginOperation({
    kind: expectCanvas ? "photo-switch" : "panel-rebuild",
    photoId: state.sourceId,
    activation: state.activationId,
    sessionId: state.sessionToken,
    timeoutMs: expectCanvas ? 5000 : 0,
  });
  state.switchOpId = opId;
  const candidate = panelRebuild.begin(identity);
  const scope = candidate.scope;
  try {
    const spec = await invoke("prod_panel_specs");
    const model = panelModel(spec);
    const nextPanel = createPanel(document, model, {
      onBind: (input, item, output) => {
        bindSlider(
          input,
          (v) => ({ kind: "global", key: item.key, value: v }),
          output,
          (v) => formatValue(item, v),
        );
      },
      onReset: (key) => {
        resetParam(key).catch((error) => fail(error?.message || String(error)));
      },
      // V3-03/1.3：数值框回车确认一次（commit:true 与单项复位同语义，可撤销）。
      onCommit: (key, value) => {
        applyPatches([{ kind: "global", key, value }], { commit: true })
          .catch((error) => fail(error?.message || String(error)));
      },
      onInvalid: (key, message) => status(message),
    });
    scope.add(() => nextPanel.dispose?.());
    const nextCurveEditor = createCurveEditor(document, {
      onChange: (points, { commit, interpolation }) => {
        const channel = state.curveEditor?.channel() ?? "rgb";
        const patch = curvePatch(channel, points, interpolation);
        if (!patch) return;
        applyCurves([patch], { commit }).catch((error) =>
          fail(error?.message || String(error)),
        );
      },
      onCommit: () => {
        finishGesture().catch((error) => fail(error?.message || String(error)));
      },
      onCancel: () => {
        cancelGesture().catch((error) => fail(error?.message || String(error)));
      },
      onReset: (channel) => {
        const patch = curvePatch(channel, null);
        if (!patch) return;
        applyCurves([patch], { commit: true }).catch((error) =>
          fail(error?.message || String(error)),
        );
      },
      onResetAll: () => {
        const patches = CHANNELS.map((channel) => curvePatch(channel.id, null)).filter(Boolean);
        applyCurves(patches, { commit: true }).catch((error) =>
          fail(error?.message || String(error)),
        );
      },
    });
    const nextColorMixPanel = createColorMixPanel(document, {
      onBind: (input, axis, output) => {
        bindSlider(
          input,
          (v) => mixPatch(nextColorMixPanel?.band() ?? BANDS[0].id, axis, v),
          output,
          (v) => String(Math.round(v)),
        );
      },
      onAxisChange: (band, axis, value) => {
        applyMix([mixPatch(band, axis, value)], { commit: true }).catch((error) =>
          fail(error?.message || String(error)),
        );
      },
      onResetBand: (band) => {
        applyMix([mixResetPatch(band)], { commit: true }).catch((error) =>
          fail(error?.message || String(error)),
        );
      },
      onResetAll: () => {
        const patches = BANDS.map((band) => mixResetPatch(band.id));
        applyMix(patches, { commit: true }).catch((error) =>
          fail(error?.message || String(error)),
        );
      },
    });
    scope.add(() => nextColorMixPanel.dispose?.());
    // V3-08：分级/分色/黑白控件，改动走统一光色段补丁。
    const nextLightColorControls = createLightColorControls(document, {
      onGrading: (zone, axis, value) =>
        patchLightColor((doc) => withGradingAxis(doc, zone, axis, value)),
      onGradingField: (field, value) =>
        patchLightColor((doc) => withGradingField(doc, field, value)),
      onSplit: (field, value) => patchLightColor((doc) => withSplitField(doc, field, value)),
      onMono: (enabled) => patchLightColor((doc) => withMonoEnabled(doc, enabled)),
      onMonoWeight: (index, value) =>
        patchLightColor((doc) => withMonoWeight(doc, index, value)),
      // V3-08：整组重置（一次确认）；单项复位由各滑杆 ↺ 按钮发纯值补丁。
      onResetGroup: (group) =>
        patchLightColor((doc) => resetGroup(doc, group), { commit: true }),
      // V3-08/R2：分色取色——进入取样模式只改查看状态，采用整组一次确认。
      onSamplePick: (button) => toggleSampleMode("split", button),
      onSampleAdopt: () => adoptSplitDraft(),
      onSampleCancel: () => cancelSample(),
      // 手势由手势控制器在首笔补丁时自动开始，这里只做松手确认。
      onGestureEnd: () => finishGesture().catch((error) => fail(error?.message || String(error))),
    });
    // V3-19：HDR 高光控件——只提交高光意图，冻结解释由服务层继承。
    const nextHdrControls = createHdrControls(document, {
      onHighlight: (ev) => {
        applyPatches([highlightPatch(ev)]).catch((error) => fail(error?.message || String(error)));
      },
      onReset: () => {
        applyPatches([resetPatch()], { commit: true }).catch((error) => fail(error?.message || String(error)));
      },
      onEnabled: (enabled) => {
        applyPatches([highlightPatch(highlightCentiEv(current()), enabled)], { commit: true })
          .catch((error) => fail(error?.message || String(error)));
      },
      onGestureEnd: () => finishGesture().catch((error) => fail(error?.message || String(error))),
      onGestureCancel: () => cancelGesture().catch((error) => fail(error?.message || String(error))),
    });
    scope.add(() => nextHdrControls.dispose?.());

    const committed = panelRebuild.commit(candidate, {
      identity: { activation: state.activationId, sourceId: state.sourceId },
      mount() {
        state.panelModel = model;
        state.panel = nextPanel;
        state.curveEditor = nextCurveEditor;
        state.colorMixPanel = nextColorMixPanel;
        state.lightColorControls = nextLightColorControls;
        state.hdrControls = nextHdrControls;
        // 挂载点固定：全图滑块进 adjust-slot，曲线与颜色混合在各自的折叠组里
        // （D2：初次默认收起；折起的控件不接收焦点）。重新开图只替换内容，不重建折叠结构。
        buildLocalParams();
        buildMaskParams();
        adjustSlot.replaceChildren(state.panel.root);
        curveSlot.replaceChildren(state.curveEditor.root);
        mixSlot.replaceChildren(state.colorMixPanel.root);
        lightColorSlot.replaceChildren(state.lightColorControls.root);
        if (hdrSlot) hdrSlot.replaceChildren(state.hdrControls.root);
        curveFold.open = false;
        mixFold.open = false;
        lightColorFold.open = false;
        // V3-19：HDR 高光是 HDR 版本的核心操作，默认展开便于直接调节（SDR 源仍隐藏）。
        if (hdrFold) hdrFold.open = Boolean(state.doc?.hdr);
        panelEl.hidden = false;
        syncControlsFrom(current());
        state.switchDiagnostics.markPanelReady(opId);
        if (!expectCanvas) {
          state.switchDiagnostics.markNoCanvasUpdate(opId);
          state.switchDiagnostics.finish(opId, "ok");
        }
      },
    });
    if (!committed) {
      state.switchDiagnostics.finish(opId, "superseded");
      return;
    }
  } catch (error) {
    const verdict = panelRebuild.fail(candidate, {
      identity: { activation: state.activationId, sourceId: state.sourceId },
      hide: () => {
        panelEl.hidden = true;
        if (hdrFold) hdrFold.hidden = true;
        syncProjectFolds();
      },
    });
    // 过期候选的成功与失败均只释放自身，不触碰当前面板与提示。
    if (verdict === "stale") {
      state.switchDiagnostics.finish(opId, "superseded");
      return;
    }
    state.switchDiagnostics.finish(opId, "failed");
    if (verdict === "hide") {
      state.panel = null;
      state.panelModel = null;
      state.curveEditor = null;
      state.colorMixPanel = null;
      state.lightColorControls = null;
      state.hdrControls = null;
    }
    // 同一激活下保留仍有效的面板并提示重试；已换片时停用旧栏等待当前照片重建。
    fail(error?.message || String(error));
  }
}

async function resetParam(key) {
  await applyPatches([{ kind: "global", key, value: 0 }], { commit: true });
}

// UI01 D3：默认界面没有「确认快照」按钮。滑块与画布松手统一走手势控制器 finish()
// 的收尾（冲刷最新候选后至多确认一次）；数字输入与按钮走同一控制器的提交路径。

async function doUndo() {
  try {
    // V3-01 / R1：松手确认在途时先等末值落档，撤销才退回到"本次拖动后"的修订，
    // 一次撤销回到拖动前的值；拖动中被打断走既有取消规则。
    await settleBeforeContextChange();
    // V3-07：未完成的构图草稿先作为一步确认，撤销才退到这整组构图之前。
    if (state.cropDraft) {
      await completeCropDraft();
      if (state.cropDraft) return;
    }
    await cancelGesture();
    const requestedVariant = state.variant?.variantId ?? null;
    const out = await invoke("prod_undo", { activation: state.activationId, variantId: requestedVariant });
    state.revision = out.revision;
    state.imagingId = out.imagingId;
    await refreshVariantIdentity();
    state.doc = out.document;
    syncControlsFrom(state.doc);
    // C21：撤销/重做换掉文档后，镜头面板的确认态必须跟着服务重读。
    void lensController.refresh();
    void photoBlurController.refresh();
    saveStatus.invalidate("confirmation");
    void saveStatus.refresh();
    state.editGeneration = out.renderGeneration ?? state.editGeneration + 1;
    syncHistory(out.history);
    clearError();
    await requestPreview();
  } catch (error) {
    fail(error?.message || String(error));
  }
}

async function doRedo() {
  try {
    await settleBeforeContextChange();
    if (state.cropDraft) {
      await completeCropDraft();
      if (state.cropDraft) return;
    }
    const requestedVariant = state.variant?.variantId ?? null;
    const out = await invoke("prod_redo", { activation: state.activationId, variantId: requestedVariant });
    state.revision = out.revision;
    state.imagingId = out.imagingId;
    await refreshVariantIdentity();
    state.doc = out.document;
    syncControlsFrom(state.doc);
    // C21：撤销/重做换掉文档后，镜头面板的确认态必须跟着服务重读。
    void lensController.refresh();
    void photoBlurController.refresh();
    saveStatus.invalidate("confirmation");
    void saveStatus.refresh();
    state.editGeneration = out.renderGeneration ?? state.editGeneration + 1;
    syncHistory(out.history);
    clearError();
    await requestPreview();
  } catch (error) {
    fail(error?.message || String(error));
  }
}

document.getElementById("undo").addEventListener("click", doUndo);
document.getElementById("redo").addEventListener("click", doRedo);

// 窄窗下撤销／重做仍可键盘操作：⌘Z / ⇧⌘Z（D2）。折起的控件不接收焦点，这里在窗口层接。
window.addEventListener("keydown", (event) => {
  // UI03 D3：确认窗／网格打开时，全局快捷键不得穿透到被盖住的编辑。
  if (dialogs.active || state.gridOpen) return;
  // V3-03/2.1：⌘0 适窗、⌘1 100%（design「用 ⌘0/⌘1」）。
  if ((event.metaKey || event.ctrlKey) && (event.key === "0" || event.key === "1")) {
    const tag = event.target?.tagName;
    if (tag === "INPUT" || tag === "TEXTAREA") return;
    event.preventDefault();
    setView(event.key === "0" ? "fit" : "full100").catch((error) => fail(error?.message || String(error)));
    return;
  }
  if (!(event.metaKey || event.ctrlKey) || event.key.toLowerCase() !== "z") return;
  // V3-24：排版工作区激活时，⌘Z/⇧⌘Z 走排版持久历史，不穿透到修图。
  if (document.body.dataset.layout === "1") {
    event.preventDefault();
    void layoutPanel.navigate(event.shiftKey ? "redo" : "undo").then((ok) => {
      layoutStatus(ok ? (event.shiftKey ? "已重做一步" : "已撤销一步") : "没有可" + (event.shiftKey ? "重做" : "撤销") + "的历史");
      if (ok) layoutRenderCurrent();
    });
    return;
  }
  const enabled = state.historyOn ?? { undo: false, redo: false };
  if (event.shiftKey) {
    if (enabled.redo && !redoBtn.disabled) {
      event.preventDefault();
      doRedo();
    }
  } else if (enabled.undo && !undoBtn.disabled) {
    event.preventDefault();
    doUndo();
  }
});

document.getElementById("clear-crop").addEventListener("click", async () => {
  try {
    await applyPatches([{ kind: "crop", clear: true }], { commit: true });
  } catch (error) {
    fail(error?.message || String(error));
  }
});

document.getElementById("compare").addEventListener("click", async () => {
  try {
    if (!state.compare) {
      await invalidateContext();
      gestureController.resetLocal();
      // V4-17/2：进入对照时退出人像画布命中提示与未采用候选，已确认编辑保持。
      portraitWorkspace?.resetInteraction();
      state.selectedComponentId = null;
      exitLevelMode();
      // 对比切换会推进服务侧渲染代次；不回填的话首帧必被帧闸判成 stale_edit。
      const out = await invoke("prod_compare_enter");
      state.compare = true;
      clearWorkDiagnostics({ exitPick: true });
      drawOverlay();
      // 进「前」时 Rust 已取消草稿：草稿与待办都不留在页面里，控件按权威文档回填。
      state.draft = null;
      state.doc = out.document ?? state.doc;
      state.editGeneration = out.renderGeneration ?? state.editGeneration;
      setServiceFrozen(out.freeze);
      syncCompareButton();
      syncControlsFrom(current());
      await requestPreview();
    } else {
      const out = await invoke("prod_compare_exit");
      state.compare = false;
      state.doc = out.document ?? state.doc;
      state.editGeneration = out.renderGeneration ?? state.editGeneration;
      setServiceFrozen(out.freeze);
      syncCompareButton();
      syncControlsFrom(state.doc);
      await requestPreview();
    }
  } catch (error) {
    fail(error?.message || String(error));
  }
});

toolBackBtn.addEventListener("click", () => selectToolCategory("view").catch((error) => fail(error?.message || String(error))));
// V4-08/1.2 / V4-12/3：显影页直达光色实际控件（普通 JPEG 与 RAW 白平衡依据入口）。
async function goToLightColorControl(key = "color.temperature") {
  if (!(await selectToolCategory("view"))) return;
  const target = panelEl.querySelector(`input[data-param="${key}"]`)
    ?? panelEl.querySelector('input[data-param="exposure.ev"]');
  target?.scrollIntoView({ block: "center" });
  target?.focus({ preventScroll: true });
}
document.getElementById("develop-to-view")?.addEventListener("click", () => {
  void goToLightColorControl("color.temperature").catch((error) => fail(error?.message || String(error)));
});
document.getElementById("raw-develop-wb-go")?.addEventListener("click", () => {
  void goToLightColorControl("color.temperature").catch((error) => fail(error?.message || String(error)));
});
saveRetryBtn.addEventListener("click", async () => {
  if (await saveStatus.retry()) {
    status("已重新提交保存");
    watchSave();
  }
});
for (const btn of document.querySelectorAll("[data-view-tab]")) {
  btn.addEventListener("click", () => setView(btn.dataset.viewTab).catch((error) => fail(error?.message || String(error))));
}
// V3-03/2.1：浮动缩放条 −/＋ 按倍率阶梯缩放（0.5/0.75/1/1.5/2/4…），倍率框可直接输入。
const ZOOM_STEPS = [0.25, 0.5, 0.75, 1, 1.5, 2, 3, 4, 6, 8];
function stepZoom(direction) {
  const cur = state.zoom;
  const next = direction > 0
    ? (ZOOM_STEPS.find((z) => z > cur + 1e-3) ?? ZOOM_STEPS[ZOOM_STEPS.length - 1])
    : ([...ZOOM_STEPS].reverse().find((z) => z < cur - 1e-3) ?? ZOOM_STEPS[0]);
  setZoom(next).catch((error) => fail(error?.message || String(error)));
}
document.getElementById("view-out")?.addEventListener("click", () => stepZoom(-1));
document.getElementById("view-in")?.addEventListener("click", () => stepZoom(1));
document.getElementById("zoom-input")?.addEventListener("keydown", (event) => {
  if (event.key !== "Enter") return;
  const text = String(event.currentTarget.value).trim().replace(/%$/, "");
  const value = Number(text) / 100;
  if (!Number.isFinite(value) || value <= 0) {
    fail("倍率无效，请输入如 150%");
    event.currentTarget.value = `${Math.round(state.zoom * 100)}%`;
    return;
  }
  setZoom(value).catch((error) => fail(error?.message || String(error)));
  event.currentTarget.blur();
});
document.getElementById("zoom-input")?.addEventListener("blur", (event) => {
  // 失焦后按当前倍率重新格式化（回车输入纯数字后显示成 150%）。
  event.currentTarget.value = `${Math.round(state.zoom * 100)}%`;
});

// V3-03/1.2：专注查看与栏收放的文字入口（始终可达）。
document.getElementById("focus-toggle")?.addEventListener("click", toggleFocus);
document.getElementById("panel-expand")?.addEventListener("click", () => {
  state.layout = togglePanel(state.layout);
  if (!state.layout.focus) {
    state.prefs.panelCollapsed = state.layout.panelCollapsed;
    persistWorkspacePrefs();
  }
  applyLayout();
  scheduleViewportRefresh();
});
document.getElementById("strip-expand")?.addEventListener("click", () => {
  state.layout = toggleStrip(state.layout);
  if (!state.layout.focus) {
    state.prefs.stripCollapsed = state.layout.stripCollapsed;
    persistWorkspacePrefs();
  }
  applyLayout();
  scheduleViewportRefresh();
});
document.getElementById("curation-toggle").addEventListener("click", (event) => {
  const open = gridEl.dataset.filters !== "1";
  gridEl.dataset.filters = open ? "1" : "0";
  event.currentTarget.setAttribute("aria-expanded", String(open));
  if (open) document.getElementById("curation-search").focus();
});

// V3-03/3.1：「文件与色彩」详情浮层 + 无声明 JPEG 的输入配置入口。
const colorInfoOpen = document.getElementById("color-info-open");
const colorInfoPanel = document.getElementById("color-info-panel");
const colorInfoRowsEl = document.getElementById("color-info-rows");
const colorInfoProfile = document.getElementById("color-info-profile");
const colorInfoClose = document.getElementById("color-info-close");

function renderColorInfo() {
  if (!colorInfoRowsEl) return;
  const rows = [
    ...colorInfoRows(state.colorInfo),
    ...developDetailRows(state.developInfo ?? null, state.doc ?? null),
    ...currentEditorColorStatus().rows,
  ];
  colorInfoRowsEl.replaceChildren(
    ...rows.map(({ label, value }) => {
      const row = document.createElement("div");
      const dt = document.createElement("dt");
      const dd = document.createElement("dd");
      dt.textContent = label;
      dd.textContent = value;
      row.append(dt, dd);
      return row;
    }),
  );
  const chooseable = canChooseInputProfile(state.colorInfo, state.sourceKind);
  if (colorInfoProfile) colorInfoProfile.hidden = !chooseable;
  // 同步当前配置选中态：文档里的 inputProfile 决定自动/srgb/p3 哪一项高亮。
  const current = state.doc?.inputProfile ?? null;
  for (const btn of document.querySelectorAll("[data-input-profile]")) {
    const want = current === null ? "auto" : current;
    btn.setAttribute("data-active", btn.dataset.inputProfile === want ? "1" : "0");
  }
}

function closeColorInfo() {
  if (colorInfoPanel) colorInfoPanel.hidden = true;
  colorInfoOpen?.setAttribute("aria-pressed", "false");
}

colorInfoOpen?.addEventListener("click", () => {
  if (!colorInfoPanel) return;
  renderColorInfo();
  colorInfoPanel.hidden = !colorInfoPanel.hidden;
  colorInfoOpen.setAttribute("aria-pressed", colorInfoPanel.hidden ? "false" : "true");
});
colorInfoClose?.addEventListener("click", closeColorInfo);
for (const btn of document.querySelectorAll("[data-input-profile]")) {
  btn.addEventListener("click", async () => {
    const patch = inputProfilePatch(btn.dataset.inputProfile);
    if (!patch) return;
    try {
      await applyPatches([patch], { commit: true });
      state.colorInfo = {
        ...(state.colorInfo || {}),
        effective: btn.dataset.inputProfile === "auto"
          ? (state.colorInfo?.declared?.startsWith("EXIF") ? "假定 sRGB" : "假定 sRGB")
          : btn.dataset.inputProfile === "p3" ? "手动指定 Display P3" : "手动指定 sRGB",
      };
      closeColorInfo();
      status(`输入配置已更新：${btn.textContent}`);
    } catch (error) {
      fail(error?.message || String(error));
    }
  });
}

/** 转 90° 时比例锁在同一工具内交换横竖（设计 §D1），不留一个横着的 16:9 去套竖图。 */
function swapAspect() {
  if (!state.cropAspect) return;
  const [width, height] = state.cropAspect.split(":");
  const swapped = `${height}:${width}`;
  state.cropAspect = [...aspectEl.options].some((option) => option.value === swapped) ? swapped : "";
  aspectEl.value = state.cropAspect;
  if (!state.cropAspect) status("转 90° 后没有对应比例的竖版：已回到自由裁框");
}

async function rotate(clockwise) {
  swapAspect();
  await runCompose({ kind: "rotate", clockwise });
}

document.getElementById("rotate-left").addEventListener("click", () => rotate(false));
document.getElementById("rotate-right").addEventListener("click", () => rotate(true));
levelBtn.addEventListener("click", () => {
  state.levelling = !state.levelling;
  state.levelLine = null;
  syncCropBar(current());
  status(state.levelling ? "拉水平：在画面上沿应当水平的方向拖一条线" : "已退出拉水平");
});
aspectEl.addEventListener("change", async () => {
  state.cropAspect = aspectEl.value;
  // 已有裁框时立即按新比例收一次；没有框就只约束下一次拖动
  if (current().crop) await runCompose({ kind: "aspect" });
  else status(state.cropAspect ? `比例锁 ${state.cropAspect}：下次拖动按它收框` : "自由裁框");
});
document.getElementById("crop-reset").addEventListener("click", () => runCompose({ kind: "reset" }));
document.getElementById("crop-cancel").addEventListener("click", async () => {
  exitLevelMode();
  try {
    await abandonCropDraft();
    state.lastFrameSeq = 0;
    syncCropBar(current());
    updateCropSize();
    // V4-08/2.3：取消后回到普通查看并恢复进入构图前的取景。
    await selectToolCategory("view");
  } catch (error) {
    fail(error?.message || String(error));
  }
});

// ---- V3-07 裁剪与几何：翻转、透视、长宽、缩放、位移、空白、完成 ----
document.getElementById("crop-done").addEventListener("click", async () => {
  exitLevelMode();
  try {
    await completeCropDraft();
    state.lastFrameSeq = 0;
    syncCropBar(current());
    updateCropSize();
  } catch (error) {
    fail(error?.message || String(error));
  }
});

document.getElementById("flip-h").addEventListener("click", () => runCompose({ kind: "flipH" }));
document.getElementById("flip-v").addEventListener("click", () => runCompose({ kind: "flipV" }));

document.getElementById("blank-policy").addEventListener("change", async () => {
  await runCompose({ kind: "blank", blank: document.getElementById("blank-policy").value });
});
document.getElementById("check-final").addEventListener("click", async () => {
  const nextChecking = !state.checkingFinal;
  if (state.tool === "crop" && state.cropDraft) {
    if (nextChecking) {
      state.cropGView = snapshotView();
      // V4-12/7：恢复进检查前的成片取景，并按该取景所属成片几何核对；新草稿构图由报告映射。
      if (state.cropSavedView) restoreView(state.cropSavedView);
      const savedComposition = state.cropSavedComposition ?? state.cropBaseComposition;
      state.viewGeometry = savedComposition ? {
        mode: "output",
        composition: savedComposition,
        compositionId: savedComposition.compositionId ?? "",
        distortion: state.cropSavedComposition
          ? Boolean(state.cropSavedDistortion)
          : Boolean(state.cropBaseDistortion),
        binding: observationBinding(currentObservationContext()),
      } : null;
    } else {
      state.cropSavedView = snapshotView();
      state.cropSavedComposition = state.viewGeometry?.mode === "output"
        ? state.viewGeometry.composition
        : state.geometryReport?.after ?? null;
      state.cropSavedDistortion = state.viewGeometry?.mode === "output"
        ? Boolean(state.viewGeometry.distortion)
        : effectiveDistortion(state.doc);
      if (state.cropGView) restoreView(state.cropGView);
      const cropView = state.geometryReport?.cropView ?? null;
      state.viewGeometry = cropView ? {
        mode: "cropview",
        composition: cropView,
        compositionId: cropView.compositionId ?? "",
        distortion: false,
        binding: observationBinding(currentObservationContext()),
      } : null;
    }
  }
  state.checkingFinal = nextChecking;
  document.body.dataset.checkingFinal = state.checkingFinal ? "1" : "0";
  document.getElementById("check-final").textContent = state.checkingFinal ? "返回改框" : "检查成片";
  syncFitZoomNow();
  syncViewTabs();
  syncPanUi();
  for (const btn of document.querySelectorAll("[data-view-tab]")) btn.disabled = false;
  state.lastFrameSeq = 0;
  await requestPreview();
});

// 视图切换改由画布边缘页签驱动（setView），不再有下拉的 change 事件。

// ---- 换图／退出的离页确认 ----
// 关闭的权威判定在 Rust（`CloseRequested`）：拦下时它会 emit `prod-leave` 并保持会话冻结，
// 这里只呈现「等待／失败」并提供留下、重试、明确放弃三条出路。
async function pickAndOpen() {
  try {
    if (!(await mayLeaveWithSettle("switch"))) {
      status("已留在当前照片：请先处理未保存的编辑");
      return;
    }
    const path = await invoke("plugin:dialog|open", {
      options: {
        multiple: false,
        filters: photoDialogFilter(),
      },
    });
    if (!path) {
      await keepCurrentSession(state.sourceId ? "已取消选择，仍在使用原来的照片" : "已取消选择");
      return;
    }
    await openPath(path);
  } catch (error) {
    // 对话框本身出错也要解冻，否则页面停在"既没换图也不能编辑"
    fail(`${error?.message || error}：选图未完成${state.sourceId ? "，仍在使用原来的照片" : ""}`);
    await keepCurrentSession();
  }
}

/** 真正的开图流程。面板与自动化入口共用同一条路径，不另设绕过校验的后门。 */
async function openPath(path, opts = {}) {
  const hadSession = Boolean(state.sourceId);
  const previousPath = state.sourcePath;
  const seq = openSequence.next();
  try {
    await settleBeforeContextChange();
    const info = opts.variantId
      ? await invoke("prod_recent_open_variant", {
          path,
          variantId: opts.variantId,
          revisionToken: opts.revisionToken ?? null,
          expectedSha256: opts.expectedSha256 ?? null,
        })
      : await invoke("prod_open", { path });
    // R1：过期的打开回执直接丢弃——快速连开 A、B 时 A 的慢回执不得把会话改回旧图。
    if (!openSequence.isCurrent(seq)) return;
    // R1：路径与会话一起接替——只有打开成功才让候选路径替换原路径。此前先改路径再开图，
    // 坏片失败后 sourcePath 停留在坏片路径，而会话仍是原片，另存/重连/导出会用错路径。
    state.sourcePath = sourcePathAfterOpen(previousPath, { ok: true, path });
    // V4-06/2.1：已核验的打开与版本记录统一由 adoptOpenInfo 写入，
    // 不再写一份未核验的 single 旧记录造成同一照片重复卡片。
    await adoptOpenInfo(info, path);
  } catch (error) {
    if (!openSequence.isCurrent(seq)) return;
    // 空白态失败仍是空白态；已开图失败才说"仍在使用原来的照片"
    state.sourcePath = sourcePathAfterOpen(previousPath, { ok: false });
    if (opts.rethrow) throw error;
    fail(`${error?.message || error}：开图失败${hadSession ? "，仍在使用原来的照片" : ""}`);
    await keepCurrentSession();
  }
}

/** 接纳后的唯一状态落地路径：单图与组图共用，不让组图走兼容旁路。 */
async function adoptOpenInfo(info, path) {
    // V4-12/7：离开当前切片/版本前先把最近观察点记入会话记忆。
    rememberCurrentObservation();
    // V4-12/9：先按旧所有权撤下旧原生 EDR 层，避免新上下文撤销不到旧层。
    if (nativeEdrActive || hdrProbing) void hideNativeHdr(false);
    clearReferenceMatch();
    const previousWorkspaceId = state.workspaceState?.workspaceId;
    if (state.gridOpen) gridScrollTop = gridSlotEl.scrollTop;
    // V3-05/2.1：一旦正式激活某张，就退出纯浏览态（进入修图会话）。
    // V4-06/2.2：离页前先写回该目录的浏览查询与位置。
    if (state.browseMode && state.gridOpen) void saveBrowseState();
    state.browseMode = false;
    state.browsePath = "";
    // 新激活的失败凭据与新激活无关：先作废旧投影与旧查询。
    leaveController.close();
    saveStatus.invalidate("activation");
    // 切图前按旧激活取消试用并退出全览，不把旧图视口／代次带到新图。
    if (styleController.isOpen) await styleController.closeStyleBrowser({ silent: true });
    styleController.clearTrialUi();
    state.sourceId = info.sourceId;
    state.sourceSha256 = info.sourceSha256 ?? null;
    state.workspaceExportId = info.workspaceId || info.workspace?.workspaceId || "";
    state.currentPhotoId = info.currentPhotoId || info.workspace?.currentPhotoId || "";
    state.sessionToken = String(info.activationId ?? 0);
    state.activationId = info.activationId ?? 0;
    state.presentationReceipt = null;
    state.presentationUpdating = true;
    clearWorkDiagnostics({ exitPick: true });
    hdrCapabilityReason = null;
    hdrNativeFallbackUntil = 0;
    invalidateEditorEdrClaim();
    if (state.nativePhoto) {
      void invoke("prod_photo_claim", {
        owner: editorLayerOwner(),
        displayGeneration: currentDisplayGeneration(),
      }).catch(() => {});
    }
    // V3-09：切图后刷新 LUT 失联恢复标注（画布明确提示未应用 LUT）。
    void styleController.refreshStack();
    state.editContext = info.editContext ?? 0;
    state.sourceDir = info.sourceDir || null;
  state.variant = info.variant ?? null;
  // 新画面尚未拿到几何报告：先清空旧取景锚点，等首个报告按新绑定/版本恢复。
  state.viewAnchor = null;
  state.viewGeometry = null;
  state.viewActual = null;
  state.pendingObservation = null;
  state.observationSlot = "";
  await refreshVariantIdentity();
  {
    const observationCtx = currentObservationContext();
    const remembered = observationMemory.recall(observationSlot(observationCtx));
    if (remembered) {
      state.pendingObservation = { entry: remembered };
      state.observationSlot = observationSlot(observationCtx);
    }
  }
  state.size = { width: info.width, height: info.height };
    state.viewIntent = 0;
    state.publishedView = null;
    state.seq = 0;
    state.lastFrameSeq = 0;
    // 切图即作废旧几何与旧映射：新图的第一帧必须先拿到自己的尺寸
    state.geometryReport = null;
    state.lastHistogram = null;
    showHistogram(null);
    state.composition = null;
    state.compositionMode = "fit";
    state.mapping = null;
    state.compareOverlay = false;
    state.pan = { x: 0, y: 0 };
    state.viewAnchor = null;
    state.tempHand = false;
    state.panDrag = null;
    state.cropSavedView = null;
    state.cropGView = null;
    state.cropBaseComposition = null;
    state.cropBaseDistortion = false;
    state.cropSavedComposition = null;
    state.cropSavedDistortion = false;
    gestureController.resetLocal();
    state.patchSeq = 0;
    state.draft = null;
    state.taskId = null;
    state.compare = false;
    // C22：换组/激活使旧比较会话作废（不在此发命令，服务侧按激活代次拒绝旧帧）。
    comparison.reset();
    state.serviceFrozen = false;
    state.historyOn = { undo: false, redo: false };
    syncCompareButton();
    // 换图是新的编辑上下文：回到调整态。否则上一张图的裁剪工具视图
    // （源图外棋盘格示意）会残留到新图上，看起来像「画面没换」。
    if (state.tool !== "view") {
      state.tool = "view";
      stageWrap.dataset.tool = "view";
      setActiveToolAction("view");
      document.getElementById("panel-home").hidden = false;
      document.getElementById("panel-tool").hidden = true;
      cropControlsEl.hidden = true;
      localControlsEl.hidden = true;
      repairControlsEl.hidden = true;
      exitLevelMode();
    }
    styleController.setPanelMode("adjust");
    document.getElementById("panel-home").hidden = false;
    document.getElementById("panel-develop").hidden = true;
    document.getElementById("panel-dock").hidden = false;
    setActiveToolAction("view");
    state.doc = info.document ?? { global: {}, crop: null, local_regions: [], repair_spots: [] };
    // V3-11：打开新照片时以已确认文档重置蒙版段镜像与绘制目标。
    state.manualMaskSegment = state.doc.manual_masks ? structuredClone(state.doc.manual_masks) : null;
    // V4-16/2：换片解除全部画布意图与捕获。
    canvasModes.resetAll();
    state.selectedComponentId = null;
    resetRangeFlow({ clearSample: true });
    {
      const sr = state.sampledRepair;
      sr.pickTarget = "next";
      sr.pendingSource = null;
      sr.cloneSource = null;
      sr.cloneOffset = null;
      sr.pendingCandidate = null;
      sr.candidateBusy = false;
      sr.queue = [];
      sr.queueBusy = false;
      sr.failedHead = null;
      sr.relocateRequest = null;
      state.repairProtectPaint = null;
    }
    // V3-14/3.1：换图清空蒙版选中，避免旧蒙版 ID 落到新照片的参数写入。
    maskPanel.selectMask(null);
    linkedMaskIds.clear();
    syncMaskParams();
    syncCanvasCursor();
    state.selectedRegionId = null;
    state.nextRegionId = allocateRegionId(localRegions(state.doc), 0);
    state.localDrag = null;
    state.revision = info.revision ?? 0;
    state.imagingId = info.snapshot?.imagingId ?? null;
    state.editGeneration = info.renderGeneration ?? 0;
    state.sourceLabel = `${info.sourceKind} ${info.width}×${info.height}`;
    // V3-03/3.1：保存打开回执里的「文件与色彩」判定，供详情浮层渲染。
    state.colorInfo = info.colorInfo ?? null;
    document.getElementById("variant-hdr-source").hidden = !info.hdrSource?.hdr || Boolean(state.doc.hdr);
    document.getElementById("variant-sdr-base").hidden = !info.hdrSource?.sdr || (!state.doc.hdr && info.hdrSource?.hdr);
    if (state.colorInfo && info.hdrSource?.sdr && !state.doc.hdr) {
      state.colorInfo.effective = "SDR 基底 → 线性工作图";
    }
    state.sourceKind = info.sourceKind ?? "ordinary";
    // V3-04：保存 RAW 显影能力回执，供「显影」面板按文件说明来源与受限项。
    state.developInfo = info.developInfo ?? null;
    rawDevelopController?.syncFromContext();
    closeColorInfo();
    state.switchExpectCanvas = true;
    await refreshPanel();
    await versions.refreshVariantBar();
    // V3-02：换图/切版后作废旧历史回包，关掉上一张图的历史浮层；V4-08/1.3 按偏好恢复显隐。
    versions.resetHistory();
    if (state.prefs.historyOpen) versions.setHistoryOpen(true, { focus: false });
    applyWorkspaceWidths();
    buildLocalParams();
    buildMaskParams();
    syncControlsFrom(state.doc);
    // C21：冷开/换图接回存档后，镜头面板要按恢复的确认段重绘（否则谎报未启用）。
    void lensController.refresh();
    void photoBlurController.refresh();
    setBlank(false);
    showFileName(info.fileName ?? path);
    const noteText = archiveNoteText(info.archive);
    status(state.sourceLabel);
    // 重开先禁用撤销/重做，待服务回执后再按恢复后的历史深度回显（持久历史可继续撤销/重做）。
    syncHistory({ undo: 0, redo: 0 });
    // 查档结论单独占一格：它原先写在 #status 上，下一帧状态行一来就被冲掉，
    // 用户根本来不及看到"接回第几版"。
    archiveNoteEl.textContent = noteText;
    const restoredStatus = await saveStatus.refresh();
    if (restoredStatus) syncHistory(restoredStatus.history ?? { undo: 0, redo: 0 });
    clearError();
    // UI03 D1/T02：同组激活（切图／切方案／另存）保留仍属该组的勾选；
    // 成功换组或回到单图才整体重置。
    const next = adoptActivation(state.workspaceState, info);
    if (next.workspaceId !== state.workspaceState.workspaceId
      || next.bindingGeneration !== state.workspaceState.bindingGeneration) {
      curation.reset();
      state.browsePairs = createPairView({ pairs: [] }, next.entries);
      state.editSides = {};
      browseEpoch += 1;
      activationQueue.clear();
    }
    state.workspaceState = next;
    syncProjectSaveButton();
    state.gridOpen = false;
    syncWorkspaceNavigation();
    curation.setVisible(false);
    if (next.workspaceId !== previousWorkspaceId) {
      gridScrollTop = 0;
      workspaceView.reset();
    }
    workspaceView.render();
    // V4-04/3.1：进入修图即按当前工作区接续标记投影（照片带精选不依赖窗口是否仍在纯浏览态）。
    curation.ensureMarksLoaded();
    await requestPreview();
    void workspaceView.refreshThumbs();
    comparison.syncViewDirectButton();
    requestAnimationFrame(() => theme.syncNative());
    // V4-06/2.1：正式接纳单张或切到另一版本后，记录已核验的原片绑定与实际版本。
    void recordRecentWork(path, info.fileName, info);
}

let gridScrollTop = 0;
let previousWindowWidth = window.innerWidth;
function syncWorkspaceNavigation() {
  document.getElementById("ws-cull").setAttribute("aria-pressed", String(state.gridOpen));
  document.getElementById("ws-edit").setAttribute("aria-pressed", String(!state.gridOpen && Boolean(state.sourceId)));
  applyLayout();
}

function returnToEditor() {
  if (curation.comparing) curation.exitCompare();
  if (!state.browseMode) {
    setGridOpen(false);
    return;
  }
  const candidate = curation.entries.find((entry) => !entry.failed);
  if (candidate) void activateGroupPhoto(candidate.photoId);
}

function setGridOpen(on) {
  if (!isGroup(state.workspaceState)) return;
  if (state.gridOpen === on) return;
  if (!on) gridScrollTop = gridSlotEl.scrollTop;
  state.gridOpen = on;
  syncWorkspaceNavigation();
  void syncHdrViewPresentation();
  state.workspaceState = setWorkspaceView(state.workspaceState, on ? "grid" : "strip");
  // V4-5.5/1.4：回到网格时隐藏下方原生照片层，避免网页透明区露出旧照片。
  if (state.nativePhoto) void invoke("prod_photo_hide", {
    owner: editorLayerOwner(),
    displayGeneration: currentDisplayGeneration(),
  }).catch(() => {});
  workspaceView.render();
  void workspaceView.refreshThumbs();
  // V3-06：网格打开时显示查询/标记条，并加载已存标记与初始结果。
  curation.setVisible(on);
  if (on) {
    curation.refresh();
    void curation.loadMarks();
    gridSlotEl.scrollTop = gridScrollTop;
    void curation.refreshSets();
  } else {
    document.getElementById("ws-edit").focus();
    scheduleViewportRefresh();
  }
}

/** 原生两种组图入口：只把路径交给服务，清单、排序与验证全在 Rust 侧。 */
async function pickGroup(directory) {
  try {
    if (!(await mayLeaveWithSettle("switch", () => pickGroup(directory)))) {
      status("已留在当前照片：请先处理未保存的编辑");
      return;
    }
    const chosen = await invoke("plugin:dialog|open", {
      options: {
        multiple: !directory,
        directory,
        filters: directory ? undefined : photoDialogFilter(),
      },
    });
    const paths = Array.isArray(chosen) ? chosen : chosen ? [chosen] : [];
    if (!paths.length) {
      await keepCurrentSession(state.sourceId ? "已取消选择，仍在使用原来的照片" : "已取消选择");
      return;
    }
    // V3-05/2.1：明确选中单片直接进修图；目录与多选先接纳浏览清单进入选片。
    const source = directory ? "directory" : (paths.length > 1 ? "files" : "single");
    if (source === "single") {
      await openWorkspacePaths(paths, source);
    } else {
      await openBrowse(paths, source);
    }
  } catch (error) {
    fail(`${error?.message || error}：组图未打开${state.sourceId ? "，仍在使用原来的照片" : ""}`);
    await keepCurrentSession();
  }
}

/**
 * V3-05/4.1：记录一次成功打开到「最近使用」（folder/single 入口）。
 * 只记引用与恢复信息，不触碰编辑/标记。失败静默，不打断主流程。
 */
async function recordRecent(path, kind, name, lastPhotoId = null) {
  if (!path) return;
  try {
    await invoke("prod_recent_record", {
      path, kind, name: name || String(path).split("/").pop() || String(path),
      lastPhotoId, members: null,
    });
  } catch { /* 最近使用是辅助信息，失败不打断主流程 */ }
  // V4-06/2.2：成员指纹补采走后台；迟到结果只更新仍有效的记录，不改动活动时间。
  if (kind === "folder") {
    void invoke("prod_folder_fingerprint", { path })
      .then((members) => invoke("prod_recent_update_fingerprint", { path, members }))
      .catch(() => {});
  }
}

/**
 * V4-06/2.2：写回当前文件夹浏览状态（筛选、排序、滚动与焦点锚点）。
 * 仅在正式选片浏览态记录，重复刷新与缩略图加载不改变活动时间。
 */
async function saveBrowseState() {
  const path = state.browsePath;
  if (!path || !state.browseMode || !state.gridOpen) return;
  try {
    const q = curation.queryView();
    await invoke("prod_recent_browse_state", {
      update: {
        path,
        name: String(path).split("/").filter(Boolean).pop() || path,
        query: JSON.stringify(q),
        sort: q.sort,
        reverse: q.reverse,
        filter: q.starredOnly ? "starred" : null,
        scrollTop: gridSlotEl?.scrollTop ?? 0,
        anchorPhotoId: workspaceView.focusedPhotoId?.() || state.workspaceState?.currentId || "",
        anchorRelPath: "",
      },
    });
  } catch { /* 浏览状态是辅助信息，失败不打断当前浏览 */ }
}

/** V4-06/2.2：从已保存浏览信息恢复查询；缺字段时沿用默认浏览状态。 */
function restoreBrowseQuery(browse) {
  if (!browse) return;
  try {
    const q = typeof browse.query === "string" ? JSON.parse(browse.query) : null;
    if (q && typeof q === "object") curation.restoreQuery(q);
    else if (browse.sort) curation.restoreQuery({ sort: browse.sort, reverse: browse.reverse });
  } catch { /* 旧记录或坏查询一律回退默认浏览状态 */ }
}

/** V4-06/2.2：在选片结果就绪后恢复滚动与焦点锚点；锚点失效时落到当前结果可用项。 */
function restoreBrowsePosition(browse) {
  if (!browse) return;
  requestAnimationFrame(() => {
    if (gridSlotEl && Number.isFinite(browse.scrollTop)) {
      gridSlotEl.scrollTop = browse.scrollTop;
    }
    const anchor = browse.anchorPhotoId;
    const card = anchor && state.gridOpen
      ? gridSlotEl?.querySelector(`[data-photo-card="${CSS.escape(anchor)}"] [data-open-photo]`)
      : null;
    if (card) card.focus?.({ preventScroll: true });
    else workspaceView.focusFirstResult();
  });
}

/**
 * V4-06/2.1：接纳具体照片或切到另一版本后，写已核验的最近工作记录。
 * 时间取成功接纳时刻；重复刷新、缩略图加载与失败打开不走这里。
 */
async function recordRecentWork(path, name, info, opts = {}) {
  if (!path) return;
  try {
    const now = Math.floor(Date.now() / 1000);
    const sourceId = Number(info?.sourceId);
    const variant = info?.variant ?? state.variant ?? {};
    await invoke("prod_recent_record_work", {
      entry: {
        path,
        kind: "photo",
        name: name || info?.fileName || String(path).split("/").pop() || String(path),
        lastPhotoId: info?.currentPhotoId || "",
        openedAt: now,
        activityAt: now,
        sourceSha256: info?.sourceSha256 || "",
        sourceId: Number.isFinite(sourceId) ? sourceId : 0,
        variantId: opts.variantId || variant.variantId || "",
        revisionToken: opts.revisionToken || variant.revisionToken || "",
        displayPath: opts.displayPath || String(path),
      },
    });
  } catch { /* 最近记录写入失败不影响当前会话 */ }
}

/** V4-06/2.3：记录成功打开的命名组图或排版作品。 */
async function recordRecentObject(entry) {
  try {
    const now = Math.floor(Date.now() / 1000);
    await invoke("prod_recent_record_work", {
      entry: {
        sourceSha256: "",
        sourceId: 0,
        variantId: "",
        revisionToken: "",
        ...entry,
        openedAt: now,
        activityAt: now,
      },
    });
  } catch { /* 最近记录失败不影响当前工作区 */ }
}

/** 刷新启动页「最近工作」合并视图。 */
async function refreshRecentList() {
  return recentWork?.refresh();
}

/** V4-06/2.4-2.5：最近工作重新定位的影响确认，使用正式对话框层管理焦点。 */
function confirmRecentAction(title, message) {
  return new Promise((resolve) => {
    const dialog = document.getElementById("recent-confirm-dialog");
    if (!dialog) { resolve(false); return; }
    const titleEl = document.getElementById("recent-confirm-title");
    const msgEl = document.getElementById("recent-confirm-message");
    const cancelBtn = document.getElementById("recent-confirm-cancel");
    const okBtn = document.getElementById("recent-confirm-ok");
    let settled = false;
    const finish = (ok) => {
      if (settled) return;
      settled = true;
      dialog.hidden = true;
      closeTopLayer(dialog);
      cancelBtn.removeEventListener("click", onCancel);
      okBtn.removeEventListener("click", onOk);
      resolve(ok);
    };
    const onCancel = () => finish(false);
    const onOk = () => finish(true);
    cancelBtn.addEventListener("click", onCancel);
    okBtn.addEventListener("click", onOk);
    titleEl.textContent = title;
    msgEl.textContent = message;
    dialog.hidden = false;
    openTopLayer(dialog, okBtn, onCancel);
  });
}

/** V4-06/2.4：照片卡片上的原片重新定位（核验 → 显示影响 → 确认时复核提交）。 */
async function relinkRecentPhoto(card) {
  const req = {
    key: card.key,
    path: card.primaryPath,
    expectedSha256: card.sourceSha256 || "",
    sourceId: card.sourceId || 0,
    variantId: card.primaryVariantId || "",
    candidate: "",
  };
  try {
    const chosen = boot?.relinkPhoto
      || await invoke("plugin:dialog|open", { options: { multiple: false, filters: photoDialogFilter() } });
    if (!chosen) return;
    req.candidate = String(chosen);
    const plan = await invoke("prod_recent_relocate_photo_plan", { req });
    const kind = plan?.kind || "";
    const newPath = plan?.newPath || req.candidate;
    const impact = kind === "relink"
      ? ZH.relocate.photoDifferent
      : kind === "sync_only"
        ? ZH.relocate.photoSyncOnly
        : ZH.relocate.photoLocalOnly;
    const ok = await confirmRecentAction(
      `${ZH.relocate.photoConfirmTitle}：${newPath}`,
      `${impact}\n${ZH.relocate.photoConfirmNext}`,
    );
    if (!ok) return;
    const receipt = await invoke("prod_recent_relocate_photo_commit", { req });
    await refreshRecentList();
    status(receipt?.kind === "relink"
      ? `${ZH.relocate.photoUpdated}：${receipt.newPath}`
      : `${ZH.relocate.photoLocalUpdated}：${receipt?.newPath || newPath}`);
  } catch (err) {
    status(errorContextZh(String(err?.message || err), ZH.relocate.photoConfirmTitle));
  }
}

/**
 * V3-05/4.2：最近使用的文件夹离线后重连。选新目录 → 按相对路径+内容摘要核对 →
 * 只有全部匹配才提交（保守：部分匹配/冲突不自动接回，避免同名错配）。
 */
async function relinkRecentFolder(entry) {
  try {
    // 测试提示：预置目标目录绕过原生面板；仍走同一核对/验源/条件写流程。
    const chosen = boot?.relinkRoot
      || await invoke("plugin:dialog|open", { options: { multiple: false, directory: true } });
    if (!chosen) return;
    const members = entry.members ?? [];
    if (!members.length) {
      status(ZH.relocate.folderNoMembers);
      return;
    }
    const plan = await invoke("prod_folder_reconnect_plan", {
      members, newRoot: chosen,
    });
    const total = plan.total ?? 0;
    const matched = plan.matched ?? 0;
    if (total <= 0 || matched !== total) {
      const detail = (plan.results ?? [])
        .filter((r) => r.outcome !== "match")
        .map((r) => `${r.rel}:${r.outcome}`)
        .slice(0, 5)
        .join("，");
      status(`${ZH.relocate.folderRejected}（${matched}/${total}，${detail || "无可用成员"}）`);
      return;
    }
    const ok = await confirmRecentAction(
      `${ZH.relocate.photoConfirmTitle}：${chosen}`,
      `${matched}/${total}。\n${ZH.relocate.folderImpact}\n${ZH.relocate.folderConfirmNext}`,
    );
    if (!ok) return;
    // V4-06/2.5：确认时复核以前记录的成员，防止候选文件在核验后被替换。
    const recheck = await invoke("prod_folder_reconnect_plan", {
      members, newRoot: chosen,
    });
    if ((recheck.total ?? 0) <= 0 || recheck.matched !== recheck.total) {
      status(ZH.relocate.folderRecheckFailed);
      return;
    }
    await invoke("prod_recent_relink", { oldPath: entry.path, newPath: chosen });
    await refreshRecentList();
    status(`${ZH.relocate.folderUpdated}（${matched}/${total}）`);
  } catch (err) {
    fail(`${err?.message || err}：${ZH.relocate.folderFailed}`);
  }
}

/** V4-04/3.1：明确打开单片时以「浏览所在文件夹」扩展选片范围（切到目录选片网格）。 */
async function expandCurrentFolder() {
  const path = state.sourcePath;
  if (!path) return;
  const idx = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  if (idx <= 0) return;
  const dir = path.slice(0, idx);
  try {
    await openBrowse([dir], "directory");
  } catch (error) {
    fail(`${error?.message || error}：无法展开所在文件夹`);
  }
}

/**
 * V3-05/2.1：接纳浏览清单进入选片，不激活首张、不建编辑会话。
 * 显示覆盖在空白画布上的选片网格；点某张卡片才正式进修图。
 */
async function openBrowse(paths, source, opts = {}) {
  const seq = openSequence.next();
  const info = await invoke("prod_browse_open", { paths, source });
  if (!openSequence.isCurrent(seq)) return;
  state.browseMode = true;
  state.editSides = {};
  browseEpoch += 1;
  activationQueue.clear();
  state.browseScanGeneration = info.scanGeneration ?? 0;
  state.workspaceState = createWorkspaceState(info.workspace);
  curation.reset();
  // V3-05/3.1：取配对建议并按合并视图投影（失败只退化为不合并，不挡浏览）。
  try {
    const pairInfo = await invoke("prod_browse_pairs", { workspaceId: info.workspace.workspaceId });
    if (openSequence.isCurrent(seq)) {
      state.browsePairs = createPairView(pairInfo, info.workspace.entries);
    }
  } catch {
    state.browsePairs = createPairView({ pairs: [] }, info.workspace.entries);
  }
  // 清掉旧会话痕迹：纯浏览态没有当前大图。
  state.sourceId = null;
  state.currentPhotoId = null;
  state.workspaceExportId = info.workspace?.workspaceId ?? "";
  state.gridOpen = true;
  gridScrollTop = 0;
  setBlank(true);
  workspaceView.reset();
  workspaceView.render();
  workspaceView.setGridEnabled(false);
  // V3-06：浏览入口直接进入网格，显示查询/标记条并加载初始结果与已存标记。
  curation.setVisible(true);
  const browsePath = source === "directory" && paths.length === 1 ? paths[0] : "";
  state.browsePath = browsePath;
  restoreBrowseQuery(opts.browse);
  curation.refresh();
  void curation.loadMarks();
  syncWorkspaceNavigation();
  const sourceName = browsePath
    ? String(browsePath).split("/").filter(Boolean).pop() : "所打开的照片";
  const gridSource = document.getElementById("grid-source");
  gridSource.textContent = sourceName;
  gridSource.title = sourceName;
  // V4-04/2.2 / V4-06/2.2：有已存位置时恢复滚动与锚点，否则落在第一个可用结果。
  if (browsePath && opts.browse) restoreBrowsePosition(opts.browse);
  else workspaceView.focusFirstResult();
  void curation.refreshSets();
  status(`选片：${info.fileCount ?? info.workspace?.entries?.length ?? 0} 张照片`);
  comparison.syncViewDirectButton();
  if (browsePath) {
    recordRecent(browsePath, "folder", sourceName);
    void saveBrowseState();
  }
}

/** C27 D1/D4：把已打开的临时组项目状态（星标 + 显式当前）在条件写成功后发布。 */
async function persistProjectState(lastPhotoId = null) {
  const ws = state.workspaceState;
  if (!ws?.projectId || !ws?.workspaceId) return null;
  const expected = ws.stateGeneration ?? 0;
  const receipt = await invoke("prod_project_state", {
    workspaceId: ws.workspaceId,
    expectedGeneration: expected,
    lastPhotoId,
  });
  state.workspaceState = adoptActivation(ws, receipt);
  return receipt;
}

/** C22 D1：打星/取消星标，走服务乐观代次核验；回执按意图代次合入，过期不覆盖。 */
async function toggleWorkspaceStar(photoId, starred) {
  const ws = state.workspaceState;
  if (!ws?.workspaceId) return;
  const expected = ws.starGeneration ?? 0;
  try {
    const receipt = await invoke("prod_workspace_star", {
      workspaceId: ws.workspaceId,
      photoId,
      starred,
      expectedGeneration: expected,
    });
    state.workspaceState = adoptStarReceipt(ws, receipt, expected);
    workspaceView.render();
    // C27 T05：项目打星落条件写；失败只提示，不改内存权威状态。
    void persistProjectState().catch((error) => fail(`${error?.message || error}：项目星标未保存`));
  } catch (error) {
    // 过期回执只刷新权威状态，不把打星失败误报成编辑错误。
    fail(`${error?.message || error}：星标未更新`);
  }
}

async function openWorkspacePaths(paths, source = "directory") {
  await settleBeforeContextChange();
  const info = await invoke("prod_workspace_open", { paths, source });
  // C26：组图也要记住当前原片的规范路径，方案条与方案回执都按它归属。
  state.sourcePath = info.sourceDir && info.fileName
    ? `${info.sourceDir}/${info.fileName}`
    : paths[0];
  await adoptOpenInfo(info, state.sourcePath);
  status(`已打开组图 ${info.workspace.entries.length} 张`);
}

/** UI03 D1/R11：真正执行一次组内激活；离页守门通过后由 mayLeave 的续接或直接调用。 */
async function performGroupActivation(photoId) {
  const requestWorkspace = state.workspaceState?.workspaceId ?? null;
  const requestEpoch = browseEpoch;
  // V4-05/2.3：松手后立即换片先等末值确认结算；清晰帧不阻塞切换。
  await settleBeforeContextChange();
  const info = await invoke("prod_workspace_activate", { photoId });
  // V4-04/3.2：旧来源的激活反馈不得接管新来源。
  if ((state.workspaceState?.workspaceId ?? null) !== requestWorkspace || browseEpoch !== requestEpoch) {
    return false;
  }
  const sourcePath = info.sourceDir && info.fileName
    ? `${info.sourceDir}/${info.fileName}`
    : (info.sourceDir ? `${info.sourceDir}/${photoId}` : photoId);
  state.sourcePath = sourcePath;
  await adoptOpenInfo(info, sourcePath);
  if (state.gridOpen) setGridOpen(false);
  // C22 R02：从网格开图成功后，优先聚焦当前图在照片条（精选照片带）的可见卡片，
  // 不在照片带则回退到可见的「展开选图」。
  const stripCard = document.querySelector(
    `#strip-slot [data-photo-card="${photoId}"] [data-open-photo]`,
  );
  (stripCard ?? document.getElementById("grid-open"))?.focus?.();
  status("已切换照片");
  // V4-04/3.2：显式切侧成功后沿用续修语义记下实际侧（单独记录，不影响共享标记与撤回资格）。
  void recordEditSideForPhoto(photoId);
  // C27 T05：显式切图才写项目上次位置；自动回退不写。
  void persistProjectState(photoId).catch((error) => fail(`${error?.message || error}：项目位置未保存`));
  return true;
}

/**
 * V4-07/2.6：比较格「用这张续修」。
 * 离页结算之后由服务端核对实际文件绑定、比较时所见保存版本与修订 token；
 * 守门取消或核验失败时留在比较，保留原会话与返回锚点。
 */
async function continueFromCompare(photoId, meta) {
  const ws = state.workspaceState;
  if (!ws?.workspaceId || !photoId) {
    fail("比较会话已失效，请重新进入比较");
    return false;
  }
  const requestWorkspace = ws.workspaceId;
  const requestEpoch = browseEpoch;
  const resume = async () => {
    const info = await invoke("prod_workspace_activate_verified", { req: {
      workspaceId: requestWorkspace,
      bindingGeneration: ws.bindingGeneration,
      photoId,
      expectedSha256: meta?.sha256 ?? null,
      variantId: meta?.variantId ?? null,
      revisionToken: meta?.revisionToken ?? null,
    } });
    if ((state.workspaceState?.workspaceId ?? null) !== requestWorkspace || browseEpoch !== requestEpoch) {
      return false;
    }
    const sourcePath = info.sourceDir && info.fileName
      ? `${info.sourceDir}/${info.fileName}`
      : (info.sourceDir ? `${info.sourceDir}/${photoId}` : photoId);
    state.sourcePath = sourcePath;
    await adoptOpenInfo(info, sourcePath);
    if (state.gridOpen) setGridOpen(false);
    const stripCard = document.querySelector(
      `#strip-slot [data-photo-card="${photoId}"] [data-open-photo]`,
    );
    (stripCard ?? document.getElementById("grid-open"))?.focus?.();
    void recordEditSideForPhoto(photoId);
    void persistProjectState(photoId).catch((error) => fail(`${error?.message || error}：项目位置未保存`));
    status(`已用 ${info.fileName ?? photoId} 续修`);
    return true;
  };
  try {
    if (!(await mayLeaveWithSettle("switch", resume))) {
      status("已留在比较：请先处理未保存的编辑");
      return false;
    }
    return await resume();
  } catch (error) {
    await keepCurrentSession();
    const message = `${error?.message || error}：续修核对未通过，仍留在比较`;
    fail(message);
    status(message);
    return false;
  }
}

/** V4-04/3.2：记录已确认配对当前实际修图侧；失败静默，不挡切图或保存。 */
async function recordEditSideForPhoto(photoId) {
  const wsId = state.workspaceState?.workspaceId;
  if (!wsId || !photoId) return;
  let pair = null;
  try {
    pair = (curation.markView().confirmedPairs ?? [])
      .find((item) => item.rawId === photoId || item.jpegId === photoId) ?? null;
  } catch { pair = null; }
  if (pair) {
    state.editSides = { ...(state.editSides ?? {}), [pair.pairId]: pair.rawId === photoId ? "raw" : "jpeg" };
  }
  try {
    const out = await invoke("prod_curation_record_edit_source", { workspaceId: wsId, photoId });
    if (out?.pairId && out?.editSource && state.workspaceState?.workspaceId === wsId) {
      state.editSides = { ...(state.editSides ?? {}), [out.pairId]: out.editSource };
    }
  } catch {
    // 续修侧记录失败不影响切图或保存。
  }
}

/**
 * 组内切图入口：经在途队列合并尚未开始的导航（缩略图、前后按钮与方向键共用）。
 * 离页处理与已开始的激活按原流程完成；守门取消或打不开时留在当前编辑。
 */
function activateGroupPhoto(photoId) {
  return activationQueue.request(photoId);
}

async function activateGroupPhotoNow(photoId) {
  if (photoId === state.workspaceState.currentId) {
    setGridOpen(false);
    return "done";
  }
  const targetId = photoId;
  // UI03 R11：组内离页意图固定原组、发起时的激活与目标；续接只激活该组目标，
  // 不走单图选择器。离开被拦时保留原卡片与触发控件（留在这里不导航）。
  const resume = () => performGroupActivation(targetId);
  try {
    if (!(await mayLeaveWithSettle("switch", resume))) {
      status("已留在当前照片：请先处理未保存的编辑");
      return "stay";
    }
    const switched = await performGroupActivation(targetId);
    return switched === false ? "stay" : "done";
  } catch (error) {
    const code = error?.message || String(error);
    // 只有打不开的目标才标坏；离页、代次或取消失败不算坏文件。
    if (code.startsWith("io.") || code.startsWith("service.fault.workspace")) {
      // UI03 D1：失败只标对应卡片，不改当前图、不动勾选；离页取消也不算坏图。
      state.workspaceState = markFailed(state.workspaceState, photoId, true);
    }
    workspaceView.render();
    const message = `${code}：打不开所选照片，仍在使用原来的照片`;
    fail(message);
    status(message);
    await keepCurrentSession();
    return "stay";
  }
}
const activationQueue = createNavigationQueue((photoId) => activateGroupPhotoNow(photoId));

/**
 * 换图没走成（取消选择／开图失败）：解除离页冻结，原会话继续可编辑。
 * 设计 §1 要求"换图目标不能打开时保留当前会话"，而离页请求已经把提交冻结了，
 * 不解除的话界面会停在"既没换图也不能编辑"。
 */
async function keepCurrentSession(note) {
  leaveController.close();
  const ticket = leaveRequests.ticket();
  await leaveRequests.request(ticket, "prod_leave_cancel", async (cancel) => {
    setServiceFrozen(cancel.freeze);
    if (note) status(note);
    if (!state.sourceId) return;
    void saveStatus.refresh();
    syncControlsFrom(current());
    await requestPreview().catch(() => {});
  }, leaveController.reportError);
}

bindProjectDialogs({
  document, invoke, openTopLayer, closeTopLayer, status, fail, keepCurrentSession,
  readWorkspace: () => state.workspaceState,
  mayLeave: (kind, resume) => mayLeaveWithSettle(kind, resume),
  adoptOpened: async (info, path) => {
    state.sourcePath = path;
    await adoptOpenInfo(info, path);
  },
  adoptProject: (receipt) => { state.workspaceState = adoptActivation(state.workspaceState, receipt); },
});

document.getElementById("open").addEventListener("click", pickAndOpen);
document.getElementById("blank-open").addEventListener("click", pickAndOpen);
document.getElementById("open-group").addEventListener("click", () => pickGroup(false));
document.getElementById("open-folder").addEventListener("click", () => pickGroup(true));
document.getElementById("open-group").addEventListener("click", () => pickGroup(false));
document.getElementById("blank-open-folder").addEventListener("click", () => pickGroup(true));
// V3-23/1.2：启动页新建排版——从空白画布直接进排版工作区，不依赖先打开照片。
document.getElementById("blank-new-layout").addEventListener("click", () => {
  openLayoutPanel();
  void layoutPanel.createBlank(1920, 1080, `排版 ${new Date().toLocaleDateString()}`).then((doc) => {
    if (doc) {
      layoutRenderCurrent();
      void layoutPanel.refreshList("work").then(layoutRenderLists);
    }
  });
});

exportController.bindButtons();


// 外部自动化按「窗口内容区原点 + 视口内中心」换算屏幕点；只报矩形，不报像素。
function geometrySnapshot() {
  const cv = canvas.getBoundingClientRect();
  return {
    screenX: window.screenX,
    screenY: window.screenY,
    dpr: window.devicePixelRatio,
    innerWidth: window.innerWidth,
    innerHeight: window.innerHeight,
    // UI04：右栏共享滚动容器的当前位置，供既有几何诊断核对进出专用栏的接续。
    panelScrollTop: panelBody.scrollTop,
    panelMode: styleController.mode,
    panelTools: {
      tool: state.tool,
      home: !document.getElementById("panel-home").hidden,
      adjust: !document.getElementById("panel-adjust").hidden,
      style: !document.getElementById("panel-style").hidden,
      crop: !cropControlsEl.hidden,
      local: !localControlsEl.hidden,
      repair: !repairControlsEl.hidden,
    },
    // 画布矩形与当前映射：外部换算 100% 裁片／裁剪拖拽落点只能靠这组数，
    // 靠截图量边界会把裁剪手势丢到画面外（T25 实测）。
    canvas: {
      left: cv.left,
      top: cv.top,
      width: cv.width,
      height: cv.height,
      backing: cv.width ? canvas.width / cv.width : 1,
    },
    mapping: state.mapping
      ? {
          scale: state.mapping.scale,
          dx: state.mapping.dx,
          dy: state.mapping.dy,
          originX: state.mapping.originX,
          originY: state.mapping.originY,
        }
      : null,
    frame: state.frame,
    region: state.region,
    // V4-12/7：用户目标观察点与实际求值区域分开回报（GUI 核对夹紧/映射/回中心）。
    view: {
      mode: state.view,
      zoom: state.zoom,
      target: state.viewAnchor ? { x: state.viewAnchor.x, y: state.viewAnchor.y } : null,
      actual: state.viewActual ? { ...state.viewActual } : null,
    },
  };
}

document.getElementById("refresh").addEventListener("click", async () => {
  try {
    const diag = await invoke("prod_diagnostics");
    const geometry = await invoke("prod_gui_geometry", {
      geometry: geometrySnapshot(),
    });
    diagEl.textContent = JSON.stringify({ ...diag, geometry }, null, 2);
    clearError();
  } catch (error) {
    fail(error?.message || String(error));
  }
});

exportController.bindEvents();

// 窗口关闭的权威处理在 Rust 的 `CloseRequested`（apps/desktop/src-tauri/src/production.rs）。
// 这里不再挂 `beforeunload`：它拦不住 Tauri 销毁窗口，反而会把会话留在冻结态。

const { c10Candidates, openItemDialog, openNamedSetSync } = createAdjustmentActions({
  document, invoke, openTopLayer, closeTopLayer, taskController, readEditorContext, refreshVariantIdentity,
  refreshPresets: () => styleController.refreshPresets(), fail, status, clearError,
  refreshSyncResults: (photoIds) => {
    const affected = new Set(photoIds ?? []);
    if (state.currentPhotoId && affected.has(state.currentPhotoId)) void refreshVariantIdentity();
    if (state.gridOpen) void workspaceView.refreshThumbs?.();
    void curation.refresh?.();
  },
  prepareSyncEntry: () => guardSyncEntry(),
  readSyncScope: () => curation.syncScopeView(),
  readCullingAnchor: () => ({
    workspaceId: state.workspaceState?.workspaceId ?? null,
    photoId: workspaceView.focusedPhotoId?.(),
    scrollTop: workspaceView.gridScrollTop?.() ?? 0,
  }),
  restoreCullingAnchor: (anchor) => {
    if (!anchor || !state.gridOpen || state.workspaceState?.workspaceId !== anchor.workspaceId) return;
    workspaceView.restoreGridAnchor?.(anchor);
  },
});

const versions = createVersionWorkspace({
  document, invoke, openTopLayer, closeTopLayer, status, fail, clearError,
  beforeSwitch: () => settleBeforeContextChange(),
  readContext: () => ({
    sourcePath: state.sourcePath, variant: state.variant, activationId: state.activationId,
    workspace: state.workspaceState, workspaceExportId: state.workspaceExportId, photoId: state.currentPhotoId,
  }),
  adoptOpened: adoptOpenInfo,
  onViewChange: scheduleViewportRefresh,
  viewStep: (stepId) => { void comparison?.viewStep?.(stepId); },
  onHistoryToggle: (open) => {
    state.prefs.historyOpen = Boolean(open);
    persistWorkspacePrefs();
    applyWorkspaceWidths();
    scheduleViewportRefresh();
  },
});
const { adoptVariantReceipt } = versions;

// V4-04/3.1：配对合并视图合并候选建议与已确认配对（已确认配对也可查看直出/续修侧）。
function currentPairView() {
  const entries = state.workspaceState?.entries ?? [];
  const base = (state.browsePairs?.groups ?? []).map((group) => ({ rawId: group.rawId, jpegId: group.jpegId }));
  const seen = new Set(base.map((pair) => `${pair.rawId}|${pair.jpegId}`));
  let confirmed = [];
  try { confirmed = curation.markView?.().confirmedPairs ?? []; } catch { confirmed = []; }
  for (const pair of confirmed) {
    if (!pair.rawId || !pair.jpegId) continue;
    const key = `${pair.rawId}|${pair.jpegId}`;
    if (seen.has(key)) continue;
    seen.add(key);
    base.push({ rawId: pair.rawId, jpegId: pair.jpegId });
  }
  return createPairView({ pairs: base }, entries);
}

const comparison = createComparisonController({
  document, window, invoke, openTopLayer, closeTopLayer, displayReqFields,
  activateGroupPhoto, adoptVariantReceipt, status, fail, clearError, fix02,
  onOverlayChange: setCompareOverlayActive,
  readContext: () => ({
    view: state.view, zoom: state.zoom, pan: state.pan, region: state.region,
    variant: state.variant, workspace: state.workspaceState,
    pairs: currentPairView(), photoId: state.currentPhotoId, sourceId: state.sourceId,
    gridOpen: state.gridOpen, browseMode: state.browseMode,
  }),
  readHistory: versions.readHistory,
  readMarkLabel: (id) => curation.flagLabel(id),
  onMarkPhoto: (id, flag) => curation.markPhotoFlag(id, flag),
  onUndoMarks: () => curation.undoMarks(),
  returnFromCompare: () => { if (state.gridOpen) workspaceView.returnFromCompareView(); },
  onViewChange: () => {
    void syncHdrViewPresentation();
    scheduleViewportRefresh();
  },
});

window.addEventListener("resize", () => {
  onLayoutResize();
  scheduleViewportRefresh();
});

styleController.bindDragDrop();
void styleController.refreshStack();
styleController.bindTrialButtons();

styleController.bindPanelButtons();

// 切工具、看「前」、离页都要作废试用；服务侧按原激活／上下文拒绝迟到应用。
styleController.bindInvalidation();
filmController.bind();
filmController.syncFromContext();
creativeStyleController.bind();
creativeStyleController.syncFromContext();
referenceView.bind();
rawDevelopController.bind();
rawDevelopController.syncFromContext();
lensController.bind();
photoBlurController.bind();
// V4-15/10：窗口失焦或 Esc 结束按住对照；切工具/切版已在上下文失效处清理临时帧。
window.addEventListener("blur", () => {
  if (state.blurCompare) photoBlurController.hold(state.blurCompare, false);
});
window.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && state.blurCompare) {
    event.preventDefault();
    photoBlurController.hold(state.blurCompare, false);
  }
});

// FIX08 · 图层合成右栏事件
if (layersEl.enabled) {
  layersEl.enabled.addEventListener("change", () => layerController.setEnabled(layersEl.enabled.checked));
}
if (layersEl.diagnose) {
  layersEl.diagnose.addEventListener("click", () => {
    void layerController.diagnose().then(renderLayers);
  });
}
if (layersEl.templatePhotoCard) {
  layersEl.templatePhotoCard.addEventListener("click", () => {
    const cutout = Array.isArray(state.doc?.local_regions)
      && state.doc.local_regions.some((r) => r.enabled && r.geometry?.auto_kind === "subject");
    void layerController.previewTemplate(cutout).then(() => {
      layersEl.templateApply.disabled = false;
      layersEl.templateCancel.disabled = false;
    });
  });
}
if (layersEl.templateApply) {
  layersEl.templateApply.addEventListener("click", () => {
    void layerController.confirmTemplate().then((out) => {
      layersEl.templateApply.disabled = true;
      layersEl.templateCancel.disabled = true;
      // 首次编辑（空档）也要立即刷新层表：用命令回执的确认文档，不等下一次 full refresh。
      if (out?.document) state.doc = out.document;
      if (out?.revision) state.revision = out.revision;
      void refreshVariantIdentity();
      renderLayers();
      void requestPreview();
    });
  });
}
if (layersEl.templateCancel) {
  layersEl.templateCancel.addEventListener("click", () => {
    layerController.cancelTemplate();
    layersEl.templateApply.disabled = true;
    layersEl.templateCancel.disabled = true;
  });
}
async function layersPickFile(intent) {
  // FIX08/D2：真 GUI 取证用启动提示预置素材路径，绕过自动不可达的原生文件面板；
  // 只注入路径，验真／受管发布／重连条件写仍走同一 importAsset／relink 正式链。
  const hint = await invoke("prod_boot_hint").catch(() => ({}));
  const preset = hint?.fix08Asset;
  const presetIntent = hint?.fix08AssetIntent;
  let path;
  if (preset && (!presetIntent || presetIntent === intent.kind)) {
    path = preset;
  } else {
    const chosen = await invoke("plugin:dialog|open", {
      options: { multiple: false, filters: [{ name: "图片", extensions: ["png", "jpg", "jpeg"] }] },
    });
    path = Array.isArray(chosen) ? chosen[0] : chosen;
  }
  if (!path) return;
  const name = String(path).split(/[\\/]/).pop() || "素材";
  layersStatus("正在导入本机素材…");
  const reference = await layerController.importAsset(path, name);
  if (!reference) return;
  if (intent.kind === "add") layerController.addImage(reference);
  else if (intent.kind === "replace") layerController.replaceAsset(intent.layerId, reference);
  else if (intent.kind === "relink") {
    await layerController.relink(intent.layerId, reference.locator);
    renderLayers();
  }
}
if (layersEl.importBtn) {
  layersEl.importBtn.addEventListener("click", () => {
    void layersPickFile({ kind: "import", layerId: 0 });
  });
}
if (layersEl.addImage) {
  layersEl.addImage.addEventListener("click", () => {
    void layersPickFile({ kind: "add", layerId: 0 });
  });
}

// V3-22 · 图层树右栏事件
if (layerTreeEl.enter) {
  layerTreeEl.enter.addEventListener("click", () => {
    void layerTreeController.enter();
  });
}
if (layerTreeEl.name) {
  layerTreeEl.name.addEventListener("change", () => {
    const sel = layerTreeController.selectedNode();
    if (sel) void layerTreeController.rename(sel.id, layerTreeEl.name.value);
  });
}
if (layerTreeEl.opacity) {
  layerTreeEl.opacity.addEventListener("change", () => {
    const sel = layerTreeController.selectedNode();
    if (sel) void layerTreeController.setOpacity(sel.id, Number(layerTreeEl.opacity.value));
  });
}
if (layerTreeEl.addAdjust) {
  layerTreeEl.addAdjust.addEventListener("click", () => {
    void layerTreeController.addAdjustment();
  });
}
if (layerTreeEl.bgTry) {
  layerTreeEl.bgTry.addEventListener("click", () => {
    const sel = layerTreeController.selectedNode();
    if (!sel) return;
    const bg = { id: 999, name: "新背景", content: { kind: "solid", color: [0.5, 0.5, 0.5], interpretation: 1 }, visible: true, opacity: 100, blend: "Normal", transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100, angle_millideg: 0, flip_h: false, flip_v: false, mask_linked: true }, children: [] };
    layerTreeController.tryReplaceBackground(sel.id, bg);
    renderLayerTree();
  });
}
if (layerTreeEl.bgCommit) {
  layerTreeEl.bgCommit.addEventListener("click", () => {
    void layerTreeController.commitBackground().then(renderLayerTree);
  });
}
if (layerTreeEl.bgCancel) {
  layerTreeEl.bgCancel.addEventListener("click", () => {
    layerTreeController.cancelDraft();
    renderLayerTree();
  });
}
if (layerTreeEl.matchAdopt) {
  layerTreeEl.matchAdopt.addEventListener("click", () => {
    const sel = layerTreeController.selectedNode();
    if (!sel || nodeKind(sel) !== "photo") return;
    void layerTreeController.adoptMatch(
      sel.id,
      {
        exposure_ev: Number(layerTreeEl.matchEv?.value ?? 0),
        temperature: Number(layerTreeEl.matchTemp?.value ?? 0),
        tint: 0,
      },
      "manual",
    );
  });
}
if (layerTreeEl.addRepair) {
  layerTreeEl.addRepair.addEventListener("click", () => {
    const sel = layerTreeController.selectedNode();
    const photo = sel && nodeKind(sel) === "photo" ? sel : null;
    if (photo) void layerTreeController.addRepair(photo.id);
    else layerTreeStatus("请先选中一张照片，再添加修复层。");
  });
}
if (layerTreeEl.duplicate) {
  layerTreeEl.duplicate.addEventListener("click", () => {
    const sel = layerTreeController.selectedNode();
    if (sel) void layerTreeController.duplicate(sel.id);
  });
}
if (layerTreeEl.visible) {
  layerTreeEl.visible.addEventListener("change", () => {
    const sel = layerTreeController.selectedNode();
    if (sel) void layerTreeController.setFlag(sel.id, "visible", layerTreeEl.visible.checked);
  });
}
if (layerTreeEl.locked) {
  layerTreeEl.locked.addEventListener("change", () => {
    const sel = layerTreeController.selectedNode();
    if (sel) void layerTreeController.setFlag(sel.id, "locked", layerTreeEl.locked.checked);
  });
}
for (const [el, key, conv] of [
  [layerTreeEl.cx, "center_x_permille", Number],
  [layerTreeEl.cy, "center_y_permille", Number],
  [layerTreeEl.scale, "scale_percent", Number],
  [layerTreeEl.angle, "angle_millideg", (v) => Math.round(Number(v) * 1000)],
]) {
  if (!el) continue;
  el.addEventListener("change", () => {
    const sel = layerTreeController.selectedNode();
    if (sel) void layerTreeController.setTransform(sel.id, { [key]: conv(el.value) });
  });
}
for (const [el, key] of [[layerTreeEl.flipH, "flip_h"], [layerTreeEl.flipV, "flip_v"]]) {
  if (!el) continue;
  el.addEventListener("change", () => {
    const sel = layerTreeController.selectedNode();
    if (sel) void layerTreeController.setTransform(sel.id, { [key]: el.checked });
  });
}
for (const [el, factory] of [[layerTreeEl.maskWhite, maskWhite], [layerTreeEl.maskBlack, maskBlack]]) {
  if (!el) continue;
  el.addEventListener("click", () => {
    const sel = layerTreeController.selectedNode();
    if (sel) void layerTreeController.setMask(sel.id, factory());
  });
}
if (layerTreeEl.maskLink) {
  layerTreeEl.maskLink.addEventListener("click", () => {
    const sel = layerTreeController.selectedNode();
    if (sel) void layerTreeController.setMaskLinked(sel.id, !(sel.transform?.mask_linked !== false));
  });
}
for (const [el, key] of [[layerTreeEl.maskInset, "inset"], [layerTreeEl.maskFeather, "feather"], [layerTreeEl.maskSmooth, "smooth"]]) {
  if (!el) continue;
  el.addEventListener("change", () => {
    const sel = layerTreeController.selectedNode();
    if (sel) void layerTreeController.setMask(sel.id, setEdge(sel.mask, { [key]: Number(el.value) }));
  });
}
if (layerTreeEl.defringe) {
  layerTreeEl.defringe.addEventListener("change", () => {
    const sel = layerTreeController.selectedNode();
    if (sel) void layerTreeController.setMask(sel.id, { ...(sel.mask ?? { object_id: "", content_id: "", enabled: true, inset: 0, smooth: 0, feather: 0 }), defringe: layerTreeEl.defringe.checked });
  });
}
function commitShadow() {
  const sel = layerTreeController.selectedNode();
  if (!sel) return;
  const enabled = layerTreeEl.shadow?.checked ?? false;
  void layerTreeController.setShadow(sel.id, {
    enabled,
    offset_x_permille: Number(layerTreeEl.shadowX?.value ?? 0),
    offset_y_permille: Number(layerTreeEl.shadowY?.value ?? 0),
    blur_permille: Number(layerTreeEl.shadowBlur?.value ?? 0),
    color: [0, 0, 0],
    density_percent: enabled ? 100 : 0,
  });
}
for (const el of [layerTreeEl.shadow, layerTreeEl.shadowX, layerTreeEl.shadowY, layerTreeEl.shadowBlur]) {
  if (el) el.addEventListener("change", commitShadow);
}
if (layerTreeEl.clip) {
  layerTreeEl.clip.addEventListener("click", () => {
    const sel = layerTreeController.selectedNode();
    if (sel) void layerTreeController.setClip(sel.id);
  });
}
if (layerTreeEl.background) {
  layerTreeEl.background.addEventListener("click", () => {
    const sel = layerTreeController.selectedNode();
    // 指定选中层为下方主节点/照片的背景：这里取第一个主照片作主体。
    const tree = layerTreeController.tree();
    if (!sel || !tree) return;
    function findPrimary(n) {
      if (layerTreeController.isPrimary(n)) return n;
      for (const c of n.children ?? []) { const hit = findPrimary(c); if (hit) return hit; }
      return null;
    }
    const subject = findPrimary(tree.root);
    if (subject && sel.id !== subject.id) void layerTreeController.setBackgroundFor(sel.id, subject.id);
  });
}
if (layerTreeEl.remove) {
  layerTreeEl.remove.addEventListener("click", () => {
    const sel = layerTreeController.selectedNode();
    if (sel) void layerTreeController.remove(sel.id);
  });
}
if (layerTreeEl.group) {
  layerTreeEl.group.addEventListener("click", () => {
    const rows = flatRows(layerTreeController.tree() ?? {});
    const ids = rows.filter((r) => r.depth === 0).map((r) => r.node.id);
    if (ids.length >= 2) void layerTreeController.group(ids);
  });
}
if (layerTreeEl.ungroup) {
  layerTreeEl.ungroup.addEventListener("click", () => {
    const sel = layerTreeController.selectedNode();
    if (sel) void layerTreeController.ungroup(sel.id);
  });
}

// D1：开始 LUT／预设试用前先丢弃未确认的胶片草稿，回到确认快照再派发试用；
// 迟到请求不得补交旧草稿。试用在途时胶片控件由 isTrialActive 禁用。
{
  const rawStart = styleController.startTrial.bind(styleController);
  styleController.startTrial = async (...args) => {
    await filmController.discardDraft();
    await creativeStyleController.discardDraft();
    // C21：试用开始前丢弃未确认的深度候选，不把候选带进新上下文。
    await lensController.cancel();
    return rawStart(...args);
  };
}

const bundleDialogs = bindBundleDialogs({ document, invoke, openTopLayer, closeTopLayer, status, openTaskMigration: () => { taskController.openPanel?.(); } });
bindBackupDialogs({ document, invoke, openTopLayer, closeTopLayer, status, adoptVariantReceipt, restoreBundleFromPath: bundleDialogs.restoreFromPath, reconcileBundleCreations: bundleDialogs.reconcileCreations });

resizeSurfaces();
// V3-03/1.2：按启动窗口宽度应用收纳规则并落布局状态；V4-08/1.3：先恢复本机显隐偏好。
state.layout = applyNarrowRules({
  ...initialLayout(),
  panelCollapsed: state.prefs.panelCollapsed,
  stripCollapsed: state.prefs.stripCollapsed,
}, window.innerWidth);
wireResizers();
applyLayout();
applyWorkspaceWidths();
// V3-03/3.4：启动时探测一次送显能力；首帧即按正确目标/代次出帧（无 P3 时仍 sRGB）。
refreshDisplayEnvironment();
new ResizeObserver(scheduleViewportRefresh).observe(canvas);

// 空白态启动；dev 证据（原型跳转、诊断）只在 LUMICRAFT_DEV=1 时出现（UI01 D1）。
// V4-06/1.4：先建立最近工作视图再进入空白态，避免 setBlank 触发的首次刷新遇到未初始化引用。
let settingsDialog = null;
const startPage = createStartPage({
  document, openTopLayer, closeTopLayer,
  onOpenSettings: () => settingsDialog?.sync(),
});
startPage.setHasRecent(false);
void listen("prod-open-settings", () => startPage.openSettings());
const recentWork = createRecentWork({
  document,
  invoke,
  status,
  fail,
  canLeave: () => mayLeaveWithSettle("switch"),
  onStartPageChange: (hasRecent, showEmpty) => startPage.setHasRecent(hasRecent, showEmpty),
  onOpen: async (action) => {
    if (action.kind === "folder") {
      await openBrowse([action.path], "directory", { browse: action.card.browse });
      return;
    }
    if (action.kind === "set") {
      const detail = await curation.openNamedSetById(action.setId);
      const name = detail?.displayName || detail?.name || action.card.name;
      await recordRecentObject({
        path: `set:${action.setId}`,
        kind: "set",
        name,
        setId: action.setId,
        displayPath: `命名组图 · ${name}`,
      });
      return;
    }
    if (action.kind === "layout") {
      const opened = await invoke("prod_layout_open", { assetId: action.assetId });
      openLayoutPanel();
      layoutRenderCurrent();
      void layoutPanel.refreshList("work").then(layoutRenderLists);
      const name = opened?.name || action.card.name;
      await recordRecentObject({
        path: `layout:${action.assetId}`,
        kind: "layout",
        name,
        assetId: action.assetId,
        displayPath: `排版作品 · ${name}`,
      });
      return;
    }
    try {
      await openPath(action.path, {
        variantId: action.variantId,
        revisionToken: action.revisionToken,
        expectedSha256: action.sourceSha256,
        rethrow: true,
      });
    } catch (e) {
      const code = String(e?.message || e);
      if (code.includes("recent.variant_updated")) {
        void recentWork.refresh();
        status(ZH.errors.variantUpdated);
        return;
      }
      throw e;
    }
  },
  onRelocatePhoto: (card) => relinkRecentPhoto(card),
  onRelocateFolder: (card) => relinkRecentFolder({ path: card.primaryPath, name: card.name, members: card.members }),
});
let browseSaveTimer;
gridSlotEl?.addEventListener("scroll", () => {
  clearTimeout(browseSaveTimer);
  browseSaveTimer = setTimeout(() => void saveBrowseState(), 400);
});
setBlank(true);
syncWorkspaceNavigation();
initPanelProjects();
applyHistogramHeight();
wireHistogramControls();
setActiveToolAction("view");
// V3-03/1.2：顶栏文件菜单与选片入口接线（在所有初始态之后绑定，确保不被覆盖）。

const theme = createThemeController({
  document,
  onThemeChange: () => {
    showHistogram({ histogram: state.lastHistogram });
    scheduleViewportRefresh();
  },
  onNativeTheme: (mode) => {
    void invoke("prod_set_window_theme", { mode }).catch(() => {});
  },
});
void listen("prod-system-theme", (event) => theme.setSystemDark(Boolean(event?.payload?.dark)));
settingsDialog = createSettingsDialog({
  document,
  theme,
  readPanelModel: () => state.panelModel,
  readWorkspaceView: () => workspaceView,
  readCuration: () => curation,
  onOpen: () => {},
  onResetLayout: () => resetWorkspaceLayout(),
});
bindDesktopShell(document, {
  themeController: theme,
  onSelectCulling: () => {
    if (isGroup(state.workspaceState)) setGridOpen(true);
    else document.getElementById("open-folder").click();
  },
  onSelectEditor: () => { if (state.gridOpen) returnToEditor(); },
  onSelectLayout: openLayoutPanel,
  onThemeChange: () => {
    showHistogram({ histogram: state.lastHistogram });
    scheduleViewportRefresh();
  },
  onDirectJpeg: comparison.viewDirectJpeg,
});
toolNavigation.bind();
wireLayoutPanel();
createToolFinder({
  document, openTopLayer, closeTopLayer, locateTool, status, fail,
  readPanelModel: () => state.panelModel,
  readDocument: current,
  canLocate: () => Boolean(state.sourceId) && !state.gridOpen && !dialogs.active
    && !state.gesture && !document.querySelector("dialog[open]"),
});

// 只作测试：真 GUI 取证用 `LUMICRAFT_AUTOOPEN` 指定原片，走与面板完全相同的 `prod_open`
const modelDialogController = createModelDialogController({
  document, invoke, openTopLayer, closeTopLayer, taskController, fail,
  onSkyChanged: () => { autoController.cancel("sky").finally(syncAutoPanel); },
});

createGenerativePrefsController({ document, invoke, openTopLayer, closeTopLayer, fail });
const generativeConfirmController = createGenerativeConfirmController({ document, invoke, openTopLayer, closeTopLayer, fail });

const curation = createCurationWorkspace({
  document, window, invoke, openTopLayer, closeTopLayer, setGridOpen, status, fail,
  readWorkspace: () => state.workspaceState,
  readPairs: () => state.browsePairs,
  readGridOpen: () => state.gridOpen,
  readActivation: () => state.activationId,
  view: () => workspaceView,
  tasks: () => taskController,
  openModels: modelDialogController.open,
  openNamedSetExport: (named, returnToSet) => exportController.openExportDialog(named, returnToSet),
  openExportResult: (args) => taskController.openExportResult(args),
  openNamedSetSync,
  layoutBridge: {
    openForSet(context) {
      layoutSetHandoff = { ...context };
      openLayoutPanel();
      layoutStatus("新建或打开目标作品后，点击「带入组图…」核对全组清单");
    },
    currentTarget() {
      const panelState = layoutPanel.state;
      return panelState.assetId
        ? { assetId: panelState.assetId, revision: panelState.revision, name: panelState.displayName }
        : null;
    },
    refresh(assetId) {
      if (!assetId) return;
      void layoutPanel.open(assetId).then(() => layoutRenderCurrent()).catch(() => {});
    },
    clearPending() {
      layoutSetHandoff = null;
      syncLayoutBringSet();
    },
  },
  mayLeave: (resume) => mayLeaveWithSettle("switch", resume),
  onContinueFromCompare: continueFromCompare,
  onQueryChange: () => void saveBrowseState(),
  adoptOpened: async (info, path) => {
    state.sourcePath = path;
    await adoptOpenInfo(info, path);
  },
  adoptVariantReceipt,
  refreshPairs: async () => {
    const wsId = state.workspaceState?.workspaceId;
    if (!wsId) return;
    try {
      const pairInfo = await invoke("prod_browse_pairs", { workspaceId: wsId });
      if (state.workspaceState?.workspaceId !== wsId) return;
      state.browsePairs = createPairView(pairInfo, state.workspaceState.entries);
    } catch {
      if (state.workspaceState?.workspaceId === wsId) {
        state.browsePairs = createPairView({ pairs: [] }, state.workspaceState.entries);
      }
    }
  },
});

// V4-11/2：选片网格批量导出入口；按网格排序与筛选交给同一导出控制器。
document.getElementById("grid-export-open")?.addEventListener("click", () => {
  exportController.openCullingExport(curation.exportScopeView());
});

// V3-27：启动门槛。启动裁决或档库升级受阻时，启动页显示稳定原因与重试入口；
// 旧档库和队列保持原样，用户也可从「备份与恢复」选择已验证副本。
const bootGateEl = document.getElementById("boot-gate");
const bootGateText = document.getElementById("boot-gate-text");
function bootGateStageText(stage) {
  if (stage === "restore") return ZH.errors.bootStageRestore;
  if (stage === "upgrade") return ZH.errors.bootStageUpgrade;
  return ZH.errors.bootStageData;
}
async function refreshBootGate() {
  const st = await invoke("prod_boot_status").catch(() => ({}));
  if (!bootGateEl || !bootGateText) return st;
  if (st?.blocked) {
    const reason = st.reason ? `，原因：${st.reason}` : "";
    const locations = Array.isArray(st.locations) && st.locations.length
      ? `；涉及位置：${st.locations.join("、")}`
      : "";
    bootGateEl.hidden = false;
    bootGateText.textContent = `${ZH.errors.bootReason}（${bootGateStageText(st.stage)}：${st.code}${reason}）${locations}。${ZH.errors.bootNext}`;
  } else {
    bootGateEl.hidden = true;
    bootGateText.textContent = "";
  }
  return st;
}
document.getElementById("boot-gate-retry")?.addEventListener("click", async () => {
  const st = await invoke("prod_boot_retry").catch((error) => ({ blocked: true, stage: "data", code: String(error) }));
  const shown = await refreshBootGate();
  if (st?.blocked) status(`启动检查仍未通过：${st.code}`);
  else if (shown && !shown.blocked) status("启动检查已通过，可以重新打开照片或继续操作");
});
await refreshBootGate();

// 流程（不绕过任何校验）。系统文件面板对 CGEvent 键盘不可达，自动化不能靠它选图。
const boot = await invoke("prod_boot_hint").catch(() => ({}));
state.traceFrontend = Boolean(boot?.dev || boot?.diagnostics || boot?.c12Trace);
if (boot?.dev) document.body.dataset.dev = "1";
if (boot?.diagnostics && !state.switchDiagnostics.enabled) {
  state.switchDiagnostics = createDiagnostics(true);
  window.__LUMICRAFT_DIAGNOSTICS_SNAPSHOT__ = () => state.switchDiagnostics.snapshot();
  // V4-11：记录导出首开、正确画面与预检就绪等待（诊断开启时只读暴露）。
  window.__LUMICRAFT_EXPORT_TIMINGS__ = () => exportController.timings?.();
  // V4-04/3.4：缩略图请求、并发、驻留与释放观察值（诊断开启时只读暴露）。
  window.__LUMICRAFT_THUMB_SNAPSHOT__ = () => workspaceView.thumbStats();
  // V4-5.5/1.2：诊断开启时记录窗口内容区与画布矩形（供显示探针按照片区域取证）。
  let lastGeometryKey = "";
  const recordGeometry = async () => {
    if (!state.sourceId) return;
    try {
      const g = geometrySnapshot();
      const key = [g.screenX, g.screenY, g.innerWidth, g.innerHeight,
        g.canvas?.left, g.canvas?.top, g.canvas?.width, g.canvas?.height].join(",");
      if (key === lastGeometryKey) return;
      lastGeometryKey = key;
      await invoke("prod_gui_geometry", { geometry: g });
    } catch {
      // 仅为诊断记录，不打断操作。
    }
  };
  setInterval(recordGeometry, 800);
  void recordGeometry();
}
void anchorClock();
setTimeout(() => void anchorClock(), 2000);
// V4-5.5/1.4：原生照片层（默认启用，`LUMICRAFT_PHOTO_LAYER=0` 可关闭）在 WebView 下方呈现照片，网页照片区透明。
if (boot?.photoLayer) {
  state.nativePhoto = true;
  document.body.dataset.nativePhoto = "1";
}
if (boot?.canvasProbe) state.canvasProbe = true;
if (boot?.autoOpen) await openPath(boot.autoOpen);
if (boot?.autoWorkspace) {
  await openWorkspacePaths(String(boot.autoWorkspace).split(":").filter(Boolean));
}
if (boot?.autoBrowse) {
  const browsePaths = String(boot.autoBrowse).split(":").filter(Boolean);
  if (browsePaths.length) await openBrowse(browsePaths, browsePaths.length > 1 ? "files" : "directory");
}
void refreshRecentList();
// V4-12/9：周期性读取显示环境快照（捕获同 DPR/同 headroom 的换屏与显示配置变化），
// 与原生事件共同推进显示代次。
setInterval(() => void pollDisplayEnvironment(), 900);
setTimeout(() => void pollDisplayEnvironment(), 0);
syncColorStatus();
syncWorkDiagnosticsUi();
