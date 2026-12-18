// C03 生产服务验证页 + C04 单张非破坏编辑工作区。
// 前端只做选图、输入与画布：不重算像素、不自己判坐标语义，一切换算走 region.js 的纯函数。
import { invoke } from "./vendor/@tauri-apps/api/core.js";
import { listen } from "./vendor/@tauri-apps/api/event.js";
import { createLeaveRequests, createSaveStatus } from "./save_status.js";
import { createBackupController, IMPACT_NOTICE } from "./backup_controller.js";
import { createHistoryController, validPointName } from "./history_controller.js";
import { defaultCompareSides, resolveCompareSides, swapCompareSides } from "./compare_sides.js";
import {
  canUseBefore,
  clampFraction,
  createSplitCompareState,
  fractionFromPointer,
  setTemporary,
  splitRegions,
} from "./split_compare.js";
import {
  clampRegion,
  compareTarget,
  composedSize,
  composedToSource,
  frameMapping,
  gradientUsable,
  gradientWeight,
  pointerToComposed,
  previewTarget,
  savePending,
  historyEnabled,
} from "./region.js";
import { createPanel, formatValue, panelModel } from "./panel.js";
import { CHANNELS, createCurveEditor, isIdentity } from "./curve_editor.js";
import { createLightColorControls } from "./light_color_controls.js";
import { drawHistogram as drawHistogramView, endpointText } from "./histogram_view.js";
import {
  curveTick,
  hueOf,
  isSampleable,
  createSampleGuard,
  splitCandidate,
} from "./sampling.js";
import {
  emptyPrefs,
  loadPrefs,
  toggleFavorite,
  pushRecent,
  adjustedKeys,
  bindShortcut,
  clearShortcut,
  toolForShortcut,
} from "./tool_prefs.js";
import {
  withGradingAxis,
  withGradingField,
  withSplitField,
  withSplitFields,
  splitParams,
  withMonoEnabled,
  withMonoWeight,
  resetGroup,
} from "./light_color_panel.js";
import {
  BANDS,
  adjustWithAxis,
  createColorMixPanel,
  isNeutral,
} from "./color_mix_panel.js";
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
} from "./local_tools.js";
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
} from "./repair_tool.js";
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
} from "./sampled_repair_tools.js";
import { discGesture } from "./disc.js";
import { createPatchQueue } from "./patch_queue.js";
import { createSampledRepairQueue } from "./sampled_repair_queue.js";
import { createSettleGuard } from "./gesture_settle.js";
import { createSliderGesture } from "./slider_gesture.js";
import { frameRejection } from "./frame_gate.js";
import {
  fitZoom as computeFitZoom,
  regionForZoom,
  panAfterZoom,
  pointerAnchor,
  clampZoom,
} from "./zoom_view.js";
import {
  initialLayout, enterFocus, exitFocus, togglePanel, toggleStrip, applyNarrowRules,
} from "./focus_layout.js";
import {
  buildCatalog, toolEntries, searchCatalog, locateResult, hasBothScopesFor,
} from "./tool_catalog.js";
import {
  SRGB as DISPLAY_SRGB,
  chooseDisplayTarget,
  createDisplayMode,
  probeDisplayP3,
} from "./display_mode.js";
import { withFrameAck, withPreviewDeadline } from "./frame_ack.js";
import { gridInitialFocus, topLayerKey } from "./focus_scope.js";
import {
  buildFormalSyncRequest,
  captureSyncSource,
  presentTargets,
} from "./sync_confirm.js";
import { acceptsResult, projectBatch, projectSync } from "./task_panel.js";
import { photoDialogFilter } from "./open_formats.js";
import { sourcePathAfterOpen, createOpenSequence } from "./session_open.js";
import { archiveNoteText } from "./archive_note.js";
import {
  adoptActivation,
  adoptStarReceipt,
  createWorkspaceState,
  isGroup,
  markCurrent,
  markFailed,
  selectedCountLabel,
  selectedPhotoIds,
  setView as setWorkspaceView,
  stepPhotoId,
  clearSelection,
} from "./workspace_ui.js";
import {
  createItemSelection,
  orderedTargets,
  outcomeSummary,
} from "./c10_ui.js";
import { createExportController } from "./export_controller.js";
import { createLutPanel } from "./lut_panel.js";
import { createStyleController } from "./style_controller.js";
import { createSharedIntent } from "./style_intent.js";
import { createFilmController } from "./film_controller.js";
import { createRawDevelopController } from "./raw_develop_controller.js";
import { createLensController } from "./lens_controller.js";
import {
  createLayersController,
  contentKind,
  stackFromWire,
  stackToWire,
} from "./layers_controller.js";
import { createManualMaskPanel } from "./manual_mask_panel.js";
import {
  regionViewFromComponent,
  findComponent,
  applyRegionToSegment,
  maskPatch,
} from "./mask_draw.js";
import { drawMaskOverlay } from "./mask_overlay_view.js";
import { acceptsEdgeStroke, strokeFrameFromPaint } from "./layer_transform.js";

// FIX08/R03：修边落笔守卫。只有已绘制、未叠层变换、同激活同修订的 c18-tool 帧可接源落点。
function edgeStrokeAllowed() {
  const frame = strokeFrameFromPaint(state.paintedEdit);
  if (!frame) return false;
  const identity = { activation: state.activationId, revision: state.revision };
  return acceptsEdgeStroke(frame, identity);
}
import { createLeaveController } from "./leave_controller.js";
import {
  projectListModel,
  relocationModel,
  reconnectListModel,
} from "./project_controller.js";
import {
  adoptExitIntent,
  canChoose,
  createExitState,
  exitPrompt,
} from "./exit_controller.js";
import { createTaskController } from "./task_controller.js";
import { createOverlayRenderer } from "./overlay_renderer.js";
import { createWorkspaceView } from "./workspace_view.js";
import { createPairView, resolveEditTarget, directJpegFor } from "./pairing_view.js";
// V3-06 · 筛选、标记、比较、组图
import {
  activeConditions,
  clearConditions,
  createCurationQuery,
  matchedMembers,
  removeCondition,
  runCurationQuery,
  toggleFacet,
} from "./curation_query.js";
import {
  MARK,
  MARK_LABEL,
  adoptBatch,
  adoptUndo,
  collectBatchTargets,
  createMarkState,
  flagOf,
  freezeBatch,
  nextFlag,
  rejectBatch,
  sourceSignature,
} from "./mark_controller.js";
import {
  applyFraming,
  closeCompare,
  createCompareState,
  setActiveSlot,
  setLinked,
  stepCandidate,
  toggleReference,
} from "./curation_compare.js";
import {
  addMember,
  createSetState,
  moveMember,
  pageCount,
  removeMember,
  setLayout,
  setMemberVariant,
  stepPage,
  wireMembers,
} from "./curation_set.js";
import { createCurationPanel } from "./curation_panel.js";
import { createPhotoSetDialog } from "./photo_set_dialog.js";
import {
  adoptAuthorized,
  adoptPage,
  adoptStart,
  adoptStatus,
  anyCheck,
  checksFromFlags,
  toggleIgnored,
  createCullingState,
  defaultCullingScope,
  hideSuggestions,
  markStarted,
  markStopped,
} from "./culling_controller.js";
import { createCullingView } from "./culling_view.js";
import { buildReviewCandidates, faceBoxOverlay } from "./culling_review.js";
import {
  READINESS_TEXT, SOURCE_TEXT, filterCapabilities,
  offlineSummary, sizeText, versionText, formatModelBytes,
} from "./local_models_view.js";
import {
  createFrameProbe,
  decodeFrame as decodeFrameBuffer,
  frameDigest as digestFrame,
  recordFrontend as recordFrontendEvent,
  resizeSurfaces as resizeFrameSurfaces,
} from "./frame_delivery.js";
import {
  canChooseInputProfile,
  colorInfoRows,
  inputProfilePatch,
} from "./color_info_panel.js";
import {
  autoStroke,
  createAutoMaskController,
  isAutoKind,
  paintCandidatePreview,
} from "./auto_mask_controller.js";
import { createSkinController } from "./skin_controller.js";
import { createMakeupController } from "./makeup_controller.js";
import { createWarpController } from "./warp_controller.js";
import { createWarpProjector, warpActive } from "./warp_projection.js";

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
} from "./geometry.js";
// V3-07 构图草稿：进工具取基线，所有操作更新同一份候选，完成一次提交、取消恢复基线。
import {
  applyComposeResult,
  commitPatches as cropCommitPatches,
  composeRequest as cropComposeRequest,
  createCropDraft,
  draftChanged as cropDraftChanged,
} from "./crop_controller.js";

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
// V3-03/3.4：主画布上下文随送显目标色域创建；P3 帧必须用 display-p3 上下文绘制。
// 默认 sRGB；只有探测到可靠 P3 才重建为广色域上下文。
let ctx = canvas.getContext("2d", { alpha: false, colorSpace: DISPLAY_SRGB });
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
const autoControlsEl = document.getElementById("auto-controls");
const autoDetectEl = document.getElementById("auto-detect");
const autoApplyEl = document.getElementById("auto-apply");
const autoReplaceEl = document.getElementById("auto-replace");
const autoCancelEl = document.getElementById("auto-cancel");
const autoInvertEl = document.getElementById("auto-invert");
const autoPreviewEl = document.getElementById("auto-preview");
const autoStatusEl = document.getElementById("auto-status");
const localParamsEl = document.getElementById("local-params");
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
const repairRadiusEl = document.getElementById("repair-radius");
const repairRadiusOut = document.getElementById("repair-radius-out");
const repairDeleteBtn = document.getElementById("repair-delete");
const repairListEl = document.getElementById("repair-list");
const repairHintEl = document.getElementById("repair-hint");
// V3-12：四种取样修复工具控件。
const repairToolsEl = document.getElementById("repair-tools");
const sampledListEl = document.getElementById("sampled-list");
const sampledStrengthEl = document.getElementById("sampled-strength");
const sampledStrengthOut = document.getElementById("sampled-strength-out");
const sampledToggleBtn = document.getElementById("sampled-toggle-btn");
const sampledDeleteBtn = document.getElementById("sampled-delete-btn");
const sampledMarkersBtn = document.getElementById("sampled-markers-btn");
const regionToggleBtn = document.getElementById("region-toggle");
const regionDeleteBtn = document.getElementById("region-delete");
const regionResetBtn = document.getElementById("region-reset");
const panelEl = document.getElementById("panel");
const stageWrap = document.getElementById("stage-wrap");
const saveChip = document.getElementById("save-chip");
const saveRetryBtn = document.getElementById("save-retry");
const undoBtn = document.getElementById("undo");
const redoBtn = document.getElementById("redo");
const aspectEl = document.getElementById("aspect");
const angleEl = document.getElementById("angle");
const levelBtn = document.getElementById("level");
const leaveEl = document.getElementById("leave");
const leaveText = document.getElementById("leave-text");
const blankEl = document.getElementById("blank");
const fileNameEl = document.getElementById("file-name");
const fileTitleEl = document.getElementById("file-title");
const toolBackBtn = document.getElementById("tool-back");
const cropControlsEl = document.getElementById("crop-controls");
const localControlsEl = document.getElementById("local-controls");
const adjustSlot = document.getElementById("adjust-slot");
const curveSlot = document.getElementById("curve-slot");
const mixSlot = document.getElementById("mix-slot");
const curveFold = document.getElementById("curve-fold");
const mixFold = document.getElementById("mix-fold");
const lightColorSlot = document.getElementById("light-color-slot");
const lightColorFold = document.getElementById("light-color-fold");
const histogramCanvas = document.getElementById("histogram-canvas");
const histogramNote = document.getElementById("histogram-note");
const histogramToggle = document.getElementById("histogram-toggle");
const endpointToggle = document.getElementById("endpoint-toggle");
const exportTaskText = document.getElementById("export-task-text");
const themeBtn = document.getElementById("theme");
const workspaceBarEl = document.getElementById("workspace-bar");
const stripEl = document.getElementById("strip-slot");
const gridEl = document.getElementById("grid-view");
const gridSlotEl = document.getElementById("grid-slot");
const selectedCountEl = document.getElementById("selected-count");
const gridCountEl = document.getElementById("grid-count");
const syncOpenBtn = document.getElementById("sync-open");
const syncStopBtn = document.getElementById("sync-stop");
const presetNameEl = document.getElementById("c10-name");
const presetTrialName = document.getElementById("preset-trial-name");
const c10DialogEl = document.getElementById("c10-dialog");
const c10TitleEl = document.getElementById("c10-title");
const c10NoteEl = document.getElementById("c10-note");
const c10ItemsEl = document.getElementById("c10-items");

// ---- 外观：亮／暗两套配色只换一组 CSS 变量；选择记在本机，不进编辑存档 ----
const THEME_KEY = "lumicraft.theme";

function applyTheme(theme) {
  const next = theme === "dark" ? "dark" : "light";
  document.body.dataset.theme = next;
  themeBtn.textContent = next === "dark" ? "暗色" : "亮色";
}

function storedTheme() {
  try {
    return localStorage.getItem(THEME_KEY);
  } catch {
    return null;
  }
}

themeBtn.addEventListener("click", () => {
  const next = document.body.dataset.theme === "dark" ? "light" : "dark";
  applyTheme(next);
  try {
    localStorage.setItem(THEME_KEY, next);
  } catch {
    // 存储不可用时只影响下一次启动的默认值
  }
});

// UI05/3.1：八类工具分类高亮。四个基础工具由 data-tool-tab 映射到真实 setTool，
// 另四类由 data-tool-action 映射到既有面板模式/局部子工具。高亮只表达当前入口，
// 不改编辑语义、不写任何参数值。setTool 只负责基础四类的高亮，新四类由点击时
// 的 setActiveToolAction 单独维护，避免光色(tool=view)与显影(也落在 view)同亮。
function syncToolTabActive(tool) {
  for (const btn of document.querySelectorAll("#tool-tabs button[data-tool-tab]")) {
    btn.dataset.active = btn.dataset.toolTab === tool ? "1" : "0";
  }
  // 基础工具被激活时，清掉新四类的高亮（它们不是当前工具态）。
  for (const btn of document.querySelectorAll("#tool-tabs button[data-tool-action]")) {
    btn.dataset.active = "0";
  }
}
function setActiveToolAction(action) {
  for (const btn of document.querySelectorAll("#tool-tabs button")) {
    const id = btn.dataset.toolAction ?? btn.dataset.toolTab;
    btn.dataset.active = id === action ? "1" : "0";
  }
}

// V3-03/1.2：顶栏布局接线集中在此函数，脚本末尾统一调用（确保 DOM 与初始态就绪）。
function wireTopbarLayout() {
  const wrap = document.getElementById("file-menu-wrap");
  const btn = document.getElementById("file-menu-btn");
  const menu = document.getElementById("file-menu");
  if (wrap && btn && menu) {
    const setOpen = (open) => {
      wrap.classList.toggle("open", open);
      btn.setAttribute("aria-expanded", open ? "true" : "false");
    };
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      setOpen(!wrap.classList.contains("open"));
    });
    for (const item of menu.querySelectorAll("button")) {
      item.addEventListener("click", () => setOpen(false));
    }
    btn.addEventListener("blur", () => {
      window.setTimeout(() => {
        if (!wrap.contains(document.activeElement)) setOpen(false);
      }, 120);
    });
  }
  // 顶栏「选片」复用画面下沿已有的 grid-open 逻辑，避免两套状态。
  const topGrid = document.getElementById("grid-open-top");
  const gridBtn = document.getElementById("grid-open");
  topGrid?.addEventListener("click", () => {
    if (gridBtn && !gridBtn.disabled) gridBtn.click();
  });
  // UI05/2.1：工作区导航同样复用已有入口，不引入第二套工作区状态。
  document.getElementById("ws-cull")?.addEventListener("click", () => {
    if (gridBtn && !gridBtn.disabled) gridBtn.click();
  });
  document.getElementById("ws-edit")?.addEventListener("click", () => {
    document.getElementById("grid-back")?.click();
  });
  // UI05/3.1：新增四类工具入口——复用既有面板模式与局部子工具，不新拆控制器。
  for (const btn of document.querySelectorAll("#tool-tabs button[data-tool-action]")) {
    btn.addEventListener("click", () => {
      const action = btn.dataset.toolAction;
      // 入口高亮即时反馈，不依赖后端成功；映射动作异步跟进。
      setActiveToolAction(action);
      if (action === "style" || action === "layers") {
        try { styleController.setPanelMode(action); }
        catch (error) { fail(error?.message || String(error)); }
      } else if (action === "develop") {
        void setTool("view").then(() => {
          document.getElementById("panel-mode-adjust")?.click();
          document.getElementById("raw-develop-box")?.scrollIntoView?.({ block: "center" });
          setActiveToolAction("develop");
        }).catch((error) => fail(error?.message || String(error)));
      } else if (action === "portrait") {
        void setTool("gradient").then(() => {
          document.querySelector('[data-local-tool="skin"]')?.click();
          setActiveToolAction("portrait");
        }).catch((error) => fail(error?.message || String(error)));
      }
    });
  }
  // V3-05/3.3：临时查看配对 JPEG 的相机直出（不改编辑来源）。
  document.getElementById("view-direct")?.addEventListener("click", () => {
    void viewDirectJpeg();
  });

  // V3-03/1.3：常驻 dock——曲线/混色快捷入口，切到调整模式并展开对应折叠面板。
  const dockTo = (id) => {
    styleController.setPanelMode("adjust");
    const fold = document.getElementById(id);
    if (!fold) return;
    fold.open = true;
    fold.scrollIntoView?.({ block: "nearest" });
  };
  document.getElementById("dock-curve")?.addEventListener("click", () => dockTo("curve-fold"));
  document.getElementById("dock-mix")?.addEventListener("click", () => dockTo("mix-fold"));
}

applyTheme(storedTheme() ?? "light");

/** 没接会话前不可用的控件：空白态整批禁用，只留「打开照片…」（UI01-01）。 */
const photoControls = [
  "compare", "undo", "redo", "export-open",
  "tool-view", "tool-crop", "tool-local", "tool-repair", "view-fit", "view-100",
].map((id) => document.getElementById(id));

/** UI03 D3：登记最上层键盘接管层，返回关闭用的焦点回收目标。 */
function openTopLayer(el, initial) {
  if (state.topLayer && state.topLayer !== el) return;
  state.topLayer = el;
  state.topLayerReturn = document.activeElement;
  document.body.dataset.modal = "1";
  if (initial) requestAnimationFrame(() => initial.focus?.());
}

function closeTopLayer() {
  const back = state.topLayerReturn;
  state.topLayer = null;
  state.topLayerReturn = null;
  delete document.body.dataset.modal;
  if (back?.isConnected && !back.disabled) back.focus();
}

const workspaceView = createWorkspaceView({
  document,
  invoke,
  photoControls,
  readWorkspace: () => state.workspaceState,
  readGridOpen: () => state.gridOpen,
  readSourceId: () => state.sourceId,
  readBrowseMode: () => state.browseMode,
  readPairView: () => state.browsePairs,
  readGridEntries: () => state.curationResult?.visible ?? [],
  readCardSelection: (id) => state.selectedPairCards.has(id),
  onCardSelection: (id, checked) => {
    if (checked) state.selectedPairCards.add(id);
    else state.selectedPairCards.delete(id);
    // 其他批量工具仍使用已有的合并卡片锚点。
    updateMarkBar();
  },
  onPairToggle: (id, open) => {
    if (open) state.expandedPairs.add(id);
    else state.expandedPairs.delete(id);
    refreshCurationQuery({ redraw: true });
  },
  onClearSelection: () => state.selectedPairCards.clear(),
  onGridFilter: (starredOnly) => {
    state.curationQuery = { ...state.curationQuery, starredOnly };
    refreshCurationQuery({ redraw: true });
  },
  onWorkspaceChange: (next) => {
    const changed = next?.workspaceId !== state.workspaceState?.workspaceId;
    state.workspaceState = next;
    // 换组整体失效旧检查；同组内的星标/勾选变化不碰建议。
    if (changed) {
      state.selectedPairCards.clear();
      state.expandedPairs.clear();
      cullingReset();
    }

    if (state.gridOpen) refreshCurationQuery();
  },
  onGridChange: (on) => setGridOpen(on),
  onActivate: (id) => activateGroupPhoto(id),
  // V3-05/3.3：明确指定 JPEG 单独进修图（走同一离页守门的激活路径）。
  onChooseJpeg: (id) => activateGroupPhoto(id),
  onStar: (id, starred) => { void toggleWorkspaceStar(id, starred); },
  onCompareView: (leftId, rightId) => { void openPhotoCompare(leftId, rightId); },
  onCompareCancel: () => { /* 选取模式自身已退出，状态在 view 内 */ },
  openTopLayer,
  closeTopLayer,
});

// C28 · 辅助选片：纯状态 + 薄 DOM 投影。所有 invoke 都带工作区身份与意图，
// 建议按原意图、视图与结果版本接纳；不重建网格、不改星标/勾选/筛选。
const cullingView = createCullingView({
  document,
  readWorkspace: () => ({ ...state.workspaceState, starred: state.workspaceState.stars }),
  readResultIds: (id) => {
    const entry = state.curationResult?.visible?.find((entry) => entry.photoId === id);
    return entry ? matchedMembers(entry, state.curationQuery).map((member) => member.photoId) : [];
  },
  readFilter: () => (document.getElementById("grid-filter")?.getAttribute("aria-pressed") === "true" ? "starred" : "all"),
  onOpen: () => {
    refreshCullingScopeNote();
    state.culling = { ...state.culling, visible: true };
    cullingView.sync(state.culling);
    void cullingFetchVisible(true);
  },
  onStart: () => { void cullingRun(false); },
  onStop: () => { void cullingStop(); },
  onRefresh: () => { void cullingRun(true); },
  onRetry: () => { void cullingRun(true, true); },
  onHide: () => {
    state.culling = hideSuggestions(state.culling);
    cullingView.sync(state.culling);
  },

  onScope: (scope) => {
    state.cullingScope = scope;
    refreshCullingScopeNote();
  },
  onReview: (photoId, item) => { void reviewFromSuggestion(photoId, item); },
  onModels: () => openModelDialog(),
  onToggleIgnore: (photoId, suggestion) => {
    state.culling = toggleIgnored(state.culling, photoId, suggestion);
    cullingView.project(state.culling);
  },
});

/**
 * V3-13/3.5：从相似提示进入复核。候选来自该照片的直接命中，按浏览顺序，
 * 跳过被筛选隐藏的对端；无候选时走单张只读大图；不借用也不改写网格勾选。
 */
async function reviewFromSuggestion(photoId, item) {
  const plan = buildReviewCandidates(photoId, item, cullingResultIds());
  state.cullingReviewAnchor = photoId;
  clearCompareFrames();
  const candidates = [photoId, ...plan.candidates];
  state.multiCompare = { ...createCompareState(candidates, Math.min(4, candidates.length)),
    reference: 0, reviewRun: state.culling.runId };
  curationPanel.setCompareVisible(true);
  renderMultiCompare();
  document.getElementById("multi-compare-close").focus({ preventScroll: true });
  const hiddenNote = plan.hiddenCount ? ` · ${plan.hiddenCount} 个候选已被筛选隐藏` : "";
  status(plan.single ? `单张复核${hiddenNote}` : `从相似提示比较 ${plan.candidates.length + 1} 张${hiddenNote}`);
}

/** V3-13/2.1：按当前查询与勾选刷新辅助选片范围说明（只读投影）。 */
function refreshCullingScopeNote() {
  const ws = state.workspaceState;
  if (!ws?.workspaceId) return;
  const scope = state.cullingScope ?? defaultCullingScope(ws.selected.length + state.selectedPairCards.size);
  const info = currentCullingScope(scope);
  cullingView.setScope(scope, info);
}

function currentCullingScope(scope) {
  const entries = state.curationResult?.visible ?? [];
  const selected = new Set(state.workspaceState?.selected ?? []);
  const pairCards = state.selectedPairCards;
  const all = [];
  const chosen = [];
  const visible = new Set();
  for (const entry of entries) {
    const matches = matchedMembers(entry, state.curationQuery);
    const preferred = matches.find((member) => member.format === "jpeg") ?? matches[0];
    if (!preferred) continue;
    all.push(preferred.photoId);
    const sides = matches.filter((member) => selected.has(member.photoId));
    if (sides.length) chosen.push(...sides.map((member) => member.photoId));
    if (pairCards.has(entry.photoId) && entry.members.length > 1 && sides.length === 0) {
      chosen.push(preferred.photoId);
    }
    for (const member of matches) visible.add(member.photoId);
    if (pairCards.has(entry.photoId) && entry.members.length > 1) visible.add(entry.photoId);
  }
  const memberIds = [...new Set(scope === "selected" ? chosen : all)];
  return { memberIds, count: memberIds.length, selectedCount: chosen.length, resultCount: all.length,
    hiddenSelectedCount: [...selected].filter((id) => !visible.has(id)).length };
}

function cullingResultIds() {
  return (state.curationResult?.visible ?? []).flatMap((entry) =>
    matchedMembers(entry, state.curationQuery).map((member) => member.photoId));
}

function cullingReset() {
  if (state.culling.runId !== null) taskController.dropAux("culling", state.culling.runId);
  if (state.multiCompare.open) exitMultiCompare();
  state.cullingRequest = null;
  state.culling = createCullingState();
  state.cullingScope = null;
  cullingView.setActive(false);
  cullingView.sync(state.culling);
  cullingView.setScope(null, null);
}

// 网格重建（打星/筛选/切图）后把建议重新投影到新卡片；不改焦点、滚动或网格状态。
if (cullingView.el?.gridSlot && typeof MutationObserver !== "undefined") {
  let reprojecting = false;
  new MutationObserver(() => {
    if (reprojecting) return;
    reprojecting = true;
    queueMicrotask(() => {
      cullingView.project(state.culling);
      injectMarkButtons();
      reprojecting = false;
    });
  }).observe(cullingView.el.gridSlot, { childList: true });
}

/** V3-06/1.3：给每张卡片注入四态标记按钮（薄 DOM 层，不改组图视图的状态）。 */
function injectMarkButtons() {
  if (!state.gridOpen) return;
  const slot = document.getElementById("grid-slot");
  if (!slot) return;
  for (const card of slot.querySelectorAll("[data-photo-card]")) {
    const id = card.dataset.photoCard;
    const flag = flagOf(state.curationMarks, id);
    let mark = card.querySelector(".photo-mark");
    if (!mark) {
      mark = document.createElement("button");
      mark.type = "button";
      mark.className = "photo-mark";
      mark.dataset.markPhoto = id;
      mark.addEventListener("click", (event) => {
        event.stopPropagation();
        void markOnePhoto(id);
      });
      (card.querySelector(".photo-card-actions") ?? card).append(mark);
    }
    mark.dataset.flag = String(flag);
    mark.textContent = MARK_LABEL[flag] ?? "标记";
    mark.setAttribute("aria-label", `标记：当前 ${MARK_LABEL[flag] ?? "未标记"}，点击切换`);
    card.dataset.flag = String(flag);
  }
}

/** 单张四态标记：photo_id 交给服务解析绑定，保证与批量/撤回同事务同语义。 */
async function markOnePhoto(photoId, flag, seen = null) {
  const ws = state.workspaceState;
  if (!ws?.workspaceId) return;
  const current = flagOf(state.curationMarks, photoId);
  const next = flag ?? nextFlag(current);
  const entry = curationEntriesProjection().find((e) => e.photoId === photoId || e.members.some((m) => m.photoId === photoId));
  const confirmed = confirmedPairFor(photoId);
  const item = confirmed
    ? { kind: "pair", pairId: confirmed.pairId, expectedRevision: confirmed.revision ?? 0, flag: next }
    : entry?.pairId
      ? { kind: "confirmPair", rawId: entry.pairRawId ?? photoId, jpegId: entry.pairJpegId ?? photoId, flag: next }
      : { kind: "file", photoId, expectedRevision: entry?.revision ?? 0, flag: next };
  const sig = sourceSignature({ sourceId: ws.workspaceId, queryKey: state.curationResult.resultRevision, focusId: ws.currentId });
  const frozen = freezeBatch(state.curationMarks, {
    scope: ws.workspaceId,
    targets: [item],
    signature: sig,
    advanceTo: stepPhotoId(ws, 1),
  });
  state.curationMarks = frozen.state;
  const intent = frozen.intent;
  try {
    await invoke("prod_curation_apply_marks", { req: { ...frozen.request, seen } });
    const flags = { [photoId]: next };
    if (entry?.pairJpegId) flags[entry.pairJpegId] = next;
    if (entry?.pairRawId) flags[entry.pairRawId] = next;
    const adopted = adoptBatch(state.curationMarks, intent, { applied: 1 }, {
      signature: sig,
      flags,
      revisions: { [photoId]: (entry?.revision ?? 0) + 1 },
    });
    state.curationMarks = { ...adopted.state, canUndo: true };
    refreshCurationQuery();
    injectMarkButtons();
    if (state.multiCompare.open) renderMultiCompare();
    void loadCurationMarks();
  } catch (error) {
    state.curationMarks = rejectBatch(state.curationMarks, intent);
    fail(`${error?.message || error}：标记未保存`);
  }
}

/** 已确认配对：服务返回 pairs（按 rawId），两侧 photoId 都能查到。 */
function confirmedPairFor(photoId) {
  const pairs = state.curationMarks.confirmedPairs ?? [];
  return pairs.find((p) => p.rawId === photoId || p.jpegId === photoId) ?? null;
}

// ---- V3-06 · 筛选、标记、多图比较、组图 ----

/** 把工作区条目投影成查询模块需要的轻量字段（含 V3-05 配对合并与已存标记）。 */
function curationEntriesProjection() {
  const ws = state.workspaceState;
  if (!ws?.workspaceId) return [];
  const pairView = state.browsePairs;
  const stars = new Set(ws.stars ?? []);
  const byId = new Map(ws.entries.map((entry) => [entry.photoId, entry]));
  const flagBySha = state.curationMarks.flags ?? {};
  const meta = state.curationMeta ?? {};
  const deviceOf = (id) => meta.devices?.[id] ?? null;
  const timeOf = (id) => meta.times?.[id] ?? null;
  const editedOf = (id) => meta.edited?.[id] ?? null;
  const entries = [];
  for (const e of ws.entries) {
    const anchor = pairView?.anchorOf?.get(e.photoId);
    const explicitSide = state.expandedPairs.has(anchor);
    if (!explicitSide && anchor && anchor !== e.photoId) continue;
    const pair = pairView?.byAnchor?.get(anchor) ?? confirmedPairFor(e.photoId);
    const memberIds = !explicitSide && pair ? [pair.rawId, pair.jpegId] : [e.photoId];
    const members = memberIds.filter((id) => byId.has(id)).map((id) => ({
      photoId: id, name: byId.get(id).name, format: formatOfName(byId.get(id).name),
      device: deviceOf(id), edited: editedOf(id), time: timeOf(id), starred: stars.has(id),
      primary: !pair || id === pair.rawId,
    }));
    entries.push({
      photoId: e.photoId,
      name: e.name,
      explicitSide,
      flag: flagBySha[e.photoId] ?? MARK.none,
      members,
      format: formatOfName(e.name),
      device: deviceOf(e.photoId),
      edited: editedOf(e.photoId),
      time: timeOf(e.photoId),
      pairId: pair ? `${pair.rawId}|${pair.jpegId}` : null,
      pairRawId: pair?.rawId ?? null,
      pairJpegId: pair?.jpegId ?? null,
      revision: state.curationMarks.revisions?.[e.photoId] ?? 0,
      failed: e.failed,
    });
  }
  return entries;
}

function formatOfName(name = "") {
  const ext = String(name).split(".").pop()?.toLowerCase();
  if (["nef", "cr3", "cr2", "arw", "raf", "dng", "orf", "rw2"].includes(ext)) return "raw";
  return ext === "jpg" ? "jpeg" : ext ?? "";
}

