// C03 生产服务验证页 + C04 单张非破坏编辑工作区。
// 前端只做选图、输入与画布：不重算像素、不自己判坐标语义，一切换算走 region.js 的纯函数。
import { invoke } from "./vendor/@tauri-apps/api/core.js";
import { listen } from "./vendor/@tauri-apps/api/event.js";
import { createLeaveRequests, createSaveStatus } from "./save_status.js";
import {
  clampRegion,
  compareTarget,
  composedSize,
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
import { discGesture } from "./disc.js";
import { createPatchQueue } from "./patch_queue.js";
import { createSliderGesture } from "./slider_gesture.js";
import { frameRejection } from "./frame_gate.js";
import { withFrameAck, withPreviewDeadline } from "./frame_ack.js";
import { gridInitialFocus, topLayerKey } from "./focus_scope.js";
import {
  buildFormalSyncRequest,
  captureSyncSource,
  presentTargets,
} from "./sync_confirm.js";
import { acceptsResult, projectBatch, projectSync } from "./task_panel.js";
import {
  adoptActivation,
  createWorkspaceState,
  isGroup,
  markCurrent,
  markFailed,
  selectedCountLabel,
  selectedPhotoIds,
  setView as setWorkspaceView,
  stepPhotoId,
  toggleSelection,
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
const ctx = canvas.getContext("2d", { alpha: false, colorSpace: "srgb" });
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
const toolBackBtn = document.getElementById("tool-back");
const cropControlsEl = document.getElementById("crop-controls");
const localControlsEl = document.getElementById("local-controls");
const adjustSlot = document.getElementById("adjust-slot");
const curveSlot = document.getElementById("curve-slot");
const mixSlot = document.getElementById("mix-slot");
const curveFold = document.getElementById("curve-fold");
const mixFold = document.getElementById("mix-fold");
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

applyTheme(storedTheme() ?? "light");

/** 没接会话前不可用的控件：空白态整批禁用，只留「打开照片…」（UI01-01）。 */
const photoControls = [
  "compare", "undo", "redo", "export-open",
  "tool-view", "tool-crop", "tool-local", "tool-repair", "view-fit", "view-100",
].map((id) => document.getElementById(id));

/** 空白态与照片态的唯一开关；打开成功与否不改变当前照片身份。 */
function setBlank(on) {
  blankEl.hidden = !on;
  document.body.dataset.blank = on ? "1" : "0";
  for (const el of photoControls) el.disabled = on;
  for (const id of ["open-group", "open-folder", "grid-open", "selected-clear", "sync-open", "preset-save", "preset-apply", "style-browse-open", "style-trial-all", "style-apply"]) {
    const el = document.getElementById(id);
    if (el) el.disabled = on;
  }
  fileNameEl.hidden = on;
  if (on) {
    fileNameEl.textContent = "";
    document.title = "LumiCraft";
    workspaceBarEl.hidden = true;
    gridEl.hidden = true;
  }
}

/** 开图成功才更新照片身份：文件名徽标与窗口标题都用原片 basename。 */
function showFileName(path) {
  const name = String(path).split("/").pop() || String(path);
  fileNameEl.textContent = name;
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
  thumbCache: new Map(),
  thumbGeneration: 0,
  gridOpen: false,
  // UI03 D3：当前接管键盘的最上层（网格／同步窗／导出窗）；为空时背景照常。
  topLayer: null,
  topLayerReturn: null,
  // UI03 D4：任务区只保留本次进程当前或最近一批，非模态、不抢焦点。
  task: null,
  taskGeneration: 0,
  taskRetryIntent: 0,
  taskPoll: null,
  taskNames: new Map(),
  // 原片所在目录：另存为面板的默认落点
  sourceDir: null,
  sourcePath: null,
  sourceLabel: null,
  // C26：当前方案与不可复用修订身份。发令前固定，迟到回执不匹配即丢弃。
  variant: null,
  compareSession: null,
  compareIntent: [0, 0],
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
  revision: 0,
  imagingId: null,
  viewGeneration: 0,
  viewIntent: 0,
  publishedView: null,
  editGeneration: 0,
  seq: 0,
  lastFrameSeq: 0,
  pan: { x: 0, y: 0 },
  frame: { width: 0, height: 0 },
  region: { x: 0, y: 0 },
  // 服务给的构图回执（三种观察配方各一份）与"当前画面属于哪份几何"
  geometryReport: null,
  composition: null,
  compositionMode: "fit",
  // 视图模式：适窗 / 100%。切换入口在画布边缘（D2），不再是顶栏下拉。
  view: "fit",
  // 构图工具：比例锁只在本次操作生效，不入档；拉水平是一次两点手势
  cropAspect: "",
  levelling: false,
  levelLine: null,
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
  // C14：候选只在本代次有效；确认前不写文档，所有点选都经服务复核。
  person: { candidates: [], handle: null, status: "" },
  repair: { radius: DEFAULT_REPAIR_RADIUS, selectedId: null },
  nextSpotId: 1,
  localDrag: null,
  editContext: 0,
  taskId: null,
  pendingPointer: null,
  // 离页意图：none / switch / close。Rust 侧 CloseRequested 是关闭的权威判据，
  // 这里只负责把"被拦下"呈现出来并驱动重试／放弃后的下一步。
  exitIntent: "none",
  leaveResume: null,
  leavePoll: null,
  // C10：按项选择、同步批次留在页面；试用与风格的专属状态归 style_controller。
  c10Candidates: null,
  c10Selection: null,
  c10Confirm: null,
  syncJobId: null,
  syncPoll: null,
  // FIX07 D4：默认关闭的本机帧取证配置；只有环境门打开时才非 null。
  fix07Probe: null,
};

// UI04：保存区的只读投影与就地派单只走这一个入口；离页／导出回执不得直接写它。
const leaveRequests = createLeaveRequests(invoke);
const saveStatus = createSaveStatus({
  invoke,
  matches: (status) => status.activationId === state.activationId
    && (status.revision == null || status.revision >= state.revision),
  canRetry: () => state.exitIntent === "none",
  onProjection: ({ save, retry }) => applySaveProjection(save, retry),
  fail: (message) => fail(message),
});

// 冻结在预览发令处、按帧 key 关联；成功绘制并取证后立刻删除，不留第二份像素。
const fix07FrozenFrames = new Map();
invoke("prod_fix07_probe_config")
  .then((config) => { state.fix07Probe = config?.enabled ? config : null; })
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
      if (item.fileName) state.taskNames.set(item.photoId, item.fileName.replace(/\.[^.]+$/, ""));
    }
    showTask({ kind: "export", batch, generation: state.taskGeneration });
  },
});

const styleController = createStyleController({
  document,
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
});

