// C03 生产服务验证页：只发小参数，收二进制 sRGB RGBA8 帧，不重算像素。
import { invoke } from "./vendor/@tauri-apps/api/core.js";
import { listen } from "./vendor/@tauri-apps/api/event.js";
import { clampRegion } from "./region.js";

const canvas = document.getElementById("view-canvas");
const ctx = canvas.getContext("2d", { alpha: false, colorSpace: "srgb" });
const statusEl = document.getElementById("status");
const errorEl = document.getElementById("error");
const diagEl = document.getElementById("diag");
const evEl = document.getElementById("ev");
const tempEl = document.getElementById("temp");
const tintEl = document.getElementById("tint");
const viewEl = document.getElementById("view");
const formatEl = document.getElementById("format");

const state = {
  sourceId: null,
  sourceLabel: null,
  viewGeneration: 0,
  editGeneration: 0,
  imagingId: null,
  seq: 0,
  lastFrameSeq: 0,
  pan: { x: 0, y: 0 },
  draftDirty: false,
  taskId: null,
  size: { width: 0, height: 0 },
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

function params() {
  return {
    exposure: Number(evEl.value),
    temperature: Number(tempEl.value),
    tint: Number(tintEl.value),
  };
}

function resizeCanvas() {
  const dpr = window.devicePixelRatio || 1;
  const w = Math.max(1, Math.round(canvas.clientWidth * dpr));
  const h = Math.max(1, Math.round(canvas.clientHeight * dpr));
  if (canvas.width !== w || canvas.height !== h) {
    canvas.width = w;
    canvas.height = h;
  }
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
  if (meta.version !== 1) throw new Error("frame_version");
  if (meta.colorSpace !== "srgb") throw new Error("frame_color_space");
  if (!meta.width || !meta.height) throw new Error("frame_dimension");
  const need = meta.width * meta.height * 4;
  if (meta.width > canvas.width || meta.height > canvas.height) throw new Error("frame_exceeds_canvas");
  if (buf.byteLength !== 4 + metaLen + need) throw new Error("frame_pixel_length");
  const rgba = new Uint8ClampedArray(buf, 4 + metaLen, need);
  return { meta, imageData: new ImageData(rgba, meta.width, meta.height) };
}

async function recordFrontend(event, sourceId, seq, micros, detail) {
  await invoke("prod_record_frontend", {
    req: { event, sourceId, seq, micros, detail },
  }).catch(() => {});
}

async function requestPreview() {
  if (!state.sourceId) return;
  const seq = ++state.seq;
  const requestedSource = state.sourceId;
  const requestedView = state.viewGeneration;
  const requestedEdit = state.editGeneration;
  const vp = resizeCanvas();
  // 100% 是 1:1 物理像素取片，裁片区域必须落在源图有效尺寸内；小图整图居中，
  // 不能拿画布尺寸当区域发给服务（否则 geometry.invalid_region）。
  const region = clampRegion(vp, state.size, state.pan.x, state.pan.y, viewEl.value);
  const req = {
    seq,
    viewGeneration: state.viewGeneration,
    viewport: { width: vp.width, height: vp.height, dprMilli: vp.dprMilli, panX: 0, panY: 0 },
    mode: viewEl.value,
    x: region.x,
    y: region.y,
    width: region.width,
    height: region.height,
  };
  const tSent = performance.now();
  try {
    const buf = await invoke("prod_preview", { req });
    const tBytes = performance.now();
    const { meta, imageData } = decodeFrame(buf);
    if (!meta.accepted) throw new Error("帧被服务状态机丢弃");
    if (meta.sourceId !== state.sourceId) throw new Error("帧属于另一张照片");
    if (meta.viewGeneration !== state.viewGeneration) throw new Error("帧来自过期视图");
    if (meta.editGeneration !== state.editGeneration) throw new Error("帧来自过期快照");
    if (meta.seq <= state.lastFrameSeq) throw new Error("帧序号倒退");

    ctx.fillStyle = "#000";
    ctx.fillRect(0, 0, canvas.width, canvas.height);
    const dx = Math.round((canvas.width - meta.width) / 2);
    const dy = Math.round((canvas.height - meta.height) / 2);
    ctx.putImageData(imageData, dx, dy);
    const tDrawn = performance.now();
    state.lastFrameSeq = meta.seq;
    clearError();
    status(
      `${state.sourceLabel ?? "?"} | seq=${meta.seq} 帧=${meta.width}×${meta.height} ` +
        `${(meta.renderUs / 1000).toFixed(1)}ms 绘制=${(tDrawn - tBytes).toFixed(1)}ms ` +
        `快照=${state.imagingId?.slice(0, 12) ?? "-"}`,
    );
    await recordFrontend("ipc", state.sourceId, seq, Math.round(tBytes - tSent), "bytes");
    await recordFrontend("draw", state.sourceId, seq, Math.round(tDrawn - tBytes), "putImageData");
  } catch (error) {
    // 迟到错误不得覆盖当前正常画面：只有仍是最新请求的失败才显示。
    if (
      requestedSource === state.sourceId &&
      requestedView === state.viewGeneration &&
      requestedEdit === state.editGeneration &&
      seq > state.lastFrameSeq
    ) {
      fail(error?.message || String(error));
    }
  }
}

function markDirty() {
  state.draftDirty = true;
  document.getElementById("commit").textContent = "确认快照 *";
}

// 换图必须把整个编辑会话复位，不只是画布。后端 open() 已清空草稿／快照／
// 序号，前端若不归零，滑块残留值会在下次 commit 被重新写进新图。
function resetSessionUi() {
  for (const el of [evEl, tempEl, tintEl]) {
    el.value = "0";
    document.getElementById(`${el.id}-out`).textContent = "0.00";
  }
  viewEl.value = "fit";
  formatEl.value = "png";
  diagEl.textContent = "";
  state.taskId = null;
  state.draftDirty = false;
  document.getElementById("commit").textContent = "确认快照";
}

document.getElementById("open").addEventListener("click", async () => {
  try {
    const path = await invoke("plugin:dialog|open", {
      options: {
        multiple: false,
        filters: [{ name: "照片", extensions: ["png", "jpg", "jpeg", "nef", "tif", "tiff"] }],
      },
    });
    if (!path) return;
    const info = await invoke("prod_open", { path });
    state.sourceId = info.sourceId;
    state.size = { width: info.width, height: info.height };
    state.viewGeneration += 1;
    state.editGeneration = 0;
    state.seq = 0;
    state.lastFrameSeq = 0;
    state.pan = { x: 0, y: 0 };
    resetSessionUi();
    state.sourceLabel = `${info.sourceKind} ${info.width}×${info.height}`;
    status(`${info.sourceKind} ${info.width}×${info.height} ${info.sourceId}`);
    clearError();
    const snap = await invoke("prod_commit");
    state.editGeneration = snap.revision;
    state.imagingId = snap.imagingId;
    await requestPreview();
  } catch (error) {
    fail(error?.message || String(error));
  }
});

for (const el of [evEl, tempEl, tintEl]) {
  el.addEventListener("input", () => {
    document.getElementById(`${el.id}-out`).textContent = Number(el.value).toFixed(2);
    markDirty();
  });
}

document.getElementById("commit").addEventListener("click", async () => {
  try {
    const p = params();
    await invoke("prod_set_params", { req: p });
    const snap = await invoke("prod_commit");
    state.editGeneration = snap.revision;
    state.imagingId = snap.imagingId;
    state.draftDirty = false;
    document.getElementById("commit").textContent = "确认快照";
    clearError();
    await requestPreview();
  } catch (error) {
    fail(error?.message || String(error));
  }
});

viewEl.addEventListener("change", async () => {
  state.viewGeneration += 1;
  state.lastFrameSeq = 0;
  clearError();
  await requestPreview();
});

canvas.addEventListener("wheel", async (event) => {
  if (viewEl.value !== "full100") return;
  event.preventDefault();
  const scale = canvas.width / (canvas.clientWidth || 1);
  // Rust 侧 x/y 是 u32：触控板 delta 是小数，必须取整后再累加／上送，
  // 否则反序列化失败被 catch 吞掉，表现为「拖不动」。
  const nx = Math.round(state.pan.x + event.deltaX * scale);
  const ny = Math.round(state.pan.y + event.deltaY * scale);
  state.pan.x = Math.max(0, Math.min(state.size.width - canvas.width, nx));
  state.pan.y = Math.max(0, Math.min(state.size.height - canvas.height, ny));
  await requestPreview();
}, { passive: false });

document.getElementById("export").addEventListener("click", async () => {
  try {
    if (state.draftDirty) throw new Error("请先确认快照");
    state.taskId = await invoke("prod_export", {
      req: { outputName: `c03-${Date.now()}`, format: formatEl.value },
    });
    status(`导出任务 #${state.taskId} 已提交`);
    clearError();
  } catch (error) {
    fail(error?.message || String(error));
  }
});

document.getElementById("cancel").addEventListener("click", async () => {
  if (state.taskId == null) return;
  const result = await invoke("prod_cancel_export", { taskId: state.taskId });
  status(`取消 #${state.taskId}: ${result}`);
});

document.getElementById("refresh").addEventListener("click", async () => {
  try {
    const diag = await invoke("prod_diagnostics");
    diagEl.textContent = JSON.stringify(diag, null, 2);
    clearError();
  } catch (error) {
    fail(error?.message || String(error));
  }
});

listen("prod-export", (event) => {
  const d = event.payload;
  if (d.status === "done") status(`导出 #${d.taskId} 完成：${d.detail} (${d.ms}ms)`);
  else fail(`导出 #${d.taskId} 失败：${d.detail}`);
});

resizeCanvas();
window.addEventListener("resize", () => requestPreview());