/** 重新执行查询并把结果Revision投影到网格：隐藏不在结果中的卡片。 */
function refreshCurationQuery({ redraw = true } = {}) {
  const previous = state.curationResult?.resultRevision;
  state.curationResult = runCurationQuery(curationEntriesProjection(), state.curationQuery);
  document.getElementById("culling-empty").hidden = state.curationResult.visible.length !== 0;
  if (state.gridOpen && redraw && previous !== state.curationResult.resultRevision) {
    const focusId = document.activeElement?.closest("[data-photo-card]")?.dataset.photoCard;
    workspaceView.render();
    if (focusId) document.querySelector(`#grid-slot [data-open-photo="${CSS.escape(focusId)}"]`)?.focus({ preventScroll: true });
    void workspaceView.refreshThumbs();
  }
  if (previous !== state.curationResult.resultRevision && cullingView.shown) void cullingFetchVisible();
  curationPanel.renderConditions(
    activeConditions(state.curationQuery),
    (cond) => {
      state.curationQuery = removeCondition(state.curationQuery, cond);
      refreshCurationQuery();
    },
  );
  updateMarkBar();
}

function updateMarkBar() {
  const checked = [...new Set([...(state.workspaceState?.selected ?? []), ...state.selectedPairCards])];
  const { targets, hidden } = collectBatchTargets(
    checked,
    curationEntriesProjection(),
    state.curationResult.visible.map((e) => e.photoId),
  );
  curationPanel.renderMarkBar({
    selectedCount: checked.length,
    resultCount: state.curationResult.visible.length,
    hiddenCount: hidden.length,
    canUndo: state.curationMarks.pending === null && state.curationMarks.canUndo === true,
  });
  // V3-13/2.1：筛选/勾选变化后同步辅助选片范围说明（仅面板可见时）。
  if (cullingView.shown) refreshCullingScopeNote();
  return { targets, hidden };
}

const curationPanel = createCurationPanel({
  document,
  invoke,
  readWorkspace: () => state.workspaceState,
  readGridOpen: () => state.gridOpen,
  onQueryChange: (change) => {
    if (change.clear) state.curationQuery = clearConditions(state.curationQuery);
    else if (change.toggle) {
      state.curationQuery = toggleFacet(state.curationQuery, change.toggle.dimension, change.toggle.value);
    } else if (change.toggleSort) {
      state.curationQuery = { ...state.curationQuery, sort: state.curationQuery.sort === "name" ? "time" : "name" };
      curationPanel.el.sort.textContent = `排序：${state.curationQuery.sort === "name" ? "名称" : "拍摄时间"}`;
    } else if (change.reverse !== undefined) {
      state.curationQuery = { ...state.curationQuery, reverse: change.reverse };
    } else if (change.search !== undefined) {
      state.curationQuery = { ...state.curationQuery, search: change.search };
    }
    refreshCurationQuery();
  },
  onMarkBatch: (flag) => { void batchMark(flag); },
  onUndoMarks: () => { void undoMarks(); },
  onEnterCompare: () => { void enterMultiCompare(); },
  onExitCompare: () => { void exitMultiCompare(); },
  onCompareFraming: (op) => { void applyCompareFraming(op); },
  onNotice: (text) => status(text),
});

const photoSetDialog = createPhotoSetDialog({
  document,
  openTopLayer,
  closeTopLayer,
  onList: () => { void refreshPhotoSetList(); },
  onCreate: (name) => { void createPhotoSet(name); },
  onOpen: (arg) => { void handlePhotoSetOpen(arg); },
  onSave: (op) => { void handlePhotoSetSave(op); },
  onDelete: () => { void deleteCurrentPhotoSet(); },
  onEditMember: (memberId) => { void editSetMember(memberId); },
  onNotice: (text) => status(text),
});

/** 冻结并提交一批四态标记；来源签名未变才接纳回执与自动前进。 */
async function batchMark(flag) {
  const ws = state.workspaceState;
  if (!ws?.workspaceId) return;
  const wsId = ws.workspaceId;
  const { targets } = updateMarkBar();
  if (!targets.length) {
    status("请先在结果中勾选照片");
    return;
  }
  const entries = curationEntriesProjection();
  const items = [];
  const flags = {};
  const revisions = {};
  for (const t of targets) {
    const entry = entries.find((e) => e.photoId === t.photoId);
    const newFlag = flag ?? nextFlag(flagOf(state.curationMarks, t.photoId));
    const confirmed = confirmedPairFor(t.photoId);
    if (confirmed) {
      items.push({ kind: "pair", pairId: confirmed.pairId, expectedRevision: confirmed.revision ?? 0, flag: newFlag });
    } else if (entry?.pairId) {
      items.push({ kind: "confirmPair", rawId: entry.pairRawId, jpegId: entry.pairJpegId, flag: newFlag });
    } else {
      items.push({ kind: "file", photoId: t.photoId, expectedRevision: t.expectedRevision, flag: newFlag });
    }
    flags[t.photoId] = newFlag;
    if (entry?.pairJpegId) flags[entry.pairJpegId] = newFlag;
    if (entry?.pairRawId) flags[entry.pairRawId] = newFlag;
    revisions[t.photoId] = (t.expectedRevision ?? 0) + 1;
  }
  const sig = sourceSignature({ sourceId: wsId, queryKey: state.curationResult.resultRevision, focusId: ws.currentId });
  const frozen = freezeBatch(state.curationMarks, {
    scope: wsId,
    targets: items,
    signature: sig,
    advanceTo: null,
  });
  state.curationMarks = frozen.state;
  const intent = frozen.intent;
  try {
    await invoke("prod_curation_apply_marks", { req: frozen.request });
    const adopted = adoptBatch(state.curationMarks, intent, { applied: items.length }, {
      signature: sig,
      flags,
      revisions,
    });
    state.curationMarks = { ...adopted.state, canUndo: true };
    refreshCurationQuery();
    status(`已标记 ${items.length} 张`);
  } catch (error) {
    state.curationMarks = rejectBatch(state.curationMarks, intent);
    fail(`${error?.message || error}：标记未保存`);
  }
}

async function undoMarks() {
  const ws = state.workspaceState;
  if (!ws?.workspaceId) return;
  try {
    const out = await invoke("prod_curation_undo_marks", { scope: ws.workspaceId });
    // 撤回后端按 undo 记录恢复；前端重新拉取权威标记投影。
    const marks = await invoke("prod_curation_marks", { workspaceId: ws.workspaceId });
    if (state.workspaceState?.workspaceId !== ws.workspaceId) return;
    state.curationMarks = { ...adoptUndo(state.curationMarks, out?.undone === true, marks?.flags ?? {}), canUndo: false };
    state.curationMarks.revisions = marks?.revisions ?? {};
    state.curationMarks.confirmedPairs = marks?.pairs ?? [];
    refreshCurationQuery();
    if (state.multiCompare.open) renderMultiCompare();
    status(out?.undone ? "已撤回上次改标" : "没有可撤回的改标");
  } catch (error) {
    fail(`${error?.message || error}：撤回失败`);
  }
}

/** 从勾选照片进入多图比较（纯浏览，不建编辑会话）。 */
async function enterMultiCompare() {
  const selected = [...new Set([...(state.workspaceState?.selected ?? []), ...state.selectedPairCards])];
  if (selected.length < 2) {
    status("请勾选至少两张照片再进入比较");
    return;
  }
  const ordered = curationEntriesProjection()
    .filter((e) => selected.includes(e.photoId))
    .map((e) => e.photoId);
  clearCompareFrames();
  state.cullingReviewAnchor = null;
  state.multiCompare = createCompareState(ordered, Math.min(4, Math.max(2, ordered.length)));
  curationPanel.setCompareVisible(true);
  renderMultiCompare();
  document.getElementById("multi-compare-close").focus({ preventScroll: true });
  status(`已比较 ${ordered.length} 张 · 固定参考后可换候选`);
}

const compareFrames = new Map();
const comparePending = new Map();
let compareEpoch = 0;

function clearCompareFrames() {
  compareEpoch += 1;
  for (const frame of compareFrames.values()) if (frame.url) URL.revokeObjectURL(frame.url);
  compareFrames.clear();
  comparePending.clear();
}

function renderMultiCompare() {
  const names = (id) => state.workspaceState?.entries?.find((e) => e.photoId === id)?.name ?? id;
  const sourceOf = (id) => formatOfName(names(id)) === "raw" ? "初始 RAW 显影" : "未编辑原片";
  curationPanel.renderCompare(state.multiCompare, {
    nameOf: names,
    sourceOf,
    frameOf: (id) => compareFrames.get(id) ?? null,
    flagOf: (id) => MARK_LABEL[flagOf(state.curationMarks, id)] ?? "未标记",
    boxOf: (id) => state.multiCompare.framings[id]?.mode === "zoom" ? null
      : faceBoxOverlay(state.culling?.suggestions?.[id]),
    onToggleReference: (i) => { state.multiCompare = toggleReference(state.multiCompare, i); renderMultiCompare(); },
    onRotate: (i, dir) => {
      state.multiCompare = stepCandidate(setActiveSlot(state.multiCompare, i), dir);
      renderMultiCompare();
    },
    onActivate: (i) => { state.multiCompare = setActiveSlot(state.multiCompare, i); renderMultiCompare(); },
    onMark: (id) => markComparedPhoto(id),
    onRetry: (id) => { compareFrames.delete(id); renderMultiCompare(); },
    onPan: (i, cx, cy) => {
      state.multiCompare = applyFraming(setActiveSlot(state.multiCompare, i), { cx, cy });
      renderMultiCompare();
    },
  });
  loadCompareFrames();
}

function markComparedPhoto(id, flag) {
  const frame = compareFrames.get(id);
  if (!frame?.sha) return;
  void markOnePhoto(id, flag, [id, frame.sha]);
}

async function loadCompareFrames() {
  const ws = state.workspaceState;
  if (!ws?.workspaceId || !state.multiCompare.open) return;
  const epoch = compareEpoch;
  const stateNow = state.multiCompare;
  const slots = new Set(stateNow.slots.filter(Boolean));
  for (const [id, frame] of compareFrames) {
    if (slots.has(id)) continue;
    if (frame.url) URL.revokeObjectURL(frame.url);
    compareFrames.delete(id);
  }
  // 同一时刻只准备一格，前台可继续选择或关闭。换格后的旧图不会回填。
  if (comparePending.size > 0) return;
  const active = stateNow.slots[stateNow.active];
  const ordered = [...new Set([active, ...slots].filter(Boolean))];
  for (const id of ordered) {
    const framing = stateNow.framings[id];
    const dpr = window.devicePixelRatio || 1;
    const slotIndex = stateNow.slots.indexOf(id);
    const box = document.querySelector(`[data-compare-slot="${slotIndex}"] .compare-slot-image`);
    const region = framing?.mode === "zoom" ? [framing.cx, framing.cy,
      Math.max(1, (box?.clientWidth || 560) * dpr), Math.max(1, (box?.clientHeight || 320) * dpr)] : null;
    const key = JSON.stringify(region);
    if (compareFrames.get(id)?.key === key) continue;
    comparePending.set(id, epoch);
    const current = () => epoch === compareEpoch && state.multiCompare.open
      && state.workspaceState?.workspaceId === ws.workspaceId
      && state.workspaceState?.bindingGeneration === ws.bindingGeneration
      && state.multiCompare.slots.includes(id) && state.multiCompare.framings[id] === framing;
    try {
      const bytes = await invoke("prod_culling_review", { req: {
        workspaceId: ws.workspaceId, bindingGeneration: ws.bindingGeneration,
        runId: stateNow.reviewRun ?? null, photoId: id, region,
      } });
      if (!current()) return;
      const data = new Uint8Array(bytes);
      const sha = new TextDecoder().decode(data.subarray(0, 64));
      const old = compareFrames.get(id)?.url;
      if (old) URL.revokeObjectURL(old);
      compareFrames.set(id, { key, sha, original: region !== null,
        url: URL.createObjectURL(new Blob([data.subarray(64)], { type: "image/png" })) });
    } catch (error) {
      if (current()) {
        const old = compareFrames.get(id)?.url;
        if (old) URL.revokeObjectURL(old);
        compareFrames.set(id, { key, error: error?.message ?? String(error) });
        void cullingFetchVisible();
      }
    } finally {
      if (comparePending.get(id) === epoch) comparePending.delete(id);
      if (epoch === compareEpoch && state.multiCompare.open) renderMultiCompare();
    }
    return;
  }
}

function exitMultiCompare() {
  const anchor = state.cullingReviewAnchor;
  clearCompareFrames();
  state.multiCompare = closeCompare(state.multiCompare);
  state.cullingReviewAnchor = null;
  curationPanel.setCompareVisible(false);
  if (anchor) {
    const pair = state.browsePairs?.anchorOf?.get(anchor);
    const id = state.expandedPairs.has(pair) ? anchor : pair ?? anchor;
    const target = document.querySelector(`#grid-slot [data-open-photo="${CSS.escape(id)}"]`);
    (target ?? cullingView.el.open)?.focus({ preventScroll: true });
  }
}

async function applyCompareFraming(op) {
  if (op.linked !== undefined) {
    state.multiCompare = setLinked(state.multiCompare, op.linked);
  } else if (op.mode === "fit") {
    state.multiCompare = applyFraming(state.multiCompare, { cx: 0.5, cy: 0.5, scale: 1 });
  } else if (op.mode === "original") {
    const face = state.culling.suggestions[state.multiCompare.slots[state.multiCompare.active]]?.suggestions
      ?.find((suggestion) => suggestion.faceBox)?.faceBox;
    const center = face ? { cx: face[0] + face[2] / 2, cy: 1 - face[1] - face[3] / 2 } : {};
    state.multiCompare = applyFraming(state.multiCompare, { ...center, scale: 2 });
  }
  renderMultiCompare();
}

document.getElementById("grid-view")?.addEventListener("keydown", (event) => {
  if (state.multiCompare.open && event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    exitMultiCompare();
    return;
  }
  if (!state.multiCompare.open || event.isComposing || event.metaKey || event.ctrlKey || event.altKey
      || event.target?.matches("input, textarea, select, [contenteditable]")) return;
  const flags = { "0": MARK.none, "1": MARK.picked, "2": MARK.selected, x: MARK.rejected };
  const flag = flags[event.key.toLowerCase()];
  if (flag === undefined) return;
  event.preventDefault();
  event.stopPropagation();
  markComparedPhoto(state.multiCompare.slots[state.multiCompare.active], flag);
});

// ---- 命名组图弹窗 ----

async function refreshPhotoSetList() {
  try {
    const payload = await invoke("prod_photo_set_list");
    photoSetDialog.renderList(payload?.sets ?? []);
    photoSetDialog.openList();
  } catch (error) {
    fail(`${error?.message || error}：组图列表未加载`);
  }
}

async function createPhotoSet(name) {
  const selected = state.workspaceState?.selected ?? [];
  if (!selected.length) {
    photoSetDialog.setListNote("请先勾选照片再新建组图");
    return;
  }
  const entries = curationEntriesProjection().filter((e) => selected.includes(e.photoId));
  const members = entries.map((e) => ({
    memberId: e.photoId,
    path: pathForPhoto(e.photoId),
    sha256: e.sha ?? "",
    displayName: e.name,
    variantId: "",
  }));
  try {
    await invoke("prod_photo_set_create", {
      req: { displayName: name, layout: { perPage: 9, aspectMode: "original", targetRatio: "1:1" }, members },
    });
    photoSetDialog.setListNote(`已新建组图 ${name}`);
    await refreshPhotoSetList();
  } catch (error) {
    photoSetDialog.setListNote(`${error?.message || error}`);
  }
}

async function handlePhotoSetOpen(arg) {
  if (arg.step !== undefined) {
    state.photoSet = stepPage(state.photoSet, arg.step);
    renderPhotoSetEdit();
    return;
  }
  if (!arg.setId) return;
  try {
    const detail = await invoke("prod_photo_set_detail", { setId: arg.setId });
    state.photoSet = createSetState(detail);
    photoSetDialog.openEdit();
    renderPhotoSetEdit();
  } catch (error) {
    photoSetDialog.setListNote(`${error?.message || error}：组图未打开`);
  }
}

function renderPhotoSetEdit() {
  photoSetDialog.renderEdit(state.photoSet, {
    onSetVariant: (memberId) => {
      // 版本选择当前固定为原片（空 variantId）；切版本走精修入口另建后再选。
      state.photoSet = setMemberVariant(state.photoSet, memberId, "");
      renderPhotoSetEdit();
    },
    onMove: (index, delta) => {
      const target = index + delta;
      if (target < 0 || target >= state.photoSet.members.length) return;
      state.photoSet = moveMember(state.photoSet, index, target);
      renderPhotoSetEdit();
    },
    onRemove: (memberId) => {
      state.photoSet = removeMember(state.photoSet, memberId);
      renderPhotoSetEdit();
    },
    onAdd: () => {},
    onEditMember: (memberId) => { void editSetMember(memberId); },
  });
}

/** 从组图成员进入精修：先由服务核对绑定与版本，失败保留当前视图。 */
async function editSetMember(memberId) {
  try {
    const info = await invoke("prod_photo_set_member_edit", {
      req: { setId: state.photoSet.setId, memberId },
    });
    state.photoSet = focusMember(state.photoSet, memberId);
    photoSetDialog.closeEdit();
    // 返回位置记在组图状态；按成员的确切文件激活（复用单文件打开入口）。
    state.photoSetReturn = { setId: state.photoSet.setId, memberId };
    const opened = await invoke("prod_open", { path: info.path });
    await adoptOpenInfo(opened, info.path);
    if (info.variantId) {
      await invoke("prod_variant_switch", {
        req: {
          workspaceId: state.workspaceState?.workspaceId ?? "",
          photoId: opened?.currentPhotoId ?? "",
          activationId: state.activationId,
          variantId: info.variantId,
        },
      }).catch(() => { status("引用的版本暂不可用，已按原片起点打开"); });
    }
    status(`已进入组图成员精修${info.verified ? "" : "（原片未核验，按路径打开）"}`);
  } catch (error) {
    photoSetDialog.setEditNote(`${error?.message || error}：无法进入该成员，当前位置未变`);
  }
}

async function handlePhotoSetSave(op) {
  if (op.name) state.photoSet = { ...state.photoSet, displayName: op.name };
  if (op.perPage !== undefined) state.photoSet = setLayout(state.photoSet, { perPage: op.perPage });
  if (op.cycleAspect) {
    const nextMode = state.photoSet.aspectMode === "original" ? "target" : "original";
    state.photoSet = setLayout(state.photoSet, { aspectMode: nextMode });
  }
  renderPhotoSetEdit();
  try {
    await invoke("prod_photo_set_rewrite", {
      req: {
        setId: state.photoSet.setId,
        expectedRevision: state.photoSet.revision,
        displayName: state.photoSet.displayName,
        layout: {
          perPage: state.photoSet.perPage,
          aspectMode: state.photoSet.aspectMode,
          targetRatio: state.photoSet.targetRatio,
        },
        lastMemberId: state.photoSet.lastMemberId,
        members: wireMembers(state.photoSet),
      },
    });
    state.photoSet = { ...state.photoSet, revision: state.photoSet.revision + 1 };
    photoSetDialog.setEditNote("已保存");
  } catch (error) {
    photoSetDialog.setEditNote(`${error?.message || error}：保存失败，保留上次结构`);
  }
}

async function deleteCurrentPhotoSet() {
  if (!state.photoSet.setId) return;
  try {
    await invoke("prod_photo_set_delete", {
      req: { setId: state.photoSet.setId, expectedRevision: state.photoSet.revision },
    });
    photoSetDialog.closeEdit();
    await refreshPhotoSetList();
  } catch (error) {
    photoSetDialog.setEditNote(`${error?.message || error}：删除失败`);
  }
}

// ---- end V3-06 ----

const cullingTerminal = (phase) => ["settled", "cancelled", "failed"].includes(phase);

async function cullingPollLoop(runId) {
  while (state.culling.runId === runId) {
    let progress;
    try {
      progress = await invoke("prod_culling_status");
    } catch (error) {
      if (state.culling.runId === runId) fail(`无法刷新辅助选片进度。 ${error?.message ?? String(error)}`);
      return;
    }
    if (state.culling.runId !== runId || progress?.runId !== runId) return;
    const previous = state.culling.resultRevision;
    state.culling = adoptStatus(state.culling, progress);
    cullingView.sync(state.culling);
    const running = !cullingTerminal(progress.phase);
    const label = progress.phase === "settled" ? "检查完成" : progress.phase === "cancelled" ? "已停止"
      : progress.phase === "stopping" ? "正在停止" : progress.phase === "matching" ? "正在匹配相似照片" : "检查中";
    taskController.showAux("culling", runId, {
      label: `${label} · ${progress.checked ?? 0}/${progress.total ?? 0}${progress.failedCount ? ` · ${progress.failedCount} 项待重试` : ""}`,
      stoppable: running && progress.phase !== "stopping",
      retryable: !running && progress.failedCount > 0,
    }, {
      view: () => {
        if (!state.gridOpen) setGridOpen(true);
        cullingView.setActive(true);
        state.culling = { ...state.culling, visible: true };
        refreshCullingScopeNote();
        void cullingFetchVisible(true);
      },
      stop: () => { void cullingStop(); },
      retry: () => { void cullingRun(true, true); },
    });
    if (progress.hasResult && (previous !== progress.resultRevision || !running)) void cullingFetchVisible();
    if (!running) return;
    await new Promise((resolve) => setTimeout(resolve, 300));
  }
}

let cullingLoading = false;
let cullingNeedsRefresh = false;

async function cullingFetchVisible(revalidate = false) {
  if (!state.culling.visible || !state.gridOpen || !cullingView.shown || state.culling.runId === null) return;
  if (cullingLoading) {
    cullingNeedsRefresh = true;
    return;
  }
  cullingLoading = true;
  const runId = state.culling.runId;
  const queryRevision = state.curationResult?.resultRevision;
  const hiddenAt = state.culling.hiddenAt;
  const current = () => state.culling.runId === runId && state.culling.visible && state.gridOpen
    && cullingView.shown && state.culling.hiddenAt === hiddenAt
    && state.curationResult?.resultRevision === queryRevision;
  try {
    if (revalidate && cullingTerminal(state.culling.status?.phase)) {
      const visibleIds = [...document.querySelectorAll("#grid-slot [data-photo-card]")].filter((card) => {
        const box = card.getBoundingClientRect();
        return box.bottom > 0 && box.top < innerHeight;
      }).flatMap((card) => {
        const entry = state.curationResult?.visible?.find((item) => item.photoId === card.dataset.photoCard);
        return entry ? matchedMembers(entry, state.curationQuery).map((member) => member.photoId) : [];
      });
      await invoke("prod_culling_revalidate", { runId, visibleIds });
      if (!current()) return;
    }
    const req = { runId, viewEpoch: 0, resultRevision: 0 };
    const view = await invoke("prod_culling_view", { req });
    if (!current() || !view || view.stale) return;
    const granted = await invoke("prod_culling_authorize", { req: view });
    if (!current() || !granted?.authorized) return;
    state.culling = adoptAuthorized({
      ...state.culling, view, projectionOpen: false, pageToken: null,
      suggestions: {}, resultRevision: view.resultRevision,
    }, granted);
    const visibleIds = cullingResultIds();
    let offset = 0;
    while (current()) {
      const page = await invoke("prod_culling_page_visible", {
        req: { ...view, visibleIds, offset },
      });
      if (!page || page.stale) break;
      if (current()) state.culling = adoptPage(state.culling, page);
      await invoke("prod_culling_page_ack", { req: { pageToken: page.pageToken } });
      if (page.last || !page.items?.length) break;
      offset += page.items.length;
    }
    if (current()) cullingView.project(state.culling);
  } catch (error) {
    if (current()) fail(`建议读取失败。 ${error?.message ?? String(error)}`);
  } finally {
    cullingLoading = false;
    if (cullingNeedsRefresh) {
      cullingNeedsRefresh = false;
      void cullingFetchVisible();
    }
  }
}

/** V3-13/3.4：读取面板勾选的检查项（只读 DOM，不改状态）。 */
function readCullingChecks() {
  const flags = {};
  for (const el of document.querySelectorAll(".culling-check")) {
    flags[el.dataset.check] = el.checked;
  }
  return checksFromFlags(flags);
}

async function cullingRun(refresh, retryFailed = false) {
  const ws = state.workspaceState;
  if (!ws?.workspaceId || state.culling.starting) return;
  let request = state.cullingRequest;
  if (!retryFailed) {
    const scope = currentCullingScope(state.cullingScope ?? defaultCullingScope(ws.selected.length + state.selectedPairCards.size));
    if (scope.count === 0) {
      fail("没有可检查的照片，请调整筛选或勾选范围");
      return;
    }
    const checks = readCullingChecks();
    if (!anyCheck(checks)) {
      fail("请至少选择一项检查");
      return;
    }
    request = { workspaceId: ws.workspaceId, bindingGeneration: ws.bindingGeneration ?? 0,
      memberIds: scope.memberIds, checks };
  }
  if (!request || request.workspaceId !== ws.workspaceId
      || request.bindingGeneration !== (ws.bindingGeneration ?? 0)) return;
  const oldRun = state.culling.runId;
  const queryRevision = state.curationResult?.resultRevision;
  const attempt = {};
  state.culling = { ...state.culling, starting: attempt };
  cullingView.sync(state.culling);
  try {
    const { intent } = await invoke("prod_culling_alloc_intent");
    if (state.culling.starting !== attempt || ws.workspaceId !== state.workspaceState?.workspaceId) return;
    if (!retryFailed && (queryRevision !== state.curationResult?.resultRevision
      || request.memberIds.join() !== currentCullingScope(state.cullingScope ?? defaultCullingScope(state.workspaceState.selected.length + state.selectedPairCards.size)).memberIds.join())) {
      fail("检查范围已变化，请核对后重新开始");
      return;
    }
    state.culling = markStarted(state.culling, intent);
    const { closed_eyes: closedEyes, ...options } = request.checks;
    const receipt = await invoke("prod_culling_start", {
      req: { ...request, checks: { ...options, closedEyes }, intent, refresh, retryFailed },
    });
    const adopted = adoptStart(state.culling, intent, receipt);
    if (adopted === state.culling) return;
    state.culling = { ...adopted, visible: cullingView.shown && state.culling.visible };
    state.cullingRequest = request;
    if (oldRun !== null) taskController.dropAux("culling", oldRun);
    void cullingPollLoop(receipt.runId);
  } catch (error) {
    if (state.culling.starting === attempt) fail(`辅助选片未启动。 ${error?.message ?? String(error)}`);
  } finally {
    if (state.culling.starting === attempt) {
      state.culling = { ...state.culling, starting: null };
      cullingView.sync(state.culling);
    }
  }
}

async function cullingStop() {
  const intent = state.culling.activeIntent;
  const running = state.culling.runId !== null;
  state.culling = { ...state.culling, starting: null };
  if (intent === null) {
    cullingView.sync(state.culling);
    return;
  }
  if (!running) state.culling = markStopped(state.culling, intent);
  try {
    await invoke("prod_culling_cancel", { intent });
  } catch (error) {
    fail(`无法停止检查。 ${error?.message ?? String(error)}`);
  }
  cullingView.sync(state.culling);
}

function syncProjectSaveButton() {
  const btn = document.getElementById("project-save");
  if (!btn) return;
  const ws = state.workspaceState;
  btn.hidden = !state.sourceId || !ws?.workspaceId || Boolean(ws?.projectId);
}

function setBlank(on) {
  blankEl.hidden = !on;
  document.body.dataset.blank = on ? "1" : "0";
  if (on) void refreshRecentList();
  syncProjectSaveButton();
  for (const el of photoControls) el.disabled = on;
  for (const id of ["grid-open", "selected-clear", "sync-open", "preset-save", "preset-apply",
    "style-browse-open", "style-trial-all", "style-apply"]) {
    const el = document.getElementById(id);
    if (el) el.disabled = on;
  }
  fileNameEl.hidden = on;
  if (on) {
    fileTitleEl.textContent = "";
    document.title = "LumiCraft";
    workspaceBarEl.hidden = true;
    gridEl.hidden = true;
  }
}

function showFileName(path) {
  const name = String(path).split("/").pop() || String(path);
  fileTitleEl.textContent = name;
  fileNameEl.hidden = false;
  document.title = `${name} – LumiCraft`;
}

// V3-08：工具偏好的本机持久化（失败时退回内存状态，不影响编辑）。
const TOOL_PREFS_KEY = "lumicraft.toolPrefs.v1";
function safeReadPrefs() {
  try {
    const text = localStorage.getItem(TOOL_PREFS_KEY);
    return text ? JSON.parse(text) : null;
  } catch { return null; }
}
function saveToolPrefs() {
  try { localStorage.setItem(TOOL_PREFS_KEY, JSON.stringify(state.toolPrefs)); } catch { /* 存储不可用时仅保留内存态 */ }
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
  browseScanGeneration: 0,
  // V3-05/3.1：浏览清单的配对合并视图（只读投影，不改清单/勾选/编辑来源）。
  browsePairs: createPairView({ pairs: [] }, []),
  // C28：辅助选片只读状态（建议、意图、视图版本），与编辑/出片状态分离。
  culling: createCullingState(),
  cullingPoll: null,
  // V3-13/2.1：辅助选片范围（selected/result），null 表示按勾选情况取默认。
  cullingScope: null,
  cullingRequest: null,
  selectedPairCards: new Set(),
  expandedPairs: new Set(),
  // V3-13/3.5：从提示进入比较前的锚点，退出后按原位置返回。
  cullingReviewAnchor: null,
  // V3-06：选片查询 / 标记 / 多图比较 / 组图
  curationQuery: createCurationQuery(),
  curationResult: { visible: [], resultRevision: "" },
  curationMarks: createMarkState(),
  curationMeta: { devices: {}, times: {}, edited: {}, pending: 0 },
  multiCompare: createCompareState([]),
  photoSet: createSetState(null),
  // UI03 D3：当前接管键盘的最上层（网格／同步窗／导出窗）；为空时背景照常。
  topLayer: null,
  topLayerReturn: null,
  // 原片所在目录：另存为面板的默认落点
  sourceDir: null,
  sourcePath: null,
  sourceLabel: null,
  // C26：当前方案与不可复用修订身份。发令前固定，迟到回执不匹配即丢弃。
  variant: null,
  compareSession: null,
  compareIntent: [0, 0],
  // C22 D2：双照片比较——独立会话、左右照片身份、视窗模式与两侧 O 尺寸。
  photoCompare: null,
  // V3-03/2.2：同图分割对照——基准、分界线、临时查看；独立会话不改历史。
  split: createSplitCompareState(),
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
  toolPrefs: loadPrefs(safeReadPrefs()),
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
  // V3-03/1.2：布局状态（专注查看/右栏/照片带收起），只在本窗口内保存。
  layout: initialLayout(),
  pan: { x: 0, y: 0 },
  frame: { width: 0, height: 0 },
  region: { x: 0, y: 0 },
  // 服务给的构图回执（三种观察配方各一份）与"当前画面属于哪份几何"
  geometryReport: null,
  composition: null,
  compositionMode: "fit",
  // 视图模式：适窗 / 100% / custom（V3-03/2.1 中间倍率）。切换入口在画面浮动条。
  view: "fit",
  // 中间倍率：目标物理像素 / 成片像素（1=100%）；pan 仍是成片 O 网格左上角。
  zoom: 1,
  // 构图工具：比例锁只在本次操作生效，不入档；拉水平是一次两点手势
  cropAspect: "",
  levelling: false,
  levelLine: null,
  // V3-07 构图草稿：进工具取基线；所有几何操作改候选；完成一次提交、取消恢复。
  cropDraft: null,
  checkingFinal: false,
  save: "detached",
  saveRetry: null,
  // UI04：共享滚动容器在进入专用栏前的位置；只记调整子模式，不记忆各专用栏。
  panelScrollTop: 0,
  compare: false,
  // 服务侧离页冻结的权威回显：取消离页只解这一成因，不顺手解开「前」。
  serviceFrozen: false,
  tool: "view",
  // 局部：工具、选中选区、画笔设置、拖拽中的候选与编辑上下文
  localTool: "linear",
  selectedRegionId: null,
  nextRegionId: 1,
  brush: { radius: 40, feather: 0.5, erase: false },
  // V3-11：画布绘制目标。为 null 时画布写旧局部区；为蒙版 ID 时写该蒙版的组件
  // （regionPatch 在提交边界翻译成 manualMasks 整段补丁，走同一手势账本）。
  maskDrawTarget: null,
  // V3-11：命名蒙版段的权威前端镜像。面板段替换与画布绘制共用，避免服务隐式草稿
  // 被切工具/无效化取消后丢失对象；每次提交仍由服务按整段严格校验（不绕过门禁）。
  manualMaskSegment: null,
  // V3-11：蒙版权重覆盖预览（服务求值），随覆盖模式/蒙版段变化刷新。
  maskOverlay: null,
  maskOverlaySeq: 0,
  // V3-11：范围候选覆盖预览（对照用），随候选生成/取消刷新。
  rangeCandidateOverlay: null,
  rangeKind: null,
  // C14：候选只在本代次有效；确认前不写文档，所有点选都经服务复核。
  person: { candidates: [], handle: null, status: "" },
  repair: { radius: DEFAULT_REPAIR_RADIUS, selectedId: null },
  // V3-12：四种取样修复工具与当前工具/选中项。
  sampledRepair: { tool: TOOL_KINDS.point, selectedId: null, radius: 12, strength: 1 },
  nextSpotId: 1,
  localDrag: null,
  editContext: 0,
  taskId: null,
  pendingPointer: null,
  // 离页意图：none / switch / close。Rust 侧 CloseRequested 是关闭的权威判据，
  // 这里只负责把"被拦下"呈现出来并驱动重试／放弃后的下一步。
  // C10：按项选择、同步批次留在页面；试用与风格的专属状态归 style_controller。
  c10Candidates: null,
  c10Selection: null,
  c10Confirm: null,
  syncJobId: null,
  syncPoll: null,
  // FIX07 D4：默认关闭的本机帧取证配置；只有环境门打开时才非 null。
};

