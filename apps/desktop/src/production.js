// C03 生产服务验证页 + C04 单张非破坏编辑工作区。
// 前端只做选图、输入与画布：不重算像素、不自己判坐标语义，一切换算走 region.js 的纯函数。
import { invoke } from "./vendor/@tauri-apps/api/core.js";
import { listen } from "./vendor/@tauri-apps/api/event.js";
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
import {
  createWorkspaceState,
  isGroup,
  markCurrent,
  selectedPhotoIds,
  setView as setWorkspaceView,
  stepPhotoId,
  toggleSelection,
  clearSelection,
} from "./workspace_ui.js";
import {
  buildExportRequest,
  canSubmitExport,
  exportContextStale,
  openExportContext,
  scopeIds,
  summarizeBatch,
} from "./export_ui.js";
import {
  createItemSelection,
  nextIntent,
  orderedTargets,
  outcomeSummary,
  usablePresets,
} from "./c10_ui.js";
import {
  ALL_CATEGORY,
  applyMessage,
  ackMatches,
  createThumbScheduler,
  filterPresets,
  needsBrowse,
  presetCategories,
  quickPresets,
  selectionForTrial,
  THUMB_MAX_EDGE,
  THUMB_MAX_PAYLOAD,
  usableCount,
} from "./style_browser.js";
import {
  clampOutputRegion,
  composePatches,
  cropWithAspect,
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
const exportDialogEl = document.getElementById("export-dialog");
const exportNoteEl = document.getElementById("export-note");
const exportTaskEl = document.getElementById("export-task");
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
const presetListEl = document.getElementById("preset-list");
const presetNameEl = document.getElementById("c10-name");
const presetTrialBar = document.getElementById("preset-trial-bar");
const presetTrialName = document.getElementById("preset-trial-name");
const c10DialogEl = document.getElementById("c10-dialog");
const c10TitleEl = document.getElementById("c10-title");
const c10NoteEl = document.getElementById("c10-note");
const c10ItemsEl = document.getElementById("c10-items");
const styleAdjustBtn = document.getElementById("panel-mode-adjust");
const styleModeBtn = document.getElementById("panel-mode-style");
const stylePaneEl = document.getElementById("panel-style");
const adjustPaneEl = document.getElementById("panel-adjust");
const styleEmptyEl = document.getElementById("style-empty");
const styleBrowseBtn = document.getElementById("style-browse-open");
const styleBrowserEl = document.getElementById("style-browser");
const styleSearchEl = document.getElementById("style-search");
const styleCategoriesEl = document.getElementById("style-categories");
const styleGridEl = document.getElementById("style-grid");
const styleTrialNameEl = document.getElementById("style-hint");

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
  // C09 D3：会话/导出/手势的唯一令牌是激活代次，原片摘要只用于存档命中与导出前重验
  sessionToken: null,
  activationId: 0,
  workspaceState: createWorkspaceState(null),
  thumbCache: new Map(),
  thumbGeneration: 0,
  gridOpen: false,
  // 原片所在目录：另存为面板的默认落点
  sourceDir: null,
  sourceLabel: null,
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
  compare: false,
  // 服务侧离页冻结的权威回显：取消离页只解这一成因，不顺手解开「前」。
  serviceFrozen: false,
  tool: "view",
  // 局部：工具、选中选区、画笔设置、拖拽中的候选与编辑上下文
  localTool: "linear",
  selectedRegionId: null,
  nextRegionId: 1,
  brush: { radius: 40, feather: 0.5, erase: false },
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
  // C10：按项选择、同步批次与试用控制。意图号前端分配，服务按水位拒绝迟到命令。
  c10Candidates: null,
  c10Selection: null,
  c10Confirm: null,
  trialIntent: 0,
  trialToken: 0,
  trialPresetId: null,
  trialKeys: [],
  trialAllKeys: [],
  trialPresetName: "",
  trialReqId: 0,
  trialPending: false,
  // UI02：右栏模式、全览代次与选中身份；全览只借用当前工作区。
  panelMode: "adjust",
  presetEntries: [],
  styleBrowse: { open: false, generation: 0, query: "", category: ALL_CATEGORY, selectedId: null, restore: null },
  styleObserver: null,
  syncJobId: null,
  syncPoll: null,
};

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
  if (state.styleBrowse.open) await closeStyleBrowser();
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
  home.hidden = inTool;
  toolPane.hidden = !inTool;
  cropControlsEl.hidden = tool !== "crop";
  localControlsEl.hidden = tool !== "gradient";
  repairControlsEl.hidden = tool !== "repair";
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
  // UI02：上下文推进前先按原身份取消试用；无 token 也发更高意图的取消。
  await notifyTrialInvalidated();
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
  };
  localHintEl.textContent = hints[state.localTool];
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
  let ticks = 0;
  saveWatch = setInterval(async () => {
    try {
      const st = await invoke("prod_edit_status");
      setSave(st.save);
      setServiceFrozen(st.freeze);
    } catch (error) {
      clearInterval(saveWatch);
      saveWatch = null;
      return;
    }
    if (!savePending(state.save)) {
      clearInterval(saveWatch);
      saveWatch = null;
    } else if (++ticks >= 40) {
      clearInterval(saveWatch);
      saveWatch = null;
    }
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

/** 预览链路超时自救：IPC 若挂起，释放在途标记让下一次输入能重新取帧（UI01-02）。 */
function withPreviewTimeout(promise) {
  return Promise.race([
    promise,
    new Promise((_, reject) =>
      setTimeout(() => reject(new Error("预览请求超时：可重试或换一张视图")), 15000),
    ),
  ]);
}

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
        await withPreviewTimeout(once());
      } while (previewQueued);
    } finally {
      previewInFlight = null;
    }
  })();
  return previewInFlight;

  async function once() {
    const published = await ensurePublishedView();
    const seq = ++state.seq;
    const requestedSource = state.sourceId;
    const requestedActivation = state.activationId;
    const requestedView = published.generation;
    const vp = resizeSurfaces();
    // 先有同代尺寸再取片：这份回执既是 100% 钳制与覆盖层映射的依据，
    // 也是帧是否属于"这次规划"的判据（旧回执直接被服务拒绝）。
    const report = await invoke("prod_geometry", { activation: state.activationId });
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
      const buf = await invoke("prod_preview", { req });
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
      drawOverlay();
      const tDrawn = performance.now();
      state.lastFrameSeq = meta.seq;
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
  state.doc = out.document ?? state.doc;
  state.draft = null;
  state.editGeneration = out.renderGeneration ?? state.editGeneration + 1;
  fix02("finish", {
    intent: gesture.intent, phase: "commit", generation: state.editGeneration,
    revision: state.revision ?? 0,
  });
  setSave(out.save);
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
  try {
    const st = await invoke("prod_edit_status");
    setSave(st.save);
    syncHistory(st.history);
    setServiceFrozen(st.freeze);
    state.revision = st.revision ?? state.revision;
    state.editGeneration = st.renderGeneration ?? state.editGeneration;
    state.editContext = st.editContext ?? state.editContext;
  } catch (error) {
    // 状态查询失败不改画面
    void error;
  }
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
    y: (point.y - mapping.originY) * mapping.scale + mapping.dy,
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
  if (inCropView && doc.crop && state.composition) {
    const a = composedToDevice(m, { x: doc.crop.x, y: doc.crop.y });
    const b = composedToDevice(m, { x: doc.crop.x + doc.crop.width, y: doc.crop.y + doc.crop.height });
    octx.strokeStyle = "#f2c14e";
    octx.lineWidth = 2;
    octx.strokeRect(a.x, a.y, b.x - a.x, b.y - a.y);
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
  if (state.tool === "gradient") drawRegionOverlay(doc);
  if (state.tool === "repair") drawRepairOverlay(doc);
}

/** 只在修补工具下画修补标记：足迹圈与选中点高亮。标记不进成片，也不进导出。 */
function drawRepairOverlay(doc) {
  const m = state.mapping;
  if (!m || state.compare) return;
  const spots = repairSpots(doc);
  if (!spots.length) return;
  const scale = (m.scale || 1) * (m.backing || 1);
  for (const spot of spots) {
    const center = composedToDevice(m, overlayPoint(spot.center));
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
function repairDown(event) {
  const point = pointerSource(event);
  if (!Number.isFinite(point.x) || !Number.isFinite(point.y)) {
    status("修补换算失败：画面映射未就绪");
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
  const raw = pointerSource(event);
  if (!Number.isFinite(raw.x) || !Number.isFinite(raw.y)) return;
  const point = clampSourcePoint(raw, state.size);
  const spot = repairSpots(current()).find((item) => item.id === drag.id);
  if (!spot) return;
  const center = spotCenter(point);
  if (center.x === spot.center.x && center.y === spot.center.y) return;
  drag.sent = true;
  await applyPatches([spotPatch({ ...spot, center })]);
}

async function localMove(event, drag) {
  const raw = pointerSource(event);
  if (!Number.isFinite(raw.x) || !Number.isFinite(raw.y)) {
    fail("局部换算失败：画面映射未就绪");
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
      // 裁框存在 G 上：工具视图里指针落点就是 G 坐标，不反投到源
      const start = pointerPoint(event);
      state.pendingPointer = { kind: "crop", start, end: start };
      await ensureGesture();
    } else if (state.tool === "gradient") {
      canvas.setPointerCapture(event.pointerId);
      const point = pointerSource(event);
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
      const drag = repairDown(event);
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
  });
}

canvas.addEventListener("pointermove", (event) => {
  if (state.levelLine) {
    state.levelLine.end = pointerPoint(event);
    scheduleOverlay();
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
    // 裁框存在 G 上：候选框按 G 的尺寸钳，不能按源尺寸
    const grid = state.geometryReport?.cropView
      ? { width: state.geometryReport.cropView.grid.width, height: state.geometryReport.cropView.grid.height }
      : state.size;
    const ratio = ratioOf(state.cropAspect);
    const rect = cropWithAspect(drag.start, drag.end, grid, ratio, 8);
    if (rect) void applyPatches([{ kind: "crop", ...rect }]).catch(onError);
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
  if (drag?.mode && !drag.sent) {
    // 拖成退化形状（太短的线／零半径椭圆）或一笔没画成：整笔作废，不留草稿
    await cancelGesture();
    return;
  }
  // 松手＝冲刷最新完整候选后至多确认一次（review P1）：不直接 commit，
  // 补丁或预览在途时 finish() 会把确认意图排到冲刷之后（见 patch_queue.js）。
  await finishGesture();
}

canvas.addEventListener("pointerup", async () => {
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
canvas.addEventListener("pointercancel", async () => {
  // 捕获丢失＝未完成的手势整笔作废并推进上下文，迟到回执不再呈现
  const had = state.pendingPointer;
  state.pendingPointer = null;
  if (state.levelLine) {
    state.levelLine = null;
    drawOverlay();
  }
  if (had) await invalidateContext();
});

// 设计 §1 的 Esc 入口：画布与滑杆的未完成手势都整笔丢弃，回到已确认显示。
// 此前只有 pointercancel 走这条路，键盘用户按 Esc 什么都不会发生。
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
    const out = await invoke("prod_undo", { activation: state.activationId });
    state.revision = out.revision;
    state.imagingId = out.imagingId;
    state.doc = out.document;
    syncControlsFrom(state.doc);
    setSave(out.save);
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
    const out = await invoke("prod_redo", { activation: state.activationId });
    state.revision = out.revision;
    state.imagingId = out.imagingId;
    state.doc = out.document;
    syncControlsFrom(state.doc);
    setSave(out.save);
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
    clearInterval(state.leavePoll);
    state.leavePoll = null;
  }
}

function closeLeaveDialog() {
  leaveEl.dataset.open = "0";
  stopLeavePoll();
  state.exitIntent = "none";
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
  let ticks = 0;
  state.leavePoll = setInterval(async () => {
    let poll = null;
    try {
      poll = await invoke("prod_leave_poll");
    } catch (error) {
      stopLeavePoll();
      fail(error?.message || String(error));
      return;
    }
    setSave(poll.save);
    setServiceFrozen(poll.freeze);
    if (poll.status === "free") {
      const intent = state.exitIntent;
      if (intent === "close") {
        stopLeavePoll();
        await invoke("prod_close_window").catch(() => {});
      } else {
        // 换图没继续走下去也要解冻，否则页面停在"不能编辑"的状态
        await keepCurrentSession("已保存，可重新选择照片");
      }
      return;
    }
    // 写失败，或待办已被放弃清空（没有任何东西在写）：等不出结果，交回用户决定
    if (poll.status === "blocked" || poll.save.state === "unsaved") {
      stopLeavePoll();
      openLeaveDialog(pollCopy(poll));
      return;
    }
    if (++ticks >= LEAVE_POLL_TICKS) {
      stopLeavePoll();
      status("保存仍未落定：可留下继续等待，或明确放弃后离开");
    }
  }, LEAVE_POLL_MS);
}

async function mayLeave(intent, resume) {
  state.exitIntent = intent;
  state.leaveResume = resume ?? pickAndOpen;
  const verdict = await invoke("prod_leave_request");
  if (verdict.status === "free" || verdict.status === "no-session") {
    closeLeaveDialog();
    return true;
  }
  openLeaveDialog(leaveCopy(verdict, intent === "close" ? "退出" : "换图"));
  startLeavePoll();
  return false;
}

/** 拦下的事解决了，按原意图继续：退出就真关窗，换图就重新选文件。 */
async function resumeLeaveIntent(intent) {
  closeLeaveDialog();
  if (intent === "close") {
    await invoke("prod_close_window").catch((error) => fail(error?.message || String(error)));
    return;
  }
  const resume = state.leaveResume ?? pickAndOpen;
  state.leaveResume = null;
  await resume();
}

document.getElementById("leave-stay").addEventListener("click", async () => {
  closeLeaveDialog();
  setServiceFrozen((await invoke("prod_leave_cancel").catch(() => null))?.freeze);
  syncControlsFrom(current());
  await requestPreview();
});

document.getElementById("leave-retry").addEventListener("click", async () => {
  const intent = state.exitIntent;
  try {
    setSave(await invoke("prod_save_retry"));
    if (state.save === "saved") await resumeLeaveIntent(intent);
  } catch (error) {
    fail(error?.message || String(error));
  }
});

document.getElementById("leave-giveup").addEventListener("click", async () => {
  const intent = state.exitIntent;
  const outcome = await invoke("prod_leave_give_up");
  status(
    `已放弃 ${outcome.removed} 条未开始的保存${outcome.inFlight ? "（在途事务不回滚）" : ""}`,
  );
  await resumeLeaveIntent(intent);
});

listen("prod-leave", (event) => {
  const verdict = event.payload;
  if (verdict.status === "free" || verdict.status === "no-session") return;
  state.exitIntent = "close";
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
        filters: [{ name: "照片", extensions: ["png", "jpg", "jpeg", "nef", "tif", "tiff"] }],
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
    // 切图前按旧激活取消试用并退出全览，不把旧图视口／代次带到新图。
    if (state.styleBrowse.open) await closeStyleBrowser({ silent: true });
    clearTrialUi();
    state.sourceId = info.sourceId;
    state.sessionToken = String(info.activationId ?? 0);
    state.activationId = info.activationId ?? 0;
    state.editContext = info.editContext ?? 0;
    state.sourceDir = info.sourceDir || null;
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
    exportTaskState("");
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
    setSave((await invoke("prod_edit_status")).save);
    clearError();
    // C09：切图即换组视图态；单图没有清单就不占照片栏空间。
    state.workspaceState = createWorkspaceState(info.workspace ?? null);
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
  const open = document.createElement("button");
  open.type = "button";
  open.className = "photo-open";
  open.dataset.openPhoto = entry.photoId;
  open.title = entry.name;
  open.setAttribute("aria-label", `打开 ${entry.name}`);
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
  const count = `已选 ${selectedPhotoIds(group).length} 张`;
  selectedCountEl.textContent = count;
  gridCountEl.textContent = count;
  stripEl.replaceChildren(...group.entries.map(makePhotoCard));
  gridSlotEl.replaceChildren(...group.entries.map(makePhotoCard));
  document.getElementById("photo-prev").disabled = !stepPhotoId(group, -1);
  document.getElementById("photo-next").disabled = !stepPhotoId(group, 1);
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
          { name: "照片", extensions: ["png", "jpg", "jpeg", "tif", "tiff", "nef", "cr2", "cr3", "arw", "raf", "orf", "rw2", "dng", "nrw"] },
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
  await adoptOpenInfo(info, paths[0]);
  status(`已打开组图 ${info.workspace.entries.length} 张`);
}

/** 组内切图：失败保持当前图与勾选，坏项反馈落在对应卡片。 */
async function activateGroupPhoto(photoId) {
  if (photoId === state.workspaceState.currentId) {
    setGridOpen(false);
    return;
  }
  try {
    if (!(await mayLeave("switch"))) {
      status("已留在当前照片：请先处理未保存的编辑");
      return;
    }
    const info = await invoke("prod_workspace_activate", { photoId });
    await adoptOpenInfo(info, info.sourceDir ? `${info.sourceDir}/${photoId}` : photoId);
    if (state.gridOpen) setGridOpen(false);
    status("已切换照片");
  } catch (error) {
    const code = error?.message || String(error);
    // 只有打不开的目标才标坏；离页、代次或取消失败不算坏文件。
    if (code.startsWith("io.") || code.startsWith("service.fault.workspace")) {
      state.workspaceState = markCurrent(state.workspaceState, photoId, true);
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
  const cancel = await invoke("prod_leave_cancel").catch(() => null);
  setServiceFrozen(cancel?.freeze);
  if (note) status(note);
  if (!state.sourceId) return;
  syncControlsFrom(current());
  await requestPreview().catch(() => {});
}

document.getElementById("open").addEventListener("click", pickAndOpen);
document.getElementById("blank-open").addEventListener("click", pickAndOpen);
document.getElementById("open-group").addEventListener("click", () => pickGroup(false));
document.getElementById("open-folder").addEventListener("click", () => pickGroup(true));
document.getElementById("blank-open-group").addEventListener("click", () => pickGroup(false));
document.getElementById("blank-open-folder").addEventListener("click", () => pickGroup(true));

// ---- C11 导出：一个入口、三种范围、同一面板；结果区可找回与重试 ----
let pendingExport = null;
let currentBatch = null;

function exportTaskState(text) {
  exportTaskText.textContent = text;
  exportTaskEl.dataset.open = text ? "1" : "0";
}

function exportScope() {
  return document.querySelector('input[name="export-scope"]:checked')?.value ?? "current";
}

function exportSize() {
  return document.querySelector('input[name="export-size"]:checked')?.value ?? "original";
}

function formatScope(scope) {
  return { current: "当前", selected: "所选", all: "整组" }[scope] ?? scope;
}

function openExportDialog() {
  try {
    if (!state.sessionToken) throw new Error("service.session.none");
    const format = document.querySelector('input[name="export-format"]:checked')?.value ?? "png";
    const captured = openExportContext(state);
    const ids = scopeIds(captured, exportScope());
    pendingExport = { ...captured, format };
    const group = Boolean(captured.workspaceId);
    for (const scope of ["current", "selected", "all"]) {
      const el = document.getElementById(`export-scope-${scope}`);
      if (el) el.disabled = !group && scope !== "current";
    }
    const count = scopeIds(captured, "selected").length;
    const selectedEl = document.getElementById("export-scope-selected");
    const selectedCountEl = document.getElementById("export-scope-selected-count");
    if (selectedEl) selectedEl.disabled = count === 0;
    if (selectedCountEl) selectedCountEl.textContent = `所选 ${count} 张`;
    const allCountEl = document.getElementById("export-scope-all-count");
    if (allCountEl) allCountEl.textContent = `整组 ${captured.entries.length} 张`;
    exportNoteEl.textContent = `将导出${formatScope(exportScope())} ${ids.length} 张的第 ${state.revision} 版已确认编辑（不含未确认草稿）`;
    exportDialogEl.hidden = false;
    clearError();
  } catch (error) {
    fail(error?.message || String(error));
  }
}

document.getElementById("export-open").addEventListener("click", openExportDialog);
document.getElementById("export-cancel").addEventListener("click", () => {
  exportDialogEl.hidden = true;
  pendingExport = null;
  status("已取消导出：未写任何文件");
});
for (const id of ["export-scope-current", "export-scope-selected", "export-scope-all", "export-format-png", "export-format-jpeg", "export-size-original", "export-size-fit2048"]) {
  document.getElementById(id)?.addEventListener("change", () => {
    if (pendingExport) openExportDialog();
  });
}

async function refreshBatch(batchId) {
  const batch = await invoke("prod_export_status", batchId == null ? {} : { batchId });
  currentBatch = batch || null;
  renderBatchResult(currentBatch);
  return currentBatch;
}

function renderBatchResult(batch) {
  const resultEl = document.getElementById("export-result");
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
  const textEl = document.getElementById("export-result-text") ?? resultEl;
  textEl.textContent = `批次 #${batch.batchId}：成功 ${summary.published}/${summary.total}${summary.failed ? `，失败 ${summary.failed}` : ""}${batch.done ? "（已终态）" : ""}\n${lines.join("\n")}`;
  const stopBtn = document.getElementById("export-batch-stop");
  if (stopBtn) stopBtn.hidden = Boolean(batch.done);
  const retryBtn = document.getElementById("export-batch-retry");
  if (retryBtn) retryBtn.hidden = summary.failed === 0;
}

document.getElementById("export-start").addEventListener("click", async () => {
  try {
    const captured = pendingExport;
    const scope = exportScope();
    const chosen = await invoke("plugin:dialog|open", {
      options: {
        title: "选择导出文件夹",
        directory: true,
        multiple: false,
        defaultPath: state.sourceDir || undefined,
      },
    });
    exportDialogEl.hidden = true;
    pendingExport = null;
    if (!canSubmitExport(captured, state, chosen)) {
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
});

document.getElementById("export-task-cancel").addEventListener("click", async () => {
  if (!currentBatch) return;
  const result = await invoke("prod_export_stop", { batchId: currentBatch.batchId });
  exportTaskState(`已请求停止批次 #${currentBatch.batchId}`);
  status(`停止请求 #${currentBatch.batchId}: ${result}`);
});

document.getElementById("export-batch-stop")?.addEventListener("click", async () => {
  if (!currentBatch) return;
  await invoke("prod_export_stop", { batchId: currentBatch.batchId });
  await refreshBatch(currentBatch.batchId);
});

document.getElementById("export-batch-retry")?.addEventListener("click", async () => {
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

// 窗口关闭的权威处理在 Rust 的 `CloseRequested`（apps/desktop/src-tauri/src/production.rs）。
// 这里不再挂 `beforeunload`：它拦不住 Tauri 销毁窗口，反而会把会话留在冻结态。

// ---- C10：按项同步与「我的预设」----
// 两个入口共用同一套 C05 项选择器；组件只发选择结果，语义与校验都在服务里。
function trialTicket() {
  return {
    intent: nextIntent(state.trialIntent),
    requestId: ++state.trialReqId,
    activationId: state.activationId,
    editContext: state.editContext,
    baseRevision: state.revision,
  };
}

function trialContext() {
  return {
    activationId: state.activationId,
    editContext: state.editContext,
    baseRevision: state.revision,
  };
}

function syncTrialControls() {
  for (const id of ["preset-trial-switch", "preset-trial-cancel", "preset-apply", "style-trial-switch", "style-trial-cancel", "style-apply"]) {
    document.getElementById(id).disabled = !state.trialToken;
  }
  document.getElementById("style-trial-all").disabled = !state.sourceId;
  const selected = state.styleBrowse.selectedId;
  const entry = state.presetEntries.find((item) => item.id === selected);
  document.getElementById("style-trial-all").disabled =
    !state.sourceId || !entry?.usable || !entry.keys?.length;
}

function clearTrialUi(keepIntent = false) {
  state.trialToken = 0;
  state.trialPresetId = null;
  state.trialKeys = [];
  state.trialAllKeys = [];
  state.trialPresetName = "";
  state.trialReqId += 1;
  state.trialPending = false;
  if (!keepIntent) state.trialIntent = 0;
  presetTrialBar.hidden = true;
  syncTrialControls();
}

/** 离开试用：即使尚无 token，也按原激活／上下文登记更高的取消意图。 */
async function notifyTrialInvalidated(force = false) {
  if (!force && !state.trialToken && !state.trialPending) return;
  const ticket = trialTicket();
  // 本地水位与发给服务的取消意图同步推进，下一次试用的意图必须更高。
  state.trialIntent = ticket.intent;
  clearTrialUi(true);
  try {
    await invoke("prod_preset_trial_cancel", {
      req: {
        intent: ticket.intent,
        activation: ticket.activationId,
        editContext: ticket.editContext,
      },
    });
  } catch {
    // 无会话或迟到取消被拒：本地令牌已失效，服务水位不会接纳旧开始。
  }
}

const styleThumbs = createThumbScheduler({
  invoke,
  release: (token) => invoke("prod_preset_thumb_release", { req: { token } }).catch(() => {}),
  onImage: ({ id, src }) => {
    const card = styleGridEl.querySelector(`.style-card[data-id="${CSS.escape(id)}"]`);
    const slot = card?.querySelector(".style-thumb");
    if (!slot) return;
    const image = document.createElement("img");
    image.src = src;
    image.alt = "预设补丁的参考示意，非当前照片";
    slot.replaceChildren(image);
  },
  isCurrent: (requestGeneration, currentGeneration) => requestGeneration === currentGeneration,
});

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
  c10DialogEl.hidden = false;
  clearError();
}

document.getElementById("c10-cancel").addEventListener("click", () => {
  c10DialogEl.hidden = true;
  state.c10Confirm = null;
});
document.getElementById("c10-confirm").addEventListener("click", () => {
  const confirm = state.c10Confirm;
  const keys = state.c10Selection?.keys() ?? [];
  c10DialogEl.hidden = true;
  state.c10Confirm = null;
  confirm?.(keys);
});

async function runSync(targetIds, keys) {
  if (!keys.length) {
    status("未勾选调整项，未启动同步");
    return;
  }
  const out = await invoke("prod_sync_begin", {
    req: {
      workspaceId: state.workspaceState.workspaceId,
      sourcePhotoId: state.workspaceState.currentId,
      activationId: state.activationId,
      editContext: state.editContext,
      baseRevision: state.revision,
      targetIds,
      keys,
    },
  });
  state.syncJobId = out.id;
  syncStopBtn.hidden = false;
  status(`同步已接纳 ${targetIds.length} 张 / ${keys.length} 项，正在运行…`);
  clearError();
  pollSync(out.id);
}

function pollSync(id) {
  clearTimeout(state.syncPoll);
  const tick = async () => {
    try {
      const batch = await invoke("prod_sync_status", { id });
      if (!batch) return;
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

syncOpenBtn.addEventListener("click", () => {
  try {
    const group = state.workspaceState;
    const targets = orderedTargets(group, group.currentId, selectedPhotoIds(group));
    if (!targets.length) throw new Error("请先勾选其它照片（同步不含当前照片）");
    c10Candidates().then(({ items }) => {
      openItemDialog({
        title: "按项同步到所选",
        note: `来源：当前照片；目标：${targets.length} 张已勾选照片。未勾选的项目保持各自原值。`,
        items,
        keys: [],
        onConfirm: (keys) => runSync(targets, keys).catch((error) => fail(error?.message || String(error))),
      });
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

/** 快捷列表与全览共用同一份真实目录投影；保存成功后也只刷新这份目录。 */
async function refreshPresets() {
  const out = await invoke("prod_preset_list");
  state.presetEntries = out.items || [];
  renderQuickPresets();
  if (state.styleBrowse.open) renderStyleBrowser();
  syncTrialControls();
}

function renderQuickPresets() {
  const entries = state.presetEntries.slice(0, 6);
  styleEmptyEl.hidden = state.presetEntries.length > 0;
  styleBrowseBtn.hidden = !needsBrowse(state.presetEntries);
  presetListEl.replaceChildren(...entries.map((entry) => {
    const row = document.createElement("div");
    row.className = "preset-row";
    row.dataset.usable = entry.usable ? "1" : "0";
    const name = document.createElement("span");
    name.textContent = entry.reason ? `${entry.name} · ${entry.reason}` : entry.name;
    const button = document.createElement("button");
    button.textContent = "试全部";
    button.disabled = !entry.usable || !state.sourceId || !entry.keys?.length;
    button.addEventListener("click", () => {
      startTrial(entry.id, entry.keys || [], {
        name: entry.name,
        mode: "all",
      }).catch((error) => fail(error?.message || String(error)));
    });
    row.append(name, button);
    return row;
  }));
}

function setPanelMode(mode) {
  if (state.panelMode === mode) return;
  if (mode === "adjust") void notifyTrialInvalidated();
  state.panelMode = mode;
  styleAdjustBtn.dataset.active = mode === "adjust" ? "1" : "0";
  styleModeBtn.dataset.active = mode === "style" ? "1" : "0";
  adjustPaneEl.hidden = mode !== "adjust";
  stylePaneEl.hidden = mode !== "style";
  if (mode === "style") refreshPresets().catch((error) => fail(error?.message || String(error)));
}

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
          return refreshPresets();
        }).catch((error) => fail(error?.message || String(error)));
      },
    });
  }).catch((error) => fail(error?.message || String(error)));
});

/** 开始／换项：发请求前预留单调意图，迟到回执按身份丢弃，不覆盖新试用。 */
async function startTrial(presetId, keys, { name, mode = "selected" } = {}) {
  const selected = selectionForTrial(keys, keys, mode);
  if (!selected.length) {
    status("未勾选调整项；空选不会隐式试全部");
    return;
  }
  const ticket = trialTicket();
  const requestContext = trialContext();
  // 发请求前就推进本地水位并记在途：关闭时尚未收到回执也能发出更高取消。
  state.trialIntent = ticket.intent;
  state.trialToken = 0;
  state.trialPending = true;
  syncTrialControls();
  let ack;
  try {
    ack = await invoke("prod_preset_trial", {
      req: {
        presetId,
        intent: ticket.intent,
        keys: selected,
        activation: ticket.activationId,
        editContext: ticket.editContext,
        baseRevision: ticket.baseRevision,
      },
    });
  } finally {
    state.trialPending = false;
  }
  if (!ackMatches(ack, ticket, requestContext) || !ack.token) return;

  state.trialToken = ack.token;
  state.trialPresetId = presetId;
  state.trialKeys = ack.keys;
  state.trialAllKeys = keys.slice();
  state.trialPresetName = name || presetId;
  const label = `试用：${state.trialPresetName}`;
  presetTrialName.textContent = label;
  presetTrialBar.hidden = false;
  styleTrialNameEl.textContent = `${label} · 小图仅示意；实际效果是当前照片的预览，未确认也未保存。`;
  syncTrialControls();
  status("试用中：只改变当前照片的预览，未确认也未保存");
  clearError();
  await requestPreview();
}

/** 换项在同一预设已保存的键集合里选，去掉的项可以重新勾回。 */
async function showTrialSwitch() {
  if (!state.trialPresetId) return;
  const { items } = await c10Candidates();
  const allowed = items.filter((item) => state.trialAllKeys.includes(item.key));
  openItemDialog({
    title: "换项试用",
    note: "按预设实际保存的项目勾选；空选不会试全部，只影响当前照片。",
    items: allowed,
    keys: state.trialKeys,
    onConfirm: (picked) => {
      const keys = selectionForTrial(state.trialAllKeys, picked);
      if (!keys.length) {
        status("未勾选任何项目，保持当前试用");
        return;
      }
      startTrial(state.trialPresetId, keys, {
        name: state.trialPresetName,
        mode: "selected",
      }).catch((error) => fail(error?.message || String(error)));
    },
  });
}

async function cancelTrialFromUi() {
  await notifyTrialInvalidated(true);
  status("已取消试用：回到确认态");
  await requestPreview();
}

async function applyTrialFromUi() {
  if (!state.trialToken) {
    status("当前没有可应用的试用");
    return;
  }
  const req = {
    intent: state.trialIntent,
    token: state.trialToken,
    activation: state.activationId,
    editContext: state.editContext,
    baseRevision: state.revision,
  };
  const out = await invoke("prod_preset_apply", { req });
  clearTrialUi(true);
  state.revision = out.revision;
  state.editGeneration = out.renderGeneration;
  status(applyMessage(out));
  await refreshStatus();
  await refreshPanel();
  await requestPreview();
}

for (const id of ["preset-trial-switch", "style-trial-switch"]) {
  document.getElementById(id).addEventListener("click", () => {
    showTrialSwitch().catch((error) => fail(error?.message || String(error)));
  });
}
for (const id of ["preset-trial-cancel", "style-trial-cancel"]) {
  document.getElementById(id).addEventListener("click", () => {
    cancelTrialFromUi().catch((error) => fail(error?.message || String(error)));
  });
}
for (const id of ["preset-apply", "style-apply"]) {
  document.getElementById(id).addEventListener("click", () => {
    applyTrialFromUi().catch((error) => fail(error?.message || String(error)));
  });
}

// ---- UI02：同一右栏切模式；全览临时借用当前工作区的画布旁区域 ----
styleAdjustBtn.addEventListener("click", () => setPanelMode("adjust"));
styleModeBtn.addEventListener("click", () => setPanelMode("style"));
styleBrowseBtn.addEventListener("click", () => {
  openStyleBrowser().catch((error) => fail(error?.message || String(error)));
});
document.getElementById("style-back").addEventListener("click", () => {
  closeStyleBrowser().catch((error) => fail(error?.message || String(error)));
});
document.getElementById("style-trial-all").addEventListener("click", () => {
  const entry = state.presetEntries.find((item) => item.id === state.styleBrowse.selectedId);
  if (!entry?.usable || !entry.keys?.length) return;
  startTrial(entry.id, entry.keys, { name: entry.name, mode: "all" })
    .catch((error) => fail(error?.message || String(error)));
});
styleSearchEl.addEventListener("input", () => {
  state.styleBrowse.query = styleSearchEl.value;
  renderStyleBrowser();
});
styleCategoriesEl.addEventListener("click", (event) => {
  const button = event.target.closest("button[data-category]");
  if (!button) return;
  state.styleBrowse.category = button.dataset.category;
  renderStyleBrowser();
});

function nextStyleGeneration() {
  state.styleBrowse.generation += 1;
  styleThumbs.open(state.styleBrowse.generation);
}

function renderStyleBrowser() {
  if (!state.styleBrowse.open) return;
  nextStyleGeneration();
  const categories = presetCategories(state.presetEntries.filter((entry) => entry.usable));
  styleCategoriesEl.replaceChildren(...categories.map((category) => {
    const button = document.createElement("button");
    button.type = "button";
    button.dataset.category = category;
    button.textContent = category;
    button.dataset.active = category === state.styleBrowse.category ? "1" : "0";
    return button;
  }));
  const visible = filterPresets(state.presetEntries, state.styleBrowse.query, state.styleBrowse.category);
  const visibleIds = new Set(visible.map((entry) => entry.id));
  for (const id of styleThumbs.stats().ids) {
    if (!visibleIds.has(id)) styleThumbs.discard(id);
  }
  state.styleObserver?.disconnect();
  const cards = visible.map((entry) => {
    const card = document.createElement("button");
    card.type = "button";
    card.className = "style-card";
    card.dataset.id = entry.id;
    card.dataset.usable = entry.usable ? "1" : "0";
    if (entry.id === state.styleBrowse.selectedId) card.dataset.active = "1";
    card.disabled = !entry.usable;
    const thumb = document.createElement("div");
    thumb.className = "style-thumb";
    const fallback = document.createElement("div");
    fallback.className = "style-fallback";
    fallback.textContent = entry.usable ? "示意加载中" : entry.reason || "不可用";
    thumb.append(fallback);
    const name = document.createElement("span");
    name.textContent = entry.reason ? `${entry.name} · ${entry.reason}` : entry.name;
    name.title = entry.name;
    card.append(thumb, name);
    card.addEventListener("click", () => {
      state.styleBrowse.selectedId = entry.id;
      for (const other of styleGridEl.querySelectorAll(".style-card")) other.dataset.active = "0";
      card.dataset.active = "1";
      status(`已选中「${entry.name}」；试全部才会改变预览`);
      syncTrialControls();
    });
    return { card, entry };
  });
  styleGridEl.replaceChildren(...cards.map((item) => item.card));
  if (!cards.length) {
    const empty = document.createElement("p");
    empty.className = "style-empty";
    empty.textContent = "没有匹配的预设；这不是目录损坏。";
    styleGridEl.append(empty);
  }
  if (!("IntersectionObserver" in window)) {
    for (const { entry } of cards) styleThumbs.enqueue(entry);
    return;
  }
  state.styleObserver = new IntersectionObserver((records) => {
    for (const record of records) {
      if (!record.isIntersecting) continue;
      const hit = cards.find((item) => item.card === record.target);
      if (hit) styleThumbs.enqueue(hit.entry);
      state.styleObserver.unobserve(record.target);
    }
  }, { root: styleGridEl, rootMargin: "80px" });
  for (const { card } of cards) state.styleObserver.observe(card);
}

async function openStyleBrowser() {
  if (state.styleBrowse.open) return;
  if (!state.sourceId) {
    status("请先打开一张照片再浏览风格");
    return;
  }
  state.styleBrowse.open = true;
  state.styleBrowse.restore = {
    activation: state.activationId,
    panelMode: state.panelMode,
    panelScroll: panelEl.scrollTop,
    focus: document.activeElement,
  };
  nextStyleGeneration();
  document.body.dataset.styleBrowse = "1";
  styleBrowserEl.hidden = false;
  await refreshPresets();
  await publishViewport();
  await requestPreview();
  styleSearchEl.focus();
}

async function closeStyleBrowser({ silent = false } = {}) {
  if (!state.styleBrowse.open) return;
  await notifyTrialInvalidated(true);
  state.styleBrowse.open = false;
  state.styleObserver?.disconnect();
  state.styleObserver = null;
  nextStyleGeneration();
  styleBrowserEl.hidden = true;
  document.body.dataset.styleBrowse = "0";
  const restore = state.styleBrowse.restore;
  state.styleBrowse.restore = null;
  if (restore && restore.activation === state.activationId) {
    setPanelMode(restore.panelMode);
    panelEl.scrollTop = restore.panelScroll;
    const trigger = document.getElementById("style-browse-open");
    const fallback = document.getElementById("panel-mode-style");
    const target = !trigger.hidden ? trigger : fallback;
    target.focus();
  } else {
    clearTrialUi(true);
  }
  if (!silent) {
    await publishViewport();
    await requestPreview();
  }
}

// 切工具、看「前」、离页都要作废试用；服务侧按原激活／上下文拒绝迟到应用。
for (const btn of document.querySelectorAll("[data-tool-tab]")) {
  btn.addEventListener("click", () => notifyTrialInvalidated().catch(() => {}));
}
document.getElementById("tool-back").addEventListener("click", () => notifyTrialInvalidated().catch(() => {}));
document.getElementById("compare").addEventListener("click", () => notifyTrialInvalidated().catch(() => {}));
document.getElementById("leave").addEventListener("click", () => notifyTrialInvalidated().catch(() => {}));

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
