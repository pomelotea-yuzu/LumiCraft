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
import { discGesture } from "./disc.js";
import { createPatchQueue } from "./patch_queue.js";
import { createSliderGesture } from "./slider_gesture.js";
import { frameRejection } from "./frame_gate.js";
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
const localEl = document.getElementById("local");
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
  "tool-view", "tool-crop", "tool-local", "view-fit", "view-100",
].map((id) => document.getElementById(id));

/** 空白态与照片态的唯一开关；打开成功与否不改变当前照片身份。 */
function setBlank(on) {
  blankEl.hidden = !on;
  document.body.dataset.blank = on ? "1" : "0";
  for (const el of photoControls) el.disabled = on;
  fileNameEl.hidden = on;
  if (on) {
    fileNameEl.textContent = "";
    document.title = "LumiCraft";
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
  // 原片 sha256：导出与原生对话框用它当会话令牌，换图即变
  sessionToken: null,
  // 原片所在目录：另存为面板的默认落点
  sourceDir: null,
  sourceLabel: null,
  size: { width: 0, height: 0 },
  doc: { global: {}, crop: null, gradient: null },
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
  taskId: null,
  pendingPointer: null,
  // 离页意图：none / switch / close。Rust 侧 CloseRequested 是关闭的权威判据，
  // 这里只负责把"被拦下"呈现出来并驱动重试／放弃后的下一步。
  exitIntent: "none",
  leavePoll: null,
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

function localExposure(doc) {
  return doc?.gradient?.exposure_ev ?? doc?.gradient?.exposureEv ?? 0;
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
  localEl.value = String(localExposure(doc) ?? 0);
  document.getElementById("local-out").textContent = Number(localExposure(doc) ?? 0).toFixed(2);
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
}

/** 文档里的构图角是 snake_case（存档形态），线上补丁是 camelCase：只在边界换算一次。 */
function framingOf(doc) {
  const framing = doc?.framing ?? {};
  return {
    quarterTurns: framing.quarterTurns ?? framing.quarter_turns ?? 0,
    angleTenths: framing.angleTenths ?? framing.angle_tenths ?? 0,
  };
}

/** 工具切换：同一右栏容器在「调整 / 裁剪 / 局部」间切换（D2），画布覆盖与取景随 state.tool 走。 */
function setTool(tool) {
  if (state.tool === tool) return;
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
  // 裁剪工具契约是整图 G 视图：适窗/100% 与它冲突，禁用而不是点了没反应
  for (const btn of document.querySelectorAll("[data-view-tab]")) {
    btn.disabled = tool === "crop";
  }
  syncControlsFrom(current());
  requestPreview().catch((error) => fail(error?.message || String(error)));
}

/** 视图切换：画布边缘适窗/100%。同值点击也刷新——工具视图（如裁剪的棋盘格示意）
    占着画面时，用户点「适窗」的期待是回到成片视图，不能因为状态相同而静默无动作。 */
function setView(view) {
  if (state.tool === "crop") return; // 裁剪工具下视图切换已禁用
  state.view = view;
  syncViewTabs();
  state.lastFrameSeq = 0;
  clearError();
  requestPreview().catch((error) => fail(error?.message || String(error)));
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
 * 面板、局部曝光、清除裁剪／局部，以及撤销／重做。历史按钮同样产生新修订，
 * 不能因为"只是走历史"就留在可点状态。
 */
function applyEditLock(doc) {
  const locked = state.compare || state.serviceFrozen;
  const target = doc ?? current();
  const hasLocal = Boolean(target?.gradient);
  if (state.panel) state.panel.setDisabled(locked);
  localEl.disabled = locked || !hasLocal;
  document.getElementById("clear-crop").disabled = locked || !target?.crop;
  document.getElementById("clear-gradient").disabled = locked || !hasLocal;
  const on = state.historyOn ?? { undo: false, redo: false };
  undoBtn.disabled = locked || !on.undo;
  redoBtn.disabled = locked || !on.redo;
  state.curveEditor?.setDisabled(locked);
  state.colorMixPanel?.setDisabled(locked);
  syncCropBar(target);
}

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
    req: { intent, viewport: currentViewport() },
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

let previewInFlight = false;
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
  // 一次只让一帧在飞：拖动时后到的请求排队，落手时必定呈现最终值
  if (previewInFlight) {
    previewQueued = true;
    return;
  }
  previewInFlight = true;
  try {
    do {
      previewQueued = false;
      await withPreviewTimeout(once());
    } while (previewQueued);
  } finally {
    previewInFlight = false;
  }

  async function once() {
    const published = await ensurePublishedView();
    const seq = ++state.seq;
    const requestedSource = state.sourceId;
    const requestedView = published.generation;
    const vp = resizeSurfaces();
    // 先有同代尺寸再取片：这份回执既是 100% 钳制与覆盖层映射的依据，
    // 也是帧是否属于"这次规划"的判据（旧回执直接被服务拒绝）。
    const report = await invoke("prod_geometry");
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
      mode: plan.mode,
      observe: plan.observe,
      x: plan.origin.x,
      y: plan.origin.y,
      // Fit／观察配方的目标尺寸是画布设备像素，不是源尺寸：把 grid 当目标送过去，
      // 大图会按原始分辨率出帧，回来又被"帧比画布大"拒掉，画面永远空白（2026-12-03 真 GUI 复跑发现）。
      ...previewTarget(plan.mode, plan.grid, vp),
    };
    const tSent = performance.now();
    try {
      const buf = await invoke("prod_preview", { req });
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

// ---- 手势：显式意图 + 补丁序号；一次拖动 = 一个修订 ----
async function ensureGesture() {
  if (state.compare || state.serviceFrozen) {
    throw new Error(state.compare ? "「前」对比下不可编辑" : "离页处理中不可编辑");
  }
  if (state.gesture) return state.gesture;
  if (state.gesturePending) return state.gesturePending;
  state.gesturePending = (async () => {
    const intent = ++state.intent;
    const token = await invoke("prod_gesture_begin_intent", { req: { intent } });
    state.gesture = { ...token, intent };
    state.patchSeq = 0;
    return state.gesture;
  })().finally(() => {
    state.gesturePending = null;
  });
  return state.gesturePending;
}

async function sendBatch(patches) {
  const gesture = await ensureGesture();
  const seq = ++state.patchSeq;
  try {
    const out = await invoke("prod_gesture_apply_intent", {
      req: { token: { session: gesture.session, gesture: gesture.gesture }, intent: gesture.intent, seq, patches },
    });
    // 迟到回执守卫（review P2）：手势已被取消或提交作废后，这份回执不得回填草稿，
    // 也不得用旧草稿回显控件；下一个有效手势重新开始。
    if (state.gesture !== gesture || gesture.cancelled) return out;
    state.draft = out.draft;
    state.editGeneration = out.renderGeneration ?? state.editGeneration;
    syncControlsFrom(state.draft);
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
  return patchQueue.apply(patches, options);
}

async function commitGesture() {
  if (!state.gesture) return;
  const gesture = state.gesture;
  state.gesture = null;
  patchQueue.discard();
  const out = await invoke("prod_gesture_commit_intent", {
    req: { token: { session: gesture.session, gesture: gesture.gesture }, intent: gesture.intent },
  });
  state.revision = out.revision;
  state.imagingId = out.imagingId;
  state.doc = out.document ?? state.doc;
  state.draft = null;
  state.editGeneration = out.renderGeneration ?? state.editGeneration + 1;
  setSave(out.save);
  // 确认值回读：面板、曲线与构图条都按确认文档重画，不依赖拖动时的乐观状态
  syncControlsFrom(state.doc);
  await refreshStatus();
  clearError();
  await requestPreview();
}

function discardPendingPatches() {
  patchQueue.discard();
}

/** 松手先冲刷最新目标，再确认一次；在途补丁期间只登记"待确认"。 */
async function finishGesture() {
  await patchQueue.finish();
}

async function cancelGesture() {
  const gesture = state.gesture;
  const pendingIntent = state.gesturePending ? state.intent : null;
  if (gesture) gesture.cancelled = true;
  state.gesture = null;
  patchQueue.discard();
  if (gesture) {
    await invoke("prod_gesture_cancel_intent", { req: { intent: gesture.intent } }).catch(() => {});
  } else if (pendingIntent !== null) {
    // 取消先于 begin/apply 抵达：Rust 登记墓碑，迟到的 begin 不得复活
    await invoke("prod_gesture_cancel_intent", { req: { intent: pendingIntent } }).catch(() => {});
  }
  if (!gesture && pendingIntent === null) return;
  state.draft = null;
  syncControlsFrom(state.doc);
  await requestPreview();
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
  if (doc.gradient) {
    const g = doc.gradient;
    const start = composedToDevice(m, overlayPoint(g.start));
    const end = composedToDevice(m, overlayPoint(g.end));
    octx.strokeStyle = "#4ea8f2";
    octx.lineWidth = 2;
    octx.beginPath();
    octx.moveTo(start.x, start.y);
    octx.lineTo(end.x, end.y);
    octx.stroke();
    for (const p of [start, end]) {
      octx.fillStyle = "#ffffff";
      octx.beginPath();
      octx.arc(p.x, p.y, 7, 0, Math.PI * 2);
      octx.fill();
      octx.strokeStyle = "#4ea8f2";
      octx.stroke();
    }
    // 中点标出权重 0.5 的位置，便于肉眼核对方向没有反
    const mid = composedToDevice(m, overlayPoint({
      x: (g.start.x + g.end.x) / 2,
      y: (g.start.y + g.end.y) / 2,
    }));
    octx.fillStyle = "#4ea8f2";
    octx.beginPath();
    octx.arc(mid.x, mid.y, 4, 0, Math.PI * 2);
    octx.fill();
  }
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
      const g = doc.gradient;
      canvas.setPointerCapture(event.pointerId);
      if (g && nearHandle(event, g.end)) {
        state.pendingPointer = { kind: "gradient", which: "end", fixed: g.start, moved: g.end };
      } else if (g && nearHandle(event, g.start)) {
        state.pendingPointer = { kind: "gradient", which: "start", fixed: g.end, moved: g.start };
      } else {
        const start = pointerSource(event);
        state.pendingPointer = { kind: "gradientNew", start, end: start };
      }
      await ensureGesture();
    }
  } catch (error) {
    fail(error?.message || String(error));
  }
});

canvas.addEventListener("pointermove", async (event) => {
  if (state.levelLine) {
    state.levelLine.end = pointerPoint(event);
    drawOverlay();
    return;
  }
  if (!state.pendingPointer) return;
  const drag = state.pendingPointer;
  const doc = current();
  // 裁框拖拽用 G 坐标；渐变用源坐标（端点永远存 S）
  const point = drag.kind === "crop" ? pointerPoint(event) : pointerSource(event);
  try {
    if (drag.kind === "crop") {
      drag.end = point;
      // 裁框存在 G 上：候选框按 G 的尺寸钳，不能按源尺寸
      const grid = state.geometryReport?.cropView
        ? { width: state.geometryReport.cropView.grid.width, height: state.geometryReport.cropView.grid.height }
        : state.size;
      const ratio = ratioOf(state.cropAspect);
      const rect = cropWithAspect(drag.start, drag.end, grid, ratio, 8);
      if (!rect) return;
      await applyPatches([{ kind: "crop", ...rect }]);
    } else if (drag.kind === "gradientNew") {
      drag.end = point;
      // 端点被丢弃是用户"拖了没反应"的唯一静默路径：分清映射没就绪与真的拖出画面。
      if (![drag.start.x, drag.start.y, drag.end.x, drag.end.y].every(Number.isFinite)) {
        fail("渐变换算失败：画面映射未就绪");
        return;
      }
      if (!gradientUsable(drag.start, drag.end, state.size)) {
        status("渐变端点超出画面：两端都要落在可见画面内");
        return;
      }
      await applyPatches([
        {
          kind: "gradient",
          start: drag.start,
          end: drag.end,
          exposure: doc.gradient?.exposureEv ?? doc.gradient?.exposure_ev ?? 1,
        },
      ]);
    } else {
      const fixed = drag.fixed;
      if (!gradientUsable(drag.which === "start" ? point : fixed, drag.which === "start" ? fixed : point, state.size)) {
        return;
      }
      await applyPatches([
        {
          kind: "gradient",
          start: drag.which === "start" ? point : fixed,
          end: drag.which === "start" ? fixed : point,
          exposure: doc.gradient?.exposureEv ?? doc.gradient?.exposure_ev ?? 0,
        },
      ]);
    }
  } catch (error) {
    fail(error?.message || String(error));
  }
});

async function endPointerDrag() {
  if (!state.pendingPointer) return;
  state.pendingPointer = null;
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
  // 未完成的手势整笔作废，不留在另一张图上；画了一半的拉水平线也一并丢掉
  const had = state.pendingPointer;
  state.pendingPointer = null;
  if (state.levelLine) {
    state.levelLine = null;
    drawOverlay();
  }
  if (had) await cancelGesture();
});

// 设计 §1 的 Esc 入口：画布与滑杆的未完成手势都整笔丢弃，回到已确认显示。
// 此前只有 pointercancel 走这条路，键盘用户按 Esc 什么都不会发生。
window.addEventListener("keydown", async (event) => {
  if (event.key !== "Escape" || (!state.gesture && !state.gesturePending)) return;
  event.preventDefault();
  state.pendingPointer = null;
  await cancelGesture();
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

bindSlider(localEl, (v) => {
  const g = current().gradient;
  return {
    kind: "gradient",
    start: g?.start,
    end: g?.end,
    exposure: v,
  };
}, document.getElementById("local-out"));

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
    const out = await invoke("prod_undo");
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
    const out = await invoke("prod_redo");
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

document.getElementById("clear-gradient").addEventListener("click", async () => {
  try {
    await applyPatches([{ kind: "gradient", clear: true }], { commit: true });
  } catch (error) {
    fail(error?.message || String(error));
  }
});

document.getElementById("compare").addEventListener("click", async () => {
  try {
    if (!state.compare) {
      await cancelGesture();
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
  btn.addEventListener("click", () => setTool(btn.dataset.toolTab));
}
toolBackBtn.addEventListener("click", () => setTool("view"));
for (const btn of document.querySelectorAll("[data-view-tab]")) {
  btn.addEventListener("click", () => setView(btn.dataset.viewTab));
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

async function mayLeave(intent) {
  state.exitIntent = intent;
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
  await pickAndOpen();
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
    state.sourceId = info.sourceId;
    state.sessionToken = info.identity;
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
    localEl.disabled = false;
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
      exitLevelMode();
    }
    state.doc = info.document ?? { global: {}, crop: null, gradient: null };
    state.revision = info.revision ?? 0;
    state.imagingId = info.snapshot?.imagingId ?? null;
    state.editGeneration = info.renderGeneration ?? 0;
    state.sourceLabel = `${info.sourceKind} ${info.width}×${info.height}`;
    await refreshPanel();
    syncControlsFrom(state.doc);
    setBlank(false);
    showFileName(path);
    const note = info.archive?.kind ?? "detached";
    const noteText = {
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
    await requestPreview();
  } catch (error) {
    // 空白态失败仍是空白态；已开图失败才说"仍在使用原来的照片"
    fail(`${error?.message || error}：开图失败${hadSession ? "，仍在使用原来的照片" : ""}`);
    await keepCurrentSession();
  }
}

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

// ---- 导出：一个入口 + 对话框；后台任务反馈在状态区，可取消（D4） ----
// 打开对话框时就固定会话与格式：迟到的目标不得用于另一张照片（服务在接纳点还会复核令牌）。
let pendingExport = null;

function exportTaskState(text) {
  exportTaskText.textContent = text;
  exportTaskEl.dataset.open = text ? "1" : "0";
}

function openExportDialog() {
  try {
    if (!state.sessionToken) throw new Error("service.session.none");
    const format = document.querySelector('input[name="export-format"]:checked')?.value ?? "png";
    const confirmed = state.revision;
    pendingExport = { session: state.sessionToken, format, confirmed };
    // W06：导出不含活跃草稿。草稿留在原处，成片是点击这一刻前最后一次确认的修订——说明白。
    exportNoteEl.textContent = state.gesture
      ? `存在未确认草稿：本次导出第 ${confirmed} 版的已确认编辑`
      : `本次导出第 ${confirmed} 版的已确认编辑`;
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

document.getElementById("export-start").addEventListener("click", async () => {
  try {
    if (!pendingExport) throw new Error("service.session.none");
    const { session, format, confirmed } = pendingExport;
    if (session !== state.sessionToken) {
      fail("会话已变：本次导出不为另一张照片接纳");
      exportDialogEl.hidden = true;
      pendingExport = null;
      return;
    }
    const jpeg = format === "jpeg";
    const chosen = await invoke("plugin:dialog|save", {
      options: {
        title: "导出为",
        // 绝对路径：面板直接开在原片所在目录并带着建议名，用户只需确认或改名
        defaultPath: `${state.sourceDir || ""}/lumicraft-r${confirmed}.${jpeg ? "jpg" : "png"}`,
        filters: [
          { name: jpeg ? "JPEG" : "PNG", extensions: jpeg ? ["jpg", "jpeg"] : ["png"] },
        ],
      },
    });
    exportDialogEl.hidden = true;
    pendingExport = null;
    if (!chosen) {
      status("已取消导出：未写任何文件");
      return;
    }
    state.taskId = await invoke("prod_export", {
      req: {
        outputName: `c04-${Date.now()}`,
        format,
        session,
        targetPath: chosen,
      },
    });
    exportTaskState(`正在导出 #${state.taskId}…`);
    status(`导出第 ${confirmed} 版 → ${chosen}`);
    clearError();
  } catch (error) {
    fail(error?.message || String(error));
  }
});

document.getElementById("export-task-cancel").addEventListener("click", async () => {
  if (state.taskId == null) return;
  const result = await invoke("prod_cancel_export", { taskId: state.taskId });
  exportTaskState(`已请求取消 #${state.taskId}`);
  status(`取消 #${state.taskId}: ${result}`);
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

resizeSurfaces();
window.addEventListener("resize", () => requestPreview());

// 空白态启动；dev 证据（原型跳转、诊断）只在 LUMICRAFT_DEV=1 时出现（UI01 D1）。
setBlank(true);

// 只作测试：真 GUI 取证用 `LUMICRAFT_AUTOOPEN` 指定原片，走与面板完全相同的 `prod_open`
// 流程（不绕过任何校验）。系统文件面板对 CGEvent 键盘不可达，自动化不能靠它选图。
const boot = await invoke("prod_boot_hint").catch(() => ({}));
if (boot?.dev) document.body.dataset.dev = "1";
if (boot?.autoOpen) await openPath(boot.autoOpen);