// UI04：保存区的只读投影与就地派单只走这一个入口；离页／导出回执不得直接写它。
const leaveRequests = createLeaveRequests(invoke);
const saveStatus = createSaveStatus({
  invoke,
  matches: (status) => status.activationId === state.activationId
    && (status.revision == null || status.revision >= state.revision),
  canRetry: () => leaveController.idle(),
  onProjection: ({ save, retry }) => applySaveProjection(save, retry),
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
  if (await leaveController.mayLeave("close", finish, stay)) await finish();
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
// 与 resize 触发的 refreshDisplayEnvironment 幂等：同一次变化只推进一代。
listen("prod-display-change", () => {
  refreshDisplayEnvironment();
});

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
  skinSlot: current()?.skin ?? null,
  makeupSlot: current()?.makeup ?? null,
  filmStyle: current()?.film_style ?? null,
  developInfo: state.developInfo ?? null,
  document: current(),
  makeupRect: state.makeupRect ?? null,
  doc: state.doc,
  sourceSize: state.size ?? null,
});

// FIX07：首存后服务侧才按档库回填方案 ID／修订令牌；开图与每次确认后都从
// 权威状态刷新，避免出片票带着开图时的空身份被判 stale.variant。
async function refreshVariantIdentity() {
  try {
    const identity = await invoke("prod_variant_identity");
    if (identity?.variantId) state.variant = identity;
  } catch {
    // 无会话时保留既有身份，下一次确认会再取。
  }
}

const taskController = createTaskController({ document, invoke, status, fail });

const exportController = createExportController({
  document,
  invoke,
  listen,
  readExportContext: readEditorContext,
  status: (text) => status(text),
  clearError: () => clearError(),
  fail: (message) => fail(message),
  onDialogOpen: (dialog) => {
    const initial = dialog.querySelector('#export-scope-current') ?? dialog.querySelector('button, input');
    openTopLayer(dialog, initial);
    setTimeout(() => initial?.focus?.(), 0);
  },
  onDialogClose: () => {
    if (state.topLayer === document.getElementById("export-dialog")) closeTopLayer();
  },
  onBatchRefresh: (batch) => {
    if (!batch) return;
    // UI03 D4：接纳时固定批次的 ID→可读名称映射，供切图后回看仍按名可辨。
    for (const item of batch.items ?? []) {
      if (item.fileName) taskController.rememberName(item.photoId, item.fileName);
    }
    taskController.show({ kind: "export", batch, generation: taskController.generation() });
  },
});

// V3-09：预设与 LUT 两类试套共用单调意图序列，防止较新操作被旧回执覆盖。
const styleSharedIntent = createSharedIntent();