const lutPanel = createLutPanel({
  document,
  invoke,
  readContext: readEditorContext,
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

/** typed JSON 的参数值形如 {"f32": 1.5}；这里只取数值，不做第二套默认值规则。 */
function paramNumber(value) {
  if (typeof value === "number") return value;
  return value?.f32 ?? 0;
}

function localRegions(doc) {
  return doc?.local_regions ?? [];
}

function selectedRegion(doc) {
  // 参数滑杆与停用/删除按钮都不带文档调用：缺省读当前候选
  const target = doc ?? current();
  return localRegions(target).find((region) => region.id === state.selectedRegionId) ?? null;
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
  syncSliderVisuals();
  applyEditLock(doc);
  syncCropBar(doc);
  syncLocalPanel(doc);
  syncRepairPanel(doc);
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
  await invalidateContext();
  state.tool = tool;
  exitLevelMode();
  state.lastFrameSeq = 0;
  stageWrap.dataset.tool = tool;
  for (const btn of document.querySelectorAll("[data-tool-tab]")) {
    btn.dataset.active = btn.dataset.toolTab === tool ? "1" : "0";
  }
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
  if (state.tool === "crop") return; // 裁剪工具下视图切换已禁用
  await invalidateContext();
  state.view = view;
  syncViewTabs();
  state.lastFrameSeq = 0;
  clearError();
  await requestPreview();
}

function syncViewTabs() {
  for (const btn of document.querySelectorAll("[data-view-tab]")) {
    btn.dataset.active = btn.dataset.viewTab === state.view ? "1" : "0";
  }
}

/** 构图工具条：角度值始终从候选文档回读（不另存一份）；可用性由锁与工具态共同决定。 */
function syncCropBar(doc) {
  const target = doc ?? current();
  const tenths = framingOf(target).angleTenths;
  if (document.activeElement !== angleEl) angleEl.value = (tenths / 10).toFixed(1);
  const locked = state.compare || state.serviceFrozen;
  for (const id of ["rotate-left", "rotate-right", "level", "crop-reset", "crop-cancel", "clear-crop"]) {
    document.getElementById(id).disabled = locked;
  }
  angleEl.disabled = locked;
  aspectEl.disabled = locked;
  levelBtn.textContent = state.levelling ? "拉水平中…（在画面上画一条水平线）" : "拉水平";
  document.body.dataset.levelling = state.levelling ? "1" : "0";
}

/**
 * 构图工具的一次操作：由 Rust 的几何层解出新的构图角与裁框，再作为**同一批**补丁提交。
 * 前端不自己算旋转后的裁框：角度与为它收回的裁框必须同批落地。
 */
async function composeAndApply(op) {
  if (state.compare || state.serviceFrozen) throw new Error("当前不可编辑");
  const doc = current();
  const out = await invoke("prod_compose", {
    req: {
      op: op.kind,
      framing: framingOf(doc),
      crop: doc.crop ? { ...doc.crop } : null,
      clockwise: Boolean(op.clockwise),
      tenths: op.tenths ?? null,
      from: op.from ?? null,
      to: op.to ?? null,
      aspect: state.cropAspect || null,
    },
  });
  clearError();
  await applyPatches(composePatches(out), { commit: true });
  // 构图变化推进编辑上下文：旧几何上的把手与在途手势全部作废
  await invalidateContext();
  await requestPreview();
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
  state.paintedEdit = null;
  state.warpStroke = null;
  state.liquifyHover = null;
  // UI02：上下文推进前先按原身份取消试用；无 token 也发更高意图的取消。
  await styleController.notifyTrialInvalidated();
  lutPanel.resetTrial();
  state.localDrag = null;
  state.pendingPointer = null;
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

function drawPersonCandidates() {
  if (!state.mapping || !state.composition) return;
  const m = state.mapping;
  for (const candidate of state.person.candidates) {
    const a = composedToDevice(
      m,
      overlayPoint({ x: candidate.x0, y: candidate.y0 }),
    );
    const b = composedToDevice(
      m,
      overlayPoint({ x: candidate.x1, y: candidate.y1 }),
    );
    octx.strokeStyle = candidate.handle === state.person.handle ? "#f2c14e" : "#7ad7ff";
    octx.lineWidth = candidate.handle === state.person.handle ? 3 : 1;
    octx.strokeRect(a.x, a.y, b.x - a.x, b.y - a.y);
  }
}

async function detectPerson() {
  personDetectEl.disabled = true;
  personStatusEl.textContent = "正在本机检测人物候选…";
  try {
    const detected = await invoke("prod_person_detect");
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
    personDetectEl.disabled = state.compare || state.serviceFrozen;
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

let localParamControls = null;

/** 三个局部参数控件由 Rust 规格生成一次，切换选区只回填数值。 */
function buildLocalParams() {
  if (!state.panelModel?.local || localParamControls) return;
  localParamControls = state.panelModel.local.map((spec) => {
    const row = document.createElement("div");
    row.className = "param-row";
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
        regionPatch({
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
}

function resizeSurfaces() {
  const dpr = window.devicePixelRatio || 1;
  const w = Math.max(1, Math.round(canvas.clientWidth * dpr));
  const h = Math.max(1, Math.round(canvas.clientHeight * dpr));
  if (canvas.width !== w || canvas.height !== h) {
    canvas.width = w;
    canvas.height = h;
  }
  if (overlay.width !== w || overlay.height !== h) {
    overlay.width = w;
    overlay.height = h;
  }
  overlay.style.width = `${canvas.clientWidth}px`;
  overlay.style.height = `${canvas.clientHeight}px`;
  return { width: w, height: h, dprMilli: Math.round(dpr * 1000) };
}

// FIX07 D4：在发令处冻结身份，不在收帧后读当前状态补签。
function fix07Freeze(key, req, plan) {
  if (!state.fix07Probe) return;
  const parts = String(state.fix07Probe.roi || "").split(",").map(Number);
  if (parts.length !== 4 || !parts.every(Number.isFinite)) return;
  const roi = {
    x: Math.trunc(parts[0]), y: Math.trunc(parts[1]),
    width: Math.trunc(parts[2]), height: Math.trunc(parts[3]),
  };
  if (roi.x < req.x || roi.y < req.y
    || roi.x + roi.width > req.x + req.width
    || roi.y + roi.height > req.y + req.height) return;
  fix07FrozenFrames.set(key, {
    frameKey: key,
    requestSeq: req.seq,
    sourceId: state.sourceId,
    photoId: state.currentPhotoId,
    activationId: state.activationId,
    variantId: state.variant?.variantId ?? null,
    revisionToken: state.variant?.revisionToken ?? null,
    revision: state.revision,
    imagingId: state.imagingId,
    nonDraft: !state.draft,
    compositionId: req.compositionId,
    planMode: req.mode,
    observe: req.observe,
    outputRegion: { x: req.x, y: req.y, width: req.width, height: req.height },
    roi,
  });
}

// 只在 `putImageData` 完成之后取这一帧的受限 RGBA8，取完立即释放冻结记录。
async function fix07Capture(key, meta, imageData) {
  const frozen = fix07FrozenFrames.get(key);
  if (!frozen) return;
  fix07FrozenFrames.delete(key);
  const { x, y, width, height } = frozen.roi;
  const localX = x - frozen.outputRegion.x;
  const localY = y - frozen.outputRegion.y;
  const rgba = [];
  for (let row = 0; row < height; row += 1) {
    const from = ((localY + row) * imageData.width + localX) * 4;
    for (let at = from; at < from + width * 4; at += 1) rgba.push(imageData.data[at]);
  }
  await invoke("prod_fix07_capture_frame", {
    req: { ...frozen, frameSeq: meta.seq, colorSpace: meta.colorSpace, roi: frozen.roi, rgba },
  }).catch(() => {});
}

// 二进制帧：4B LE 元数据长度 + JSON + 紧凑 RGBA8。逐项验长度与口径。
function decodeFrame(buf) {
  const view = new DataView(buf);
  if (buf.byteLength < 4) throw new Error("frame_truncated_header");
  const metaLen = view.getUint32(0, true);
  if (metaLen === 0 || metaLen > 64 * 1024 || 4 + metaLen >= buf.byteLength) {
    throw new Error("frame_meta_size");
  }
  const meta = JSON.parse(new TextDecoder().decode(new Uint8Array(buf, 4, metaLen)));
  if (meta.version !== 2) throw new Error("frame_version");
  if (meta.colorSpace !== "srgb") throw new Error("frame_color_space");
  if (!meta.width || !meta.height) throw new Error("frame_dimension");
  const need = meta.width * meta.height * 4;
  if (meta.width > canvas.width || meta.height > canvas.height) {
    throw new Error(
      `frame_exceeds_canvas 帧=${meta.width}×${meta.height} 画布=${canvas.width}×${canvas.height}`,
    );
  }
  if (buf.byteLength !== 4 + metaLen + need) throw new Error("frame_pixel_length");
  const rgba = new Uint8ClampedArray(buf, 4 + metaLen, need);
  return { meta, imageData: new ImageData(rgba, meta.width, meta.height) };
}

async function recordFrontend(event, sourceId, seq, micros, detail) {
  await invoke("prod_record_frontend", { req: { event, sourceId, seq, micros, detail } }).catch(() => {});
}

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

/** 画布中央固定照片区（64×64 设备像素）的 RGBA 摘要：重绘同值不算新帧，覆盖层不参与。 */
function frameDigest() {
  const side = 64;
  const x = Math.max(0, Math.floor((canvas.width - side) / 2));
  const y = Math.max(0, Math.floor((canvas.height - side) / 2));
  let hash = 2166136261;
  try {
    const data = ctx.getImageData(x, y, side, side).data;
    for (let i = 0; i < data.length; i += 4) {
      hash ^= data[i];
      hash = Math.imul(hash, 16777619);
      hash ^= data[i + 1];
      hash = Math.imul(hash, 16777619);
      hash ^= data[i + 2];
      hash = Math.imul(hash, 16777619);
      hash ^= data[i + 3];
      hash = Math.imul(hash, 16777619);
    }
  } catch {
    return "unreadable";
  }
  return (hash >>> 0).toString(16);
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

function targetPlan(vp, report) {
  // 三种观察配方各自的几何由服务算好：构图工具看 G，其余看成片 O。
  const composition = state.tool === "crop" && !state.compare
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
  if (state.tool === "crop") {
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
          void invoke("prod_frame_quarantine", {}).catch(() => {});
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
    };
    const tSent = performance.now();
    fix02("preview", {
      intent: state.gesture?.intent ?? 0, seq, phase: "sent",
      generation: report.editGeneration, mode: plan.mode,
    });
    try {
      // 外层截止不终止原始 invoke；晚来的响应仍按原 key ACK，但不进入绘制。
      const key = `preview:${req.seq}`;
      deadline.trackFrame(key);
      fix07Freeze(key, req, plan);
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
        },
        state.lastFrameSeq,
      );
      if (rejection === "not_accepted") throw new Error("帧被服务状态机丢弃");
      if (rejection === "wrong_source") throw new Error("帧属于另一张照片");
      if (rejection === "stale_view") throw new Error("帧来自过期视图");
      if (rejection === "stale_edit") throw new Error("帧来自过期快照");
      if (rejection === "stale_seq") throw new Error("帧序号倒退");
      if (rejection === "stale_composition") throw new Error("帧来自旧构图（尺寸与映射已作废）");
      if (rejection === "unsupported_version") throw new Error("帧协议版本不受支持");
      if (rejection === "missing_composition") throw new Error("帧缺少构图回执");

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
      };
      drawOverlay();
      const tDrawn = performance.now();
      state.lastFrameSeq = meta.seq;
      await fix07Capture(key, meta, imageData);
      fix02("draw", {
        intent: state.gesture?.intent ?? 0, seq: meta.seq,
        phase: state.gesture ? "candidate" : "confirmed",
        generation: meta.editGeneration ?? report.editGeneration,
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
  await patchQueue.finish();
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
  return {
    x: (point.x - mapping.originX) * mapping.scale + mapping.dx,
    y: (point.y - mapping.originY) * (mapping.scaleY ?? mapping.scale) + mapping.dy,
  };
}

function drawOverlay() {
  octx.clearRect(0, 0, overlay.width, overlay.height);
  if (state.gesture && fix02OverlayPending > 0) {
    fix02("overlay", {
      intent: state.gesture.intent, coveredT: fix02LastInputT,
      pending: fix02OverlayPending, phase: "painted",
    });
    fix02OverlayPending = 0;
  }
  if (!state.mapping || state.compare) return;
  const m = state.mapping;
  const inCropView = state.tool === "crop";
  const doc = current();
  if (state.tool === "gradient" && state.localTool === "liquify") {
    const hover = state.liquifyHover;
    if (hover) {
      octx.beginPath();
      octx.strokeStyle = "#fff";
      octx.lineWidth = 1.5;
      octx.ellipse(hover.x, hover.y, hover.radius * m.scale,
        hover.radius * (m.scaleY ?? m.scale), 0, 0, Math.PI * 2);
      octx.stroke();
    }
    return;
  }
  if (state.tool === "gradient" && state.localTool === "warp") return;
  if (inCropView && doc.crop && state.composition) {
    const a = composedToDevice(m, { x: doc.crop.x, y: doc.crop.y });
    const b = composedToDevice(m, { x: doc.crop.x + doc.crop.width, y: doc.crop.y + doc.crop.height });
    octx.strokeStyle = "#f2c14e";
    octx.lineWidth = 2;
    octx.strokeRect(a.x, a.y, b.x - a.x, b.y - a.y);
    // FIX07-03：四角手柄只画在覆盖层，指示可直接缩放；不进照片帧或成片。
    octx.fillStyle = "#f2c14e";
    for (const corner of [
      { x: a.x, y: a.y },
      { x: b.x, y: a.y },
      { x: b.x, y: b.y },
      { x: a.x, y: b.y },
    ]) {
      octx.fillRect(corner.x - 4, corner.y - 4, 8, 8);
    }
    octx.fillStyle = "rgba(0,0,0,0.35)";
    octx.fillRect(0, 0, overlay.width, a.y);
    octx.fillRect(0, b.y, overlay.width, overlay.height - b.y);
    octx.fillRect(0, a.y, a.x, b.y - a.y);
    octx.fillRect(b.x, a.y, overlay.width - b.x, b.y - a.y);
  }
  if (state.levelLine) {
    const a = composedToDevice(m, state.levelLine.start);
    const b = composedToDevice(m, state.levelLine.end);
    octx.strokeStyle = "#f2c14e";
    octx.lineWidth = 2;
    octx.setLineDash([6, 4]);
    octx.beginPath();
    octx.moveTo(a.x, a.y);
    octx.lineTo(b.x, b.y);
    octx.stroke();
    octx.setLineDash([]);
  }
  if (state.tool === "gradient" && state.localTool === "person") drawPersonCandidates();
  else if (state.tool === "gradient" && state.localTool === "makeup") drawMakeupOverlay();
  else if (state.tool === "gradient" && state.localTool === "skin") drawSkinSpots();
  else if (state.tool === "gradient") drawRegionOverlay(doc);
  if (state.tool === "repair") drawRepairOverlay(doc);
}

/** C17：按已画帧把候选作用区投到画布；非准确候选不写入照片。 */
function drawMakeupOverlay() {
  const overlay = makeupController.overlay();
  const m = state.mapping;
  if (!overlay || !m || state.compare || !state.composition) return;
  const { x0, y0, x1, y1 } = overlay.rect;
  const corners = [
    { x: x0, y: y0 },
    { x: x1, y: y0 },
    { x: x1, y: y1 },
    { x: x0, y: y1 },
  ].map((source) => {
    const visible = geometrySourceToVisible(state.composition, source, state.compositionMode);
    return composedToDevice(m, visible);
  });
  octx.save();
  octx.beginPath();
  octx.moveTo(corners[0].x, corners[0].y);
  for (const point of corners.slice(1)) octx.lineTo(point.x, point.y);
  octx.closePath();
  octx.fillStyle = overlay.view === "lip" ? "rgba(255,58,84,0.16)" : "rgba(255,160,48,0.14)";
  octx.fill();
  octx.strokeStyle = overlay.view === "lip" ? "#ff6d8a" : "#ffb15c";
  octx.setLineDash([7, 4]);
  octx.lineWidth = 2;
  octx.stroke();
  octx.restore();
}

/** 只在肤质工具下画祛瑕点标记：标记不进成片，也不进导出。 */
function drawSkinSpots() {
  const m = state.mapping;
  if (!m || state.compare || !state.composition) return;
  const scale = (m.scale || 1) * (m.backing || 1);
  for (const spot of skinController.spots()) {
    if (!Number.isFinite(spot.x) || !Number.isFinite(spot.y)) continue;
    const anchored = warpMarkPoint({ x: spot.x, y: spot.y });
    const visible = geometrySourceToVisible(state.composition, anchored, state.compositionMode);
    const center = composedToDevice(m, visible);
    const selected = spot.id === skinController.activeSpot();
    octx.lineWidth = selected ? 2.5 : 1.5;
    octx.strokeStyle = selected ? "#f2c14e" : "rgba(242,193,78,0.65)";
    octx.beginPath();
    octx.arc(center.x, center.y, Math.max(3, spot.radius * scale), 0, Math.PI * 2);
    octx.stroke();
  }
}

/** 只在修补工具下画修补标记：足迹圈与选中点高亮。标记不进成片，也不进导出。 */
function drawRepairOverlay(doc) {
  const m = state.mapping;
  if (!m || state.compare) return;
  const spots = repairSpots(doc);
  if (!spots.length) return;
  const scale = (m.scale || 1) * (m.backing || 1);
  for (const spot of spots) {
    const center = composedToDevice(m, overlayPoint(warpMarkPoint(spot.center)));
    const selected = spot.id === state.repair.selectedId;
    const radius = Math.max(3, (spot.radius ?? 0) * scale);
    octx.lineWidth = selected ? 2.5 : 1.5;
    octx.strokeStyle = selected ? "#f2c14e" : "rgba(78,168,242,0.85)";
    octx.beginPath();
    octx.arc(center.x, center.y, radius, 0, Math.PI * 2);
    octx.stroke();
    if (selected) {
      octx.fillStyle = "#f2c14e";
      octx.beginPath();
      octx.arc(center.x, center.y, 3, 0, Math.PI * 2);
      octx.fill();
    }
  }
}

/** 只画**当前选中**的局部选区：定位靠它，成片与导出都不含这些标记。 */
function drawRegionOverlay(doc) {
  const m = state.mapping;
  const region = selectedRegion(doc);
  if (!m || !region || state.compare) return;
  const scale = (m.scale || 1) * (m.backing || 1);
  const kind = region.geometry?.kind;
  octx.lineWidth = 2;
  if (kind === "linear") {
    const g = region.geometry;
    const start = composedToDevice(m, overlayPoint(g.start));
    const end = composedToDevice(m, overlayPoint(g.end));
    octx.strokeStyle = "#4ea8f2";
    octx.beginPath();
    octx.moveTo(start.x, start.y);
    octx.lineTo(end.x, end.y);
    octx.stroke();
    for (const p of [start, end]) drawHandle(p);
    // 中点标出权重 0.5 的位置，便于肉眼核对方向没有反
    const mid = composedToDevice(m, overlayPoint({
      x: (g.start.x + g.end.x) / 2,
      y: (g.start.y + g.end.y) / 2,
    }));
    octx.fillStyle = "#4ea8f2";
    octx.beginPath();
    octx.arc(mid.x, mid.y, 4, 0, Math.PI * 2);
    octx.fill();
  } else if (kind === "radial") {
    const g = region.geometry;
    octx.strokeStyle = "#4ea8f2";
    drawEllipse(g.center, g.radius_x, g.radius_y, false);
    if (g.feather > 0) {
      // 内圈是权重 1 的实心范围：虚线示意羽化从哪里开始衰减
      octx.setLineDash([4, 4]);
      drawEllipse(g.center, g.radius_x * (1 - g.feather), g.radius_y * (1 - g.feather), false);
      octx.setLineDash([]);
    }
    for (const handle of radialHandles(region)) drawHandle(composedToDevice(m, overlayPoint(handle)));
  } else if (kind === "brush") {
    octx.lineCap = "round";
    octx.lineJoin = "round";
    for (const stroke of region.geometry.strokes ?? []) {
      octx.strokeStyle = stroke.erase ? "rgba(179,38,30,0.7)" : "rgba(78,168,242,0.7)";
      octx.lineWidth = Math.max(1.5, stroke.radius * 2 * scale);
      for (const path of stroke.paths) {
        if (!path.length) continue;
        octx.beginPath();
        path.forEach((point, index) => {
          const p = composedToDevice(m, overlayPoint(point));
          if (index === 0) octx.moveTo(p.x, p.y);
          else octx.lineTo(p.x, p.y);
        });
        // 单点子路径是圆：给线段一个可渲染的最小长度
        if (path.length === 1) {
          const p = composedToDevice(m, overlayPoint(path[0]));
          octx.lineTo(p.x + 0.01, p.y);
        }
        octx.stroke();
      }
    }
  }
}

function drawEllipse(center, radiusX, radiusY) {
  let first = true;
  octx.beginPath();
  for (let i = 0; i <= 72; i++) {
    const t = (i / 72) * Math.PI * 2;
    const p = composedToDevice(state.mapping, overlayPoint({
      x: center.x + Math.cos(t) * radiusX,
      y: center.y + Math.sin(t) * radiusY,
    }));
    if (first) {
      octx.moveTo(p.x, p.y);
      first = false;
    } else {
      octx.lineTo(p.x, p.y);
    }
  }
  octx.stroke();
}

function drawHandle(devicePoint) {
  octx.fillStyle = "#ffffff";
  octx.beginPath();
  octx.arc(devicePoint.x, devicePoint.y, 7, 0, Math.PI * 2);
  octx.fill();
  octx.strokeStyle = "#4ea8f2";
  octx.lineWidth = 2;
  octx.stroke();
}

/** 源坐标 → 当前画面网格坐标：旋转、裁框原点一次性由构图回执扣掉。 */
function overlayPoint(point) {
  if (!state.composition) return point;
  return geometrySourceToVisible(state.composition, point, state.compositionMode);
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
  if (region?.geometry?.kind === "brush") {
    drag.regionId = region.id;
    drag.base = region.geometry.strokes ?? [];
    drag.params = region.params ?? {};
    drag.enabled = region.enabled !== false;
    // 首笔必须是加画：没有加画笔画时勾了擦除也先画一笔
    drag.stroke.erase = state.brush.erase && drag.base.some((stroke) => !stroke.erase);
  } else {
    drag.regionId = newLocalRegionId();
    state.selectedRegionId = drag.regionId;
    drag.stroke.erase = false;
  }
  return drag;
}

function brushPatch(drag) {
  return regionPatch({
    id: drag.regionId,
    enabled: drag.enabled,
    geometry: { kind: "brush", strokes: [...drag.base, drag.stroke] },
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
    drag.regionId = newLocalRegionId();
    state.selectedRegionId = drag.regionId;
    drag.mode = "linearEnd";
    drag.which = "end";
    drag.sent = true;
    await applyPatches([
      regionPatch({ id: drag.regionId, enabled: true, geometry: { kind: "linear", start: drag.start, end: drag.end }, params: {} }),
    ]);
    return;
  }
  if (drag.mode === "linearEnd") {
    const region = localRegions(current()).find((r) => r.id === drag.regionId);
    if (!region || region.geometry?.kind !== "linear") return;
    const g = region.geometry;
    const start = drag.which === "start" ? point : g.start;
    const end = drag.which === "end" ? point : g.end;
    if (!gradientUsable(start, end, state.size)) return;
    drag.sent = true;
    await applyPatches([regionPatch({ ...region, geometry: { kind: "linear", start, end } })]);
    return;
  }
  if (drag.mode === "radialNew") {
    const geometry = radialFromDrag(drag.center, point, state.size, drag.feather);
    if (geometry.radius_x <= 1 && geometry.radius_y <= 1) return;
    if (!drag.regionId) {
      drag.regionId = newLocalRegionId();
      state.selectedRegionId = drag.regionId;
    }
    drag.sent = true;
    await applyPatches([regionPatch({ id: drag.regionId, enabled: true, geometry, params: {} })]);
    return;
  }
  if (drag.mode === "radialAxis") {
    const region = localRegions(current()).find((r) => r.id === drag.regionId);
    if (!region || region.geometry?.kind !== "radial") return;
    const g = region.geometry;
    const geometry =
      drag.which.startsWith("x")
        ? { ...g, radius_x: Math.max(1, Math.min(state.size.width, Math.abs(point.x - g.center.x))) }
        : { ...g, radius_y: Math.max(1, Math.min(state.size.height, Math.abs(point.y - g.center.y))) };
    drag.sent = true;
    await applyPatches([regionPatch({ ...region, geometry })]);
    return;
  }
  if (drag.mode === "radialMove") {
    const region = localRegions(current()).find((r) => r.id === drag.regionId);
    if (!region || region.geometry?.kind !== "radial") return;
    const g = region.geometry;
    const center = clampSourcePoint(
      { x: drag.center.x + (raw.x - drag.grab.x), y: drag.center.y + (raw.y - drag.grab.y) },
      state.size,
    );
    drag.sent = true;
    await applyPatches([regionPatch({ ...region, geometry: { ...g, center } })]);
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

canvas.addEventListener("pointerdown", async (event) => {
  if (!state.sourceId || state.compare) return;
  const doc = current();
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
    if (state.topLayer === gridEl) setGridOpen(false);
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

canvas.addEventListener("wheel", async (event) => {
  if (state.view !== "full100" || state.compare || state.tool === "crop") return;
  event.preventDefault();
  const scale = canvas.width / (canvas.clientWidth || 1);
  const composed = state.geometryReport?.after
    ? outputSize(state.geometryReport.after)
    : composedSize(state.size, current().crop);
  const nx = Math.round(state.pan.x + event.deltaX * scale);
  const ny = Math.round(state.pan.y + event.deltaY * scale);
  state.pan.x = Math.max(0, Math.min(Math.max(0, composed.width - canvas.width), nx));
  state.pan.y = Math.max(0, Math.min(Math.max(0, composed.height - canvas.height), ny));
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
    // 挂载点固定：全图滑块与圆盘进 adjust-slot，曲线与颜色混合在各自的折叠组里
    // （D2：初次默认收起；折起的控件不接收焦点）。重新开图只替换内容，不重建折叠结构。
    buildLocalParams();
    adjustSlot.replaceChildren(state.panel.root);
    curveSlot.replaceChildren(state.curveEditor.root);
    mixSlot.replaceChildren(state.colorMixPanel.root);
    curveFold.open = false;
    mixFold.open = false;
    panelEl.hidden = false;
    syncControlsFrom(current());
  } catch (error) {
    panelEl.hidden = true;
    state.panel = null;
    state.panelModel = null;
    state.curveEditor = null;
    state.colorMixPanel = null;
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
    await cancelGesture();
    const requestedVariant = state.variant?.variantId ?? null;
    const out = await invoke("prod_undo", { activation: state.activationId, variantId: requestedVariant });
    state.revision = out.revision;
    state.imagingId = out.imagingId;
    await refreshVariantIdentity();
    state.doc = out.document;
    syncControlsFrom(state.doc);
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
    const requestedVariant = state.variant?.variantId ?? null;
    const out = await invoke("prod_redo", { activation: state.activationId, variantId: requestedVariant });
    state.revision = out.revision;
    state.imagingId = out.imagingId;
    await refreshVariantIdentity();
    state.doc = out.document;
    syncControlsFrom(state.doc);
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
  // UI03 D3：确认窗／网格打开时，全局撤销不得穿透到被盖住的编辑。
  if (state.topLayer) return;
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
  btn.addEventListener("click", () => setTool(btn.dataset.toolTab).catch((error) => fail(error?.message || String(error))));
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
    await cancelGesture();
    state.lastFrameSeq = 0;
    await requestPreview();
  } catch (error) {
    fail(error?.message || String(error));
  }
});

// 视图切换改由画布边缘页签驱动（setView），不再有下拉的 change 事件。

// ---- 换图／退出的离页确认 ----
// 关闭的权威判定在 Rust（`CloseRequested`）：拦下时它会 emit `prod-leave` 并保持会话冻结，
// 这里只呈现「等待／失败」并提供留下、重试、明确放弃三条出路。
const LEAVE_POLL_MS = 250;
const LEAVE_POLL_TICKS = 40;

function openLeaveDialog(text) {
  leaveText.textContent = text;
  document.getElementById("leave-giveup").textContent =
    state.exitIntent === "close" ? "放弃并退出" : "放弃并继续";
  leaveEl.dataset.open = "1";
}

function stopLeavePoll() {
  if (state.leavePoll) {
    clearTimeout(state.leavePoll);
    state.leavePoll = null;
  }
}

function closeLeaveDialog() {
  leaveRequests.invalidate();
  saveStatus.invalidate("leave-ended");
  leaveEl.dataset.open = "0";
  stopLeavePoll();
  state.exitIntent = "none";
}

function beginLeaveIntent(intent, resume = null) {
  closeLeaveDialog();
  state.exitIntent = intent;
  state.leaveResume = resume;
  return leaveRequests.ticket();
}

function leaveCopy(verdict, action) {
  return verdict.status === "blocked"
    ? `第 ${verdict.revision} 版保存失败（${verdict.code}），可重试或放弃${action}`
    : `第 ${verdict.revision} 版正在保存，需等它落定才能${action}`;
}

/** 拦下原因决定文案：写失败可以重试；待办已放弃清空后没有东西在写，只能重试或明确离开。 */
function pollCopy(poll) {
  const action = state.exitIntent === "close" ? "退出" : "换图";
  return poll.save.state === "failed"
    ? `第 ${poll.revision} 版保存失败（${poll.save.code}），可重试或放弃${action}`
    : `第 ${poll.revision} 版尚未保存，可重试或放弃${action}`;
}

/** 被拦下后等它自己落定：退出就直接关窗，换图只提示"现在可以重选"。 */
function startLeavePoll() {
  if (state.leavePoll) return;
  const ticket = leaveRequests.ticket();
  let ticks = 0;
  async function tick() {
    await leaveRequests.request(ticket, "prod_leave_poll", async (poll) => {
      void saveStatus.refresh();
      setServiceFrozen(poll.freeze);
      if (poll.status === "free") {
        if (state.exitIntent === "close") {
          closeLeaveDialog();
          await invoke("prod_close_window").catch(() => {});
        } else {
          // 换图等待成功不自动开面板；旧流程只提示可重新选择。
          await keepCurrentSession("已保存，可重新选择照片");
        }
      } else if (poll.status === "blocked"
        || (poll.save.state === "unsaved" && !poll.workPending && !poll.workInFlight)) {
        stopLeavePoll();
        openLeaveDialog(pollCopy(poll));
      } else if (++ticks >= LEAVE_POLL_TICKS) {
        stopLeavePoll();
        status("保存仍未落定：可留下继续等待，或明确放弃后离开");
      } else {
        state.leavePoll = setTimeout(tick, LEAVE_POLL_MS);
      }
    }, (error) => {
      stopLeavePoll();
      fail(error?.message || String(error));
    });
  }
  state.leavePoll = setTimeout(tick, LEAVE_POLL_MS);
}

async function mayLeave(intent, resume) {
  const ticket = beginLeaveIntent(intent, resume ?? pickAndOpen);
  const verdict = await invoke("prod_leave_request");
  if (!leaveRequests.current(ticket)) return false;
  if (verdict.status === "free" || verdict.status === "no-session") {
    closeLeaveDialog();
    return true;
  }
  openLeaveDialog(leaveCopy(verdict, intent === "close" ? "退出" : "换图"));
  startLeavePoll();
  return false;
}

/** 拦下的事解决了，按原意图继续：退出就真关窗，换图就重新选文件。 */
async function resumeLeaveIntent(ticket) {
  if (!leaveRequests.current(ticket)) return;
  const intent = state.exitIntent;
  const resume = state.leaveResume ?? pickAndOpen;
  state.leaveResume = null;
  closeLeaveDialog();
  if (intent === "close") {
    await invoke("prod_close_window").catch((error) => fail(error?.message || String(error)));
  } else if (intent !== "none") {
    await resume();
  }
}

const reportLeaveError = (error) => fail(error?.message || String(error));
document.getElementById("leave-stay").addEventListener("click", () => keepCurrentSession());

document.getElementById("leave-retry").addEventListener("click", async () => {
  if (state.exitIntent === "none" || saveStatus.isRetryPending()) return;
  const ticket = leaveRequests.ticket();
  await leaveRequests.request(ticket, "prod_save_retry", async () => {
    const status = await saveStatus.refresh();
    if (status?.save?.state === "saved") await resumeLeaveIntent(ticket);
  }, reportLeaveError);
});

document.getElementById("leave-giveup").addEventListener("click", async () => {
  if (state.exitIntent === "none") return;
  const ticket = leaveRequests.ticket();
  await leaveRequests.request(ticket, "prod_leave_give_up", async (outcome) => {
    status(`已放弃 ${outcome.removed} 条未开始的保存${outcome.inFlight ? "（在途事务不回滚）" : ""}`);
    await resumeLeaveIntent(ticket);
  }, reportLeaveError);
});

listen("prod-leave", (event) => {
  const verdict = event.payload;
  if (verdict.status === "free" || verdict.status === "no-session") return;
  beginLeaveIntent("close");
  openLeaveDialog(leaveCopy(verdict, "退出"));
  startLeavePoll();
});

async function pickAndOpen() {
  try {
    if (!(await mayLeave("switch"))) {
      status("已留在当前照片：请先处理未保存的编辑");
      return;
    }
    const path = await invoke("plugin:dialog|open", {
      options: {
        multiple: false,
        filters: [{ name: "照片", extensions: ["png", "jpg", "jpeg", "heic", "nef", "tif", "tiff"] }],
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
  state.sourcePath = path;
  try {
    const info = await invoke("prod_open", { path });
    await adoptOpenInfo(info, path);
  } catch (error) {
    // 空白态失败仍是空白态；已开图失败才说"仍在使用原来的照片"
    fail(`${error?.message || error}：开图失败${hadSession ? "，仍在使用原来的照片" : ""}`);
    await keepCurrentSession();
  }
}

/** 接纳后的唯一状态落地路径：单图与组图共用，不让组图走兼容旁路。 */
async function adoptOpenInfo(info, path) {
    // 新激活的失败凭据与新激活无关：先作废旧投影与旧查询。
    closeLeaveDialog();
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
    state.serviceFrozen = false;
    state.historyOn = { undo: false, redo: false };
    syncCompareButton();
    // 换图是新的编辑上下文：回到调整态。否则上一张图的裁剪工具视图
    // （源图外棋盘格示意）会残留到新图上，看起来像「画面没换」。
    if (state.tool !== "view") {
      state.tool = "view";
      stageWrap.dataset.tool = "view";
      for (const btn of document.querySelectorAll("[data-tool-tab]")) {
        btn.dataset.active = btn.dataset.toolTab === "view" ? "1" : "0";
      }
      document.getElementById("panel-home").hidden = false;
      document.getElementById("panel-tool").hidden = true;
      cropControlsEl.hidden = true;
      localControlsEl.hidden = true;
      repairControlsEl.hidden = true;
      exitLevelMode();
    }
    state.doc = info.document ?? { global: {}, crop: null, local_regions: [], repair_spots: [] };
    state.selectedRegionId = null;
    state.nextRegionId = allocateRegionId(localRegions(state.doc), 0);
    state.localDrag = null;
    state.revision = info.revision ?? 0;
    state.imagingId = info.snapshot?.imagingId ?? null;
    state.editGeneration = info.renderGeneration ?? 0;
    state.sourceLabel = `${info.sourceKind} ${info.width}×${info.height}`;
    await refreshPanel();
    await refreshVariantBar();
    buildLocalParams();
    syncControlsFrom(state.doc);
    setBlank(false);
    showFileName(info.fileName ?? path);
    const note = info.archive?.kind ?? "detached";
    const attachError = info.archive?.attachError;
    const noteText = attachError && note === "detached"
      ? `存档不可用（${attachError}）：本次编辑不会写入`
      : {
          restored: `已接回第 ${info.archive.revision} 版编辑`,
          fresh: "首次编辑这张照片",
          "source-changed": "原片已变化：未按旧记录加载",
          incompatible: `存档不可用：${info.archive.reason}`,
          detached: "未接入存档",
        }[note];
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
    state.workspaceState = adoptActivation(state.workspaceState, info);
    state.gridOpen = false;
    state.thumbGeneration += 1;
    clearThumbnails();
    renderWorkspace();
    await requestPreview();
    requestThumbnails();
}

// ---- C09 组图：照片栏 / 网格 / 有界缩略图 ----

function clearThumbnails() {
  for (const url of state.thumbCache.values()) URL.revokeObjectURL(url);
  state.thumbCache.clear();
}

/** 照片栏只请求可见窗口；网格最多 64 张前端驻留，与 D5 上限一致。 */
function visiblePhotoIds() {
  const entries = state.workspaceState.entries;
  if (state.gridOpen) return entries.slice(0, 64).map((e) => e.photoId);
  const current = entries.findIndex((e) => e.photoId === state.workspaceState.currentId);
  const from = Math.max(0, Math.min(current < 0 ? 0 : current - 4, entries.length - 1));
  return entries.slice(from, from + 12).map((e) => e.photoId);
}

/** 串行 1 个工作位；换组/切视图时递增代次淘汰排队与迟到回包。 */
async function requestThumbnails() {
  const group = state.workspaceState;
  if (!isGroup(group) || !group.workspaceId) return;
  const generation = ++state.thumbGeneration;
  const ids = visiblePhotoIds().slice(0, 32);
  for (const photoId of ids) {
    if (generation !== state.thumbGeneration) return;
    if (state.thumbCache.has(photoId)) continue;
    try {
      const bytes = await invoke("prod_workspace_thumbnail", {
        workspaceId: group.workspaceId,
        photoId,
      });
      if (generation !== state.thumbGeneration) return;
      const url = URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: "image/png" }));
      state.thumbCache.set(photoId, url);
      updateThumb(photoId, url);
    } catch {
      // 缩略图失败只留占位，不影响开图与编辑。
    }
  }
}

function updateThumb(photoId, url) {
  for (const card of document.querySelectorAll(`[data-photo-card="${photoId}"]`)) {
    const box = card.querySelector(".thumb-box");
    if (!box) continue;
    box.textContent = "";
    const img = document.createElement("img");
    img.src = url;
    img.alt = "";
    box.append(img);
  }
}

function makePhotoCard(entry) {
  const group = state.workspaceState;
  const card = document.createElement("div");
  card.className = "photo-card";
  card.dataset.photoCard = entry.photoId;
  card.dataset.current = entry.photoId === group.currentId ? "1" : "0";
  card.dataset.selected = group.selected.includes(entry.photoId) ? "1" : "0";
  card.dataset.failed = entry.failed ? "1" : "0";
  card.setAttribute("role", "listitem");
  const isCurrent = entry.photoId === group.currentId;
  const open = document.createElement("button");
  open.type = "button";
  open.className = "photo-open";
  open.dataset.openPhoto = entry.photoId;
  open.title = entry.name;
  // UI03 D1：当前正在编辑用文字与原生 aria-current 同时可辨，不只靠边框颜色。
  open.setAttribute("aria-label", `打开 ${entry.name}${isCurrent ? "（正在编辑）" : ""}`);
  if (isCurrent) open.setAttribute("aria-current", "true");
  else open.removeAttribute("aria-current");
  const box = document.createElement("div");
  box.className = "thumb-box";
  const url = state.thumbCache.get(entry.photoId);
  if (url) {
    const img = document.createElement("img");
    img.src = url;
    img.alt = "";
    box.append(img);
  } else {
    const placeholder = document.createElement("span");
    placeholder.className = "thumb-placeholder";
    placeholder.textContent = entry.failed ? "打不开" : entry.name;
    box.append(placeholder);
  }
  const label = document.createElement("span");
  label.className = "photo-name";
  label.textContent = entry.name;
  open.append(box, label);
  if (isCurrent) {
    const editing = document.createElement("span");
    editing.className = "editing-flag";
    editing.textContent = "正在编辑";
    open.append(editing);
  }
  const check = document.createElement("input");
  check.type = "checkbox";
  check.className = "photo-select";
  check.checked = group.selected.includes(entry.photoId);
  check.dataset.selectPhoto = entry.photoId;
  check.setAttribute("aria-label", `选择 ${entry.name}`);
  card.append(open, check);
  return card;
}

function renderWorkspace() {
  const group = state.workspaceState;
  const active = isGroup(group) && Boolean(state.sourceId);
  workspaceBarEl.hidden = !active;
  gridEl.hidden = !active || !state.gridOpen;
  document.body.dataset.grid = active && state.gridOpen ? "1" : "0";
  if (!active) {
    stripEl.replaceChildren();
    gridSlotEl.replaceChildren();
    return;
  }
  const count = selectedCountLabel(group);
  selectedCountEl.textContent = count;
  gridCountEl.textContent = count;
  stripEl.replaceChildren(...group.entries.map(makePhotoCard));
  gridSlotEl.replaceChildren(...group.entries.map(makePhotoCard));
  document.getElementById("photo-prev").disabled = !stepPhotoId(group, -1);
  document.getElementById("photo-next").disabled = !stepPhotoId(group, 1);
}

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

/** UI03 D4：把一批权威回执投影到固定任务区；后台刷新不移动焦点。 */
function showTask(spec) {
  const { kind, batch, generation } = spec;
  const projected = kind === "sync"
    ? projectSync(batch, { nameOf: (id) => state.taskNames.get(id), generation })
    : projectBatch(batch, { kind, nameOf: (id) => state.taskNames.get(id), generation });
  state.task = { kind, batchId: projected.batchId ?? batch?.id ?? batch?.batchId, generation, projected };
  const panel = document.getElementById("task-panel");
  const rows = document.getElementById("task-rows");
  panel.hidden = false;
  rows.replaceChildren();
  for (const row of projected.rows) {
    const line = document.createElement("div");
    line.className = "task-row";
    const name = document.createElement("span");
    name.className = "task-name";
    name.textContent = `${row.name}：${row.label}`;
    line.append(name);
    if (row.retryable) {
      const retry = document.createElement("button");
      retry.textContent = "换目录重试";
      retry.addEventListener("click", () => retryTaskRow(row).catch((e) => fail(e?.message || String(e))));
      line.append(retry);
    }
    rows.append(line);
  }
  const stop = document.getElementById("task-stop");
  stop.hidden = !projected.stoppable;
}

/** 单个失败行换目录重试：固定原批/原图/原失败尝试，只提交所选行。 */
async function retryTaskRow(row) {
  if (!state.task || row.kind !== "export") return;
  const intent = ++state.taskRetryIntent;
  const chosen = await invoke("plugin:dialog|open", {
    options: { title: `为 ${row.name} 选择替代文件夹`, directory: true, multiple: false },
  });
  if (intent !== state.taskRetryIntent || !chosen) return;
  // 复查该行仍有效后才派单。
  if (!state.task?.projected?.rows.some((r) => r.batchId === row.batchId && r.photoId === row.photoId && r.retryable)) return;
  const generation = ++state.taskGeneration;
  await invoke("prod_export_retry", {
    batchId: row.batchId,
    photoId: row.photoId,
    targetDir: chosen,
    expectedAttempt: row.attempt,
  });
  // 接纳只触发权威读取；新尝试进行中恢复有界刷新。
  refreshTaskAfterRetry(row.batchId, generation);
}

function refreshTaskAfterRetry(batchId, generation) {
  clearTimeout(state.taskPoll);
  const tick = async () => {
    const batch = await invoke("prod_export_status", { batchId });
    if (!acceptsResult(batch, { batchId, generation })) return;
    showTask({ kind: "export", batch, generation });
    if (!batch.done) state.taskPoll = setTimeout(tick, 300);
  };
  state.taskPoll = setTimeout(tick, 200);
}

function setGridOpen(on) {
  if (!isGroup(state.workspaceState)) return;
  state.gridOpen = on;
  state.workspaceState = setWorkspaceView(state.workspaceState, on ? "grid" : "strip");
  for (const el of photoControls) el.disabled = on || document.body.dataset.blank === "1";
  document.getElementById("export-open").disabled = on;
  state.thumbGeneration += 1;
  renderWorkspace();
  requestThumbnails();
  if (on) {
    const initial = gridInitialFocus(gridEl, state.workspaceState.currentId, document);
    openTopLayer(gridEl, initial);
  } else if (state.topLayer === gridEl) {
    closeTopLayer();
  }
}

/** 原生两种组图入口：只把路径交给服务，清单、排序与验证全在 Rust 侧。 */
async function pickGroup(directory) {
  try {
    if (!(await mayLeave("switch", () => pickGroup(directory)))) {
      status("已留在当前照片：请先处理未保存的编辑");
      return;
    }
    const chosen = await invoke("plugin:dialog|open", {
      options: {
        multiple: !directory,
        directory,
        filters: directory ? undefined : [
          { name: "照片", extensions: ["png", "jpg", "jpeg", "heic", "heif", "tif", "tiff", "nef", "cr2", "cr3", "arw", "raf", "orf", "rw2", "dng", "nrw"] },
        ],
      },
    });
    const paths = Array.isArray(chosen) ? chosen : chosen ? [chosen] : [];
    if (!paths.length) {
      await keepCurrentSession(state.sourceId ? "已取消选择，仍在使用原来的照片" : "已取消选择");
      return;
    }
    await openWorkspacePaths(paths);
  } catch (error) {
    fail(`${error?.message || error}：组图未打开${state.sourceId ? "，仍在使用原来的照片" : ""}`);
    await keepCurrentSession();
  }
}

async function openWorkspacePaths(paths) {
  const info = await invoke("prod_workspace_open", { paths });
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
  status("已切换照片");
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
    if (!(await mayLeave("switch", resume))) {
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
    renderWorkspace();
    const message = `${code}：打不开所选照片，仍在使用原来的照片`;
    fail(message);
    status(message);
    await keepCurrentSession();
  }
}

for (const container of [stripEl, gridSlotEl]) {
  container.addEventListener("click", (event) => {
    // 勾选框的点击只走 change，不能冒泡成「打开这张」。
    if (event.target.closest("[data-select-photo]")) return;
    const open = event.target.closest("[data-open-photo]");
    if (open) {
      activateGroupPhoto(open.dataset.openPhoto);
      return;
    }
    const id = event.target.closest("[data-photo-card]")?.dataset.photoCard;
    if (id) activateGroupPhoto(id);
  });
  container.addEventListener("change", (event) => {
    const check = event.target.closest("[data-select-photo]");
    if (!check) return;
    state.workspaceState = toggleSelection(state.workspaceState, check.dataset.selectPhoto);
    renderWorkspace();
  });
}

document.getElementById("photo-prev").addEventListener("click", () => {
  const next = stepPhotoId(state.workspaceState, -1);
  if (next) activateGroupPhoto(next);
});
document.getElementById("photo-next").addEventListener("click", () => {
  const next = stepPhotoId(state.workspaceState, 1);
  if (next) activateGroupPhoto(next);
});
document.getElementById("selected-clear").addEventListener("click", () => {
  state.workspaceState = clearSelection(state.workspaceState);
  renderWorkspace();
});
document.getElementById("grid-open").addEventListener("click", () => setGridOpen(true));
document.getElementById("grid-back").addEventListener("click", () => setGridOpen(false));

/**
 * 换图没走成（取消选择／开图失败）：解除离页冻结，原会话继续可编辑。
 * 设计 §1 要求"换图目标不能打开时保留当前会话"，而离页请求已经把提交冻结了，
 * 不解除的话界面会停在"既没换图也不能编辑"。
 */
async function keepCurrentSession(note) {
  closeLeaveDialog();
  const ticket = leaveRequests.ticket();
  await leaveRequests.request(ticket, "prod_leave_cancel", async (cancel) => {
    setServiceFrozen(cancel.freeze);
    if (note) status(note);
    if (!state.sourceId) return;
    void saveStatus.refresh();
    syncControlsFrom(current());
    await requestPreview().catch(() => {});
  }, reportLeaveError);
}

document.getElementById("open").addEventListener("click", pickAndOpen);
document.getElementById("blank-open").addEventListener("click", pickAndOpen);
document.getElementById("open-group").addEventListener("click", () => pickGroup(false));
document.getElementById("open-folder").addEventListener("click", () => pickGroup(true));
document.getElementById("blank-open-group").addEventListener("click", () => pickGroup(false));
document.getElementById("blank-open-folder").addEventListener("click", () => pickGroup(true));

exportController.bindButtons();

// UI03 D4：固定任务入口非模态打开；后台刷新不抢焦点，关闭不清除批次。
document.getElementById("task-open").addEventListener("click", () => {
  document.getElementById("task-panel").hidden = false;
  document.getElementById("task-open").focus();
});
document.getElementById("task-close").addEventListener("click", () => {
  document.getElementById("task-panel").hidden = true;
  document.getElementById("task-open").focus();
});
document.getElementById("task-stop").addEventListener("click", () => {
  const task = state.task;
  if (!task || task.kind === "sync") return;
  invoke("prod_export_stop", { batchId: task.batchId })
    .then(() => status(`已请求停止批次 #${task.batchId}`))
    .catch((error) => fail(error?.message || String(error)));
});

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
  if (!req || !(req.keys ?? []).length) {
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
      showTask({ kind: "sync", batch, generation: state.taskGeneration });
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
    ]).then(([{ items }, precheck]) => {
      state.syncContext = context;
      state.syncPrecheck = precheck;
      state.syncPresented = presentTargets(precheck, null);
      openItemDialog({
        title: "按项同步到所选",
        note: `来源：当前照片；目标：${targets.length} 张已勾选照片。未勾选的项目保持各自原值。`,
        items,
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
  c10Candidates().then(({ items }) => {
    openItemDialog({
      title: "按项命名保存",
      note: `预设「${name}」只保存当前照片已确认的所选项目，不写照片修订。`,
      items,
      keys: [],
      onConfirm: (keys) => {
        invoke("prod_preset_save", {
          req: { name, keys, activation: state.activationId, editContext: state.editContext },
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

async function adoptVariantReceipt() {
  if (!state.sourcePath) return;
  // 不能走 prod_open：那会把组图激活换成单图，丢失照片栏与导出清单。
  const info = await invoke("prod_variant_receipt", { path: state.sourcePath });
  await adoptOpenInfo(info, state.sourcePath);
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
  if (meta.colorSpace !== "srgb") throw new Error("frame_color_space");
  if (!meta.width || !meta.height) throw new Error("frame_dimension");
  // 归属门禁：会话、侧别、意图都必须是发起时捕获的同一份，拒绝旧帧与串侧帧。
  if (meta.sessionId !== expected.sessionId) throw new Error("compare_stale_session");
  if (meta.side !== expected.side) throw new Error("compare_wrong_side");
  if (meta.intent !== expected.intent) throw new Error("compare_stale_intent");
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
  const ctx = canvas.getContext("2d");
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  // 1:1 对设备像素：帧物理尺寸即画布物理尺寸，居中放置仅处理边框取整。
  ctx.putImageData(
    imageData,
    Math.round((canvas.width - meta.width) / 2),
    Math.round((canvas.height - meta.height) / 2),
  );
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
      });
    } catch (error) {
      status(error?.message || String(error));
    }
  }
}

async function openVariantCompare() {
  if (!state.variant) return;
  if (state.compareSession) {
    await invoke("prod_variant_compare_close", { sessionId: state.compareSession }).catch(() => false);
    state.compareSession = null;
  }
  const out = await invoke("prod_variant_list").catch(() => null);
  const options = (out?.variants ?? []).filter((v) => v.variantId !== state.variant.variantId);
  if (!options.length) {
    status("还没有第二套方案：先「另存方案」再比较");
    return;
  }
  try {
    const open = await invoke("prod_variant_compare_open", {
      leftVariantId: state.variant.variantId,
      rightVariantId: options[0].variantId,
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
document.getElementById("variant-choose-left").addEventListener("click", () => {
  continueVariantCompare(0).catch((e) => fail(e?.message || String(e)));
});
document.getElementById("variant-choose-right").addEventListener("click", () => {
  continueVariantCompare(1).catch((e) => fail(e?.message || String(e)));
});
window.addEventListener("resize", () => { refreshCompareFrames().catch(() => {}); });

lutPanel.bind();
lutPanel.refresh().catch(() => {});
styleController.bindTrialButtons();

styleController.bindPanelButtons();

// 切工具、看「前」、离页都要作废试用；服务侧按原激活／上下文拒绝迟到应用。
styleController.bindInvalidation();

resizeSurfaces();
window.addEventListener("resize", () => requestPreview());

// 空白态启动；dev 证据（原型跳转、诊断）只在 LUMICRAFT_DEV=1 时出现（UI01 D1）。
setBlank(true);

// 只作测试：真 GUI 取证用 `LUMICRAFT_AUTOOPEN` 指定原片，走与面板完全相同的 `prod_open`
// 流程（不绕过任何校验）。系统文件面板对 CGEvent 键盘不可达，自动化不能靠它选图。
const boot = await invoke("prod_boot_hint").catch(() => ({}));
if (boot?.dev) document.body.dataset.dev = "1";
if (boot?.autoOpen) await openPath(boot.autoOpen);
if (boot?.autoWorkspace) {
  await openWorkspacePaths(String(boot.autoWorkspace).split(":").filter(Boolean));
}