const styleController = createStyleController({
  document,
  sharedIntent: styleSharedIntent,
  invoke,
  readContext: readEditorContext,
  openItemDialog: (options) => openItemDialog(options),
  c10Candidates: () => c10Candidates(),
  publishViewport: () => publishViewport(),
  requestPreview: () => requestPreview(),
  status: (text) => status(text),
  clearError: () => clearError(),
  fail: (message) => fail(message),
  applyRevision: (out) => {
    state.revision = out.revision;
    state.editGeneration = out.renderGeneration;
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
  isTrialActive: () => Boolean(styleController.trialToken) || lutPanel.trialActive,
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
  isTrialActive: () => Boolean(styleController.trialToken) || Boolean(lutPanel?.trialActive),
  status: (text) => status(text),
  fail: (message) => fail(message),
  applyRevision: (out) => {
    state.doc = out.document;
    state.revision = out.revision;
    state.editGeneration = out.renderGeneration;
    syncControlsFrom(state.doc);
    void refreshVariantIdentity();
  },
  refreshStatus: () => refreshStatus(),
  refreshPanel: () => refreshPanel(),
  requestPreview: () => requestPreview(),
  fix02,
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
  rangeColor: document.getElementById("range-sample-color"),
  rangeLuma: document.getElementById("range-sample-luma"),
  rangeConfirm: document.getElementById("range-confirm"),
  rangeCancel: document.getElementById("range-cancel"),
  rangeHint: document.getElementById("range-hint"),
  hueWidth: document.getElementById("range-hue-width"),
  softness: document.getElementById("range-softness"),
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
});

/**
 * V3-11：从服务取蒙版权重覆盖预览（共享 CompiledMasks 求值器），贴到画布覆盖层。
 * 隐藏模式或没有源/会话时清空。请求序号守卫丢弃迟到回包。
 */
async function refreshMaskOverlay() {
  const mode = maskPanel.state.overlay;
  if (mode === "hidden" || !state.sourceId) {
    state.maskOverlay = null;
    drawOverlay();
    return;
  }
  const seq = ++state.maskOverlaySeq;
  try {
    const out = await invoke("prod_mask_overlay", {
      mode: mode === "grayscale" ? "gray" : "color",
      maskIndex: state.maskDrawTarget != null
        ? (state.manualMaskSegment?.masks ?? []).findIndex((m) => m.id === state.maskDrawTarget)
        : null,
    });
    if (seq !== state.maskOverlaySeq) return;
    state.maskOverlay = out && out.width ? out : null;
    drawOverlay();
  } catch {
    if (seq === state.maskOverlaySeq) { state.maskOverlay = null; drawOverlay(); }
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
      // 绘制模式开启时，选中蒙版即切换绘制目标。
      if (state.maskDrawTarget != null) state.maskDrawTarget = mask.id;
      renderMaskPanel();
    });
    row.append(label);
    // V3-11：选中蒙版展开组件列表（启停/组合/反选/删除）。
    if (mask.selected && mask.components.length) {
      const box = document.createElement("div");
      box.className = "mask-components";
      for (const comp of mask.components) {
        const line = document.createElement("div");
        line.className = "mask-component";
        line.dataset.componentId = String(comp.id);
        const info = document.createElement("span");
        info.textContent = `#${comp.id} ${comp.kind} · ${comp.blend}${comp.inverted ? " · 反选" : ""}${comp.enabled ? "" : " · 停用"}`;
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
  const selected = vm.masks.find((m) => m.selected);
  for (const el of [maskPanelEl.duplicate, maskPanelEl.delete, maskPanelEl.toggle, maskPanelEl.invert]) {
    if (el) el.disabled = !selected;
  }
  for (const btn of document.querySelectorAll("[data-overlay]")) {
    btn.dataset.active = btn.dataset.overlay === vm.overlay ? "1" : "0";
  }
  syncMaskDrawButton();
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
      if (state.maskDrawTarget === id) {
        state.maskDrawTarget = null;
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
  const on = state.maskDrawTarget != null;
  maskPanelEl.draw.setAttribute("aria-pressed", on ? "true" : "false");
  maskPanelEl.draw.textContent = on ? "退出蒙版绘制" : "在选中蒙版上绘制";
}
maskPanelEl.draw?.addEventListener("click", async () => {
  if (state.maskDrawTarget != null) {
    state.maskDrawTarget = null;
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
    state.maskDrawTarget = id;
    state.selectedRegionId = null;
    // 进入蒙版绘制时确保切到局部工具，画布手势才接管。
    if (state.tool !== "gradient") {
      state.tool = "gradient";
      await invalidateContext();
    }
  }
  syncMaskDrawButton();
  renderMaskPanel();
  drawOverlay();
  status(state.maskDrawTarget != null ? "蒙版绘制：画布绘制写入选中蒙版" : "已退出蒙版绘制，回到局部选区");
});
for (const btn of document.querySelectorAll("[data-overlay]")) {
  btn.addEventListener("click", () => {
    maskPanel.setOverlay(btn.dataset.overlay);
    renderMaskPanel();
    void refreshMaskOverlay();
  });
}

// V3-11：固定范围候选。取样点取显影底图中心（画布取色 AX 不稳定，按项目规则不自动化）；
// 确认时由面板控制器把范围组件（缺则新建）挂到选中蒙版。

async function requestRange(kind) {
  const maskId = maskPanel.state.selectedMaskId;
  if (maskId == null) {
    status("请先选择或新建蒙版");
    return;
  }
  const hueWidth = Number(maskPanelEl.hueWidth?.value) || 30;
  const softness = Number(maskPanelEl.softness?.value) || 10;
  const rule = kind === "luminance"
    ? { kind: "luminance", low: 0.2, high: 0.8, soft_low: 0.1, soft_high: 0.1 }
    : { kind: "color", sample_rgb: [0.5, 0.5, 0.5], hue_width: hueWidth, softness, chroma_gate: true };
  state.rangeKind = kind;
  const cand = await maskPanel.requestRange(rule);
  if (maskPanelEl.rangeConfirm) maskPanelEl.rangeConfirm.disabled = !cand;
  if (maskPanelEl.rangeCancel) maskPanelEl.rangeCancel.disabled = !cand;
  if (maskPanelEl.recompute) maskPanelEl.recompute.disabled = !cand;
  if (maskPanelEl.rangeHint) {
    maskPanelEl.rangeHint.hidden = !cand;
    maskPanelEl.rangeHint.textContent = cand
      ? (cand.near_gray_sample ? "样本接近灰色：建议改用亮度范围或换取样点。" : `候选已生成（${cand.width}×${cand.height}），可应用或取消。`)
      : "候选生成失败，请重试。";
  }
  // 取候选覆盖预览贴到画布，与「原覆盖」对照（权重由服务共享求值器生成）。
  await refreshRangeCandidateOverlay();
}

/** 取范围候选覆盖预览；rect 是源像素矩形，供画布按 S→设备映射。 */
async function refreshRangeCandidateOverlay() {
  try {
    const out = await invoke("prod_range_candidate_preview");
    state.rangeCandidateOverlay = out && out.width ? out : null;
    drawOverlay();
  } catch {
    state.rangeCandidateOverlay = null;
    drawOverlay();
  }
}

maskPanelEl.rangeColor?.addEventListener("click", () => { void requestRange("color"); });
maskPanelEl.rangeLuma?.addEventListener("click", () => { void requestRange("luminance"); });
// 改阈值先作废当前候选（不应用），再由「重算」用新阈值生成。
for (const el of [maskPanelEl.hueWidth, maskPanelEl.softness]) {
  el?.addEventListener("input", () => {
    maskPanel.cancelRange();
    state.rangeCandidateOverlay = null;
    if (maskPanelEl.rangeConfirm) maskPanelEl.rangeConfirm.disabled = true;
    if (maskPanelEl.rangeCancel) maskPanelEl.rangeCancel.disabled = true;
    if (maskPanelEl.recompute) maskPanelEl.recompute.disabled = true;
    if (maskPanelEl.rangeHint) { maskPanelEl.rangeHint.hidden = true; }
    drawOverlay();
  });
}
maskPanelEl.recompute?.addEventListener("click", () => {
  if (state.rangeKind) void requestRange(state.rangeKind);
});
maskPanelEl.rangeConfirm?.addEventListener("click", () => {
  const maskId = maskPanel.state.selectedMaskId;
  if (maskId == null) return;
  void maskPanel.confirmRange(maskId).then(async (id) => {
    if (maskPanelEl.rangeConfirm) maskPanelEl.rangeConfirm.disabled = true;
    if (maskPanelEl.rangeCancel) maskPanelEl.rangeCancel.disabled = true;
    if (maskPanelEl.recompute) maskPanelEl.recompute.disabled = true;
    if (maskPanelEl.rangeHint) maskPanelEl.rangeHint.hidden = true;
    state.rangeCandidateOverlay = null;
    // 「应用候选」是离散编辑：段替换落在草稿后提交成确认基线，落档存档。
    if (id) {
      try {
        const out = await invoke("prod_commit_draft");
        if (out?.document) {
          state.doc = out.document;
          state.draft = null;
          state.revision = out.revision ?? state.revision;
          state.manualMaskSegment = out.document.manual_masks
            ? structuredClone(out.document.manual_masks) : state.manualMaskSegment;
        }
      } catch { /* 提交失败由状态栏呈现，段仍在草稿 */ }
    }
    if (id) status(`范围已应用：${id}`);
    drawOverlay();
    renderMaskPanel();
  });
});
maskPanelEl.rangeCancel?.addEventListener("click", () => {
  maskPanel.cancelRange();
  if (maskPanelEl.rangeConfirm) maskPanelEl.rangeConfirm.disabled = true;
  if (maskPanelEl.rangeCancel) maskPanelEl.rangeCancel.disabled = true;
  if (maskPanelEl.recompute) maskPanelEl.recompute.disabled = true;
  if (maskPanelEl.rangeHint) maskPanelEl.rangeHint.hidden = true;
  state.rangeCandidateOverlay = null;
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

function renderLayers() {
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

const lutPanel = createLutPanel({
  document,
  invoke,
  sharedIntent: styleSharedIntent,
  readContext: readEditorContext,
  beforeTrial: () => filmController.discardDraft(),
  status: (text) => status(text),
  clearError: () => clearError(),
  fail: (message) => fail(message),
  applyRevision: (out) => {
    state.revision = out.revision;
    state.editGeneration = out.renderGeneration;
    void refreshVariantIdentity();
  },
  requestPreview: () => requestPreview(),
  refreshStatus: () => refreshStatus(),
});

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

// ---- FIX02 只观测探针：与成像共用一个单调时钟，fire-and-forget，不串行阻塞调度 ----
// detail 只写身份、序号与计数，不写像素、路径；像素是否变化由下面的固定区摘要表达。
let fix02LastInputT = 0;
let fix02OverlayPending = 0;

function fix02(event, fields = {}) {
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

const overlayRenderer = createOverlayRenderer({
  canvas: overlay,
  ctx: octx,
  drawMaskOverlay: (ctx, overlay, mode) => {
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
  if (state.maskDrawTarget == null) return null;
  // 优先用前端权威镜像（服务隐式草稿可能被切工具取消）；文档投影仅作兜底。
  const seg = state.manualMaskSegment ?? (doc ?? current())?.manual_masks;
  const mask = (seg?.masks ?? []).find((m) => m.id === state.maskDrawTarget);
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
  if (state.maskDrawTarget == null) return regionPatch(region);
  const base = state.manualMaskSegment ?? current()?.manual_masks ?? { version: 1, masks: [] };
  const applied = applyRegionToSegment(base, state.maskDrawTarget, region, region.id);
  if (!applied) return null;
  // 每次提交同步镜像：后续 pointermove 基于最新组件追加/更新，松手整段一致。
  state.manualMaskSegment = applied.segment;
  void refreshMaskOverlay();
  return maskPatch(applied.segment);
}

/** 为当前绘制目标分配组件/选区 ID：蒙版目标用段内组件 ID，否则用旧局部区 ID。 */
function drawRegionId(doc) {
  if (state.maskDrawTarget != null) {
    const seg = state.manualMaskSegment ?? doc?.manual_masks;
    const mask = (seg?.masks ?? []).find((m) => m.id === state.maskDrawTarget);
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
    if (row) row.dataset.modified = value === 0 ? "0" : "1";
  }
}

/** 「前／后」是开关态：文案与按下态一起回显。 */
function syncCompareButton() {
  const button = document.getElementById("compare");
  button.textContent = state.compare ? "看「后」" : "看「前」";
  button.dataset.active = state.compare ? "1" : "0";
}

function syncControlsFrom(doc) {
  const global = doc?.global ?? {};
  if (state.panel) {
    const values = {};
    for (const group of state.panelModel.groups) {
      for (const item of group.items) {
        values[item.key] = paramNumber(global[item.key]);
      }
    }
    state.panel.setValues(values);
  }
  state.curveEditor?.setDocument(doc);
  state.colorMixPanel?.setDocument(doc);
  state.lightColorControls?.setDocument(doc);
  syncSliderVisuals();
  applyEditLock(doc);
  syncCropBar(doc);
  syncLocalPanel(doc);
  syncRepairPanel(doc);
  filmController?.syncFromContext();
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
  const previous = state.tool;
  const active = document.activeElement;
  if (styleController.isOpen) await styleController.closeStyleBrowser();
  // V3-07：离开裁剪工具时，未完成的构图草稿按"放弃"处理（R1：切工具须先有草稿决策；
  // 这里先落定再让 invalidateContext 冻结上下文，避免旧守门把活跃手势直接清掉）。
  if (previous === "crop" && state.cropDraft) await abandonCropDraft();
  await invalidateContext();
  state.tool = tool;
  if (tool === "crop" && !state.cropDraft) enterCropDraft();
  exitLevelMode();
  state.lastFrameSeq = 0;
  stageWrap.dataset.tool = tool;
  syncToolTabActive(tool);
  const home = document.getElementById("panel-home");
  const toolPane = document.getElementById("panel-tool");
  const inTool = tool !== "view";
  // 只在离开全图栏时记位置；专用栏始终从顶部进入，返回同一调整子模式再接续。
  if (previous === "view" && inTool) state.panelScrollTop = panelEl.scrollTop;
  home.hidden = inTool;
  toolPane.hidden = !inTool;
  cropControlsEl.hidden = tool !== "crop";
  localControlsEl.hidden = tool !== "gradient";
  repairControlsEl.hidden = tool !== "repair";
  panelEl.scrollTop = !inTool ? state.panelScrollTop : 0;
  // 焦点：已有可见导航焦点不抢；被隐藏的「返回调整」交还给顶栏「调整」。
  const hiddenActive = active && active !== document.body
    && (active.hidden || active.closest?.("[hidden]"));
  if (hiddenActive) {
    const target = active === toolBackBtn
      ? document.querySelector('[data-tool-tab="view"]')
      : document.querySelector(`[data-tool-tab="${tool}"]`);
    if (target && !target.hidden) target.focus({ preventScroll: true });
  }
  // 裁剪工具契约是整图 G 视图：适窗/100% 与它冲突，禁用而不是点了没反应
  for (const btn of document.querySelectorAll("[data-view-tab]")) {
    btn.disabled = tool === "crop";
  }
  syncControlsFrom(current());
  await requestPreview();
}

/** 视图切换：画布边缘适窗/100%。同值点击也刷新——工具视图（如裁剪的棋盘格示意）
    占着画面时，用户点「适窗」的期待是回到成片视图，不能因为状态相同而静默无动作。
    取景变化同样是新的编辑上下文（C07 D4）。 */
async function setView(view) {
  // V3-07：裁剪工具下仅「检查成片」才允许切适窗/100%；改框时视图切换禁用。
  if (state.tool === "crop" && !state.checkingFinal) return;
  // 检查成片只是观察方式，不推进编辑上下文、不打断构图草稿手势。
  if (!(state.tool === "crop" && state.checkingFinal)) await invalidateContext();
  state.view = view;
  // V3-03/2.1：切到固定档时同步 zoom 读数；从 custom 回 fit/100% 保留 pan 作为查看中心。
  if (view === "full100") state.zoom = 1;
  else if (view === "fit" && state.geometryReport?.after) {
    const vp = resizeSurfaces();
    state.zoom = computeFitZoom(outputSize(state.geometryReport.after), vp);
  }
  syncViewTabs();
  state.lastFrameSeq = 0;
  clearError();
  await requestPreview();
}

function syncViewTabs() {
  for (const btn of document.querySelectorAll("[data-view-tab]")) {
    btn.dataset.active = btn.dataset.viewTab === state.view ? "1" : "0";
  }
  const zoomEl = document.getElementById("zoom-input");
  if (zoomEl && document.activeElement !== zoomEl) {
    zoomEl.value = `${Math.round(state.zoom * 100)}%`;
  }
}

/** V3-03/2.1：设置中间倍率（view=custom），以画布中心或指针为锚点保持成片位置。 */
async function setZoom(nextZoom, anchor = null) {
  if (state.tool === "crop" || !state.sourceId) return;
  const composition = state.geometryReport?.after;
  if (!composition) return;
  const vp = resizeSurfaces();
  const output = outputSize(composition);
  const minZ = computeFitZoom(output, vp);
  const z = clampZoom(nextZoom, minZ);
  const before = state.zoom;
  // 从 fit 进入时 pan 可能是整幅左上(0,0)，先把可见中心对到画布中心再缩放。
  const pan = state.view === "fit"
    ? { x: Math.max(0, (output.width - vp.width / Math.max(before, minZ)) / 2),
        y: Math.max(0, (output.height - vp.height / Math.max(before, minZ)) / 2) }
    : state.pan;
  const next = panAfterZoom(pan, before, z, vp, anchor);
  state.pan = next;
  state.zoom = z;
  state.view = "custom";
  syncViewTabs();
  state.lastFrameSeq = 0;
  await requestPreview();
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
  if (panelExpand) panelExpand.hidden = !l.panelCollapsed;
  if (stripExpand) stripExpand.hidden = !l.stripCollapsed || !state.workspaceState;
  const focusBtn = document.getElementById("focus-toggle");
  if (focusBtn) {
    focusBtn.setAttribute("aria-pressed", l.focus ? "true" : "false");
    focusBtn.textContent = l.focus ? "退出专注" : "专注";
    // aria-label 必须与可见文字同步，否则 AX 读到的还是旧标签（可访问性 + 自动化契约）。
    focusBtn.setAttribute("aria-label", l.focus ? "退出专注" : "专注查看");
    focusBtn.title = l.focus ? "退出专注查看" : "专注查看（隐藏面板，保留退出入口）";
  }
}

function toggleFocus() {
  const wasFocus = state.layout.focus;
  state.layout = wasFocus
    ? exitFocus(state.layout, window.innerWidth)
    : enterFocus(state.layout);
  applyLayout();
  status(wasFocus ? "已退出专注查看" : "专注查看：按「退出专注」或点顶栏返回");
  // 画布尺寸可能因侧栏收放变化，重取帧（保留 pan/zoom 查看中心）。
  void requestPreview();
}

function onLayoutResize() {
  const next = applyNarrowRules(state.layout, window.innerWidth);
  if (next.panelCollapsed !== state.layout.panelCollapsed
      || next.stripCollapsed !== state.layout.stripCollapsed) {
    state.layout = next;
    applyLayout();
    void requestPreview();
  }
}

// ---- V3-03/1.3：⌘K 工具查找 ----
let findCatalog = null;
let findResults = [];
let findIndex = 0;

function ensureFindCatalog() {
  if (findCatalog) return findCatalog;
  const model = state.panelModel ?? null;
  findCatalog = [...buildCatalog(model), ...toolEntries()];
  return findCatalog;
}

function openFind() {
  const dialog = document.getElementById("find-dialog");
  const input = document.getElementById("find-input");
  if (!dialog || !input) return;
  dialog.hidden = false;
  document.body.dataset.modal = "1";
  ensureFindCatalog();
  input.value = "";
  renderFindResults("");
  input.focus();
}

function closeFind() {
  const dialog = document.getElementById("find-dialog");
  if (!dialog) return;
  dialog.hidden = true;
  document.body.dataset.modal = "0";
  document.getElementById("find-input")?.blur();
}

/** V3-08：配置工具定位快捷键。系统保留键与已占用组合拒绝，保留既有命令。 */
function configureToolShortcut(toolId) {
  const reserved = ["⌘K", "⌘Z", "⌘⇧Z", "⌘Y", "⌘S", "⌘O", "⌘P", "⌘0", "⌘1", "⌘2"];
  const currentCombo = state.toolPrefs.shortcuts[toolId];
  const occupied = Object.entries(state.toolPrefs.shortcuts)
    .filter(([id]) => id !== toolId)
    .map(([, combo]) => combo);
  const hint = currentCombo
    ? `当前：${currentCombo}。输入新组合，或输入「清除」解除绑定。`
    : "输入快捷键组合（如 ⌥1）。保留 ⌘K / 撤销等系统命令。";
  const answer = window.prompt?.(`${toolId} 定位快捷键\n${hint}`, currentCombo ?? "");
  if (answer === null) return;
  const text = String(answer).trim();
  if (text === "清除" || text === "") {
    state.toolPrefs = clearShortcut(state.toolPrefs, toolId);
    saveToolPrefs();
    status("已清除该工具快捷键");
    renderFindResults(document.getElementById("find-input")?.value ?? "");
    return;
  }
  const result = bindShortcut(state.toolPrefs, toolId, text, [...reserved, ...occupied]);
  if (!result.ok) {
    status(result.reason === "conflict" ? "组合已被占用或属系统命令，请先解除" : "快捷键无效");
    return;
  }
  state.toolPrefs = result.prefs;
  saveToolPrefs();
  status(`已绑定 ${text}`);
  renderFindResults(document.getElementById("find-input")?.value ?? "");
}

function renderFindResults(query) {
  const list = document.getElementById("find-results");
  if (!list) return;
  findResults = searchCatalog(ensureFindCatalog(), query);
  findIndex = 0;
  list.replaceChildren();
  // V3-08：已调整从当前确认文档推导（只展示，不改文档）。默认值取面板规格。
  const specDefaults = new Map(
    (state.panelModel?.groups ?? []).flatMap((g) => g.items).map((it) => [it.key, it.default ?? 0]),
  );
  const adjusted = new Set(adjustedKeys(current(), (key, value) =>
    Number(value) === Number(specDefaults.get(key) ?? 0),
  ).map((e) => e.key));
  for (let i = 0; i < findResults.length; i += 1) {
    const entry = findResults[i];
    const row = document.createElement("button");
    row.type = "button";
    // 保留 button 原生可访问语义（Android/WebView 下 role=option 会被读成 StaticText），
    // 用 aria-selected 表达选中态，listbox 语义由容器承担。
    row.setAttribute("aria-selected", i === 0 ? "true" : "false");
    row.dataset.findIndex = String(i);
    row.dataset.active = i === 0 ? "1" : "0";
    const scope = entry.scope === "local" ? "局部" : "全局";
    const toolId = entry.key;
    const isFav = state.toolPrefs.favorites.includes(toolId);
    const shortcut = state.toolPrefs.shortcuts[toolId] ? ` [${state.toolPrefs.shortcuts[toolId]}]` : "";
    const adjustedMark = adjusted.has(entry.key) ? " · 已调整" : "";
    row.textContent = `${isFav ? "★ " : ""}${entry.label} · ${scope}${entry.groupTitle ? ` · ${entry.groupTitle}` : ""}${adjustedMark}${shortcut}`;
    row.addEventListener("click", () => {
      // 真实操作才推进最近；查询/悬停不写入。
      state.toolPrefs = pushRecent(state.toolPrefs, toolId);
      saveToolPrefs();
      selectFindResult(i);
    });
    // 常用固定按钮（独立小按钮，冒泡阻止，不触发定位）。
    const star = document.createElement("span");
    star.className = "find-fav";
    star.textContent = isFav ? "★" : "☆";
    star.setAttribute("role", "button");
    star.setAttribute("aria-label", isFav ? "取消常用" : "固定为常用");
    star.addEventListener("click", (e) => {
      e.stopPropagation();
      state.toolPrefs = toggleFavorite(state.toolPrefs, toolId);
      saveToolPrefs();
      renderFindResults(query);
    });
    // 快捷键配置：只给光色类工具开放，冲突请用户先解除已有绑定。
    if (toolId.startsWith("light.") || entry.group === "light") {
      const keyBtn = document.createElement("span");
      keyBtn.className = "find-key";
      keyBtn.textContent = "⌨";
      keyBtn.setAttribute("role", "button");
      keyBtn.setAttribute("aria-label", state.toolPrefs.shortcuts[toolId] ? "修改快捷键" : "设置快捷键");
      keyBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        configureToolShortcut(toolId);
      });
      row.appendChild(keyBtn);
    }
    list.appendChild(row);
  }
  if (!findResults.length) {
    const empty = document.createElement("p");
    empty.className = "find-empty";
    empty.textContent = "没有匹配的工具";
    list.appendChild(empty);
  }
}

function moveFindSelection(delta) {
  if (!findResults.length) return;
  findIndex = (findIndex + delta + findResults.length) % findResults.length;
  const list = document.getElementById("find-results");
  list?.querySelectorAll("[data-find-index]").forEach((el) => {
    const active = Number(el.dataset.findIndex) === findIndex;
    el.dataset.active = active ? "1" : "0";
    el.setAttribute("aria-selected", active ? "true" : "false");
  });
  list?.children[findIndex]?.scrollIntoView?.({ block: "nearest" });
}

/**
 * V3-08/R1：查找定位若发生在裁剪草稿未确认时，先给「完成/放弃/继续编辑」决策。
 * 返回 true 表示可以继续定位；"继续编辑"保留草稿与焦点并取消本次定位。
 */
function resolveCropBeforeLocate() {
  if (state.tool !== "crop" || !state.cropDraft) return Promise.resolve(true);
  return new Promise((resolve) => {
    const dialog = document.getElementById("crop-leave-dialog");
    const finish = document.getElementById("crop-leave-finish");
    const discard = document.getElementById("crop-leave-discard");
    const stay = document.getElementById("crop-leave-stay");
    const settle = (decision) => {
      dialog?.close();
      finish?.removeEventListener("click", onFinish);
      discard?.removeEventListener("click", onDiscard);
      stay?.removeEventListener("click", onStay);
      resolve(decision);
    };
    const onFinish = () => {
      document.getElementById("crop-done")?.click();
      settle(true);
    };
    const onDiscard = () => {
      document.getElementById("crop-cancel")?.click();
      settle(true);
    };
    const onStay = () => settle(false);
    finish?.addEventListener("click", onFinish);
    discard?.addEventListener("click", onDiscard);
    stay?.addEventListener("click", onStay);
    if (dialog?.showModal) dialog.showModal();
    else resolve(true); // 无 dialog 支持时不阻塞定位
  });
}

/** 选中结果：只展开/滚动/聚焦控件，不应用任何效果（design 1.3）。 */
async function selectFindResult(index) {
  const entry = findResults[index];
  if (!entry) return;
  const loc = locateResult(entry);
  if (!loc) return;
  closeFind();
  if (!(await resolveCropBeforeLocate())) return;
  if (loc.kind === "tool") {
    if (loc.tool === "colorInfo") {
      document.getElementById("color-info-open")?.click();
    } else if (loc.tool === "style") {
      document.getElementById("panel-mode-style")?.click();
    } else if (loc.tool === "lightColor") {
      // V3-08：展开「分级与黑白」折叠组，滚动聚焦（只定位不写值）。
      void setTool("view").then(() => {
        document.getElementById("panel-mode-adjust")?.click();
        if (lightColorFold) lightColorFold.open = true;
        requestAnimationFrame(() => {
          const target = loc.key?.startsWith?.("light.mono")
            ? document.getElementById("lc-mono-switch")
            : lightColorSlot?.querySelector("input:not([disabled])");
          lightColorFold?.scrollIntoView?.({ block: "center" });
          target?.focus?.({ preventScroll: true });
        });
      });
    } else if (loc.tool === "rawDevelop") {
      // V3-04：切回调整模式、展开右栏，滚动到显影面板（只定位不写值）。
      void setTool("view").then(() => {
        document.getElementById("panel-mode-adjust")?.click();
        if (state.layout.panelCollapsed) {
          state.layout = togglePanel(state.layout);
          applyLayout();
        }
        requestAnimationFrame(() => {
          const box = document.getElementById("raw-develop-box");
          box?.scrollIntoView?.({ block: "center" });
          box?.querySelector("input:not([disabled])")?.focus?.({ preventScroll: true });
        });
      });
    } else {
      void setTool(loc.tool);
    }
    return;
  }
  // 滑杆/圆盘：确保在调整模式、必要时退出工具页，再按作用域定位控件（只定位不写值）。
  // V3-08/R1：局部项走局部面板与 [data-local-param]，不被同名全局控件截获。
  void setTool("view").then(() => {
    document.getElementById("panel-mode-adjust")?.click();
    if (state.layout.panelCollapsed) {
      state.layout = togglePanel(state.layout);
      applyLayout();
    }
    const panel = document.getElementById("panel");
    if (!panel) return;
    let target;
    if (loc.scope === "local") {
      // 局部曝光需要已有选区；没有就进入局部工具并展示选择入口，不写任何值。
      if (!selectedRegion()) {
        document.querySelector('[data-local-tool="gradient"]')?.click();
        requestAnimationFrame(() => {
          localParamsEl?.scrollIntoView?.({ block: "center" });
        });
        status("先建立一个局部选区，再调整局部参数");
        return;
      }
      target = panel.querySelector(`[data-local-param="${loc.key}"]`);
    } else {
      target = panel.querySelector(`[data-param="${loc.key}"]`)
        ?? (loc.axis ? panel.querySelector(`[data-disc]`) : null);
    }
    requestAnimationFrame(() => {
      target?.scrollIntoView?.({ block: "center" });
      target?.focus?.({ preventScroll: true });
    });
  });
}

/** 构图工具条：角度值始终从候选文档回读（不另存一份）；可用性由锁与工具态共同决定。 */
function syncCropBar(doc) {
  // V3-07：草稿期间控件回显草稿候选；否则回显确认文档。
  const draft = state.cropDraft?.candidate;
  const target = doc ?? current();
  const tenths = draft ? draft.framing.angleTenths : framingOf(target).angleTenths;
  if (document.activeElement !== angleEl) angleEl.value = (tenths / 10).toFixed(1);
  const extras = draft?.frameExtras ?? normalizeDocExtras(target);
  const active = document.activeElement;
  const put = (id, value) => {
    const el = document.getElementById(id);
    if (el && active !== el) el.value = String(value);
  };
  if (extras) {
    put("persp-p", extras.perspectivePMilli ?? 0);
    put("persp-q", extras.perspectiveQMilli ?? 0);
    put("geo-aspect", extras.aspectMilli ?? 1000);
    put("geo-zoom", extras.zoomMilli ?? 1000);
    put("geo-offset-x", extras.offsetXMilli ?? 0);
    put("geo-offset-y", extras.offsetYMilli ?? 0);
    put("blank-policy", extras.blank ?? "crop");
  }
  const locked = state.compare || state.serviceFrozen;
  for (const id of [
    "rotate-left", "rotate-right", "level", "crop-reset", "crop-cancel", "clear-crop",
    "flip-h", "flip-v", "persp-p", "persp-q", "geo-aspect", "geo-zoom",
    "geo-offset-x", "geo-offset-y", "blank-policy", "check-final", "crop-done",
  ]) {
    const el = document.getElementById(id);
    if (el) el.disabled = locked;
  }
  angleEl.disabled = locked;
  aspectEl.disabled = locked;
  levelBtn.textContent = state.levelling ? "拉水平中…（在画面上画一条水平线）" : "拉水平";
  document.body.dataset.levelling = state.levelling ? "1" : "0";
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
  const req = cropComposeRequest(state.cropDraft, op.kind, {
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
  clearError();
  // 草稿旧编辑上下文与在途手势保持稳定：几何变化仍落在同一手势里。
  state.cropDraft = applyComposeResult(state.cropDraft, out);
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

/** 进裁剪工具时建立构图草稿；离开时（完成/取消/切工具）清掉。 */
function enterCropDraft() {
  state.cropDraft = createCropDraft(current());
  state.checkingFinal = false;
}

/** 完成整次构图：一次确认（手势只提交一次），随后退出草稿态。 */
async function completeCropDraft() {
  if (!state.cropDraft) return;
  const changed = cropDraftChanged(state.cropDraft);
  state.cropDraft = null;
  state.checkingFinal = false;
  if (!changed) {
    // 没有实际变化：取消多余的空手势，回到确认文档。
    await cancelGesture().catch(() => {});
    return;
  }
  await finishGesture();
}

/** 取消整份构图草稿：恢复基线取景。 */
async function abandonCropDraft() {
  if (!state.cropDraft) return;
  state.cropDraft = null;
  state.checkingFinal = false;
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
    await composeAndApply(op);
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
  if (state.cropDraft) await completeCropDraft();
  state.paintedEdit = null;
  state.warpStroke = null;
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
  lutPanel.resetTrial();
  state.localDrag = null;
  state.pendingPointer = null;
  // V3-01 / R1：若刚松手、确认仍在途，先等末值落档再清理上下文。
  // 落档后 commitGesture 已清空 state.gesture，下面的 cancelGesture 变成 no-op，
  // 不会把这次确认当取消 discard。拖动中（未松手）不登记守卫，仍是即时取消。
  await settleGuard.beforeContextChange();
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
  syncAutoPanel();
  skinController.setVisible(state.tool === "gradient" && state.localTool === "skin");
  makeupController.setVisible(state.tool === "gradient" && state.localTool === "makeup");
  const warpMode = state.tool === "gradient" && ["warp", "liquify"].includes(state.localTool)
    ? state.localTool : null;
  warpController.setMode(warpMode);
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
  };
  localHintEl.textContent = hints[state.localTool];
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
}

// ---- C14 人物候选：检测、点选与确认只走服务，不上传蒙版样点 ----

function syncPersonPanel() {
  const locked = state.compare || state.serviceFrozen;
  const candidate = state.person.candidates[0] ?? null;
  personDetectEl.disabled = locked;
  personApplyEl.disabled = locked || !candidate;
  if (!candidate) {
    personCandidatesEl.replaceChildren();
  } else {
    const row = document.createElement("div");
    row.className = "person-candidate";
    row.textContent = `已找到单人覆盖 · ${Math.round(candidate.coverage * 100)}%`;
    personCandidatesEl.replaceChildren(row);
  }
  personStatusEl.textContent =
    state.person.status || "检测在设备上离线进行；查看覆盖后点「应用」才会改动照片。";
}

async function detectPerson() {
  const activation = state.activationId;
  personDetectEl.disabled = true;
  personStatusEl.textContent = "正在本机检测人物候选…";
  try {
    const detected = await invoke("prod_person_detect", { activation });
    if (activation !== state.activationId) return;
    const candidates = detected?.candidates ?? [];
    state.person = {
      candidates,
      handle: candidates.length === 1 ? candidates[0].handle : null,
      status: candidates.length === 1
        ? "已找到唯一人物覆盖；查看后点「应用」。"
        : "没有可确认的单人覆盖；手工局部工具仍可使用。",
    };
    syncPersonPanel();
    drawOverlay();
  } catch (error) {
    if (activation !== state.activationId) return;
    const code = String(error?.message ?? error ?? "");
    const messages = {
      "person.no_person": "没有检出人物；可用手工局部工具。",
      "person.multiple_people": "这张照片检出多个人；首版只支持单人照，不自动挑人。",
      "person.invalid_mask": "人物覆盖不可用；请换一张更清晰的单人照或重试。",
      "person.provider_unavailable": "当前系统不支持离线人物检测；手工局部工具仍可用。",
    };
    state.person = { candidates: [], handle: null, status: messages[code] ?? code };
    syncPersonPanel();
  } finally {
    if (activation === state.activationId) personDetectEl.disabled = state.compare || state.serviceFrozen;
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

const autoController = createAutoMaskController({
  invoke,
  current,
  status: (text) => status(text),
  applyPatches: (patches, options) => applyPatches(patches, options),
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

async function detectAuto() {
  const kind = state.localTool;
  if (!isAutoKind(kind)) return;
  autoController.setKind(kind);
  status(`${kind === "subject" ? "主体" : "天空"}识别在本机进行…`);
  await autoController.detect(kind);
  syncAutoPanel();
}

async function applyAuto(replace) {
  const confirmed = await autoController.apply(replace);
  if (!confirmed) return;
  state.revision = confirmed.revision;
  state.doc = await invoke("prod_document");
  state.draft = null;
  state.selectedRegionId = confirmed.region_id;
  syncLocalPanel(current());
  scheduleOverlay();
  requestPreview();
}

function syncAutoPanel() {
  const visible = state.tool === "gradient" && isAutoKind(state.localTool);
  autoControlsEl.hidden = !visible;
  if (!visible) return;
  const kind = state.localTool;
  autoController.setKind(kind);
  const candidate = autoController.candidate();
  const existing = autoController.existingRegion();
  const locked = state.compare || state.serviceFrozen;
  autoDetectEl.disabled = locked;
  autoDetectEl.textContent = kind === "subject" ? "识别主体" : "识别天空";
  autoApplyEl.disabled = locked || !candidate || Boolean(existing);
  autoReplaceEl.disabled = locked || !candidate || !existing;
  autoCancelEl.disabled = locked || !candidate;
  autoInvertEl.disabled = locked || !existing;
  paintCandidatePreview(autoPreviewEl, candidate);
  autoStatusEl.textContent = autoController.message();
  brushControlsEl.hidden = !existing;
  void refreshAutoStatus(kind);
}

autoDetectEl.addEventListener("click", () => detectAuto().catch((error) => fail(error?.message || String(error))));
autoApplyEl.addEventListener("click", () => applyAuto(false).catch((error) => fail(error?.message || String(error))));
autoReplaceEl.addEventListener("click", () => applyAuto(true).catch((error) => fail(error?.message || String(error))));
autoCancelEl.addEventListener("click", () => { autoController.cancel(); syncAutoPanel(); });
autoInvertEl.addEventListener("click", () => autoController.invert()
  .then(() => { syncLocalPanel(current()); requestPreview(); })
  .catch((error) => fail(error?.message || String(error))));

personDetectEl.addEventListener("click", detectPerson);
personApplyEl.addEventListener("click", applyPerson);

// ---- C08 修补工具：标记、选中、半径与删除；几何一律存 S 坐标 ----

/** 当前选中的修补点（没有则 `null`）。 */
function selectedSpot(doc) {
  const spots = repairSpots(doc ?? current());
  return spots.find((spot) => spot.id === state.repair.selectedId) ?? null;
}

/** 选中一个修补点；只改界面状态，不产生修订。 */
function selectSpot(id) {
  state.repair.selectedId = id;
  syncRepairPanel(current());
  drawOverlay();
}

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
  const radius = spot ? clampRadius(spot.radius) : state.repair.radius;
  if (document.activeElement !== repairRadiusEl) {
    repairRadiusEl.value = String(radius);
  }
  repairRadiusOut.textContent = String(radius);
  repairRadiusEl.disabled = locked;
  repairDeleteBtn.disabled = locked || !spot;
  repairHintEl.textContent = spot
    ? `已选 #${spot.id}：拖动标记可移点，右侧改半径，删除按钮移除该点。`
    : "在画面上点击瑕疵落点；点已有标记可选中并拖动。";
  // V3-12：同步四种工具、取样修复列表与选中项控件。
  syncSampledRepairPanel(target);
}

/** 半径改动：选中点改该点，否则改下一个点的默认值。 */
async function applyRepairRadius(value) {
  const radius = clampRadius(value);
  state.repair.radius = radius;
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

repairRadiusEl.addEventListener("input", () => {
  repairRadiusOut.textContent = String(clampRadius(Number(repairRadiusEl.value)));
});
repairRadiusEl.addEventListener("change", async () => {
  try {
    await applyRepairRadius(Number(repairRadiusEl.value));
  } catch (error) {
    fail(error?.message || String(error));
  }
});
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
          syncRepairPanel(current());
        });
        return button;
      }),
    );
  }
  const selected = selectedSampledItem(doc ?? current());
  const editable = Boolean(selected && selected.entry !== "legacy" && !state.compare && !state.serviceFrozen);
  if (sampledStrengthEl && document.activeElement !== sampledStrengthEl) {
    sampledStrengthEl.value = String(Math.round(clampStrength(selected?.strength ?? sr.strength) * 100));
  }
  if (sampledStrengthOut) {
    sampledStrengthOut.textContent = `${Math.round(clampStrength(selected?.strength ?? sr.strength) * 100)}%`;
  }
  if (sampledToggleBtn) sampledToggleBtn.disabled = !editable;
  if (sampledDeleteBtn) sampledDeleteBtn.disabled = !editable;
  if (sampledStrengthEl) sampledStrengthEl.disabled = !editable;
}

/** 选中工具：只改界面状态，不修改照片；更新提示语。 */
function selectRepairTool(kind) {
  if (!TOOL_KINDS[kind]) return;
  state.sampledRepair.tool = kind;
  const hints = {
    point: "在瑕疵上点一下：默认就近选源，可先指定来源。",
    brush: "沿杂线绘制：一笔共用一个取样偏移，松手确认。",
    clone: "先指定取样点（或按住 Option 点取），再绘制；下一笔沿用偏移。",
    area: "套索圈选或从「局部」借蒙版，拖动副轮廓取样后应用。",
  };
  if (repairHintEl) repairHintEl.textContent = hints[kind];
  syncRepairPanel(current());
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

if (sampledStrengthEl) {
  sampledStrengthEl.addEventListener("input", () => {
    if (sampledStrengthOut) sampledStrengthOut.textContent = `${sampledStrengthEl.value}%`;
  });
  sampledStrengthEl.addEventListener("change", async () => {
    try {
      await applySampledStrength(Number(sampledStrengthEl.value));
    } catch (error) {
      fail(error?.message || String(error));
    }
  });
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
if (sampledDeleteBtn) {
  sampledDeleteBtn.addEventListener("click", async () => {
    try {
      await deleteSelectedSampled();
    } catch (error) {
      fail(error?.message || String(error));
    }
  });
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

for (const btn of document.querySelectorAll("[data-local-tool]")) {
  btn.addEventListener("click", () => {
    if (state.localTool === btn.dataset.localTool) return;
    state.localTool = btn.dataset.localTool;
    invalidateContext()
      .then(() => {
        syncLocalPanel(current());
        drawOverlay();
        return requestPreview();
      })
      .catch((error) => fail(error?.message || String(error)));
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

function setSave(save) {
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
  if (savePending(save.state)) watchSave();
}

/** UI04：保存区只认同一快照的投影；没有有效失败凭据就不显示就地动作。 */
function applySaveProjection(save, retry) {
  if (save) setSave(save);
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

function resizeSurfaces() {
  return resizeFrameSurfaces(canvas, overlay, window.devicePixelRatio || 1);
}

function decodeFrame(buf) {
  return decodeFrameBuffer(buf, canvas);
}

/** V3-03/3.4：发起取帧时固定的送显目标与显示代次（主画布与比较帧共用）。 */
function displayReqFields() {
  const snap = state.displayMode.snapshot();
  return { displayTarget: snap.target, displayGeneration: snap.generation };
}

/**
 * V3-03/3.4：窗口环境变化时用可控事件补测显示链路。
 * 像素比例变化（换到不同缩放的屏幕 / 系统改分辨率）视作环境变化，强制推进代次；
 * 仅窗口尺寸变化不推进代次（那只是取景变化，交给正常的重新取帧）。
 * 无广色域屏时 probe 判不可用 → 回退 sRGB，画面与旧行为一致。
 */
let lastDevicePixelRatio = window.devicePixelRatio || 1;
function refreshDisplayEnvironment() {
  const dpr = window.devicePixelRatio || 1;
  const scaleChanged = dpr !== lastDevicePixelRatio;
  const probe = probeDisplayP3(() => document.createElement("canvas"));
  const target = chooseDisplayTarget(probe);
  const changed = state.displayMode.onEnvironmentChange(target, scaleChanged);
  lastDevicePixelRatio = dpr;
  if (!changed) return;
  // 环境代次推进后旧帧一律作废，按新目标/代次重取主图与各比较视图。
  ensureCanvasColorSpace(state.displayMode.target);
  requestPreview().catch(() => {});
  refreshCompareFrames().catch(() => {});
  if (state.split.active) refreshSplitFrames().catch(() => {});
}

/** 按送显目标确保主画布上下文色域匹配；返回是否重建过。 */
function ensureCanvasColorSpace(target) {
  const wanted = target === "display-p3" ? "display-p3" : DISPLAY_SRGB;
  if (ctx && ctx.canvas === canvas && ctx.getContextAttributes?.().colorSpace === wanted) {
    return false;
  }
  ctx = canvas.getContext("2d", { alpha: false, colorSpace: wanted });
  return true;
}

function frameDigest() {
  return digestFrame(canvas, ctx);
}

async function recordFrontend(event, sourceId, seq, micros, detail) {
  await recordFrontendEvent(invoke, event, sourceId, seq, micros, detail);
}

/** 当前视图的目标模式与网格：适窗／100%／看「前」／整图工具视图。 */
function currentViewport() {
  const vp = resizeSurfaces();
  return {
    width: vp.width,
    height: vp.height,
    dprMilli: vp.dprMilli,
    panX: Math.round(state.pan.x),
    panY: Math.round(state.pan.y),
  };
}

function viewportKey(viewport) {
  return [
    viewport.width,
    viewport.height,
    viewport.dprMilli,
    viewport.panX,
    viewport.panY,
    state.view,
    state.tool,
  ].join("|");
}

/** 先发布视口，再允许预览取票；只有最新意图的回执会写进状态。 */
async function publishViewport() {
  const intent = ++state.viewIntent;
  const ack = await invoke("prod_viewport_publish", {
    req: { intent, viewport: currentViewport(), activation: state.activationId },
  });
  if (intent < state.viewIntent) return state.publishedView;
  state.publishedView = ack;
  state.viewGeneration = ack.generation;
  return ack;
}

async function ensurePublishedView() {
  const viewport = currentViewport();
  if (state.publishedView && viewportKey(state.publishedView.viewport) === viewportKey(viewport)) {
    return state.publishedView;
  }
  return publishViewport();
}

// FIX08/R03：确认栈的照片层是否叠了非中性变换。是则合成帧的坐标不是源坐标，
// 修边落笔必须用未叠层变换的 edge-tool 帧（否则旧合成帧不接笔）。
function photoLayerTransformed() {
  const stack = state.doc?.composition;
  if (!stack?.enabled) return false;
  const photo = (stack.layers ?? []).find((layer) => contentKind(layer) === "photo");
  const t = photo?.transform;
  if (!t) return false;
  return t.center_x_permille !== 500 || t.center_y_permille !== 500 || t.scale_percent !== 100;
}

function targetPlan(vp, report) {
  // 三种观察配方各自的几何由服务算好：构图工具看 G，其余看成片 O。
  // V3-07「检查成片」在草稿的裁后画面上用适窗/100%，返回继续改框。
  const inCropView = state.tool === "crop" && !state.compare && !state.checkingFinal;
  const composition = inCropView
    ? report.cropView
    : state.compare
      ? report.before
      : report.after;
  const output = outputSize(composition);
  if (state.compare) {
    // 「前」只是观察配方，取景仍按已确认视图（compareTarget）：100% 继续用同一块
    // 裁片与平移；整图工具视图是未确认构图，切「前」退回成片 Fit。
    if (compareTarget({ tool: state.tool, view: state.view }) === "fit") {
      return { mode: "fit", observe: "before", composition, grid: output, origin: { x: 0, y: 0 } };
    }
    const region = clampOutputRegion(composition, vp, state.pan.x, state.pan.y);
    return {
      mode: "full100",
      observe: "before",
      composition,
      grid: { width: region.width, height: region.height },
      origin: { x: region.x, y: region.y },
    };
  }
  if (state.tool === "crop" && !state.checkingFinal) {
    // 整图工具视图：显示当前全局与局部效果，但不应用裁剪；可见网格就是 G
    return { mode: "cropview", observe: "after", composition, grid: visibleGrid(composition, "cropview"), origin: { x: 0, y: 0 } };
  }
  if (state.view === "full100") {
    const region = clampOutputRegion(composition, vp, state.pan.x, state.pan.y);
    return {
      mode: "full100",
      observe: "after",
      composition,
      grid: { width: region.width, height: region.height },
      origin: { x: region.x, y: region.y },
    };
  }
  if (state.view === "custom") {
    // V3-03/2.1：成片坐标的可见矩形按倍率取样，缩放到画布物理尺寸。
    // pan 是成片左上角；region 是取样矩形，grid 是输出物理尺寸（预览目标）。
    const region = regionForZoom(output, vp, state.pan, state.zoom);
    state.pan.x = region.x;
    state.pan.y = region.y;
    return {
      mode: "scaled",
      observe: "after",
      composition,
      // grid 用成片取样矩形：frameMapping 的 scale=画布物理/成片=倍率，命中测试才对齐。
      grid: { width: region.width, height: region.height },
      origin: { x: region.x, y: region.y },
      region: { width: region.width, height: region.height },
    };
  }
  // FIX08/R03：从变换过的合成层返回修边时，取未叠层变换的工具帧，落笔才落在正确 S 坐标。
  const edgeTool = state.tool === "gradient"
    && (state.localTool === "brush" || isAutoKind(state.localTool))
    && photoLayerTransformed();
  if (edgeTool) {
    return { mode: "fit", observe: "edge-tool", composition, grid: output, origin: { x: 0, y: 0 } };
  }
  return { mode: "fit", observe: "after", composition, grid: output, origin: { x: 0, y: 0 } };
}

// FIX02：一在途一待办的槽由前端持有。在途记成 Promise，确认帧才能等它收尾后再取新票。
let previewInFlight = null;
let previewQueued = false;

async function requestPreview() {
  if (!state.sourceId) return;
  // 一次只让一帧在飞：拖动时后到的请求只替换待办，不在指针事件里等待
  if (previewInFlight) {
    previewQueued = true;
    return;
  }
  previewInFlight = (async () => {
    try {
      do {
        previewQueued = false;
        await withPreviewDeadline(once, () => {
          // V3-01 / R2：超时不再直接隔离实例。后台排队／慢计算时帧包还没交给
          // 传输层，服务端 probe 只对已登记且确已到期的帧仲裁；普通慢帧可重试恢复。
          void invoke("prod_frame_probe", {}).catch(() => {});
        });
      } while (previewQueued);
    } finally {
      previewInFlight = null;
    }
  })();
  return previewInFlight;

  async function once(deadline) {
    const published = await ensurePublishedView();
    if (deadline.expired) return;
    const seq = ++state.seq;
    const requestedSource = state.sourceId;
    const requestedActivation = state.activationId;
    const requestedContext = state.editContext;
    const requestedRevision = state.revision;
    const requestedTool = state.tool;
    const requestedLocalTool = state.localTool;
    const requestedView = published.generation;
    const vp = resizeSurfaces();
    // 先有同代尺寸再取片：这份回执既是 100% 钳制与覆盖层映射的依据，
    // 也是帧是否属于"这次规划"的判据（旧回执直接被服务拒绝）。
    const report = await invoke("prod_geometry", { activation: state.activationId });
    if (deadline.expired) return;
    if (!report.after) throw new Error("构图回执缺失");
    state.geometryReport = report;
    state.editGeneration = report.editGeneration ?? state.editGeneration;
    const plan = targetPlan(vp, report);
    const req = {
      seq,
      viewGeneration: published.generation,
      viewport: published.viewport,
      compositionId: plan.composition.compositionId,
      editGeneration: report.editGeneration,
      activation: state.activationId,
      mode: plan.mode,
      observe: plan.observe,
      x: plan.origin.x,
      y: plan.origin.y,
      // Fit／观察配方的目标尺寸是画布设备像素，不是源尺寸：把 grid 当目标送过去，
      // 大图会按原始分辨率出帧，回来又被"帧比画布大"拒掉，画面永远空白（2026-12-03 真 GUI 复跑发现）。
      ...previewTarget(plan.mode, plan.grid, vp),
      // V3-03/2.1：scaled 档额外带成片取样矩形尺寸（width/height 已是输出物理像素）。
      ...(plan.region
        ? { regionWidth: plan.region.width, regionHeight: plan.region.height }
        : {}),
      ...displayReqFields(),
    };
    const requestedDisplay = { ...displayReqFields() };
    const tSent = performance.now();
    fix02("preview", {
      intent: state.gesture?.intent ?? 0, seq, phase: "sent",
      generation: report.editGeneration, mode: plan.mode,
    });
    try {
      // 外层截止不终止原始 invoke；晚来的响应仍按原 key ACK，但不进入绘制。
      const key = `preview:${req.seq}`;
      deadline.trackFrame(key);
      frameProbe.freeze(key, req, plan, {
        sourceId: state.sourceId,
        photoId: state.currentPhotoId,
        activationId: state.activationId,
        variantId: state.variant?.variantId ?? null,
        revisionToken: state.variant?.revisionToken ?? null,
        revision: state.revision,
        imagingId: state.imagingId,
        nonDraft: !state.draft,
      });
      const buf = await withFrameAck(
        invoke("prod_preview", { req }),
        (ackKey) => invoke("prod_frame_ack", { key: ackKey }),
        key,
      );
      if (deadline.expired) return;
      if (requestedActivation !== state.activationId) throw new Error("帧属于旧激活");
      const tBytes = performance.now();
      const { meta, imageData } = decodeFrame(buf);
      const rejection = frameRejection(
        meta,
        {
          sourceId: state.sourceId,
          viewGeneration: state.viewGeneration,
          editGeneration: state.editGeneration,
          compositionId: plan.composition.compositionId,
          displayGeneration: requestedDisplay.displayGeneration,
          colorSpace: requestedDisplay.displayTarget,
        },
        state.lastFrameSeq,
      );
      if (rejection === "stale_display") throw new Error("帧来自旧显示环境（换屏/色域已变）");
      if (rejection === "wrong_color_space") throw new Error("帧色域与发起目标不符");
      if (rejection === "not_accepted") throw new Error("帧被服务状态机丢弃");
      if (rejection === "wrong_source") throw new Error("帧属于另一张照片");
      if (rejection === "stale_view") throw new Error("帧来自过期视图");
      if (rejection === "stale_edit") throw new Error("帧来自过期快照");
      if (rejection === "stale_seq") throw new Error("帧序号倒退");
      if (rejection === "stale_composition") throw new Error("帧来自旧构图（尺寸与映射已作废）");
      if (rejection === "unsupported_version") throw new Error("帧协议版本不受支持");
      if (rejection === "missing_composition") throw new Error("帧缺少构图回执");

      // V3-03/3.4：按接纳帧的色域确保画布上下文匹配，再绘制。P3 帧落 display-p3 上下文，
      // 由系统做最后一次屏幕适配；sRGB 回退落 sRGB 上下文。覆盖层坐标系不变。
      ensureCanvasColorSpace(meta.colorSpace);
      ctx.fillStyle = "#000";
      ctx.fillRect(0, 0, canvas.width, canvas.height);
      ctx.putImageData(imageData, Math.round((canvas.width - meta.width) / 2), Math.round((canvas.height - meta.height) / 2));
      state.frame = { width: meta.width, height: meta.height };
      state.composition = plan.composition;
      state.compositionMode = plan.mode;
      state.mapping = frameMapping({
        canvas: { width: canvas.width, height: canvas.height },
        frame: state.frame,
        grid: plan.grid,
        origin: plan.origin,
        backing: vp.width / (canvas.clientWidth || 1),
      });
      state.paintedEdit = {
        activation: requestedActivation, context: requestedContext, revision: requestedRevision,
        tool: requestedTool, localTool: requestedLocalTool, view: requestedView,
        generation: meta.editGeneration ?? report.editGeneration, mode: plan.mode,
        observe: plan.observe, mapping: state.mapping, composition: state.composition,
        grid: plan.grid, origin: plan.origin, width: canvas.width, height: canvas.height,
        // FIX08/R03：帧自证身份，修边落笔据此守卫（kind/层变换以帧为准，不用-plan 推断）。
        frameKind: meta.kind, frameActivation: meta.activation, frameRevision: meta.revision,
        hasLayerTransform: meta.hasLayerTransform, drawn: true,
      };
      drawOverlay();
      const tDrawn = performance.now();
      state.lastFrameSeq = meta.seq;
      // V3-08：直方图随帧到达，按双开关与对照状态绘制。
      state.lastHistogram = meta.histogram ?? null;
      showHistogram(meta);
      await frameProbe.capture(key, meta, imageData);
      fix02("draw", {
        intent: state.gesture?.intent ?? 0, seq: meta.seq,
        phase: state.gesture ? "candidate" : "confirmed",
        generation: meta.editGeneration ?? report.editGeneration,
        planId: meta.planId, revision: requestedRevision, viewGeneration: meta.viewGeneration,
        digest: frameDigest(), bytesMs: Math.round(tBytes - tSent), paintMs: Math.round(tDrawn - tBytes),
      });
      clearError();
      // 帧尺寸、序号与耗时只写 production.jsonl（ipc/draw 行），不占用户状态区
      // 请求形状与帧尺寸写进同一条 ipc 行：100% 切「前」是否仍取同一块裁片，
      // 只有落盘的取景＋观察＋尺寸＋原点说得住，事后截图说不清（B04）。
      await recordFrontend(
        "ipc",
        state.sourceId,
        seq,
        Math.round(tBytes - tSent),
        `bytes ${req.mode}+${req.observe} ${req.width}x${req.height}@${req.x},${req.y} frame ${meta.width}x${meta.height}`,
      );
      await recordFrontend("draw", state.sourceId, seq, Math.round(tDrawn - tBytes), "putImageData");
    } catch (error) {
      if (deadline.expired) return;
      fix02("preview", {
        intent: state.gesture?.intent ?? 0, seq, phase: "error",
        generation: state.editGeneration, reason: String(error?.message || error).slice(0, 80),
      });
      // 迟到错误不得覆盖当前正常画面
      if (
        requestedSource === state.sourceId &&
        requestedView === state.viewGeneration &&
        seq > state.lastFrameSeq
      ) {
        fail(error?.message || String(error));
      }
    }
  }
}

/**
 * 确认／取消后的终帧：先等旧在途收尾，再发一张新票。
 * 否则终帧请求会被 previewQueued 合并进旧帧，旧帧回来时身份已过期，画面停在候选上。
 */
async function requestPreviewFinal() {
  if (!state.sourceId) return;
  while (previewInFlight) await previewInFlight.catch(() => {});
  await requestPreview();
}

// ---- 手势：显式意图 + 补丁序号；一次拖动 = 一个修订 ----
async function ensureGesture() {
  if (state.compare || state.serviceFrozen) {
    throw new Error(state.compare ? "「前」对比下不可编辑" : "离页处理中不可编辑");
  }
  if (state.gesture) return state.gesture;
  if (state.gesturePending) return state.gesturePending;
  state.gesturePending = (async () => {
    const intent = ++state.intent;
    const token = await invoke("prod_gesture_begin_intent", {
      req: { intent, activation: state.activationId },
    });
    state.gesture = { ...token, intent };
    state.patchSeq = 0;
    fix02("gesture", { intent, phase: "begin", source: state.sourceId });
    return state.gesture;
  })().finally(() => {
    state.gesturePending = null;
  });
  return state.gesturePending;
}

async function sendBatch(patches) {
  const gesture = await ensureGesture();
  const seq = ++state.patchSeq;
  const contextAtSend = state.editContext;
  try {
    const out = await invoke("prod_gesture_apply_intent", {
      req: {
        token: { session: gesture.session, gesture: gesture.gesture },
        intent: gesture.intent, seq, patches, activation: state.activationId,
      },
    });
    // 迟到回执守卫（review P2）：手势已被取消或提交作废后，这份回执不得回填草稿，
    // 也不得用旧草稿回显控件；下一个有效手势重新开始。
    // 迟到回执守卫（review P1）：手势被取消、提交作废，或发送后编辑上下文已推进
    // （切图／切工具／切选区／取景变化），这份回执不得回填草稿或回显控件。
    if (state.gesture !== gesture || gesture.cancelled || contextAtSend !== state.editContext) {
      return out;
    }
    state.draft = out.draft;
    state.editGeneration = out.renderGeneration ?? state.editGeneration;
    syncControlsFrom(state.draft);
    fix02("candidate", {
      intent: gesture.intent, seq, phase: "accepted",
      generation: state.editGeneration, kinds: patches.map((p) => p.kind).join(","),
    });
    await refreshStatus();
  } catch (error) {
    fix02("candidate", {
      intent: gesture.intent, seq, phase: "rejected",
      kinds: patches.map((p) => p.kind).join(","),
      error: String(error?.message || error).replace(/[\r\n]/g, " ").slice(0, 120),
    });
    // 首批非法由 Rust 作废该意图：不留草稿，下一次输入重新登记
    if (seq === 1) {
      state.gesture = null;
      discardPendingPatches();
    }
    throw error;
  }
}

const patchQueue = createPatchQueue({
  sendPatch: (patches) => sendBatch(patches),
  commit: () => commitGesture(),
  requestPreview: () => requestPreview(),
});
// V3-01 / R1：松手确认在途时，上下文清理先等它落档，避免末值被 discard 作废。
const settleGuard = createSettleGuard();
// V3-04/1.3（R1）：单张打开的回执序号。快速连续打开时只有最后一次能接替会话，
// 先发出的慢回执即使晚到也不得把路径／激活代次改回旧图。
const openSequence = createOpenSequence();

/** 最多一个在途补丁、一个可替换的待办目标；松手优先冲刷最新目标再确认。 */
function applyPatches(patches, options = {}) {
  fix02("candidate", {
    intent: state.gesture?.intent ?? state.intent, seq: state.patchSeq + 1,
    phase: "enqueued", kinds: patches.map((p) => p.kind).join(","),
  });
  return patchQueue.apply(patches, options);
}

async function commitGesture() {
  if (!state.gesture) return;
  const gesture = state.gesture;
  state.gesture = null;
  patchQueue.discard();
  const out = await invoke("prod_gesture_commit_intent", {
    req: {
      token: { session: gesture.session, gesture: gesture.gesture },
      intent: gesture.intent, activation: state.activationId,
    },
  });
  state.revision = out.revision;
  state.imagingId = out.imagingId;
  await refreshVariantIdentity();
  state.doc = out.document ?? state.doc;
  state.draft = null;
  state.editGeneration = out.renderGeneration ?? state.editGeneration + 1;
  fix02("finish", {
    intent: gesture.intent, phase: "commit", generation: state.editGeneration,
    revision: state.revision ?? 0,
  });
  saveStatus.invalidate("confirmation");
  // 确认值回读：面板、曲线与构图条都按确认文档重画，不依赖拖动时的乐观状态
  syncControlsFrom(state.doc);
  await refreshStatus();
  clearError();
  await requestPreviewFinal();
}

function discardPendingPatches() {
  patchQueue.discard();
}

/** 松手先冲刷最新目标，再确认一次；在途补丁期间只登记"待确认"。 */
async function finishGesture() {
  fix02("finish", { intent: state.gesture?.intent ?? 0, phase: "release" });
  // 登记到守卫：松手到确认落档之间的上下文切换（切视图／切图／撤销／导出）
  // 会先等这里的 promise，避免末值补丁被当作旧草稿 discard。
  const settling = patchQueue.finish();
  settleGuard.track(settling);
  await settling;
}

async function cancelGesture() {
  const gesture = state.gesture;
  const pendingIntent = state.gesturePending ? state.intent : null;
  fix02("cancel", { intent: gesture?.intent ?? pendingIntent ?? 0, phase: "begin" });
  if (gesture) gesture.cancelled = true;
  state.gesture = null;
  patchQueue.discard();
  if (gesture) {
    await invoke("prod_gesture_cancel_intent", {
      req: { intent: gesture.intent, activation: state.activationId },
    }).catch(() => {});
  } else if (pendingIntent !== null) {
    // 取消先于 begin/apply 抵达：Rust 登记墓碑，迟到的 begin 不得复活
    await invoke("prod_gesture_cancel_intent", {
      req: { intent: pendingIntent, activation: state.activationId },
    }).catch(() => {});
  }
  if (!gesture && pendingIntent === null) return;
  state.draft = null;
  syncControlsFrom(state.doc);
  await requestPreviewFinal();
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
    person: state.person,
    liquifyHover: state.liquifyHover,
    gesture: state.gesture,
    fix02Pending: fix02OverlayPending,
    fix02LastInputT,
    doc: current(),
    maskOverlay: state.maskOverlay,
    maskOverlayMode: maskPanel.state.overlay,
    rangeCandidateOverlay: state.rangeCandidateOverlay,
    sampleMark: state.sampleMark,
    makeupOverlay: makeupController.overlay(),
    skinSpots: skinController.spots(),
    skinActive: skinController.activeSpot(),
  });
}

// ---- 画布指针：裁剪框与渐变端点 ----
function pointerPoint(event) {
  const rect = canvas.getBoundingClientRect();
  return pointerToComposed(state.mapping, rect, event.clientX, event.clientY);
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
  if (state.compare || state.compareSession || state.draft) return null;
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
  const projected = await warpProjector.project(
    [point], "toSource", toolWarpIdentity(), warpActive(current()?.warp),
  );
  return projected?.[0] ?? null;
}

/**
 * C16-02 · 标记显示的投影：把 S 锚点投到形变后 W，供覆盖层定位。
 * 批量且失配时保留原点（只影响标记，不影响已存数据）。
 */
async function marksToWarp(points) {
  if (!points.length) return points;
  const projected = await warpProjector.project(
    points, "toWarp", toolWarpIdentity(), warpActive(current()?.warp),
  );
  return projected ?? points;
}

// 显示侧投影缓存：覆盖层同步绘制，不能 await。异步投影后写缓存再重绘。
// key 含当帧身份与所有标记坐标，任一变化即整批失效。
let warpMarkCache = { key: "", map: new Map() };
let warpMarkPending = false;
async function refreshWarpMarks() {
  if (warpMarkPending) return;
  warpMarkPending = true;
  try {
    const identity = toolWarpIdentity();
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
    const key = `${identity.activation}|${identity.revision}|${marks.map((p) => `${p.x},${p.y}`).join(";")}`;
    if (key === warpMarkCache.key) return;
    const projected = await warpProjector.project(marks, "toWarp", identity, true);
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
  return drag;
}

function brushPatch(drag) {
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

/** 修补工具的按下：命中标记则选中（拖动才产生修订），否则在有效像素上新增。 */
async function repairDown(event) {
  const point = await toolSource(event);
  if (!point || !Number.isFinite(point.x) || !Number.isFinite(point.y)) {
    status("修补换算失败：画面映射未就绪或形变映射失配");
    return null;
  }
  // V3-12：选中取样修复工具时，落点新建一处取样修复（与旧圆点互斥的表示）。
  const tool = state.sampledRepair.tool;
  if (tool && TOOL_KINDS[tool]) {
    const items = segmentItems(current());
    const id = allocateRepairId(items, state.nextSpotId);
    state.nextSpotId = id;
    const center = anchorCenter(point);
    const radius = clampBrushRadius(state.sampledRepair.radius);
    // 形状必须与工具类型匹配（否则服务严格校验拒绝）。
    let shape;
    if (tool === TOOL_KINDS.brush || tool === TOOL_KINDS.clone) {
      shape = { kind: "brush", strokes: [singlePointStroke(center, radius)] };
    } else if (tool === TOOL_KINDS.area) {
      // 区域套索在收齐路径后补写；这里先放一个三点最小套索作草稿。
      shape = lassoShape([
        { x: center.x - radius, y: center.y - radius },
        { x: center.x + radius, y: center.y - radius },
        { x: center.x, y: center.y + radius },
      ]);
    } else {
      shape = circleShape(center, radius);
    }
    // 默认来源：从目标平移一段距离（自动找源会在服务求值器里进一步择优）。
    const source = { x: center.x + 24, y: center.y };
    const repair = newRepair({
      id,
      kind: tool,
      target: shape,
      targetAnchor: center,
      sourceAnchor: source,
      auto: tool !== TOOL_KINDS.clone,
      strength: state.sampledRepair.strength,
    });
    state.sampledRepair.selectedId = id;
    return { mode: "sampledNew", repair, sent: false };
  }
  const spots = repairSpots(current());
  const hit = hitSpot(spots, point, repairHitTolerance());
  if (hit) {
    state.repair.selectedId = hit.id;
    syncRepairPanel(current());
    drawOverlay();
    return { mode: "repairMove", id: hit.id, sent: false };
  }
  if (!insideSourcePixel(point, state.size)) {
    status("修补落点要落在图像内的像素上");
    return null;
  }
  const id = allocateSpotId(spots, state.nextSpotId);
  state.nextSpotId = id;
  const spot = { id, center: spotCenter(point), radius: clampRadius(state.repair.radius) };
  state.repair.selectedId = id;
  return { mode: "repairNew", spot, sent: false };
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
    drag.sent = true;
    await applyPatches([brushPatch(drag)]);
  }
}

// 手推动的是 W，不沿已变形像素回投。本次映射固定在按下时实际绘制的帧。
function matchesLiquifyPaint(paint) {
  return paint && paint.activation === state.activationId && paint.context === state.editContext
    && paint.revision === state.revision && paint.view === state.publishedView?.generation
    && paint.observe === "after" && paint.tool === state.tool && paint.localTool === "liquify"
    && state.tool === "gradient" && state.localTool === "liquify"
    && paint.width === canvas.width && paint.height === canvas.height
    && !state.compare && !state.compareSession && !state.serviceFrozen;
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

function queueLiquify(stroke) {
  return applyPatches([{
    kind: "liquify", strokeIndex: stroke.index,
    liquify: { points: stroke.points.slice(), radius: stroke.radius, strength: stroke.strength },
  }]);
}

async function abortLiquify(error) {
  state.warpStroke = null;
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
    const ctx = canvas.getContext("2d");
    // 可能有独立 display-p3 上下文，getImageData 返回的是解码后的 RGB（0..255）。
    const data = ctx.getImageData(px, py, 1, 1).data;
    const alpha = data[3] / 255;
    // 异步边界后校验：切图/切版本/切对照会 reset 守卫，作废旧回包。
    await Promise.resolve();
    if (!state.sampleGuard.isCurrent(seq, gen)) return;
    if (!isSampleable(alpha)) {
      status("该处透明或构图空白，无法取样；请用手动输入");
      return;
    }
    const rgb = [data[0] / 255, data[1] / 255, data[2] / 255];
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
  status(picking ? "取样模式：点击画面取色；再次点按钮退出" : "已退出取样模式");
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
  // V3-08：取样模式优先——点击画面取色，反投源坐标，生成曲线标记/分色候选（不写历史）。
  if (state.sampleMode) {
    event.preventDefault();
    handleCanvasSample(event);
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
    } else if (state.tool === "gradient" && state.localTool === "warp") {
      return; // 自动工具只在右栏编辑，不落通用局部选区。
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
      await ensureGesture();
      // 点按即成一笔：画笔先发首个点的候选，松手时整笔确认
      if (drag.mode === "brush") {
        drag.sent = true;
        await applyPatches([brushPatch(drag)]);
      }
    } else if (state.tool === "repair") {
      canvas.setPointerCapture(event.pointerId);
      const drag = await repairDown(event);
      if (!drag) return;
      state.pendingPointer = drag;
      if (drag.mode === "repairNew") {
        // 点按即成点：先发候选，松手时确认一次修订
        await ensureGesture();
        drag.sent = true;
        await applyPatches([spotPatch(drag.spot)]);
      } else if (drag.mode === "sampledNew") {
        // V3-12：取样修复按整段提交，松手时确认一次修订。
        await ensureGesture();
        drag.sent = true;
        const items = currentSampledItems();
        items.push({ entry: "sampled", ...drag.repair });
        await applyPatches([segmentPatch(makeSegment(items))], { commit: true });
        state.sampledRepair.selectedId = drag.repair.id;
        syncRepairPanel(current());
      }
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
  if (state.levelLine) {
    state.levelLine.end = pointerPoint(event);
    scheduleOverlay();
    return;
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

async function endPointerDrag() {
  const drag = state.pendingPointer;
  state.pendingPointer = null;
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
      await composeAndApply({ kind: "level", from: line.start, to: line.end });
      exitLevelMode();
      status(`拉水平：已校正到 ${(Number(angleEl.value) || 0).toFixed(1)}°`);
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
  // 捕获丢失＝未完成的手势整笔作废并推进上下文，迟到回执不再呈现
  const had = state.pendingPointer || state.warpStroke;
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
  const top = topLayerKey(state.topLayer, document, event);
  if (!top) return;
  if (top.kind === "focus") {
    event.preventDefault();
    event.stopPropagation();
    if (top.node) top.node.focus();
    return;
  }
  if (top.kind === "escape") {
    event.preventDefault();
    event.stopPropagation();
    // C22 R03：比较查看层 Esc 只退一层回网格，不连网格一起收起、不切图。
    if (state.photoCompare && state.topLayer === variantPair) {
      closePhotoCompare().catch((e) => fail(e?.message || String(e)));
    } else if (state.topLayer === gridEl && workspaceView.isCompareSelecting?.()) {
      workspaceView.cancelCompareSelection?.();
    } else if (state.topLayer === gridEl) setGridOpen(false);
    else if (state.topLayer === c10DialogEl) {
      c10DialogEl.hidden = true;
      state.c10Confirm = null;
      closeTopLayer();
    } else if (state.topLayer === document.getElementById("export-dialog")) {
      exportController.closeDialog();
    }
    return;
  }
  // swallow：Tab/Esc 之外的键若来自最上层之外，一律吞掉，背景撤销/手势不触发。
  if (!state.topLayer.contains(event.target)) {
    event.preventDefault();
    event.stopPropagation();
  }
}, true);

window.addEventListener("keydown", async (event) => {
  if (event.key !== "Escape" || (!state.gesture && !state.gesturePending)) return;
  event.preventDefault();
  state.pendingPointer = null;
  await invalidateContext();
});

// V3-03/2.1：空格抓手——按住空格在画布上拖动即平移（非适窗档），松开还原。
// 捕获阶段拦截，避免落到裁剪/局部等工具的 pointerdown；只在 spaceHeld 时生效。
let spaceHeld = false;
let handDrag = null;
window.addEventListener("keydown", (event) => {
  const tag = event.target?.tagName;
  const typing = tag === "INPUT" || tag === "TEXTAREA" || event.target?.isContentEditable;
  if (event.code === "Space" && !typing && !state.compare) {
    spaceHeld = true;
    event.preventDefault(); // 空格抓手不触发页面滚动/按钮
  }
});
window.addEventListener("keyup", (event) => {
  if (event.code === "Space") { spaceHeld = false; handDrag = null; }
});
window.addEventListener("blur", () => { spaceHeld = false; handDrag = null; });
canvas.addEventListener("pointerdown", (event) => {
  if (!spaceHeld || state.view === "fit") return;
  event.stopImmediatePropagation();
  event.preventDefault();
  canvas.setPointerCapture(event.pointerId);
  handDrag = { x: event.clientX, y: event.clientY };
}, true);
canvas.addEventListener("pointermove", (event) => {
  if (!handDrag) return;
  event.stopImmediatePropagation();
  const dpr = window.devicePixelRatio || 1;
  const z = state.view === "full100" ? 1 : state.zoom;
  state.pan.x = Math.max(0, state.pan.x - ((event.clientX - handDrag.x) * dpr) / z);
  state.pan.y = Math.max(0, state.pan.y - ((event.clientY - handDrag.y) * dpr) / z);
  handDrag = { x: event.clientX, y: event.clientY };
  void requestPreview();
}, true);
canvas.addEventListener("pointerup", (event) => {
  if (!handDrag) return;
  event.stopImmediatePropagation();
  handDrag = null;
}, true);

canvas.addEventListener("wheel", async (event) => {
  if (state.compare || state.tool === "crop") return;
  if (state.view === "fit") return; // 适窗档轮子不动（要缩放先点倍率）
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
  // 平移：pan 是成片坐标，物理位移除以当前倍率。边界由 targetPlan 的 clamp 收口。
  state.pan.x += event.deltaX / (state.view === "full100" ? 1 : state.zoom);
  state.pan.y += event.deltaY / (state.view === "full100" ? 1 : state.zoom);
  // 负 pan 直接收口到 0；上界由 targetPlan 的 regionForZoom/clampOutputRegion 按新画布钳制。
  state.pan.x = Math.max(0, state.pan.x);
  state.pan.y = Math.max(0, state.pan.y);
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
  const gesture = createSliderGesture();
  async function settle(action) {
    if (!action) return;
    try {
      if (action === "cancel") await cancelGesture();
      else await finishGesture();
    } catch (error) {
      fail(error?.message || String(error));
    }
  }
  el.addEventListener("pointerdown", () => { gesture.pointerDown(); });
  el.addEventListener("keydown", () => { gesture.keyPressed(); });
  el.addEventListener("keyup", () => { settle(gesture.keyReleased()); });
  el.addEventListener("input", async () => {
    setReadout(outEl, format(Number(el.value)));
    syncSliderVisuals();
    // C23 D3：滑杆原始末输入的目标值端点，绝对 JS 钟；与 gesture/candidate/finish/draw
    // 按 intent 配对，供「末有效输入→同确认修订 putImageData」复算。只写受控标签与数值。
    // 只在手势在期内发：松手后到新手势 begin 前的 re-zero 输入没有活动 intent，
    // 若回退到 state.intent 会被误配到上一轮，破坏 D3 的按票配对。
    if (state.gesture) {
      fix02("target", {
        intent: state.gesture.intent,
        label: (el.getAttribute("aria-label") || el.id || "slider").slice(0, 24),
        value: Number(el.value),
      });
    }
    try {
      await applyPatches([patchOf(Number(el.value))]);
    } catch (error) {
      fail(error?.message || String(error));
    }
  });
  // 浏览器为键盘/辅助功能合成 change：只接受辅助功能单步的独立收尾。
  el.addEventListener("change", () => { settle(gesture.changed()); });
  el.addEventListener("pointerup", () => { settle(gesture.pointerUp()); });
  el.addEventListener("pointercancel", () => { settle(gesture.pointerCancel()); });
  el.addEventListener("blur", () => { settle(gesture.elementBlur()); });
  window.addEventListener("blur", () => { settle(gesture.windowBlur()); });
}

/** 右栏完全由 Rust 规格生成；没有会话就保持隐藏。 */
/**
 * 一条曲线的补丁：单位线发 `null`（与"不设置"同义），否则发完整控制点。
 * 图形与点值都从候选文档回读，前端不另存一份曲线状态。
 */
function curvePatch(channel, points) {
  return isIdentity(points)
    ? { kind: "curve", channel, curve: null }
    : { kind: "curve", channel, curve: { points } };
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
  if (!histogramCanvas) return;
  const paused = Boolean(state.compare || state.historyOn);
  const stats = paused ? null : meta?.histogram;
  const showHist = histogramToggle?.checked && !endpointToggle?.checked;
  const showEndpoints = endpointToggle?.checked;
  if (paused) {
    histogramNote.textContent = "对照期间统计暂停";
    drawHistogramView(histogramCanvas, null);
    return;
  }
  if (!stats) {
    histogramNote.textContent = "统计更新中…";
    return;
  }
  const label = state.view === "fit" ? "成片取景 · 近似" : "当前视口";
  histogramNote.textContent = endpointText(stats, label);
  // 直方图与端点提示各自独立；端点开关开启时仍绘制直方图底图，并叠加端点文字说明。
  drawHistogramView(histogramCanvas, showHist || showEndpoints ? stats : null);
}

// 双开关切换时立即重绘最近一帧的统计，不必等下一帧。
histogramToggle?.addEventListener("change", () => showHistogram({ histogram: state.lastHistogram }));
endpointToggle?.addEventListener("change", () => showHistogram({ histogram: state.lastHistogram }));

async function refreshPanel() {
  try {
    const spec = await invoke("prod_panel_specs");
    const model = panelModel(spec);
    state.panelModel = model;
    state.panel = createPanel(document, model, {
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
      onDisc: (disc, face) => bindDisc(disc, face),
    });
    state.curveEditor = createCurveEditor(document, {
      onChange: (points, { commit }) => {
        const channel = state.curveEditor?.channel() ?? "rgb";
        applyCurves([curvePatch(channel, points)], { commit }).catch((error) =>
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
        applyCurves([{ kind: "curve", channel, curve: null }], { commit: true }).catch((error) =>
          fail(error?.message || String(error)),
        );
      },
      onResetAll: () => {
        const patches = CHANNELS.map((channel) => ({
          kind: "curve",
          channel: channel.id,
          curve: null,
        }));
        applyCurves(patches, { commit: true }).catch((error) =>
          fail(error?.message || String(error)),
        );
      },
    });
    state.colorMixPanel = createColorMixPanel(document, {
      onBind: (input, axis, output) => {
        bindSlider(
          input,
          (v) => mixPatch(state.colorMixPanel?.band() ?? BANDS[0].id, axis, v),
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
    // V3-08：分级/分色/黑白控件，改动走统一光色段补丁。
    state.lightColorControls = createLightColorControls(document, {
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
      // 手势由 sendBatch → ensureGesture 在首笔补丁时自动开始，这里只做松手确认。
      onGestureEnd: () => finishGesture().catch((error) => fail(error?.message || String(error))),
    });
    // 挂载点固定：全图滑块与圆盘进 adjust-slot，曲线与颜色混合在各自的折叠组里
    // （D2：初次默认收起；折起的控件不接收焦点）。重新开图只替换内容，不重建折叠结构。
    buildLocalParams();
    adjustSlot.replaceChildren(state.panel.root);
    curveSlot.replaceChildren(state.curveEditor.root);
    mixSlot.replaceChildren(state.colorMixPanel.root);
    lightColorSlot.replaceChildren(state.lightColorControls.root);
    curveFold.open = false;
    mixFold.open = false;
    lightColorFold.open = false;
    panelEl.hidden = false;
    syncControlsFrom(current());
  } catch (error) {
    panelEl.hidden = true;
    state.panel = null;
    state.panelModel = null;
    state.curveEditor = null;
    state.colorMixPanel = null;
    state.lightColorControls = null;
    fail(error?.message || String(error));
  }
}

async function resetParam(key) {
  await applyPatches([{ kind: "global", key, value: 0 }], { commit: true });
}

/** 圆盘：一次拖动＝一个手势；两轴总是发完整目标，不动的那轴保持精确起值。 */
function bindDisc(disc, face) {
  let drag = null;
  const specsOf = () => {
    const items = state.panelModel?.groups.flatMap((group) => group.items) ?? [];
    return {
      xItem: items.find((item) => item.key === disc.x.key),
      yItem: items.find((item) => item.key === disc.y.key),
    };
  };
  const centerOf = () => {
    const rect = face.getBoundingClientRect();
    return {
      radius: Math.max(rect.width, 1) / 2,
      origin: { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 },
    };
  };
  face.style.touchAction = "none";
  face.addEventListener("pointerdown", (event) => {
    if (state.compare || !state.sourceId) return;
    const { radius, origin } = centerOf();
    const doc = current();
    drag = {
      pointerId: event.pointerId,
      radius,
      start: { x: event.clientX - origin.x, y: event.clientY - origin.y },
      startValues: {
        x: paramNumber(doc.global?.[disc.x.key]),
        y: paramNumber(doc.global?.[disc.y.key]),
      },
    };
    face.setPointerCapture?.(event.pointerId);
    event.preventDefault();
  });
  face.addEventListener("pointermove", async (event) => {
    if (!drag || event.pointerId !== drag.pointerId) return;
    const { radius, origin } = centerOf();
    const { xItem, yItem } = specsOf();
    if (!xItem || !yItem) return;
    const target = discGesture({
      startValues: drag.startValues,
      start: drag.start,
      current: { x: event.clientX - origin.x, y: event.clientY - origin.y },
      radius,
      xSpec: xItem,
      ySpec: yItem,
    });
    try {
      await applyPatches([
        { kind: "global", key: disc.x.key, value: target.x },
        { kind: "global", key: disc.y.key, value: target.y },
      ]);
    } catch (error) {
      fail(error?.message || String(error));
    }
  });
  const finish = async (event) => {
    if (!drag) return;
    drag = null;
    face.releasePointerCapture?.(event.pointerId);
    try {
      await finishGesture();
    } catch (error) {
      fail(error?.message || String(error));
    }
  };
  face.addEventListener("pointerup", finish);
  const abort = async (event) => {
    if (!drag) return;
    drag = null;
    if (event?.pointerId !== undefined) face.releasePointerCapture?.(event.pointerId);
    try { await cancelGesture(); } catch (error) { fail(error?.message || String(error)); }
  };
  face.addEventListener("pointercancel", abort);
  face.addEventListener("lostpointercapture", abort);
  // 窗口失焦时捕获会丢失，pointercancel 可能不到；应用级失焦一律整笔作废。
  window.addEventListener("blur", abort);
}

// ---- 按钮与切换 ----
// UI01 D3：默认界面没有「确认快照」按钮。滑块、圆盘与画布松手统一走 patchQueue.finish()
// 的收尾（冲刷最新候选后至多确认一次）；数字输入与按钮仍走各自原有的提交路径。

async function doUndo() {
  try {
    // V3-01 / R1：松手确认在途时先等末值落档，撤销才退回到"本次拖动后"的修订，
    // 一次撤销回到拖动前的值；拖动中被打断则守卫不 active，照旧即时取消。
    await settleGuard.beforeContextChange();
    // V3-07：未完成的构图草稿先作为一步确认，撤销才退到这整组构图之前。
    if (state.cropDraft) await completeCropDraft();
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
    await settleGuard.beforeContextChange();
    if (state.cropDraft) await completeCropDraft();
    const requestedVariant = state.variant?.variantId ?? null;
    const out = await invoke("prod_redo", { activation: state.activationId, variantId: requestedVariant });
    state.revision = out.revision;
    state.imagingId = out.imagingId;
    await refreshVariantIdentity();
    state.doc = out.document;
    syncControlsFrom(state.doc);
    // C21：撤销/重做换掉文档后，镜头面板的确认态必须跟着服务重读。
    void lensController.refresh();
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
  // V3-03/1.3：⌘K 查找工具（在任何界面层都可调用，除中文输入法组字）。
  if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
    if (event.isComposing || event.keyCode === 229) return;
    event.preventDefault();
    openFind();
    return;
  }
  // UI03 D3：确认窗／网格打开时，全局快捷键不得穿透到被盖住的编辑。
  if (state.topLayer) return;
  // V3-03/2.1：⌘0 适窗、⌘1 100%（design「用 ⌘0/⌘1」）。
  if ((event.metaKey || event.ctrlKey) && (event.key === "0" || event.key === "1")) {
    const tag = event.target?.tagName;
    if (tag === "INPUT" || tag === "TEXTAREA") return;
    event.preventDefault();
    setView(event.key === "0" ? "fit" : "full100").catch((error) => fail(error?.message || String(error)));
    return;
  }
  if (!(event.metaKey || event.ctrlKey) || event.key.toLowerCase() !== "z") return;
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
      patchQueue.discard();
      exitLevelMode();
      // 对比切换会推进服务侧渲染代次；不回填的话首帧必被帧闸判成 stale_edit。
      const out = await invoke("prod_compare_enter");
      state.compare = true;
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

// 工具页签：调整 / 裁剪 / 局部。切到工具态换右栏容器内容，不改编辑语义（D3）。
for (const btn of document.querySelectorAll("[data-tool-tab]")) {
  btn.addEventListener("click", () => {
    // 入口高亮即时反馈，不依赖 setTool 的后端往返成功。
    setActiveToolAction(btn.dataset.toolTab);
    setTool(btn.dataset.toolTab).catch((error) => fail(error?.message || String(error)));
  });
}
toolBackBtn.addEventListener("click", () => setTool("view").catch((error) => fail(error?.message || String(error))));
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
  applyLayout();
  void requestPreview();
});
document.getElementById("strip-expand")?.addEventListener("click", () => {
  state.layout = toggleStrip(state.layout);
  applyLayout();
});

// V3-03/1.3：⌘K 查找对话框交互。
document.getElementById("tool-find")?.addEventListener("click", openFind);
document.getElementById("find-input")?.addEventListener("input", (event) => {
  renderFindResults(event.currentTarget.value);
});
document.getElementById("find-input")?.addEventListener("keydown", (event) => {
  if (event.isComposing || event.keyCode === 229) return; // 中文输入法组字不触发画布快捷键
  if (event.key === "ArrowDown") { event.preventDefault(); moveFindSelection(1); }
  else if (event.key === "ArrowUp") { event.preventDefault(); moveFindSelection(-1); }
  else if (event.key === "Enter") { event.preventDefault(); selectFindResult(findIndex); }
  else if (event.key === "Escape") { event.preventDefault(); closeFind(); }
});

// V3-03/3.1：「文件与色彩」详情浮层 + 无声明 JPEG 的输入配置入口。
const colorInfoOpen = document.getElementById("color-info-open");
const colorInfoPanel = document.getElementById("color-info-panel");
const colorInfoRowsEl = document.getElementById("color-info-rows");
const colorInfoProfile = document.getElementById("color-info-profile");
const colorInfoClose = document.getElementById("color-info-close");

function renderColorInfo() {
  if (!colorInfoRowsEl) return;
  colorInfoRowsEl.replaceChildren(
    ...colorInfoRows(state.colorInfo).map(({ label, value }) => {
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
angleEl.addEventListener("change", async () => {
  const degrees = Number(angleEl.value);
  if (!Number.isFinite(degrees) || Math.abs(degrees) > 45) {
    fail("角度需在 -45.0°…+45.0° 内");
    syncCropBar(current());
    return;
  }
  await runCompose({ kind: "angle", tenths: Math.round(degrees * 10) });
});
document.getElementById("crop-reset").addEventListener("click", () => runCompose({ kind: "reset" }));
document.getElementById("crop-cancel").addEventListener("click", async () => {
  exitLevelMode();
  try {
    await abandonCropDraft();
    state.lastFrameSeq = 0;
    syncCropBar(current());
    updateCropSize();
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

/** 从数值框读刻度，越界或非法时明确提示，不提交旧值。 */
function readScaled(id, low, high, label) {
  const el = document.getElementById(id);
  const value = Number(el.value);
  if (!Number.isFinite(value) || value < low || value > high) {
    fail(`${label} 需在 ${low}…${high} 内`);
    return null;
  }
  return Math.round(value);
}

document.getElementById("persp-p").addEventListener("change", async () => {
  const p = readScaled("persp-p", -350, 350, "透视水平");
  if (p === null) return;
  const q = readScaled("persp-q", -350, 350, "透视垂直");
  if (q === null) return;
  await runCompose({ kind: "perspective", p_milli: p, q_milli: q });
});
document.getElementById("persp-q").addEventListener("change", async () => {
  const p = readScaled("persp-p", -350, 350, "透视水平");
  const q = readScaled("persp-q", -350, 350, "透视垂直");
  if (p === null || q === null) return;
  await runCompose({ kind: "perspective", p_milli: p, q_milli: q });
});
document.getElementById("geo-aspect").addEventListener("change", async () => {
  const value = readScaled("geo-aspect", 300, 3000, "长宽");
  if (value !== null) await runCompose({ kind: "aspectScale", aspect_milli: value });
});
document.getElementById("geo-zoom").addEventListener("change", async () => {
  const value = readScaled("geo-zoom", 250, 4000, "缩放");
  if (value !== null) await runCompose({ kind: "zoom", zoom_milli: value });
});
document.getElementById("geo-offset-x").addEventListener("change", async () => {
  const x = readScaled("geo-offset-x", -1000, 1000, "位移 X");
  const y = readScaled("geo-offset-y", -1000, 1000, "位移 Y");
  if (x === null || y === null) return;
  await runCompose({ kind: "offset", offset_x_milli: x, offset_y_milli: y });
});
document.getElementById("geo-offset-y").addEventListener("change", async () => {
  const x = readScaled("geo-offset-x", -1000, 1000, "位移 X");
  const y = readScaled("geo-offset-y", -1000, 1000, "位移 Y");
  if (x === null || y === null) return;
  await runCompose({ kind: "offset", offset_x_milli: x, offset_y_milli: y });
});
document.getElementById("blank-policy").addEventListener("change", async () => {
  await runCompose({ kind: "blank", blank: document.getElementById("blank-policy").value });
});
document.getElementById("check-final").addEventListener("click", async () => {
  state.checkingFinal = !state.checkingFinal;
  document.body.dataset.checkingFinal = state.checkingFinal ? "1" : "0";
  document.getElementById("check-final").textContent = state.checkingFinal ? "返回改框" : "检查成片";
  // 检查成片时放开适窗/100% 供查看；返回改框后恢复禁用。
  for (const btn of document.querySelectorAll("[data-view-tab]")) {
    btn.disabled = !state.checkingFinal && state.tool === "crop";
  }
  await requestPreview();
});

// 视图切换改由画布边缘页签驱动（setView），不再有下拉的 change 事件。

// ---- 换图／退出的离页确认 ----
// 关闭的权威判定在 Rust（`CloseRequested`）：拦下时它会 emit `prod-leave` 并保持会话冻结，
// 这里只呈现「等待／失败」并提供留下、重试、明确放弃三条出路。
async function pickAndOpen() {
  try {
    if (!(await leaveController.mayLeave("switch"))) {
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
async function openPath(path) {
  const hadSession = Boolean(state.sourceId);
  const previousPath = state.sourcePath;
  const seq = openSequence.next();
  try {
    const info = await invoke("prod_open", { path });
    // R1：过期的打开回执直接丢弃——快速连开 A、B 时 A 的慢回执不得把会话改回旧图。
    if (!openSequence.isCurrent(seq)) return;
    // R1：路径与会话一起接替——只有打开成功才让候选路径替换原路径。此前先改路径再开图，
    // 坏片失败后 sourcePath 停留在坏片路径，而会话仍是原片，另存/重连/导出会用错路径。
    state.sourcePath = sourcePathAfterOpen(previousPath, { ok: true, path });
    await adoptOpenInfo(info, path);
    recordRecent(path, "single", info.fileName ?? String(path).split("/").pop(), info.currentPhotoId);
  } catch (error) {
    if (!openSequence.isCurrent(seq)) return;
    // 空白态失败仍是空白态；已开图失败才说"仍在使用原来的照片"
    state.sourcePath = sourcePathAfterOpen(previousPath, { ok: false });
    fail(`${error?.message || error}：开图失败${hadSession ? "，仍在使用原来的照片" : ""}`);
    await keepCurrentSession();
  }
}

/** 接纳后的唯一状态落地路径：单图与组图共用，不让组图走兼容旁路。 */
async function adoptOpenInfo(info, path) {
    // V3-05/2.1：一旦正式激活某张，就退出纯浏览态（进入修图会话）。
    state.browseMode = false;
    // 新激活的失败凭据与新激活无关：先作废旧投影与旧查询。
    leaveController.close();
    saveStatus.invalidate("activation");
    // 切图前按旧激活取消试用并退出全览，不把旧图视口／代次带到新图。
    if (styleController.isOpen) await styleController.closeStyleBrowser({ silent: true });
    styleController.clearTrialUi();
    lutPanel.resetTrial();
    state.sourceId = info.sourceId;
    state.sourceSha256 = info.sourceSha256 ?? null;
    state.workspaceExportId = info.workspaceId || info.workspace?.workspaceId || "";
    state.currentPhotoId = info.currentPhotoId || info.workspace?.currentPhotoId || "";
    state.sessionToken = String(info.activationId ?? 0);
    state.activationId = info.activationId ?? 0;
    // V3-09：切图后刷新 LUT 失联恢复标注（画布明确提示未应用 LUT）。
    void lutPanel.refreshRecovery();
    state.editContext = info.editContext ?? 0;
    state.sourceDir = info.sourceDir || null;
  state.variant = info.variant ?? null;
  await refreshVariantIdentity();
  state.size = { width: info.width, height: info.height };
    state.viewIntent = 0;
    state.publishedView = null;
    state.seq = 0;
    state.lastFrameSeq = 0;
    // 切图即作废旧几何与旧映射：新图的第一帧必须先拿到自己的尺寸
    state.geometryReport = null;
    state.composition = null;
    state.compositionMode = "fit";
    state.mapping = null;
    state.pan = { x: 0, y: 0 };
    state.gesture = null;
    state.intent = 0;
    state.patchSeq = 0;
    patchQueue.discard();
    state.draft = null;
    state.taskId = null;
    exportController.clearTaskState();
    state.compare = false;
    // C22：换组/激活使旧比较会话作废（不在此发命令，服务侧按激活代次拒绝旧帧）。
    state.photoCompare = null;
    variantPair.dataset.open = "0";
    state.serviceFrozen = false;
    state.historyOn = { undo: false, redo: false };
    syncCompareButton();
    // 换图是新的编辑上下文：回到调整态。否则上一张图的裁剪工具视图
    // （源图外棋盘格示意）会残留到新图上，看起来像「画面没换」。
    if (state.tool !== "view") {
      state.tool = "view";
      stageWrap.dataset.tool = "view";
      syncToolTabActive("view");
      document.getElementById("panel-home").hidden = false;
      document.getElementById("panel-tool").hidden = true;
      cropControlsEl.hidden = true;
      localControlsEl.hidden = true;
      repairControlsEl.hidden = true;
      exitLevelMode();
    }
    state.doc = info.document ?? { global: {}, crop: null, local_regions: [], repair_spots: [] };
    // V3-11：打开新照片时以已确认文档重置蒙版段镜像与绘制目标。
    state.manualMaskSegment = state.doc.manual_masks ? structuredClone(state.doc.manual_masks) : null;
    state.maskDrawTarget = null;
    state.selectedRegionId = null;
    state.nextRegionId = allocateRegionId(localRegions(state.doc), 0);
    state.localDrag = null;
    state.revision = info.revision ?? 0;
    state.imagingId = info.snapshot?.imagingId ?? null;
    state.editGeneration = info.renderGeneration ?? 0;
    state.sourceLabel = `${info.sourceKind} ${info.width}×${info.height}`;
    // V3-03/3.1：保存打开回执里的「文件与色彩」判定，供详情浮层渲染。
    state.colorInfo = info.colorInfo ?? null;
    state.sourceKind = info.sourceKind ?? "ordinary";
    // V3-04：保存 RAW 显影能力回执，供「显影」面板按文件说明来源与受限项。
    state.developInfo = info.developInfo ?? null;
    rawDevelopController?.syncFromContext();
    closeColorInfo();
    await refreshPanel();
    await refreshVariantBar();
    // V3-02：换图/切版后作废旧历史回包，关掉上一张图的历史浮层。
    historyController.invalidate();
    historyPanel.hidden = true;
    historyOpenBtn.setAttribute("aria-pressed", "false");
    void refreshHistory();
    buildLocalParams();
    syncControlsFrom(state.doc);
    // C21：冷开/换图接回存档后，镜头面板要按恢复的确认段重绘（否则谎报未启用）。
    void lensController.refresh();
    setBlank(false);
    showFileName(info.fileName ?? path);
    const noteText = archiveNoteText(info.archive);
    status(state.sourceLabel);
    // 重开没有历史：撤销／重做必须先禁用，否则点了才报 service.history.empty
    syncHistory({ undo: 0, redo: 0 });
    // 查档结论单独占一格：它原先写在 #status 上，下一帧状态行一来就被冲掉，
    // 用户根本来不及看到"接回第几版"。
    archiveNoteEl.textContent = noteText;
    await saveStatus.refresh();
    clearError();
    // UI03 D1/T02：同组激活（切图／切方案／另存）保留仍属该组的勾选；
    // 成功换组或回到单图才整体重置。
    const next = adoptActivation(state.workspaceState, info);
    if (next.workspaceId !== state.workspaceState.workspaceId
      || next.bindingGeneration !== state.workspaceState.bindingGeneration) {
      cullingReset();
      state.selectedPairCards.clear();
      state.expandedPairs.clear();
      state.browsePairs = createPairView({ pairs: [] }, next.entries);
    }
    state.workspaceState = next;
    syncProjectSaveButton();
    state.gridOpen = false;
    setCurationBarsVisible(false);
    workspaceView.reset();
    workspaceView.render();
    await requestPreview();
    void workspaceView.refreshThumbs();
    syncViewDirectButton();
}

function setGridOpen(on) {
  if (!isGroup(state.workspaceState)) return;
  state.gridOpen = on;
  // UI05/2.1：工作区导航与网格状态同步，指向同一份 gridOpen，不另立状态。
  const wsCull = document.getElementById("ws-cull");
  const wsEdit = document.getElementById("ws-edit");
  if (wsCull && wsEdit) {
    wsCull.setAttribute("aria-selected", on ? "true" : "false");
    wsEdit.setAttribute("aria-selected", on ? "false" : "true");
  }
  state.workspaceState = setWorkspaceView(state.workspaceState, on ? "grid" : "strip");
  workspaceView.setGridEnabled(on);
  workspaceView.reset();
  workspaceView.render();
  void workspaceView.refreshThumbs();
  // V3-06：网格打开时显示查询/标记条，并加载已存标记与初始结果。
  setCurationBarsVisible(on);
  if (on) {
    refreshCurationQuery();
    void loadCurationMarks();
    const initial = gridInitialFocus(workspaceView.gridEl, state.workspaceState.currentId, document);
    openTopLayer(workspaceView.gridEl, initial);
  } else if (state.topLayer === workspaceView.gridEl) {
    closeTopLayer();
  }
}

function setCurationBarsVisible(on) {
  for (const id of ["curation-bar", "mark-bar"]) {
    const bar = document.getElementById(id);
    if (bar) bar.hidden = !on;
  }
  if (!on) {
    curationPanel.setCompareVisible(false);
    state.culling = hideSuggestions(state.culling);
  } else if (cullingView.shown) {
    state.culling = { ...state.culling, visible: true };
    void cullingFetchVisible();
  }
}

/** 从存档加载当前工作区已存标记（纯投影，不读像素）。 */
async function loadCurationMarks() {
  const ws = state.workspaceState;
  if (!ws?.workspaceId || !state.browseMode) return;
  try {
    const payload = await invoke("prod_curation_marks", { workspaceId: ws.workspaceId });
    if (state.workspaceState?.workspaceId !== ws.workspaceId) return;
    state.curationMarks = {
      ...state.curationMarks,
      flags: payload?.flags ?? {},
      revisions: payload?.revisions ?? {},
      confirmedPairs: payload?.pairs ?? [],
    };
    refreshCurationQuery();
  } catch {
    // 标记读取失败只留空投影，不挡浏览。
  }
  // 轻量元数据按需补：设备/拍摄时间从 EXIF 前部探测，编辑状态查存档。
  try {
    const meta = await invoke("prod_curation_metadata", { workspaceId: ws.workspaceId });
    if (state.workspaceState?.workspaceId !== ws.workspaceId) return;
    state.curationMeta = {
      devices: meta?.devices ?? {},
      times: meta?.times ?? {},
      edited: meta?.edited ?? {},
      pending: meta?.pending ?? 0,
    };
    refreshCurationQuery();
  } catch {
    // 元数据补齐失败保留 null/unknown 投影，不误判为未编辑。
  }
}

/** 原生两种组图入口：只把路径交给服务，清单、排序与验证全在 Rust 侧。 */
async function pickGroup(directory) {
  try {
    if (!(await leaveController.mayLeave("switch", () => pickGroup(directory)))) {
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
  // V3-05/4.2：文件夹入口记录成员指纹，供目录搬移后按内容身份重连。
  let members = null;
  if (kind === "folder") {
    try { members = await invoke("prod_folder_fingerprint", { path }); } catch { /* 指纹失败不挡记录 */ }
  }
  try {
    await invoke("prod_recent_record", {
      path, kind, name: name || String(path).split("/").pop() || String(path),
      lastPhotoId, members,
    });
  } catch { /* 最近使用是辅助信息，失败不打断主流程 */ }
}

/** 刷新空白态的「最近使用」列表（只读入口，点选走与面板相同的打开流程）。 */
async function refreshRecentList() {
  const box = document.getElementById("recent-open-items");
  const wrap = document.getElementById("recent-open-list");
  if (!box || !wrap) return;
  let entries = [];
  try {
    const list = await invoke("prod_recent_list");
    entries = Array.isArray(list) ? list : [];
  } catch { entries = []; }
  box.replaceChildren();
  wrap.hidden = entries.length === 0;
  for (const e of entries) {
    const row = docCreateRecentRow(e);
    box.append(row);
  }
}

function docCreateRecentRow(entry) {
  const row = document.createElement("div");
  row.className = "recent-open-row";
  const open = document.createElement("button");
  open.type = "button";
  open.className = "recent-open-item";
  open.setAttribute("aria-label", `打开最近使用 ${entry.name}`);
  open.textContent = `${entry.kind === "folder" ? "📁" : "▧"} ${entry.name}`;
  open.addEventListener("click", () => {
    void (entry.kind === "folder"
      ? openBrowse([entry.path], "directory")
      : openPath(entry.path));
  });
  const remove = document.createElement("button");
  remove.type = "button";
  remove.className = "recent-open-remove";
  remove.textContent = "×";
  remove.setAttribute("aria-label", `从最近使用移除 ${entry.name}`);
  remove.addEventListener("click", () => {
    void invoke("prod_recent_remove", { path: entry.path })
      .then(() => refreshRecentList())
      .catch((err) => fail(`${err?.message || err}：移除最近使用失败`));
  });
  row.append(open, remove);
  if (entry.kind === "folder") {
    const relink = document.createElement("button");
    relink.type = "button";
    relink.className = "recent-open-relink";
    relink.textContent = "定位文件夹…";
    relink.setAttribute("aria-label", `重连 ${entry.name} 到新位置`);
    relink.addEventListener("click", () => void relinkRecentFolder(entry));
    row.append(relink);
  }
  return row;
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
    const plan = await invoke("prod_folder_reconnect_plan", {
      members: entry.members ?? [], newRoot: chosen,
    });
    const total = plan.total ?? 0;
    const matched = plan.matched ?? 0;
    if (total > 0 && matched === total) {
      await invoke("prod_recent_relink", { oldPath: entry.path, newPath: chosen });
      await refreshRecentList();
      status(`已重连到新位置：${matched}/${total} 张原片内容一致`);
    } else {
      // 保守拒绝：逐项结果里只接回全部可核实的，部分匹配留用户重新定位。
      const detail = (plan.results ?? [])
        .filter((r) => r.outcome !== "match")
        .map((r) => `${r.rel}:${r.outcome}`)
        .slice(0, 5)
        .join("，");
      status(`未重连：仅 ${matched}/${total} 张一致（${detail || "无可用成员"}），请确认目录后重试`);
    }
  } catch (err) {
    fail(`${err?.message || err}：目录重连未完成`);
  }
}

/**
 * V3-05/2.1：接纳浏览清单进入选片，不激活首张、不建编辑会话。
 * 显示覆盖在空白画布上的选片网格；点某张卡片才正式进修图。
 */
async function openBrowse(paths, source) {
  const seq = openSequence.next();
  const info = await invoke("prod_browse_open", { paths, source });
  if (!openSequence.isCurrent(seq)) return;
  state.browseMode = true;
  state.browseScanGeneration = info.scanGeneration ?? 0;
  state.workspaceState = createWorkspaceState(info.workspace);
  state.selectedPairCards.clear();
  state.expandedPairs.clear();
  cullingReset();
  state.curationMarks = createMarkState();
  state.curationMeta = { devices: {}, times: {}, edited: {}, pending: 0 };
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
  setBlank(true);
  workspaceView.reset();
  workspaceView.render();
  workspaceView.setGridEnabled(false);
  // V3-06：浏览入口直接进入网格，显示查询/标记条并加载初始结果与已存标记。
  setCurationBarsVisible(true);
  refreshCurationQuery();
  void loadCurationMarks();
  (document.getElementById("ws-cull") ?? document.getElementById("grid-open-top"))?.focus?.();
  openTopLayer(workspaceView.gridEl);
  status(`选片：${info.fileCount ?? info.workspace?.entries?.length ?? 0} 张照片`);
  syncViewDirectButton();
  if (source === "directory" && paths.length === 1) {
    recordRecent(paths[0], "folder", String(paths[0]).split("/").filter(Boolean).pop());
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
  const info = await invoke("prod_workspace_activate", { photoId });
  const sourcePath = info.sourceDir && info.fileName
    ? `${info.sourceDir}/${info.fileName}`
    : (info.sourceDir ? `${info.sourceDir}/${photoId}` : photoId);
  state.sourcePath = sourcePath;
  await adoptOpenInfo(info, sourcePath);
  if (state.gridOpen) setGridOpen(false);
  // C22 R02：从网格开图成功后，优先聚焦当前图在星标照片条的可见卡片，
  // 不在照片条（未打星）则回退到可见的「展开选图」。
  const stripCard = document.querySelector(
    `#strip-slot [data-photo-card="${photoId}"] [data-open-photo]`,
  );
  (stripCard ?? document.getElementById("grid-open"))?.focus?.();
  status("已切换照片");
  // C27 T05：显式切图才写项目上次位置；自动回退不写。
  void persistProjectState(photoId).catch((error) => fail(`${error?.message || error}：项目位置未保存`));
}

/** 组内切图：失败保持当前图与勾选，坏项反馈落在对应卡片。 */
async function activateGroupPhoto(photoId) {
  if (photoId === state.workspaceState.currentId) {
    setGridOpen(false);
    return;
  }
  const targetId = photoId;
  // UI03 R11：组内离页意图固定原组、发起时的激活与目标；续接只激活该组目标，
  // 不走单图选择器。离开被拦时保留原卡片与触发控件（留在这里不导航）。
  const resume = () => performGroupActivation(targetId);
  try {
    if (!(await leaveController.mayLeave("switch", resume))) {
      status("已留在当前照片：请先处理未保存的编辑");
      return;
    }
    await performGroupActivation(targetId);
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
  }
}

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

// ---- C27 项目与原片重连 ----
const projectEls = {
  dialog: document.getElementById("project-dialog"),
  list: document.getElementById("project-list"),
  note: document.getElementById("project-note"),
  nameDialog: document.getElementById("project-name-dialog"),
  nameInput: document.getElementById("project-name-input"),
  nameNote: document.getElementById("project-name-note"),
  relocateDialog: document.getElementById("project-relocate-dialog"),
  relocateRows: document.getElementById("project-relocate-rows"),
  relocateNote: document.getElementById("project-relocate-note"),
  reconnectDialog: document.getElementById("reconnect-dialog"),
  reconnectList: document.getElementById("reconnect-list"),
  reconnectNote: document.getElementById("reconnect-note"),
  saveBtn: document.getElementById("project-save"),
};
let pendingRelocation = null;
let pendingReconnectSha = null;

function projectDialogOpen(el, initial) {
  el.hidden = false;
  openTopLayer(el, initial ?? el.querySelector("button, input"));
}
function projectDialogClose(el) {
  el.hidden = true;
  if (state.topLayer === el) closeTopLayer();
}

async function showProjectList() {
  try {
    const payload = await invoke("prod_project_list");
    const rows = projectListModel(payload);
    projectEls.list.replaceChildren();
    if (!rows.length) {
      const empty = document.createElement("p");
      empty.className = "dlg-note";
      empty.textContent = "还没有项目。可把当前组另存为项目。";
      projectEls.list.append(empty);
    }
    for (const p of rows) {
      const card = document.createElement("div");
      card.className = "project-card";
      card.setAttribute("role", "listitem");
      const label = document.createElement("span");
      label.setAttribute("aria-label", `项目 ${p.displayName}`);
      label.textContent = `${p.displayName} · ${p.memberCount} 张`;
      const open = document.createElement("button");
      open.textContent = "打开";
      open.setAttribute("aria-label", `打开项目 ${p.displayName}`);
      open.addEventListener("click", () => void openProjectById(p.projectId));
      card.append(label, open);
      if (p.hasRoot) {
        const locate = document.createElement("button");
        locate.textContent = "定位项目文件夹…";
        locate.setAttribute("aria-label", `定位项目文件夹 ${p.displayName}`);
        locate.addEventListener("click", () => void beginRelocation(p.projectId));
        card.append(locate);
      }
      projectEls.list.append(card);
    }
    projectEls.note.textContent = rows.length ? `共 ${rows.length} 个项目` : "";
    projectDialogOpen(projectEls.dialog);
  } catch (error) {
    fail(`${error?.message || error}：项目列表未加载`);
  }
}

async function openProjectById(projectId) {
  if (!(await leaveController.mayLeave("switch", () => openProjectById(projectId)))) {
    status("已留在当前照片：请先处理未保存的编辑");
    return;
  }
  try {
    projectDialogClose(projectEls.dialog);
    const info = await invoke("prod_project_open", { projectId });
    state.sourcePath = info.sourceDir && info.fileName
      ? `${info.sourceDir}/${info.fileName}` : "";
    await adoptOpenInfo(info, state.sourcePath);
    status(`已打开项目 ${info.workspace?.projectId ?? ""}`);
  } catch (error) {
    fail(`${error?.message || error}：项目未打开`);
    await keepCurrentSession();
  }
}

async function showSaveProject() {
  if (!state.workspaceState?.workspaceId || state.workspaceState.projectId) {
    status("当前没有可另存的临时组");
    return;
  }
  try {
    const name = await invoke("prod_project_default_name");
    projectEls.nameInput.value = name || "";
  } catch {
    projectEls.nameInput.value = "";
  }
  projectEls.nameNote.textContent = "";
  projectDialogClose(projectEls.dialog);
  projectDialogOpen(projectEls.nameDialog, projectEls.nameInput);
}

async function confirmSaveProject() {
  const name = projectEls.nameInput.value.trim();
  if (!name) {
    projectEls.nameNote.textContent = "名称不能为空";
    return;
  }
  try {
    const receipt = await invoke("prod_project_save", { displayName: name });
    projectDialogClose(projectEls.nameDialog);
    state.workspaceState = adoptActivation(state.workspaceState, receipt);
    projectEls.saveBtn.hidden = true;
    status(`已保存项目 ${receipt.displayName}`);
  } catch (error) {
    projectEls.nameNote.textContent = `${error?.message || error}`;
  }
}

async function beginRelocation(projectId) {
  try {
    const chosen = await invoke("plugin:dialog|open", { options: { multiple: false, directory: true } });
    if (!chosen) return;
    const root = Array.isArray(chosen) ? chosen[0] : chosen;
    const plan = await invoke("prod_project_relocate_plan", { projectId, newRoot: root });
    pendingRelocation = { projectId, root, ...relocationModel(plan) };
    projectEls.relocateRows.replaceChildren();
    for (const row of pendingRelocation.rows) {
      const line = document.createElement("div");
      line.className = "relocate-row";
      line.setAttribute("role", "listitem");
      const text = document.createElement("span");
      text.textContent = `${row.displayName}：${row.outcome === "match" ? "可重连" : (row.outcome === "mismatch" ? "内容不符" : "未匹配")}`;
      line.append(text);
      if (row.outcome !== "match") {
        const locateOne = document.createElement("button");
        locateOne.textContent = "定位原片…";
        locateOne.setAttribute("aria-label", `定位原片 ${row.displayName}`);
        locateOne.addEventListener("click", () => void beginMemberRelocation(projectId, row.memberId));
        line.append(locateOne);
      }
      projectEls.relocateRows.append(line);
    }
    projectEls.relocateNote.textContent = `${pendingRelocation.matchedIds.length} 张可重连`;
    projectDialogClose(projectEls.dialog);
    projectDialogOpen(projectEls.relocateDialog);
  } catch (error) {
    fail(`${error?.message || error}：定位预检失败`);
  }
}

async function confirmRelocation() {
  if (!pendingRelocation) return;
  try {
    await invoke("prod_project_relocate_commit", {
      projectId: pendingRelocation.projectId,
      newRoot: pendingRelocation.root,
      memberIds: pendingRelocation.matchedIds,
    });
    projectEls.relocateNote.textContent = "定位已保存，可打开项目";
  } catch (error) {
    fail(`${error?.message || error}：定位未保存`);
  }
}

async function beginMemberRelocation(projectId, memberId) {
  try {
    const chosen = await invoke("plugin:dialog|open", {
      options: { multiple: false, filters: photoDialogFilter() },
    });
    if (!chosen) return;
    const path = Array.isArray(chosen) ? chosen[0] : chosen;
    await invoke("prod_project_relocate_member", { projectId, memberId, newPath: path });
    projectEls.relocateNote.textContent = "单张定位已保存";
  } catch (error) {
    fail(`${error?.message || error}：单张定位失败`);
  }
}

async function showReconnect() {
  try {
    const payload = await invoke("prod_project_known_sources", { limit: 50, offset: 0, nameContains: null });
    const rows = reconnectListModel(payload);
    projectEls.reconnectList.replaceChildren();
    if (!rows.length) {
      const empty = document.createElement("p");
      empty.className = "dlg-note";
      empty.textContent = "本机没有可重连的旧编辑记录";
      projectEls.reconnectList.append(empty);
    }
    for (const s of rows) {
      const card = document.createElement("div");
      card.className = "project-card";
      card.setAttribute("role", "listitem");
      const label = document.createElement("span");
      label.setAttribute("aria-label", `旧记录 ${s.fileName}`);
      label.textContent = `${s.fileName} · ${s.oldLocation}`;
      const pick = document.createElement("button");
      pick.textContent = "重连此原片…";
      pick.setAttribute("aria-label", `重连 ${s.fileName}`);
      pick.addEventListener("click", () => void reconnectPicked(s));
      card.append(label, pick);
      projectEls.reconnectList.append(card);
    }
    projectEls.reconnectNote.textContent = "";
    projectDialogOpen(projectEls.reconnectDialog);
  } catch (error) {
    fail(`${error?.message || error}：旧记录未加载`);
  }
}

async function reconnectPicked(source) {
  try {
    const chosen = await invoke("plugin:dialog|open", {
      options: { multiple: false, filters: photoDialogFilter() },
    });
    if (!chosen) return;
    const newPath = Array.isArray(chosen) ? chosen[0] : chosen;
    const oldPath = source.oldLocation && source.fileName
      ? `${source.oldLocation}/${source.fileName}` : source.fileName;
    await invoke("prod_project_reconnect", {
      oldSha256: source.sha256,
      oldPath,
      newPath,
    });
    pendingReconnectSha = source.sha256;
    projectEls.reconnectNote.textContent = "已核验并重连，正在打开…";
    projectDialogClose(projectEls.reconnectDialog);
    const info = await invoke("prod_project_open_source", { path: newPath });
    state.sourcePath = newPath;
    await adoptOpenInfo(info, newPath);
    status("已重连原片（未创建项目）");
  } catch (error) {
    fail(`${error?.message || error}：重连失败`);
  }
}

/** V3-02：异常退出后从档库列出最近一次完整保存，选一项按规范路径重开。 */
async function showRecentSaved() {
  const dialog = document.getElementById("recent-dialog");
  const list = document.getElementById("recent-list");
  const note = document.getElementById("recent-note");
  note.textContent = "";
  try {
    const entries = await invoke("prod_recent_saved");
    list.replaceChildren();
    if (!Array.isArray(entries) || !entries.length) {
      const empty = document.createElement("p");
      empty.textContent = "本机还没有已保存的编辑";
      list.append(empty);
    } else {
      for (const entry of entries) {
        const card = document.createElement("div");
        const label = document.createElement("span");
        const when = entry.updatedAt
          ? new Date(entry.updatedAt * 1000).toLocaleString()
          : "时间未知";
        label.textContent = `${entry.fileName} · ${entry.variantName || "默认"} · 修订 ${entry.revision} · ${when}`;
        const open = document.createElement("button");
        open.textContent = "继续";
        open.setAttribute("aria-label", `打开 ${entry.fileName}`);
        open.addEventListener("click", () => void continueRecent(entry));
        card.append(label, open);
        list.append(card);
      }
    }
    projectDialogOpen(dialog);
  } catch (error) {
    fail(`${error?.message || error}：读取最近保存失败`);
  }
}

async function continueRecent(entry) {
  const dialog = document.getElementById("recent-dialog");
  if (!entry.sourcePath) {
    document.getElementById("recent-note").textContent = "该记录没有可用的原片路径，请用「重连原片」定位";
    return;
  }
  try {
    const info = await invoke("prod_open", { path: entry.sourcePath });
    state.sourcePath = entry.sourcePath;
    await adoptOpenInfo(info, entry.sourcePath);
    projectDialogClose(dialog);
    status(`已从最近保存继续：${entry.fileName}`);
  } catch (error) {
    document.getElementById("recent-note").textContent =
      `原片可能已离线，请用「重连原片」定位：${error?.message || error}`;
  }
}

document.getElementById("save-copy").addEventListener("click", () => void saveEditCopy());
async function saveEditCopy() {
  try {
    const hint = await invoke("prod_boot_hint").catch(() => ({}));
    let chosen = hint?.lceditSave;
    if (!chosen) {
      chosen = await invoke("plugin:dialog|save", {
        options: {
          title: "另存编辑副本",
          defaultPath: "edit-copy.lcedit",
          filters: [{ name: "LumiCraft 编辑副本", extensions: ["lcedit"] }],
        },
      }).catch(() => null);
    }
    if (!chosen) return;
    const summary = await invoke("prod_edit_copy_save", { path: chosen });
    status(`已另存编辑副本：${summary.sourceFileName}（副本不含历史与原片本体）`);
  } catch (error) {
    fail(`${error?.message || error}：另存副本失败，原编辑仍在`);
  }
}

document.getElementById("open").addEventListener("click", pickAndOpen);
document.getElementById("blank-open").addEventListener("click", pickAndOpen);
document.getElementById("open-group").addEventListener("click", () => pickGroup(false));
document.getElementById("open-folder").addEventListener("click", () => pickGroup(true));
document.getElementById("blank-open-group").addEventListener("click", () => pickGroup(false));
document.getElementById("blank-open-folder").addEventListener("click", () => pickGroup(true));
document.getElementById("project-open").addEventListener("click", () => void showProjectList());
document.getElementById("blank-project-open").addEventListener("click", () => void showProjectList());
// V3-06：命名组图入口（在选片网格工具条）。
document.getElementById("photo-set-open")?.addEventListener("click", () => void refreshPhotoSetList());
document.getElementById("blank-reconnect").addEventListener("click", () => void showReconnect());
document.getElementById("blank-recent").addEventListener("click", () => void showRecentSaved());
document.getElementById("recent-cancel").addEventListener("click", () => {
  projectDialogClose(document.getElementById("recent-dialog"));
});
projectEls.saveBtn.addEventListener("click", () => void showSaveProject());
projectEls.nameInput.addEventListener("input", () => { projectEls.nameNote.textContent = ""; });
document.getElementById("project-name-cancel").addEventListener("click", () => projectDialogClose(projectEls.nameDialog));
document.getElementById("project-name-confirm").addEventListener("click", () => void confirmSaveProject());
document.getElementById("project-dialog-close").addEventListener("click", () => projectDialogClose(projectEls.dialog));
document.getElementById("project-save-here").addEventListener("click", () => void showSaveProject());
document.getElementById("project-relocate-cancel").addEventListener("click", () => {
  projectDialogClose(projectEls.relocateDialog);
  pendingRelocation = null;
});
document.getElementById("project-relocate-confirm").addEventListener("click", () => void confirmRelocation());
document.getElementById("project-relocate-open").addEventListener("click", () => {
  if (pendingRelocation) void openProjectById(pendingRelocation.projectId);
});
document.getElementById("reconnect-cancel").addEventListener("click", () => projectDialogClose(projectEls.reconnectDialog));

exportController.bindButtons();


// 外部自动化按「窗口内容区原点 + 视口内中心」换算屏幕点；只报矩形，不报像素。
function geometrySnapshot() {
  const discs = [];
  for (const face of document.querySelectorAll("[data-testid^='disc-face-']")) {
    const rect = face.getBoundingClientRect();
    discs.push({
      id: face.dataset.testid.slice("disc-face-".length),
      cx: rect.left + rect.width / 2,
      cy: rect.top + rect.height / 2,
      radius: rect.width / 2,
    });
  }
  const cv = canvas.getBoundingClientRect();
  return {
    screenX: window.screenX,
    screenY: window.screenY,
    dpr: window.devicePixelRatio,
    innerWidth: window.innerWidth,
    innerHeight: window.innerHeight,
    // UI04：右栏共享滚动容器的当前位置，供既有几何诊断核对进出专用栏的接续。
    panelScrollTop: panelEl.scrollTop,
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
    discs,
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

// ---- C10：按项同步与「我的预设」----
// 两个入口共用同一套 C05 项选择器；组件只发选择结果，语义与校验都在服务里。
async function c10Candidates() {
  if (!state.c10Candidates) state.c10Candidates = await invoke("prod_preset_candidates");
  return state.c10Candidates;
}

function openItemDialog({ title, note, items, keys, onConfirm }) {
  state.c10Confirm = onConfirm;
  const picked = createItemSelection(items);
  if (keys?.length) picked.set(keys);
  state.c10Selection = picked;
  c10TitleEl.textContent = title;
  c10NoteEl.textContent = note;
  const current = picked.keys();
  c10ItemsEl.replaceChildren(...items.map((item) => {
    const label = document.createElement("label");
    const box = document.createElement("input");
    box.type = "checkbox";
    box.dataset.key = item.key;
    box.checked = current.includes(item.key);
    box.addEventListener("change", () => picked.toggle(item.key));
    label.append(box, document.createTextNode(item.label));
    return label;
  }));
  const syncPanel = document.getElementById("sync-targets");
  if (syncPanel) syncPanel.hidden = true;
  document.getElementById("c10-confirm").disabled = false;
  c10DialogEl.hidden = false;
  // UI03 D3：确认窗初始焦点在始终可用的「取消」，加载完成不抢焦点。
  openTopLayer(c10DialogEl, document.getElementById("c10-cancel"));
  clearError();
}

document.getElementById("c10-cancel").addEventListener("click", () => {
  c10DialogEl.hidden = true;
  state.c10Confirm = null;
  if (state.topLayer === c10DialogEl) closeTopLayer();
});
document.getElementById("c10-confirm").addEventListener("click", () => {
  const confirm = state.c10Confirm;
  const keys = state.c10Selection?.keys() ?? [];
  c10DialogEl.hidden = true;
  state.c10Confirm = null;
  if (state.topLayer === c10DialogEl) closeTopLayer();
  confirm?.(keys);
});

async function runSync(req, targetCount) {
  const hasSegments = req?.segments?.rawDevelop === true || req?.segments?.geometry === true;
  const hasKeys = (req?.keys ?? []).length > 0
    || (req?.film?.keys ?? []).length > 0
    || (req?.lightColorKeys ?? []).length > 0
    || hasSegments;
  if (!req || !hasKeys) {
    status("未勾选调整项，未启动同步");
    return;
  }
  const out = await invoke("prod_sync_begin", { req });
  const targetIds = req.targetIds ?? [];
  state.syncJobId = out.id;
  syncStopBtn.hidden = false;
  status(`同步已接纳 ${targetIds.length} 张 / ${(req.keys ?? []).length} 项，正在运行…`);
  clearError();
  pollSync(out.id);
}

function pollSync(id) {
  clearTimeout(state.syncPoll);
  const tick = async () => {
    try {
      const batch = await invoke("prod_sync_status", { id });
      if (!batch) return;
      taskController.show({ kind: "sync", batch, generation: taskController.generation() });
      if (!batch.done) {
        state.syncPoll = setTimeout(tick, 250);
        return;
      }
      syncStopBtn.hidden = true;
      state.syncJobId = null;
      const tally = outcomeSummary(batch);
      status(`同步完成：已保存 ${tally.saved}、无变化 ${tally.unchanged}、跳过 ${tally.skipped}、失败 ${tally.failed}、未执行 ${tally.notRun}`);
      const failures = batch.items
        .filter((item) => item.outcome.kind === "failed")
        .map((item) => `${item.photoId}: ${item.outcome.reason}`);
      if (failures.length) fail(failures.join("；"));
    } catch (error) {
      syncStopBtn.hidden = true;
      fail(error?.message || String(error));
    }
  };
  state.syncPoll = setTimeout(tick, 250);
}

/** UI03 D2/T06：把预查结果渲染成可核对的逐目标方案行。 */
function renderSyncTargets(panel, presented) {
  panel.hidden = false;
  panel.replaceChildren();
  const source = captureSyncSource(readEditorContext());
  const head = document.createElement("p");
  head.className = "sync-source";
  head.textContent = `来源：${state.workspaceState.entries.find((e) => e.photoId === source.sourcePhotoId)?.name ?? source.sourcePhotoId}（${source.noRecord ? "默认方案（未首存）" : source.variantId}）`;
  panel.append(head);
  for (const row of presented.rows) {
    const line = document.createElement("div");
    line.className = "sync-target-row";
    line.dataset.photo = row.photoId;
    const label = document.createElement("span");
    label.textContent = `${row.name}：`;
    line.append(label);
    if (row.status === "unavailable" || !row.bindingSha256) {
      const reason = document.createElement("em");
      reason.className = "sync-unavailable";
      reason.textContent = `不可用（${row.reason ?? "archive.unavailable"}）`;
      line.append(reason);
    } else if (!row.variants.length) {
      const badge = document.createElement("span");
      badge.textContent = "默认方案（无存档）";
      line.append(badge);
    } else {
      const select = document.createElement("select");
      select.dataset.syncVariant = row.photoId;
      select.setAttribute("aria-label", `${row.name} 的目标方案`);
      for (const v of row.variants) {
        const option = document.createElement("option");
        option.value = v.variantId;
        option.textContent = `${v.name || "默认方案"} · 第 ${v.revision} 版${v.current ? "（当前）" : ""}`;
        select.append(option);
      }
      select.value = row.chosen ?? row.variants[0].variantId;
      select.addEventListener("change", () => {
        if (!state.syncPrecheck || !state.syncContext) return;
        const choices = collectSyncChoices(panel);
        state.syncPresented = presentTargets(state.syncPrecheck, choices);
        refreshSyncConfirm();
      });
      line.append(select);
    }
    panel.append(line);
  }
}

function collectSyncChoices(panel) {
  const choices = {};
  for (const select of panel.querySelectorAll("[data-sync-variant]")) {
    choices[select.dataset.syncVariant] = select.value;
  }
  return choices;
}

function refreshSyncConfirm() {
  const ok = Boolean(state.syncPresented?.confirmable);
  document.getElementById("c10-confirm").disabled = !ok;
}

syncOpenBtn.addEventListener("click", () => {
  try {
    const group = state.workspaceState;
    const targets = orderedTargets(group, group.currentId, selectedPhotoIds(group));
    if (!targets.length) throw new Error("请先勾选其它照片（同步不含当前照片）");
    const context = readEditorContext();
    Promise.all([
      c10Candidates(),
      invoke("prod_sync_precheck", {
        req: { workspaceId: group.workspaceId, targetIds: targets },
      }),
    ]).then(([{ items, filmItems }, precheck]) => {
      state.syncContext = context;
      state.syncPrecheck = precheck;
      state.syncPresented = presentTargets(precheck, null);
      openItemDialog({
        title: "按项同步到所选",
        note: `来源：当前照片；目标：${targets.length} 张已勾选照片。未勾选的项目保持各自原值。`,
        items: [...items, ...(filmItems || [])],
        keys: [],
        onConfirm: (keys) => {
          const panel = document.getElementById("sync-targets");
          const choices = collectSyncChoices(panel);
          const req = buildFormalSyncRequest(
            {
              workspaceId: group.workspaceId,
              sourcePhotoId: group.currentId,
              activationId: context.activationId,
              editContext: context.editContext,
              baseRevision: context.revision,
              sourceVariantId: context.variant?.variantId ?? null,
              targetIds: targets,
            },
            captureSyncSource(context),
            state.syncPresented.rows,
            choices,
            keys,
          );
          runSync(req, targets.length).catch((error) => fail(error?.message || String(error)));
        },
      });
      renderSyncTargets(document.getElementById("sync-targets"), state.syncPresented);
      refreshSyncConfirm();
    }).catch((error) => fail(error?.message || String(error)));
  } catch (error) {
    fail(error?.message || String(error));
  }
});

syncStopBtn.addEventListener("click", () => {
  if (state.syncJobId == null) return;
  invoke("prod_sync_stop", { id: state.syncJobId })
    .then(() => status("已请求停止剩余目标；已保存项保留"))
    .catch((error) => fail(error?.message || String(error)));
});

document.getElementById("preset-save").addEventListener("click", () => {
  const name = presetNameEl.value.trim();
  if (!name) {
    fail("请填写预设名称（1–64 字）");
    return;
  }
  c10Candidates().then(({ items, filmItems }) => {
    // C20-R11：胶片三项与基础项共用同一选择表；选中的胶片键由服务投影为类型化补丁。
    const allItems = [...items, ...(filmItems || [])];
    openItemDialog({
      title: "按项命名保存",
      note: `预设「${name}」只保存当前照片已确认的所选项目，不写照片修订。`,
      items: allItems,
      keys: [],
      onConfirm: (keys) => {
        const filmKeys = keys.filter((key) => String(key).startsWith("style.film_"));
        const scalarKeys = keys.filter((key) => !String(key).startsWith("style.film_"));
        invoke("prod_preset_save", {
          req: {
            name,
            keys: scalarKeys,
            film: { keys: filmKeys },
            activation: state.activationId,
            editContext: state.editContext,
          },
        }).then((out) => {
          presetNameEl.value = "";
          status(`已保存预设「${out.name}」`);
          return styleController.refreshPresets();
        }).catch((error) => fail(error?.message || String(error)));
      },
    });
  }).catch((error) => fail(error?.message || String(error)));
});

// ---- C26：方案条、另存、切换与并排比较 ----
const variantBar = document.getElementById("variant-bar");
const variantSelect = document.getElementById("variant-select");
const variantPair = document.getElementById("variant-pair");

async function refreshVariantBar() {
  if (!state.sourcePath || !state.variant) {
    variantBar.hidden = true;
    return;
  }
  variantBar.hidden = false;
  const out = await invoke("prod_variant_list").catch(() => null);
  const options = out?.variants ?? [];
  variantSelect.replaceChildren(...options.map((entry) => {
    const option = document.createElement("option");
    option.value = entry.variantId;
    option.textContent = entry.name || "默认方案";
    return option;
  }));
  if (state.variant?.variantId) variantSelect.value = state.variant.variantId;
}

// ---- V3-02：版本与历史浮层 ----
const historyPanel = document.getElementById("history-panel");
const historyOpenBtn = document.getElementById("history-open");
const historySavePoints = document.getElementById("history-save-points");
const historySteps = document.getElementById("history-steps");
const historyPointName = document.getElementById("history-point-name");

const historyController = createHistoryController({
  view: () => invoke("prod_history_view"),
  createPoint: (name) => invoke("prod_save_point_create", { name }),
  deletePoint: (pointId) => invoke("prod_save_point_delete", { pointId }),
  gotoStep: (stepId) => invoke("prod_history_goto", { stepId }),
  fail: (message) => fail(message),
  matches: (view) => !view || !view.activationId || view.activationId === state.activationId,
});

function renderHistory(view) {
  if (!view) return;
  historySavePoints.replaceChildren(
    ...view.savePoints.map((point) => {
      const row = document.createElement("div");
      row.className = "history-row";
      const label = document.createElement("span");
      label.className = "history-label";
      label.textContent = point.name;
      label.title = point.name;
      const jump = document.createElement("button");
      jump.textContent = "回到此步";
      jump.addEventListener("click", () => {
        historyController.gotoStep(point.stepId).then((r) => {
          status(r.ok ? `已回到保存点「${point.name}」` : `无法回到该步：${r.reason}`);
          if (r.ok) adoptVariantReceipt().catch((e) => fail(e?.message || String(e)));
        });
      });
      const del = document.createElement("button");
      del.textContent = "删除";
      del.title = "删除保存点（不改历史步骤）";
      del.addEventListener("click", () => {
        historyController.deletePoint(point.pointId).then((r) => {
          status(r.ok ? "已删除保存点" : `删除失败：${r.reason}`);
          if (r.ok) renderHistory(historyController.state());
        });
      });
      row.append(label, jump, del);
      return row;
    }),
  );
  if (!historySavePoints.childElementCount) {
    const empty = document.createElement("span");
    empty.className = "dlg-note";
    empty.textContent = "还没有保存点。输入名称可固定当前这一步。";
    historySavePoints.append(empty);
  }
  const steps = [...view.redo].reverse().concat(view.undo.slice().reverse(), view.current ? [view.current] : []);
  historySteps.replaceChildren(
    ...steps.map((step) => {
      const row = document.createElement("div");
      row.className = `history-row${step.current ? " is-current" : ""}`;
      const label = document.createElement("span");
      label.className = "history-label";
      // V3-03/1.4：可辨认步骤优先显示动作名；无法识别时回退到步骤与版本，不补造。
      label.textContent = step.actionLabel
        ? `${step.actionLabel} · r${step.revision}`
        : `r${step.revision} · ${step.stepId}`;
      label.title = step.actionLabel ? `${step.actionLabel}（r${step.revision} · ${step.stepId}）` : label.textContent;
      const jump = document.createElement("button");
      jump.textContent = "回到此步";
      jump.disabled = !!step.current;
      jump.addEventListener("click", () => {
        historyController.gotoStep(step.stepId).then((r) => {
          status(r.ok ? `已回到步骤 ${step.stepId}` : `无法回到该步：${r.reason}`);
          if (r.ok) adoptVariantReceipt().catch((e) => fail(e?.message || String(e)));
        });
      });
      row.append(label, jump);
      return row;
    }),
  );
}

async function refreshHistory() {
  if (historyPanel.hidden) return;
  const view = await historyController.refresh();
  renderHistory(view);
}

function toggleHistoryPanel() {
  const open = historyPanel.hidden;
  historyPanel.hidden = !open;
  historyOpenBtn.setAttribute("aria-pressed", open ? "true" : "false");
  if (open) refreshHistory().catch((e) => fail(e?.message || String(e)));
}

document.getElementById("history-close").addEventListener("click", toggleHistoryPanel);
historyOpenBtn.addEventListener("click", toggleHistoryPanel);
document.getElementById("history-point-add").addEventListener("click", () => {
  const name = historyPointName.value;
  if (!validPointName(name)) {
    status("保存点名称需为 1–64 字且不含换行");
    return;
  }
  historyController.createPoint(name).then((r) => {
    if (r.ok) {
      historyPointName.value = "";
      status("已建立保存点");
      // 控制器已刷新投影，但 DOM 列表由 renderHistory 渲染，必须同步重画。
      renderHistory(historyController.state());
    } else {
      status(`建立保存点失败：${r.reason}`);
    }
  });
});
historyPointName.addEventListener("keydown", (event) => {
  if (event.key !== "Enter") return;
  event.preventDefault();
  document.getElementById("history-point-add").click();
});

async function adoptVariantReceipt() {
  if (!state.sourcePath) return;
  // 不能走 prod_open：那会把组图激活换成单图，丢失照片栏与导出清单。
  const info = await invoke("prod_variant_receipt", { path: state.sourcePath });
  await adoptOpenInfo(info, state.sourcePath);
  void refreshHistory();
}

async function switchVariant() {
  const target = variantSelect.value;
  if (!target || target === state.variant?.variantId) return;
  const req = {
    workspaceId: state.workspaceState.workspaceId || state.workspaceExportId,
    photoId: state.currentPhotoId,
    activationId: state.activationId,
    variantId: state.variant?.variantId ?? null,
    targetVariantId: target,
    abandon: false,
  };
  try {
    await invoke("prod_variant_switch", { req });
    await adoptVariantReceipt();
    status(`已切到方案「${variantSelect.selectedOptions[0]?.textContent ?? target}」`);
  } catch (error) {
    fail(error?.message || String(error));
    await refreshVariantBar();
  }
}

const variantNameDialog = document.getElementById("variant-name-dialog");
const variantNameInput = document.getElementById("variant-name-input");

function openVariantSaveAsDialog() {
  if (!state.variant) return;
  variantNameInput.value = `${state.variant.name || "默认方案"} 副本`;
  variantNameDialog.hidden = false;
  variantNameInput.focus();
  variantNameInput.select();
  clearError();
}

async function saveVariantAs() {
  const name = variantNameInput.value.trim();
  variantNameDialog.hidden = true;
  if (!name || !state.variant) return;
  const req = {
    workspaceId: state.workspaceState.workspaceId || state.workspaceExportId,
    photoId: state.currentPhotoId,
    activationId: state.activationId,
    variantId: state.variant.variantId,
    name,
    abandon: false,
  };
  try {
    await invoke("prod_variant_save_as", { req });
    await adoptVariantReceipt();
    status(`已另存方案「${name}」`);
  } catch (error) {
    fail(error?.message || String(error));
  }
}

// 并排比较帧：4B LE 元数据长度 + JSON + 紧凑 RGBA8，元数据自带会话／侧别／意图。
// 与画布帧同布局，但归属字段不同，版本独立；绘制前必须逐项复核本次开场归属。
function decodeCompareFrame(buf, expected) {
  const view = new DataView(buf);
  if (buf.byteLength < 4) throw new Error("frame_truncated_header");
  const metaLen = view.getUint32(0, true);
  if (metaLen === 0 || metaLen > 64 * 1024 || 4 + metaLen >= buf.byteLength) {
    throw new Error("frame_meta_size");
  }
  const meta = JSON.parse(new TextDecoder().decode(new Uint8Array(buf, 4, metaLen)));
  if (meta.version !== 1) throw new Error("frame_version");
  // V3-03/3.3：比较帧也携带目标色彩空间；srgb/display-p3 都合法，未知拒收。
  if (meta.colorSpace !== "srgb" && meta.colorSpace !== "display-p3") {
    throw new Error("frame_color_space");
  }
  if (!meta.width || !meta.height) throw new Error("frame_dimension");
  // 归属门禁：会话、侧别、意图都必须是发起时捕获的同一份，拒绝旧帧与串侧帧。
  if (meta.sessionId !== expected.sessionId) throw new Error("compare_stale_session");
  if (meta.side !== expected.side) throw new Error("compare_wrong_side");
  if (meta.intent !== expected.intent) throw new Error("compare_stale_intent");
  // V3-03/3.4：换屏后旧环境的比较帧即使会话/侧别/意图都对也要丢弃。
  if ((meta.displayGeneration ?? 0) !== (expected.displayGeneration ?? 0)) {
    throw new Error("compare_stale_display");
  }
  const need = meta.width * meta.height * 4;
  if (meta.width > expected.maxWidth || meta.height > expected.maxHeight) {
    throw new Error("frame_exceeds_canvas");
  }
  if (buf.byteLength !== 4 + metaLen + need) throw new Error("frame_pixel_length");
  const rgba = new Uint8ClampedArray(buf, 4 + metaLen, need);
  return { meta, imageData: new ImageData(rgba, meta.width, meta.height) };
}

function drawCompareSide(side, canvas, bytes, expected) {
  const { meta, imageData } = decodeCompareFrame(bytes, expected);
  const ratio = window.devicePixelRatio || 1;
  const rect = canvas.getBoundingClientRect();
  canvas.width = Math.max(1, Math.round(rect.width * ratio));
  canvas.height = Math.max(1, Math.round(rect.height * ratio));
  // V3-03/3.4：按帧自带色域建上下文，避免把 P3 像素画进 sRGB 画布被改色。
  const ctx = canvas.getContext("2d", { colorSpace: meta.colorSpace });
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  // 1:1 对设备像素：帧物理尺寸即画布物理尺寸，居中放置仅处理边框取整。
  ctx.putImageData(
    imageData,
    Math.round((canvas.width - meta.width) / 2),
    Math.round((canvas.height - meta.height) / 2),
  );
  // Not an ACK or a render request: the actual pixels passed putImageData.
  fix02("compare-draw", {
    sessionId: meta.sessionId, side: meta.side, intent: meta.intent, planId: meta.planId,
  });
}

async function refreshCompareFrames() {
  const sessionId = state.compareSession;
  if (!sessionId) return;
  const mode = state.view === "full100" ? "full100" : "fit";
  for (const side of [0, 1]) {
    const canvas = document.getElementById(side === 0 ? "variant-left-canvas" : "variant-right-canvas");
    const rect = canvas.getBoundingClientRect();
    const intent = ++state.compareIntent[side];
    const width = Math.max(1, Math.round(rect.width * (window.devicePixelRatio || 1)));
    const height = Math.max(1, Math.round(rect.height * (window.devicePixelRatio || 1)));
    const requestedDisplay = displayReqFields();
    try {
      // C31/T08：并排帧与画布帧共用收包即确认接缝，按会话/侧别/意图归还 IPC 租约。
      const bytes = await withFrameAck(
        invoke("prod_variant_compare_frame", {
          req: {
            sessionId,
            side,
            intent,
            mode,
            width,
            height,
            x: state.region?.x ?? 0,
            y: state.region?.y ?? 0,
            ...requestedDisplay,
          },
        }),
        (key) => invoke("prod_frame_ack", { key }),
        `compare:${sessionId}:${side}:${intent}`,
      );
      // IPC 成功后再复核：比较会话未被退出／替换，仍可交付本侧帧。
      if (state.compareSession !== sessionId) continue;
      drawCompareSide(side, canvas, bytes, {
        sessionId,
        side,
        intent,
        maxWidth: width,
        maxHeight: height,
        displayGeneration: requestedDisplay.displayGeneration,
      });
    } catch (error) {
      status(error?.message || String(error));
    }
  }
}

/** 用方案列表填充比较两侧下拉；名称缺失时退回 ID。 */
function populateCompareSelects(variants, sides) {
  const left = document.getElementById("compare-left");
  const right = document.getElementById("compare-right");
  const fill = (select, selected) => {
    select.replaceChildren();
    for (const v of variants) {
      const option = document.createElement("option");
      option.value = v.variantId;
      option.textContent = v.name || v.variantId;
      option.selected = v.variantId === selected;
      select.appendChild(option);
    }
  };
  fill(left, sides.left);
  fill(right, sides.right);
}

/** 换侧：交换状态下两侧并重开比较会话。 */
async function swapVariantCompare() {
  if (!state.compareSession) return;
  const swapped = swapCompareSides({ left: state.compareLeft, right: state.compareRight });
  state.compareLeft = swapped.left;
  state.compareRight = swapped.right;
  await invoke("prod_variant_compare_close", { sessionId: state.compareSession }).catch(() => false);
  state.compareSession = null;
  await openVariantCompare();
}

async function openVariantCompare() {
  if (!state.variant) return;
  if (state.compareSession) {
    await invoke("prod_variant_compare_close", { sessionId: state.compareSession }).catch(() => false);
    state.compareSession = null;
  }
  const out = await invoke("prod_variant_list").catch(() => null);
  const variants = out?.variants ?? [];
  const chosen = resolveCompareSides(state.compareLeft, state.compareRight);
  if (variants.length < 2 && !chosen) {
    status("还没有第二套方案：先「另存方案」再比较");
    return;
  }
  // 首次打开或选侧失效时，用纯逻辑给出默认两侧并填充下拉。
  const fallback = defaultCompareSides(variants, state.variant.variantId);
  const sides = chosen ?? resolveCompareSides(fallback.left, fallback.right);
  if (!sides) {
    status("还没有第二套方案：先「另存方案」再比较");
    return;
  }
  state.compareLeft = sides.left;
  state.compareRight = sides.right;
  populateCompareSelects(variants, sides);
  try {
    const open = await invoke("prod_variant_compare_open", {
      leftVariantId: sides.left,
      rightVariantId: sides.right,
    });
    state.compareSession = open.sessionId;
    state.compareIntent = [0, 0];
    document.getElementById("variant-left-name").textContent = open.left.name || "方案";
    document.getElementById("variant-right-name").textContent = open.right.name || "方案";
    variantPair.dataset.open = "1";
    document.getElementById("variant-compare").setAttribute("aria-pressed", "true");
    await refreshCompareFrames();
  } catch (error) {
    fail(error?.message || String(error));
  }
}

async function closeVariantCompare() {
  if (!state.compareSession) return;
  await invoke("prod_variant_compare_close", { sessionId: state.compareSession }).catch(() => false);
  state.compareSession = null;
  variantPair.dataset.open = "0";
  document.getElementById("variant-compare").setAttribute("aria-pressed", "false");
}

async function continueVariantCompare(side) {
  if (!state.compareSession) return;
  try {
    await invoke("prod_variant_compare_continue", { sessionId: state.compareSession, side });
    await closeVariantCompare();
    await adoptVariantReceipt();
    status(`已切到第 ${side + 1} 侧方案续修`);
  } catch (error) {
    fail(error?.message || String(error));
  }
}

// ---- C22 D2/D3：同组两张不同照片的并排比较 ----
/** 双照片取帧：复用比较帧协议与收包 ACK，左右独立意图，逐侧核会话/侧别/意图。 */
async function refreshPhotoCompareFrames() {
  const pc = state.photoCompare;
  if (!pc) return;
  const mode = pc.view === "full100" ? "full100" : "fit";
  for (const side of [0, 1]) {
    const canvas = document.getElementById(side === 0 ? "variant-left-canvas" : "variant-right-canvas");
    const rect = canvas.getBoundingClientRect();
    const intent = ++state.compareIntent[side];
    const width = Math.max(1, Math.round(rect.width * (window.devicePixelRatio || 1)));
    const height = Math.max(1, Math.round(rect.height * (window.devicePixelRatio || 1)));
    const info = side === 0 ? pc.left : pc.right;
    if (info.reason) continue; // 不可用侧不取帧、不用对侧或旧帧替代。
    const requestedDisplay = displayReqFields();
    try {
      const bytes = await withFrameAck(
        invoke("prod_variant_compare_frame", {
          req: {
            sessionId: pc.sessionId, side, intent, mode, width, height,
            x: pc.origin[side].x, y: pc.origin[side].y,
            ...requestedDisplay,
          },
        }),
        (key) => invoke("prod_frame_ack", { key }),
        `compare:${pc.sessionId}:${side}:${intent}`,
      );
      if (state.photoCompare !== pc || pc.sessionId !== state.photoCompare.sessionId) continue;
      drawCompareSide(side, canvas, bytes, {
        sessionId: pc.sessionId, side, intent, maxWidth: width, maxHeight: height,
        displayGeneration: requestedDisplay.displayGeneration,
      });
    } catch (error) {
      // 单侧失败只标该侧，不遮掉另一侧；状态行说明原因。
      status(`${info.fileName || "一侧"}：${error?.message || error}`);
    }
  }
}

async function openPhotoCompare(leftId, rightId) {
  const ws = state.workspaceState;
  if (!ws?.workspaceId) return;
  if (state.compareSession) await closeVariantCompare();
  await closePhotoCompare();
  try {
    const open = await invoke("prod_photo_compare_open", {
      workspaceId: ws.workspaceId, leftPhotoId: leftId, rightPhotoId: rightId,
    });
    if (!open.installed) {
      status("两张照片都不可用，无法比较");
      return;
    }
    state.photoCompare = {
      sessionId: open.sessionId,
      workspaceId: ws.workspaceId,
      left: open.left, right: open.right,
      leftId, rightId,
      view: "fit",
      origin: [{ x: 0, y: 0 }, { x: 0, y: 0 }],
    };
    state.compareIntent = [0, 0];
    document.getElementById("variant-left-name").textContent =
      `${open.left.fileName || "左"}${open.left.reason ? `（${open.left.reason}）` : ""}`;
    document.getElementById("variant-right-name").textContent =
      `${open.right.fileName || "右"}${open.right.reason ? `（${open.right.reason}）` : ""}`;
    variantPair.dataset.open = "1";
    // C22 R03：比较查看层先退掉网格的最上层占用，再独占键盘；Esc 只退比较这一层。
    if (state.topLayer === workspaceView.gridEl) closeTopLayer();
    openTopLayer(variantPair, document.getElementById("variant-choose-left"));
    await refreshPhotoCompareFrames();
  } catch (error) {
    fail(error?.message || String(error));
  }
}

async function closePhotoCompare() {
  const pc = state.photoCompare;
  if (!pc) return;
  await invoke("prod_variant_compare_close", { sessionId: pc.sessionId }).catch(() => false);
  state.photoCompare = null;
  variantPair.dataset.open = "0";
  // 直出查看禁用过「续修」按钮，退出后恢复默认可用态（下一次比较会重设）。
  const chooseRight = document.getElementById("variant-choose-right");
  if (chooseRight) {
    chooseRight.disabled = false;
    chooseRight.removeAttribute("title");
  }
  if (state.topLayer === variantPair) closeTopLayer();
  // 查看层关闭只回网格并聚焦「双图比较」，不切图。
  workspaceView.returnFromCompareView?.();
}

/**
 * V3-05/3.3：临时查看配对 JPEG 的相机直出。复用比较会话（只读、退出恢复取景、
 * 迟到帧按代次隔离），右侧标「相机直出」并禁用续修，确保不切换编辑文件。
 */
async function viewDirectJpeg() {
  const jpegId = directJpegFor(state.browsePairs, state.currentPhotoId);
  const rawId = state.currentPhotoId;
  if (!jpegId || !rawId) {
    status("当前照片没有可查看的配对直出");
    return;
  }
  await openPhotoCompare(rawId, jpegId);
  if (!state.photoCompare) return;
  state.photoCompare.directView = true;
  const rightName = document.getElementById("variant-right-name");
  if (rightName) rightName.textContent = `${rightName.textContent}（相机直出 · 未修改）`;
  // 直出侧禁止续修：查看只换画面，不把编辑文件切到 JPEG。
  const chooseRight = document.getElementById("variant-choose-right");
  if (chooseRight) {
    chooseRight.disabled = true;
    chooseRight.title = "查看直出不会切换编辑文件";
  }
  status("正在查看相机直出 · 编辑仍在 RAW，按 Esc 返回");
}

/** 更新「看直出」按钮：仅当正在修某个合并对的 RAW 时可用。 */
function syncViewDirectButton() {
  const btn = document.getElementById("view-direct");
  if (!btn) return;
  const available = Boolean(directJpegFor(state.browsePairs, state.currentPhotoId)) && Boolean(state.sourceId);
  btn.hidden = !available;
  btn.disabled = !available;
}

async function switchPhotoCompareView() {
  const pc = state.photoCompare;
  if (!pc) return;
  pc.view = pc.view === "fit" ? "full100" : "fit";
  status(pc.view === "full100" ? "100%：按本侧原尺寸查看" : "适窗");
  await refreshPhotoCompareFrames();
}

/** 续修某侧：消费该会话冻结的组与确切照片身份，走正常切图守门；身份过期不改当前图。 */
async function continuePhotoCompare(side) {
  const pc = state.photoCompare;
  if (!pc) return;
  const info = side === 0 ? pc.left : pc.right;
  const photoId = side === 0 ? pc.leftId : pc.rightId;
  if (info.reason || !photoId) {
    status("该侧不可用，不能续修");
    return;
  }
  const ws = state.workspaceState;
  if (ws?.workspaceId !== pc.workspaceId && pc.workspaceId) {
    status("比较来源组已变化，请重新打开比较");
    return;
  }
  try {
    await closePhotoCompare();
    await activateGroupPhoto(photoId);
    status(`已切到 ${info.fileName || photoId} 续修`);
  } catch (error) {
    status(`续修失败：${error?.message || error}`);
  }
}

variantSelect.addEventListener("change", () => { switchVariant().catch((e) => fail(e?.message || String(e))); });
document.getElementById("variant-save-as").addEventListener("click", openVariantSaveAsDialog);
document.getElementById("variant-name-cancel").addEventListener("click", () => {
  variantNameDialog.hidden = true;
});
document.getElementById("variant-name-confirm").addEventListener("click", () => {
  saveVariantAs().catch((e) => fail(e?.message || String(e)));
});
variantNameInput.addEventListener("keydown", (event) => {
  if (event.key !== "Enter") return;
  event.preventDefault();
  saveVariantAs().catch((e) => fail(e?.message || String(e)));
});
document.getElementById("variant-compare").addEventListener("click", () => {
  if (state.compareSession) {
    closeVariantCompare().catch((e) => fail(e?.message || String(e)));
  } else {
    openVariantCompare().catch((e) => fail(e?.message || String(e)));
  }
});

// ---- V3-03/2.2：同图分割对照（当前 vs 原图/修改前）----
const splitEl = document.getElementById("split-compare");
const splitCanvas = document.getElementById("split-canvas");
const splitDivider = document.getElementById("split-divider");
const splitStatusEl = document.getElementById("split-status");
const splitBaseCanvas = document.getElementById("split-base-canvas");
const splitCurrentCanvas = document.getElementById("split-current-canvas");
let splitFrames = [null, null]; // 两侧解码后的 ImageData，仅显示用

/** 打开/切换分割对照：先关掉并排比较避免抢帧会话，再开 self 会话。 */
async function openSplitCompare(base) {
  if (base === "before") {
    const view = state.historyState ?? await historyController.refresh().catch(() => null);
    if (!canUseBefore(view)) {
      status("没有上一步可对照；先做一次调整再试「修改前」");
      return;
    }
  }
  if (state.compareSession) await closeVariantCompare().catch(() => false);
  if (state.split.sessionId) await invoke("prod_variant_compare_close", { sessionId: state.split.sessionId }).catch(() => false);
  try {
    const open = await invoke("prod_self_compare_open", { base });
    state.split = { ...createSplitCompareState(base), active: true, sessionId: open.sessionId };
    splitEl.hidden = false;
    splitEl.dataset.open = "1";
    document.getElementById("split-compare-open").setAttribute("aria-pressed", "true");
    syncSplitBaseButtons();
    splitStatusEl.textContent = `${open.left.name} ←→ ${open.right.name}`;
    await refreshSplitFrames();
  } catch (error) {
    fail(error?.message || String(error));
  }
}

function syncSplitBaseButtons() {
  for (const [id, base] of [["split-base-original", "original"], ["split-base-before", "before"]]) {
    const btn = document.getElementById(id);
    const on = state.split.base === base;
    btn.dataset.active = on ? "1" : "0";
    btn.setAttribute("aria-pressed", on ? "true" : "false");
  }
}

/** 取两侧帧并按分界线合成。拖线/临时查看只重合成，不重新取帧、不记步骤。 */
async function refreshSplitFrames() {
  const sid = state.split.sessionId;
  if (!sid) return;
  const mode = state.view === "full100" ? "full100" : "fit";
  const rect = splitCanvas.getBoundingClientRect();
  const ratio = window.devicePixelRatio || 1;
  const width = Math.max(1, Math.round(rect.width * ratio));
  const height = Math.max(1, Math.round(rect.height * ratio));
  for (const side of [0, 1]) {
    const intent = (state.split.intents ??= [0, 0]);
    const seq = ++intent[side];
    const requestedDisplay = displayReqFields();
    try {
      const bytes = await withFrameAck(
        invoke("prod_variant_compare_frame", {
          req: { sessionId: sid, side, intent: seq, mode, width, height,
            x: state.region?.x ?? 0, y: state.region?.y ?? 0, ...requestedDisplay },
        }),
        (key) => invoke("prod_frame_ack", { key }),
        `selfcompare:${sid}:${side}:${seq}`,
      );
      if (state.split.sessionId !== sid) continue; // 迟到帧丢弃，不覆盖新会话
      const { imageData } = decodeCompareFrame(bytes, {
        sessionId: sid, side, intent: seq, maxWidth: width, maxHeight: height,
        displayGeneration: requestedDisplay.displayGeneration,
      });
      splitFrames[side] = imageData;
    } catch (error) {
      status(error?.message || String(error));
    }
  }
  compositeSplit();
}

/** 按 splitRegions 把两侧帧裁切合成到显示画布；分界只影响合成区。 */
function compositeSplit() {
  if (!splitEl || splitEl.hidden) return;
  const ratio = window.devicePixelRatio || 1;
  const rect = splitCanvas.getBoundingClientRect();
  const w = Math.max(1, Math.round(rect.width * ratio));
  const h = Math.max(1, Math.round(rect.height * ratio));
  if (splitCanvas.width !== w || splitCanvas.height !== h) {
    splitCanvas.width = w; splitCanvas.height = h;
  }
  // V3-03/3.4：分割对照两侧同取景同送显目标，按当前目标色域建上下文。
  const splitColorSpace = state.displayMode.target;
  const ctx = splitCanvas.getContext("2d", { colorSpace: splitColorSpace });
  ctx.fillStyle = "#000"; ctx.fillRect(0, 0, w, h);
  const regions = splitRegions(state.split);
  // 两侧同图同取景，帧尺寸一致；各自铺满画布，用 clip 只显示分界线一侧。
  for (const [side, src, region] of [[0, splitFrames[0], regions.base], [1, splitFrames[1], regions.current]]) {
    if (!src) continue;
    const off = side === 0 ? splitBaseCanvas : splitCurrentCanvas;
    if (off.width !== src.width || off.height !== src.height) { off.width = src.width; off.height = src.height; }
    off.getContext("2d", { colorSpace: splitColorSpace }).putImageData(src, 0, 0);
    const x0 = Math.round(region[0] * w);
    const x1 = Math.round(region[1] * w);
    const cw = x1 - x0;
    if (cw <= 0) continue;
    // 帧等比缩放、居中（与 decodeCompareFrame 的 meta 尺寸一致），再裁切到区域。
    const scale = Math.min(w / src.width, h / src.height);
    const dw = src.width * scale;
    const dh = src.height * scale;
    const dx = Math.round((w - dw) / 2);
    const dy = Math.round((h - dh) / 2);
    ctx.save();
    ctx.beginPath();
    ctx.rect(x0, 0, cw, h);
    ctx.clip();
    ctx.drawImage(off, dx, dy, dw, dh);
    ctx.restore();
  }
  const f = state.split.temporary ? (state.split.tempSide === "base" ? 1 : 0) : clampFraction(state.split.fraction);
  splitDivider.style.left = `${f * 100}%`;
  splitDivider.setAttribute("aria-valuenow", String(Math.round(f * 100)));
  splitDivider.hidden = state.split.temporary;
}

async function closeSplitCompare() {
  if (!state.split.sessionId) return;
  await invoke("prod_variant_compare_close", { sessionId: state.split.sessionId }).catch(() => false);
  state.split.sessionId = null;
  state.split.active = false;
  state.split.temporary = false;
  splitFrames = [null, null];
  splitEl.hidden = true;
  splitEl.dataset.open = "0";
  document.getElementById("split-compare-open").setAttribute("aria-pressed", "false");
}

// 分界线拖动：只改 fraction 与合成，不取新帧、不记步骤。
function setSplitFractionFromX(clientX) {
  const rect = splitCanvas.getBoundingClientRect();
  state.split = { ...state.split, ...fractionFromPointer(state.split, clientX, rect.left, rect.width) };
  compositeSplit();
}
splitDivider.addEventListener("pointerdown", (e) => {
  splitDivider.setPointerCapture?.(e.pointerId);
  setSplitFractionFromX(e.clientX);
});
splitDivider.addEventListener("pointermove", (e) => {
  if (e.buttons) setSplitFractionFromX(e.clientX);
});
splitDivider.addEventListener("keydown", (e) => {
  const step = e.shiftKey ? 0.1 : 0.02;
  if (e.key === "ArrowLeft") { state.split = { ...state.split, fraction: clampFraction(state.split.fraction - step) }; compositeSplit(); e.preventDefault(); }
  if (e.key === "ArrowRight") { state.split = { ...state.split, fraction: clampFraction(state.split.fraction + step) }; compositeSplit(); e.preventDefault(); }
});

document.getElementById("split-compare-open").addEventListener("click", () => {
  if (state.split.active) {
    closeSplitCompare().catch((e) => fail(e?.message || String(e)));
  } else {
    openSplitCompare(state.split.base).catch((e) => fail(e?.message || String(e)));
  }
});
document.getElementById("split-close").addEventListener("click", () => {
  closeSplitCompare().catch((e) => fail(e?.message || String(e)));
});
for (const [id, base] of [["split-base-original", "original"], ["split-base-before", "before"]]) {
  document.getElementById(id).addEventListener("click", () => {
    state.split = { ...state.split, base };
    syncSplitBaseButtons();
    if (state.split.active) openSplitCompare(base).catch((e) => fail(e?.message || String(e)));
  });
}
// 按住 \ 临时查看当前侧，松开恢复；失焦也退出临时查看（不退出整个对照）。
function splitTemp(on) {
  if (!state.split.active) return;
  state.split = setTemporary(state.split, on ? "current" : null);
  compositeSplit();
}
window.addEventListener("keydown", (e) => {
  if (state.split.active && (e.key === "\\" || e.code === "Backslash") && !e.repeat) {
    e.preventDefault(); splitTemp(true);
  }
  // V3-08：工具定位快捷键。输入框/输入法/模态/画布手势优先，不抢占。
  if (e.isComposing || e.keyCode === 229 || e.repeat || state.gesture) return;
  const tag = document.activeElement?.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
  if (document.getElementById("find-dialog")?.hidden === false) return;
  if (!e.metaKey && !e.altKey) return;
  const combo = `${e.metaKey ? "⌘" : ""}${e.altKey ? "⌥" : ""}${e.shiftKey ? "⇧" : ""}${e.key.toUpperCase()}`;
  const toolId = toolForShortcut(state.toolPrefs, combo);
  if (!toolId) return;
  e.preventDefault();
  // 定位到该工具：复用查找结果定位（按 key 找到目录项）。
  const catalog = ensureFindCatalog();
  const index = catalog.findIndex((entry) => entry.key === toolId);
  if (index >= 0) {
    findResults = [catalog[index]];
    selectFindResult(0);
    state.toolPrefs = pushRecent(state.toolPrefs, toolId);
    saveToolPrefs();
  }
});
window.addEventListener("keyup", (e) => {
  if ((e.key === "\\" || e.code === "Backslash")) splitTemp(false);
});
window.addEventListener("blur", () => splitTemp(false));
document.getElementById("variant-choose-left").addEventListener("click", () => {
  if (state.photoCompare) continuePhotoCompare(0).catch((e) => fail(e?.message || String(e)));
  else continueVariantCompare(0).catch((e) => fail(e?.message || String(e)));
});
document.getElementById("variant-choose-right").addEventListener("click", () => {
  if (state.photoCompare) continuePhotoCompare(1).catch((e) => fail(e?.message || String(e)));
  else continueVariantCompare(1).catch((e) => fail(e?.message || String(e)));
});
document.getElementById("compare-left").addEventListener("change", (e) => {
  state.compareLeft = e.target.value;
  if (state.compareSession && !state.photoCompare) {
    openVariantCompare().catch((e) => fail(e?.message || String(e)));
  }
});
document.getElementById("compare-right").addEventListener("change", (e) => {
  state.compareRight = e.target.value;
  if (state.compareSession && !state.photoCompare) {
    openVariantCompare().catch((e) => fail(e?.message || String(e)));
  }
});
document.getElementById("compare-swap").addEventListener("click", () => {
  if (state.photoCompare) return;
  swapVariantCompare().catch((e) => fail(e?.message || String(e)));
});
document.getElementById("compare-view-mode").addEventListener("click", () => {
  if (state.photoCompare) switchPhotoCompareView().catch((e) => fail(e?.message || String(e)));
  else status("同图方案比较：适窗与 100% 随主视图");
});
document.getElementById("compare-close").addEventListener("click", () => {
  if (state.photoCompare) closePhotoCompare().catch((e) => fail(e?.message || String(e)));
  else closeVariantCompare().catch((e) => fail(e?.message || String(e)));
});
window.addEventListener("resize", () => {
  refreshDisplayEnvironment();
  onLayoutResize();
  refreshCompareFrames().catch(() => {});
  if (state.split.active) refreshSplitFrames().catch(() => {});
});

lutPanel.bind();
lutPanel.refresh().catch(() => {});
styleController.bindTrialButtons();

styleController.bindPanelButtons();

// 切工具、看「前」、离页都要作废试用；服务侧按原激活／上下文拒绝迟到应用。
styleController.bindInvalidation();
filmController.bind();
filmController.syncFromContext();
rawDevelopController.bind();
rawDevelopController.syncFromContext();
lensController.bind();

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

// D1：开始 LUT／预设试用前先丢弃未确认的胶片草稿，回到确认快照再派发试用；
// 迟到请求不得补交旧草稿。试用在途时胶片控件由 isTrialActive 禁用。
{
  const rawStart = styleController.startTrial.bind(styleController);
  styleController.startTrial = async (...args) => {
    await filmController.discardDraft();
    // C21：试用开始前丢弃未确认的深度候选，不把候选带进新上下文。
    await lensController.cancel();
    return rawStart(...args);
  };
}

// ---- C29 备份与恢复对话框接线 ---------------------------------------------------
const backupEls = {
  menu: document.getElementById("backup-dialog"),
  confirm: document.getElementById("backup-confirm-dialog"),
  note: document.getElementById("backup-note"),
  create: document.getElementById("backup-create"),
  restore: document.getElementById("backup-restore"),
  close: document.getElementById("backup-dialog-close"),
  meta: document.getElementById("backup-confirm-meta"),
  impact: document.getElementById("backup-confirm-impact"),
  confirmNote: document.getElementById("backup-confirm-note"),
  confirmCancel: document.getElementById("backup-confirm-cancel"),
  confirmApply: document.getElementById("backup-confirm-apply"),
};

async function restartAfterRestore() {
  // 恢复成功后档库位已切换、写入线程已停；必须退出应用，下次从新档库继续。
  try {
    const begin = await invoke("prod_exit_begin", { kind: "app" });
    const generation = begin?.generation;
    if (!generation) return;
    const verdict = await invoke("prod_exit_final", { generation, finalClose: true });
    if (verdict?.status === "finalizing") await invoke("prod_exit_perform", { generation });
  } catch {
    status("恢复已完成，请手动退出并重新打开应用");
  }
}

const backupController = createBackupController({
  pickSavePath: async () => {
    // T11 真 GUI：预置路径绕过自动化不可达的原生面板；仍走同一 prod_backup_create。
    const hint = await invoke("prod_boot_hint").catch(() => ({}));
    if (hint?.c29BackupSave) return hint.c29BackupSave;
    const defaultName = await invoke("prod_backup_default_name").catch(() => ({}));
    const chosen = await invoke("plugin:dialog|save", {
      options: {
        title: "创建备份",
        defaultPath: defaultName?.name || "lumicraft-backup.lcbackup",
        filters: [{ name: "LumiCraft 备份", extensions: ["lcbackup"] }],
      },
    }).catch(() => null);
    return typeof chosen === "string" ? chosen : null;
  },
  pickBackupPath: async () => {
    const hint = await invoke("prod_boot_hint").catch(() => ({}));
    if (hint?.c29BackupOpen) return hint.c29BackupOpen;
    const chosen = await invoke("plugin:dialog|open", {
      options: {
        title: "选择备份文件",
        multiple: false,
        filters: [{ name: "LumiCraft 备份", extensions: ["lcbackup"] }],
      },
    }).catch(() => null);
    if (!chosen) return null;
    return Array.isArray(chosen) ? chosen[0] : chosen;
  },
  create: (path) => invoke("prod_backup_create", { path }),
  precheck: (path) => invoke("prod_backup_precheck", { path }),
  confirm: (ticket, digest) => invoke("prod_backup_confirm", { ticket, digest }),
  cancel: () => void invoke("prod_backup_cancel").catch(() => {}),
  onRestartRequired: () => void restartAfterRestore(),
});

function backupMenuOpen() {
  backupEls.note.textContent = "";
  backupEls.menu.hidden = false;
  openTopLayer(backupEls.menu, backupEls.create);
}
function backupMenuClose() {
  backupEls.menu.hidden = true;
  if (state.topLayer === backupEls.menu) closeTopLayer();
}
function backupConfirmOpen(summary) {
  const date = new Date(summary.createdAt * 1000);
  backupEls.meta.textContent = `备份时间：${Number.isNaN(date.getTime()) ? "未知" : date.toLocaleString()} · 项目 ${summary.projectCount} 个 · 方案 ${summary.variantCount} 个`;
  backupEls.impact.textContent = summary.notice || IMPACT_NOTICE;
  backupEls.confirmNote.textContent = "";
  backupEls.confirm.hidden = false;
  openTopLayer(backupEls.confirm, backupEls.confirmCancel);
}
function backupConfirmClose() {
  backupEls.confirm.hidden = true;
  if (state.topLayer === backupEls.confirm) closeTopLayer();
}

document.getElementById("backup-open")?.addEventListener("click", () => backupMenuOpen());
document.getElementById("blank-backup-open")?.addEventListener("click", () => backupMenuOpen());
backupEls.close?.addEventListener("click", () => backupMenuClose());
backupEls.create?.addEventListener("click", async () => {
  try {
    const r = await backupController.createBackup();
    if (r.ok) backupEls.note.textContent = `备份已创建：${r.summary?.path || "已保存"}`;
  } catch (error) {
    backupEls.note.textContent = error?.message || String(error);
  }
});
backupEls.restore?.addEventListener("click", async () => {
  try {
    const r = await backupController.beginRestore();
    if (r.ok) {
      backupMenuClose();
      backupConfirmOpen(r.summary);
    }
  } catch (error) {
    backupEls.note.textContent = error?.message || String(error);
  }
});
document.getElementById("backup-import-copy")?.addEventListener("click", () => void importEditCopy());
async function importEditCopy() {
  try {
    const hint = await invoke("prod_boot_hint").catch(() => ({}));
    let chosen = hint?.lceditOpen;
    if (!chosen) {
      chosen = await invoke("plugin:dialog|open", {
        options: {
          title: "选择编辑副本",
          filters: [{ name: "LumiCraft 编辑副本", extensions: ["lcedit"] }],
        },
      }).catch(() => null);
    }
    if (!chosen) return;
    const path = Array.isArray(chosen) ? chosen[0] : chosen;
    const summary = await invoke("prod_edit_copy_inspect", { path });
    // 自动化走预置名称，普通用户用输入框；两者都进同一 prod_edit_copy_import。
    const presetName = hint?.lceditName;
    const name = presetName || window.prompt("导入为新版本的名称", `副本 ${summary.sourceFileName}`);
    if (!name || !name.trim()) return;
    const result = await invoke("prod_edit_copy_import", { path, name: name.trim() });
    backupMenuClose();
    await adoptVariantReceipt();
    status(`已导入为新版本：${result.variant?.name || name}`);
  } catch (error) {
    backupEls.note.textContent = `${error?.message || error}：导入失败，来源保留`;
  }
}
backupEls.confirmCancel?.addEventListener("click", () => {
  backupController.cancel();
  backupConfirmClose();
});
backupEls.confirmApply?.addEventListener("click", async () => {
  backupEls.confirmApply.disabled = true;
  try {
    const r = await backupController.confirmRestore();
    if (!r.ok) backupEls.confirmNote.textContent = `无法恢复：${r.reason}`;
  } catch (error) {
    backupEls.confirmNote.textContent = error?.message || String(error);
    backupEls.confirmApply.disabled = false;
  }
});

resizeSurfaces();
// V3-03/1.2：按启动窗口宽度应用收纳规则并落布局状态。
state.layout = applyNarrowRules(state.layout, window.innerWidth);
applyLayout();
// V3-03/3.4：启动时探测一次送显能力；首帧即按正确目标/代次出帧（无 P3 时仍 sRGB）。
refreshDisplayEnvironment();
window.addEventListener("resize", () => requestPreview());

// 空白态启动；dev 证据（原型跳转、诊断）只在 LUMICRAFT_DEV=1 时出现（UI01 D1）。
setBlank(true);
// V3-03/1.2：顶栏文件菜单与选片入口接线（在所有初始态之后绑定，确保不被覆盖）。
wireTopbarLayout();

// 只作测试：真 GUI 取证用 `LUMICRAFT_AUTOOPEN` 指定原片，走与面板完全相同的 `prod_open`
// ---- V3-13 · 本机模型页 ----
const modelDialog = {
  root: document.getElementById("model-dialog"),
  list: document.getElementById("model-list"),
  note: document.getElementById("model-note"),
  search: document.getElementById("model-search"),
  ready: document.getElementById("model-filter-ready"),
  missing: document.getElementById("model-filter-missing"),
};
let modelCaps = [];
let modelDownload = null;
let modelTaskWatch = null;
let modelDialogOpener = null;
const modelTaskNote = document.getElementById("model-task-note");
const modelDownloadControls = document.getElementById("model-downloads");
const modelPrepareButton = document.getElementById("model-sky-prepare");
const modelImportButton = document.getElementById("model-sky-import");
const modelRemoveButton = document.getElementById("model-sky-remove");

async function refreshModelCatalog() {
  if (!modelDialog.root || modelDialog.root.hidden) return;
  try {
    const result = await invoke("prod_local_model_catalog");
    modelCaps = result?.capabilities ?? [];
    modelDownload = result?.download ?? null;
    renderModelList();
    renderModelActions(result?.task);
    if (result?.task && modelRunning(result.task) && modelTaskWatch !== result.task.id) {
      void watchModelTask(result.task);
    }
  } catch (error) {
    if (modelDialog.note) modelDialog.note.textContent = `能力目录读取失败：${error?.message || error}`;
  }
}

function renderModelList() {
  if (!modelDialog.list) return;
  const only = modelDialog.ready?.getAttribute("aria-pressed") === "true" ? "ready"
    : modelDialog.missing?.getAttribute("aria-pressed") === "true" ? "missing" : null;
  const shown = filterCapabilities(modelCaps, modelDialog.search?.value ?? "", only);
  modelDialog.list.replaceChildren();
  const descriptions = {
    "model.vision.unsupported": "当前系统不支持闭眼检测。",
    "model.sky.bundled_missing": "准备天空模型后可离线识别。",
    "model.sky.load": "无法加载随包天空模型，可尝试重新准备。",
    "model.depth.bundled_missing": "此版本的应用未附带深度模型。",
    "model.depth.load": "当前系统无法加载随包深度模型。",
  };
  for (const cap of shown) {
    const row = document.createElement("div");
    row.className = "model-row";
    row.setAttribute("role", "listitem");
    const title = document.createElement("span");
    title.className = "model-purpose";
    title.textContent = cap.purpose.replace(/^选片 · /, "");
    const badge = document.createElement("span");
    badge.className = "model-badge";
    badge.dataset.state = cap.readiness;
    badge.textContent = READINESS_TEXT[cap.readiness] ?? cap.readiness;
    row.append(title, badge);
    const detail = document.createElement("span");
    detail.className = "model-detail";
    const details = [SOURCE_TEXT[cap.source]];

    if (cap.version) {
      row.title = `实际版本 ${versionText(cap)}`;
      if (cap.source === "downloadable" || cap.source === "bundled") details.push(`版本 ${versionText(cap)}`);
    }
    if (cap.bytesOnDisk > 0) details.push(sizeText(cap));
    if (descriptions[cap.reason]) details.push(descriptions[cap.reason]);
    detail.textContent = details.filter(Boolean).join(" · ");
    row.append(detail);
    if (cap.id === "mask.sky") row.append(modelDownloadControls);
    modelDialog.list.append(row);
  }
  if (!shown.length) {
    const empty = document.createElement("p");
    empty.className = "model-detail";
    empty.textContent = "没有符合条件的能力。";
    modelDialog.list.append(empty);
  }
  const summary = offlineSummary(modelCaps);
  if (modelDialog.note) {
    const cullingReady = offlineSummary(modelCaps.filter((cap) => cap.id.startsWith("culling."))).allReady;
    const missing = summary.missing ? ` · ${summary.missing} 项待准备` : "";
    modelDialog.note.textContent = cullingReady ? `选片能力可离线使用${missing}` : `${summary.ready} 项已就绪${missing}`;
  }
}

function openModelDialog() {
  if (!modelDialog.root) return;
  if (modelDialog.root.hidden) modelDialogOpener = document.activeElement;
  modelDialog.root.hidden = false;
  modelDialog.search?.focus();
  void refreshModelCatalog();
}
function closeModelDialog() {
  if (modelDialog.root) modelDialog.root.hidden = true;
  modelDialogOpener?.focus();
}

document.getElementById("model-open")?.addEventListener("click", openModelDialog);
document.getElementById("model-dialog-close")?.addEventListener("click", closeModelDialog);

const MODEL_PHASE = {
  queued: "正在准备天空模型",
  downloading: "正在读取天空模型",
  verifying: "正在核验天空模型",
  compiling: "正在编译并试算天空模型",
  ready: "天空模型已就绪，可离线使用",
  cancelled: "已停止准备天空模型",
  failed: "天空模型准备失败",
};

function modelErrorText(error) {
  const code = String(error ?? "");
  if (code.includes("model.download")) return "天空模型准备失败。无法连接下载源，可重试或从本机安装。";
  if (code.includes("model.remove.in_use")) return "模型仍在识别，完成后可以移除。";
  if (code.includes("model.import") || code.includes("model.install.digest") || code.includes("model.install.size")) {
    return "模型包不完整或版本不匹配，请选择登记版本的完整文件夹。";
  }
  if (code.includes("model.compile")) return "系统无法编译或运行这个模型，请重试或使用现有版本。";
  return "模型操作未完成，请检查本机空间后重试。";
}

function modelRunning(task) {
  return ["queued", "downloading", "verifying", "compiling"].includes(task?.phase);
}

function renderModelActions(task) {
  const res = modelDownload;
  const source = document.getElementById("model-sky-source");
  source.textContent = res?.canPrepare
    ? `下载 ${formatModelBytes(res.downloadBytes)} · ${res.source} · ${res.license}`
    : "";
  modelDownloadControls.hidden = !res?.canPrepare && !res?.installedVersion && !modelRunning(task);
  for (const button of [modelPrepareButton, modelImportButton]) {
    button.hidden = !res?.canPrepare;
    button.disabled = modelRunning(task);
  }
  modelPrepareButton.textContent = res?.isUpdate ? "更新天空模型…" : "备齐离线资源…";
  modelRemoveButton.hidden = !res?.installedVersion;
  modelRemoveButton.disabled = modelRunning(task);
  const message = task && (task.cancelled && modelRunning(task) ? "正在停止天空模型准备" : MODEL_PHASE[task.phase]);
  modelTaskNote.textContent = task?.phase === "failed" ? modelErrorText(task.reason) : message ?? "";
}

async function watchModelTask(initial, packagePath = null) {
  modelTaskWatch = initial.id;
  let task = initial;
  while (task?.id === modelTaskWatch) {
    renderModelActions(task);
    const running = modelRunning(task);
    taskController.showAux("model", "sky-seg-small", {
      label: task.cancelled && running ? "正在停止" : MODEL_PHASE[task.phase],
      stoppable: running && !task.cancelled,
      retryable: ["failed", "cancelled"].includes(task.phase),
    }, {
      view: openModelDialog,
      stop: () => invoke("prod_local_model_stop", { id: task.id }).catch(fail),
      retry: () => { void prepareSkyModel(packagePath); },
    });
    if (!running) {
      modelTaskWatch = null;
      if (task.phase === "ready") {
        autoController.cancel("sky");
        syncAutoPanel();
      }
      await refreshModelCatalog();
      return;
    }
    await new Promise((resolve) => setTimeout(resolve, 350));
    try {
      task = await invoke("prod_local_model_status");
    } catch (error) {
      modelTaskWatch = null;
      fail(error?.message ?? String(error));
      return;
    }
  }
}

async function confirmModelChange(title, message) {
  const result = await invoke("plugin:dialog|message", { title, message, buttons: "OkCancel" });
  return result === "Ok";
}

async function prepareSkyModel(packagePath = null) {
  const res = modelDownload;
  if (!res?.canPrepare) return;
  if (packagePath === null) {
    const message = `下载「选择天空」模型 ${res.version}？来源 ${res.source}。下载量 ${formatModelBytes(res.downloadBytes)}，安装时还需空间存放编译产物。`;
    try {
      if (!await confirmModelChange("准备离线资源", message)) return;
    } catch (error) {
      fail(error?.message ?? String(error));
      return;
    }
  }
  modelPrepareButton.disabled = true;
  modelImportButton.disabled = true;
  try {
    const task = await invoke("prod_local_model_prepare", {
      resourceId: res.resourceId, version: res.version, package: packagePath,
    });
    if (modelTaskWatch !== task.id) void watchModelTask(task, packagePath);
  } catch (error) {
    renderModelActions(null);
    modelTaskNote.textContent = modelErrorText(error?.message ?? error);
  }
}

async function importSkyModel() {
  try {
    const path = await invoke("plugin:dialog|open", {
      options: {
        title: "选择已下载的 SkySegSmall.mlpackage 或其所在文件夹",
        directory: true, multiple: false,
      },
    });
    if (typeof path === "string") await prepareSkyModel(path);
  } catch (error) {
    fail(error?.message ?? String(error));
  }
}

async function removeSkyModel() {
  const res = modelDownload;
  if (!res?.installedVersion) return;
  const footprint = modelCaps.find((cap) => cap.id === "mask.sky");
  const effect = res.fallback ? "之后将使用随包模型。" : "之后需重新准备模型才能识别新的天空选区。";
  const message = `移除天空模型 ${res.installedVersion}？占用 ${sizeText(footprint)}。${effect}已应用的选区仍可使用。`;
  try {
    if (!await confirmModelChange("移除下载副本", message)) return;
    await invoke("prod_local_model_remove", { resourceId: res.resourceId, version: res.installedVersion });
    autoController.cancel("sky");
    syncAutoPanel();
    await refreshModelCatalog();
  } catch (error) {
    modelTaskNote.textContent = modelErrorText(error?.message ?? error);
  }
}

modelPrepareButton?.addEventListener("click", () => { void prepareSkyModel(); });
modelImportButton?.addEventListener("click", () => { void importSkyModel(); });
modelRemoveButton?.addEventListener("click", () => { void removeSkyModel(); });
modelDialog.root?.addEventListener("keydown", (event) => {
  if (event.key === "Tab") {
    const controls = [...modelDialog.root.querySelectorAll("button:not(:disabled), input:not(:disabled)")]
      .filter((element) => !element.closest("[hidden]"));
    const first = controls[0];
    const last = controls.at(-1);
    const wrap = event.shiftKey ? document.activeElement === first : document.activeElement === last;
    if (wrap) {
      event.preventDefault();
      (event.shiftKey ? last : first)?.focus();
    }
  }
  if (event.key === "Escape") {
    event.stopPropagation();
    closeModelDialog();
  }
});
modelDialog.search?.addEventListener("input", renderModelList);
modelDialog.ready?.addEventListener("click", () => {
  const on = modelDialog.ready.getAttribute("aria-pressed") !== "true";
  modelDialog.ready.setAttribute("aria-pressed", on ? "true" : "false");
  modelDialog.missing?.setAttribute("aria-pressed", "false");
  renderModelList();
});
modelDialog.missing?.addEventListener("click", () => {
  const on = modelDialog.missing.getAttribute("aria-pressed") !== "true";
  modelDialog.missing.setAttribute("aria-pressed", on ? "true" : "false");
  modelDialog.ready?.setAttribute("aria-pressed", "false");
  renderModelList();
});

// 流程（不绕过任何校验）。系统文件面板对 CGEvent 键盘不可达，自动化不能靠它选图。
const boot = await invoke("prod_boot_hint").catch(() => ({}));
if (boot?.dev) document.body.dataset.dev = "1";
if (boot?.autoOpen) await openPath(boot.autoOpen);
if (boot?.autoWorkspace) {
  await openWorkspacePaths(String(boot.autoWorkspace).split(":").filter(Boolean));
}
if (boot?.autoBrowse) {
  const browsePaths = String(boot.autoBrowse).split(":").filter(Boolean);
  if (browsePaths.length) await openBrowse(browsePaths, browsePaths.length > 1 ? "files" : "directory");
}
void refreshRecentList();
