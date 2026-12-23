// 验证原型前端：调度、A/B 帧路径、分段计时、确定性回放。
// 画布基线固定为：Uint8ClampedArray → ImageData → Canvas 2D putImageData。

// 旧原型已移出默认构建；复跑前先执行一次 npm run prepare:dev，
// 直接复用统一构建输出的官方 SDK，不再向 src/vendor 写入任何文件。
import { invoke } from "../build/dev/frontend/vendor/@tauri-apps/api/core.js";
import { listen } from "../build/dev/frontend/vendor/@tauri-apps/api/event.js";

// 原型可观测性：任何 JS 异常写进本机日志，避免黑屏无从定位
window.addEventListener("error", (e) => {
  invoke("report_samples", {
    line: JSON.stringify({ event: "js-error", msg: String(e.message), at: e.lineno }),
  }).catch(() => {});
});
window.addEventListener("unhandledrejection", (e) => {
  invoke("report_samples", {
    line: JSON.stringify({ event: "js-reject", msg: String(e.reason && e.reason.message || e.reason) }),
  }).catch(() => {});
});

const canvas = document.getElementById("view");
const ctx = canvas.getContext("2d", { alpha: false });
const hud = document.getElementById("hud");
const photoBar = document.getElementById("photo-bar");
const modeSelect = document.getElementById("mode-select");
const viewSelect = document.getElementById("view-select");
const resSelect = document.getElementById("res-select");
const exposureInput = document.getElementById("exposure");
const exposureOut = document.getElementById("exposure-out");
const exportLog = document.getElementById("export-log");

const state = {
  photos: [],
  photoId: null,
  epoch: 0, // 切图或切查看模式使旧代次失效
  revision: 0, // 提交（pointerup）时递增
  exposure: 0,
  pan: { x: 0, y: 0 }, // 100% 模式下的源像素左上角
  frameW: 1920,
  frameH: 1080,
};

// ── 调度：每窗口最多一个在途 + 一个可替换待处理，禁止无界堆积 ──
const sched = {
  inflight: null,
  pending: null,
  seq: 0,
  lastRenderedSeq: -1,
  lastDesired: null,
  droppedInflight: 0,
  discardedStale: 0,
  staleReasons: { photo: 0, epoch: 0, revision: 0, seq: 0 },
  lastRenderedMeta: null,
};

function identity() {
  return {
    photoId: state.photoId,
    epoch: state.epoch,
    revision: state.revision,
  };
}

function clampedPan() {
  const p = currentPhoto();
  let px = state.pan.x;
  let py = state.pan.y;
  if (p) {
    // 帧尺寸恒定：钳制裁片左上角，杜绝边缘裁窄后居中偏移导致的“画面自己动”
    px = Math.max(0, Math.min(px, Math.max(0, p.width - state.frameW)));
    py = Math.max(0, Math.min(py, Math.max(0, p.height - state.frameH)));
  }
  return { x: Math.round(px), y: Math.round(py) };
}

function buildReqParams() {
  const mode = viewSelect.value === "full100" ? "full100" : "fit";
  const { x, y } = clampedPan();
  return {
    exposure: state.exposure,
    mode,
    x,
    y,
    width: state.frameW,
    height: state.frameH,
  };
}

function requestPreview(tInput) {
  if (modeSelect.value === "A") {
    playPreloaded(tInput);
    return;
  }
  const req = { ...identity(), ...buildReqParams(), seq: ++sched.seq, tInput };
  sched.lastDesired = req;
  if (sched.inflight) {
    // 新拖动输入覆盖待处理值，不排队
    sched.pending = req;
    sched.droppedInflight += 1;
    return;
  }
  send(req);
}

function send(req) {
  sched.inflight = req;
  const tSent = performance.now();
  invoke("preview", { req })
    .then((buf) => onFrame(req, buf, tSent))
    .catch((err) => {
      console.error("preview failed", err);
      invoke("report_samples", {
        line: JSON.stringify({ event: "preview-error", msg: String(err), seq: req.seq, mode: req.mode }),
      }).catch(() => {});
    })
    .finally(() => {
      sched.inflight = null;
      if (sched.pending) {
        const p = sched.pending;
        sched.pending = null;
        send(p);
      } else {
        settleFinal();
      }
    });
}

function settleFinal() {
  // 输入停止后必须落到最后一次编辑与视口
  const want = sched.lastDesired;
  if (want && (sched.lastRenderedSeq < 0 || want.seq !== sched.lastRenderedSeq)) {
    const sameState =
      want.photoId === state.photoId &&
      want.epoch === state.epoch &&
      want.revision === state.revision &&
      want.exposure === state.exposure;
    if (sameState) send(want);
  }
}

function isStale(meta) {
  let reason = null;
  if (meta.photoId !== state.photoId) reason = "photo";
  else if (meta.epoch !== state.epoch) reason = "epoch";
  else if (meta.revision !== state.revision) reason = "revision";
  else if (meta.seq <= sched.lastRenderedSeq) reason = "seq"; // 旧帧不得覆盖新画面
  if (reason) {
    sched.staleReasons[reason] += 1;
    return true;
  }
  return false;
}

// 画布固定为请求的 backing 尺寸；等比帧居中摆放，周围留黑。
function drawFrame(imageData, meta) {
  if (canvas.width !== state.frameW || canvas.height !== state.frameH) {
    canvas.width = state.frameW;
    canvas.height = state.frameH;
  }
  ctx.fillStyle = "#000";
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  const dx = Math.round((canvas.width - meta.width) / 2);
  const dy = Math.round((canvas.height - meta.height) / 2);
  ctx.putImageData(imageData, dx, dy);
}

function onFrame(req, buf, tSent) {
  const { meta, imageData, segments } = decodeFrame(buf);
  if (isStale(meta)) {
    sched.discardedStale += 1;
    return;
  }
  drawFrame(imageData, meta);
  const tDrawn = performance.now();
  sched.lastRenderedSeq = meta.seq;
  sched.lastRenderedMeta = meta;
  recordSample({
    mode: "B",
    view: req.mode,
    x: req.x,
    y: req.y,
    seq: meta.seq,
    tInput: req.tInput,
    tSent,
    tBytes: segments.tBytes,
    tPrep: segments.tPrep,
    tDrawn,
    renderUs: meta.renderUs,
    bytes: buf.byteLength,
    w: meta.width,
    h: meta.height,
  });
}

// 帧字节 → meta + ImageData（共用绘制路径，A/B 只差字节来源）
function decodeFrame(buf) {
  const tBytes = performance.now();
  const view = new DataView(buf);
  const metaLen = view.getUint32(0, true);
  const meta = JSON.parse(
    new TextDecoder().decode(new Uint8Array(buf, 4, metaLen)),
  );
  const px = new Uint8ClampedArray(buf, 4 + metaLen, meta.width * meta.height * 4);
  const imageData = new ImageData(px, meta.width, meta.height);
  return { meta, imageData, segments: { tBytes, tPrep: performance.now() } };
}

// ── A 模式：预载帧循环，只测本地绘制路径；照片/代次/尺寸变化即失效 ──
const preload = { frames: [], idx: 0, key: null, loading: false };

function preloadKey() {
  const q = clampedPan();
  return `${state.photoId}|${state.epoch}|${state.frameW}x${state.frameH}|${viewSelect.value}|${q.x >> 6},${q.y >> 6}`;
}

async function preloadFrames() {
  const key = preloadKey();
  const identitySnap = identity();
  const paramsSnap = buildReqParams();
  preload.loading = true;
  const n = 8;
  const frames = [];
  for (let i = 0; i < n; i += 1) {
    const ev = -1.5 + (3 * i) / (n - 1);
    const buf = await invoke("preview", {
      req: { ...identitySnap, ...paramsSnap, exposure: ev, seq: 100000 + i },
    });
    frames.push(buf);
  }
  if (key === preloadKey()) {
    // 仅在代次未变时落盘缓存，避免迟到预载覆盖新图
    preload.frames = frames;
    preload.key = key;
    preload.idx = 0;
  }
  preload.loading = false;
  console.log(`preloaded ${frames.length} frames, valid=${preload.key === key}`);
}

let replayActive = false;

function playPreloaded(tInput) {
  if (preload.key !== preloadKey()) {
    if (!preload.loading) preloadFrames();
    return; // 旧帧不得绘出
  }
  const n = preload.frames.length;
  if (n === 0) return;
  let idx;
  if (replayActive) {
    idx = preload.idx % n; // 测速回放：固定序列循环
    preload.idx += 1;
  } else {
    // 手动拖动：按曝光映射到对应缓存帧，画面跟随滑块
    const t = Math.min(1, Math.max(0, (state.exposure + 1.5) / 3));
    idx = Math.round(t * (n - 1));
  }
  const buf = preload.frames[idx];
  const { meta, imageData, segments } = decodeFrame(buf);
  drawFrame(imageData, meta);
  const tDrawn = performance.now();
  const vp = buildReqParams();
  recordSample({
    mode: "A",
    view: vp.mode,
    x: vp.x,
    y: vp.y,
    seq: replayActive ? preload.idx : idx,
    tInput,
    tSent: segments.tBytes,
    tBytes: segments.tBytes,
    tPrep: segments.tPrep,
    tDrawn,
    renderUs: 0,
    bytes: buf.byteLength,
    w: meta.width,
    h: meta.height,
  });
}

// ── 采样与统计 ──
const samples = [];
let runWindow = null; // {label, t0, t1}

function recordSample(s) {
  samples.push({
    ...s,
    run: runWindow ? runWindow.label : "manual",
    dpr: window.devicePixelRatio,
    cssW: canvas.clientWidth,
    cssH: canvas.clientHeight,
    photoId: state.photoId,
    epoch: state.epoch,
  });
}

function percentile(sorted, p) {
  if (sorted.length === 0) return null;
  const idx = Math.min(sorted.length - 1, Math.ceil(p * sorted.length) - 1);
  return sorted[Math.max(0, idx)];
}

async function flushRun(label) {
  const runSamples = samples.filter((s) => s.run === label);
  const lat = runSamples.map((s) => s.tDrawn - s.tInput).sort((a, b) => a - b);
  const gaps = runSamples
    .map((s) => s.tDrawn)
    .sort((a, b) => a - b)
    .map((v, i, arr) => (i ? v - arr[i - 1] : 0))
    .filter((v) => v > 0);
  const span = runSamples.length
    ? (runSamples.at(-1).tInput - runSamples[0].tInput) / 1000
    : 0;
  const summary = {
    event: "run-summary",
    label,
    count: runSamples.length,
    p50: percentile(lat, 0.5),
    p95: percentile(lat, 0.95),
    updatesPerSec: span > 0 ? runSamples.length / span : null,
    longestGapMs: gaps.length ? Math.max(...gaps) : null,
    droppedInflight: sched.droppedInflight,
    discardedStale: sched.discardedStale,
    staleReasons: sched.staleReasons,
    frameW: state.frameW,
    frameH: state.frameH,
    dpr: window.devicePixelRatio,
  };
  for (const s of runSamples) {
    await invoke("report_samples", { line: JSON.stringify(s) }).catch(() => {});
  }
  await invoke("report_samples", { line: JSON.stringify(summary) }).catch(() => {});
  showHud(summary);
  runWindow = null;
}

function showHud(sum) {
  const lines = samples
    .slice(-2)
    .map((s) => `seq=${s.seq} e2e=${(s.tDrawn - s.tInput).toFixed(1)}ms rust=${(s.renderUs / 1000).toFixed(1)}ms prep=${(s.tDrawn - s.tBytes).toFixed(1)}ms`);
  hud.textContent =
    (sum ? `p50=${fmt(sum.p50)}ms p95=${fmt(sum.p95)}ms upd/s=${fmt(sum.updatesPerSec, 1)} dropped=${sum.droppedInflight} stale=${sum.discardedStale}  ` : "") +
    lines.join(" | ");
}
const fmt = (v, d = 1) => (v == null ? "-" : Number(v).toFixed(d));

// ── 确定性回放：固定种子 LCG，60Hz，20 秒 ──
function lcg(seed) {
  let s = seed >>> 0;
  return () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 4294967296;
  };
}

async function replay(label, seconds = 20) {
  if (runWindow) return;
  runWindow = { label, t0: performance.now() };
  replayActive = true;
  sched.droppedInflight = 0;
  sched.discardedStale = 0;
  sched.staleReasons = { photo: 0, epoch: 0, revision: 0, seq: 0 };
  const rand = lcg(0x5eed);
  const seq = [];
  const n = seconds * 60;
  for (let i = 0; i < n; i += 1) {
    seq.push(1.8 * Math.sin(i / 24) + (rand() - 0.5) * 0.6);
  }
  let i = 0;
  await new Promise((done) => {
    const tick = () => {
      if (i >= seq.length) return done();
      const tInput = performance.now();
      state.exposure = seq[i];
      exposureInput.value = String(seq[i]);
      exposureOut.textContent = seq[i].toFixed(2);
      requestPreview(tInput);
      i += 1;
      setTimeout(tick, 1000 / 60);
    };
    tick();
  });
  // 等待尾帧落定
  while (sched.inflight || sched.pending) {
    await new Promise((r) => setTimeout(r, 16));
  }
  settleFinal();
  await new Promise((r) => setTimeout(r, 200));
  state.revision += 1; // 模拟 pointerup 提交
  replayActive = false;
  await flushRun(label);
}

// ── 交互 ──
exposureInput.addEventListener("input", () => {
  state.exposure = Number(exposureInput.value);
  exposureOut.textContent = state.exposure.toFixed(2);
  requestPreview(performance.now());
});
exposureInput.addEventListener("pointerup", () => {
  state.revision += 1; // 提交修订；后续帧必须携带新修订
  requestPreview(performance.now());
});

// Mac 习惯：100% 视图下双指滚动即平移（方向随系统“自然滚动”设置）
canvas.addEventListener(
  "wheel",
  (e) => {
    if (viewSelect.value !== "full100") return;
    e.preventDefault();
    state.pan.x += e.deltaX;
    state.pan.y += e.deltaY;
    requestPreview(performance.now());
  },
  { passive: false },
);

let panDrag = null;
canvas.addEventListener("pointerdown", (e) => {
  panDrag = { x: e.clientX, y: e.clientY, px: state.pan.x, py: state.pan.y };
});
window.addEventListener("pointermove", (e) => {
  if (!panDrag || viewSelect.value !== "full100") return;
  const scale = canvas.width / canvas.clientWidth;
  state.pan.x = Math.max(0, panDrag.px - (e.clientX - panDrag.x) * scale);
  state.pan.y = Math.max(0, panDrag.py - (e.clientY - panDrag.y) * scale);
  requestPreview(performance.now());
});
window.addEventListener("pointerup", () => {
  if (panDrag) {
    panDrag = null;
    state.revision += 1;
    requestPreview(performance.now());
  }
});

function currentPhoto() {
  return state.photos.find((p) => p.id === state.photoId);
}

// 100% 是 1 源像素对 1 物理像素的细看，初始居中而非左上角，避免“只剩一个角”的错觉
function centerPan() {
  const p = currentPhoto();
  if (p) {
    state.pan.x = Math.max(0, (p.width - state.frameW) / 2);
    state.pan.y = Math.max(0, (p.height - state.frameH) / 2);
  }
}

function switchCommon() {
  state.epoch += 1; // 旧代次全部失效
  sched.lastRenderedSeq = -1;
  sched.lastDesired = null;
  centerPan();
  requestPreview(performance.now());
}

photoBar.addEventListener("click", (e) => {
  const btn = e.target.closest("button[data-photo]");
  if (!btn) return;
  state.photoId = btn.dataset.photo;
  for (const b of photoBar.querySelectorAll("button")) b.classList.toggle("active", b === btn);
  switchCommon();
});
viewSelect.addEventListener("change", () => {
  switchCommon();
  syncPanBounds();
});
modeSelect.addEventListener("change", async () => {
  if (modeSelect.value === "A" && preload.key !== preloadKey()) {
    await preloadFrames();
  }
});
resSelect.addEventListener("change", () => {
  applyResolution();
  switchCommon();
});

function applyResolution() {
  if (resSelect.value === "1080p") {
    state.frameW = 1920;
    state.frameH = 1080;
  } else {
    const dpr = window.devicePixelRatio || 1;
    state.frameW = Math.round(canvas.clientWidth * dpr);
    state.frameH = Math.round(canvas.clientHeight * dpr);
  }
}

function syncPanBounds() {
  const p = state.photos.find((x) => x.id === state.photoId);
  if (p) {
    state.pan.x = Math.min(state.pan.x, Math.max(0, p.width - state.frameW));
    state.pan.y = Math.min(state.pan.y, Math.max(0, p.height - state.frameH));
  }
}

document.getElementById("replay-btn").addEventListener("click", () => {
  replay(`replay-${modeSelect.value}-${Date.now()}`);
});
document.getElementById("preload-btn").addEventListener("click", preloadFrames);

// ── 导出 ──
document.getElementById("export-btn").addEventListener("click", () => {
  const items = state.photos.map((p) => ({
    photoId: p.id,
    outputName: `export-${p.id}-ev${state.exposure.toFixed(2)}`,
    exposure: state.exposure,
  }));
  const failItem = document.getElementById("inject-fail").checked ? 1 : null;
  invoke("export_batch", { req: { items, failItem } }).then((task) => {
    exportLog.textContent = `task ${task} queued (concurrency=1)`;
  });
});

// 导出状态：只显示最近 4 条，避免长日志挤占画布（全量在 export.jsonl）
const exportLines = [];
listen("export-item", (e) => {
  const d = e.payload;
  exportLines.push(`#${d.payload.index} ${d.status}${d.ms ? ` ${d.ms}ms` : ""}${d.error ? ` ${d.error}` : ""}`);
  while (exportLines.length > 4) exportLines.shift();
  exportLog.textContent = exportLines.join(" | ");
});
listen("export-batch", () => {
  exportLines.push("batch done");
  while (exportLines.length > 4) exportLines.shift();
  exportLog.textContent = exportLines.join(" | ");
});

// ── 自动测试（env LUMICRAFT_AUTOTEST=T01,T02,T03 触发）──
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const at = { enq: 0, done: 0, maxQueue: 0 };

async function setView(resolution, path, view = "fit") {
  viewSelect.value = view;
  resSelect.value = resolution;
  applyResolution();
  modeSelect.value = path;
  state.epoch += 1;
  sched.lastRenderedSeq = -1;
  sched.lastDesired = null;
  if (path === "A") {
    await preloadFrames();
  } else {
    preload.frames = [];
    preload.key = null;
  }
  requestPreview(performance.now());
  await sleep(1500); // 预热，让首帧落定再进测量
}

function selectPhoto(id) {
  state.photoId = id;
  state.epoch += 1;
  sched.lastRenderedSeq = -1;
  sched.lastDesired = null;
  centerPan();
  requestPreview(performance.now());
}

async function report(obj) {
  await invoke("report_samples", { line: JSON.stringify(obj) }).catch(() => {});
}

function exportAndWaitOne(photoId, ev) {
  return new Promise((resolve, reject) => {
    let unlisten = null;
    const timer = setTimeout(() => {
      if (unlisten) unlisten();
      reject(new Error("export timeout"));
    }, 60000);
    listen("export-item", (e) => {
      const d = e.payload;
      if (d.payload.photoId !== photoId) return;
      if (d.status === "done") {
        clearTimeout(timer);
        if (unlisten) unlisten();
        resolve(d.payload.output);
      } else if (d.status === "failed") {
        clearTimeout(timer);
        if (unlisten) unlisten();
        reject(new Error(`export failed: ${d.error}`));
      }
    }).then((f) => {
      unlisten = f;
    });
    invoke("export_batch", {
      req: {
        items: [{ photoId, outputName: `at-${photoId}-ev${ev.toFixed(2)}-${Date.now()}`, exposure: ev }],
        failItem: null,
      },
    });
  });
}

async function scenarioT01(path, resolution) {
  await setView(resolution, path);
  for (let r = 1; r <= 3; r += 1) {
    await replay(`T01-${path}-${resolution}-r${r}`);
    await sleep(8000);
  }
}

async function scenarioT02() {
  state.exposure = 0.8;
  await setView("1080p", "B", "full100");
  const ids = state.photos.map((p) => p.id);
  for (const id of ids) {
    selectPhoto(id);
    state.exposure = 0.8;
    requestPreview(performance.now());
    await sleep(800);
    let cmp;
    try {
      const out = await exportAndWaitOne(id, 0.8);
      cmp = await invoke("compare_crop", {
        req: { photoId: id, exposure: 0.8, x: 100, y: 80, width: 640, height: 400, exportName: out },
      });
    } catch (e) {
      cmp = { photoId: id, error: String(e), pass: false };
    }
    await report({ event: "t02-pixel", ...cmp });
  }
  // 快速切图，故意不等每轮完成；最终必须落到最后修订
  for (const id of [ids[0], ids[1], ids[2 % ids.length]]) {
    selectPhoto(id);
    await sleep(120);
  }
  state.exposure = 1.1;
  requestPreview(performance.now());
  await sleep(1500);
  state.revision += 1;
  requestPreview(performance.now());
  await sleep(2000);
  await report({
    event: "t02-final",
    rendered: sched.lastRenderedMeta,
    wantPhotoId: state.photoId,
    wantExposure: state.exposure,
    wantRevision: state.revision,
    wantEpoch: state.epoch,
    stale: sched.staleReasons,
    settled:
      sched.lastRenderedMeta !== null &&
      sched.lastRenderedMeta.photoId === state.photoId &&
      sched.lastRenderedMeta.epoch === state.epoch &&
      sched.lastRenderedMeta.revision === state.revision,
  });
}

async function scenarioT03() {
  await setView("1080p", "B", "fit");
  at.enq = 0;
  at.done = 0;
  at.maxQueue = 0;
  const heavy = state.photos
    .filter((p) => p.id === "real-1" || p.id === "real-2" || p.id === "landscape-6000x4000")
    .map((p) => p.id);
  if (heavy.length === 0) heavy.push(...state.photos.slice(0, 3).map((p) => p.id));
  const unlisten = await listen("export-batch", () => {
    at.done += 1;
    at.maxQueue = Math.max(at.maxQueue, at.enq - at.done);
  });
  const timer = setInterval(() => {
    at.enq += 1;
    invoke("export_batch", {
      req: {
        items: heavy.map((id) => ({ photoId: id, outputName: `t03-${id}-${Date.now()}`, exposure: 1.2 })),
        failItem: null,
      },
    }).catch(() => {});
  }, 1000);
  for (let r = 1; r <= 3; r += 1) {
    await replay(`T03-r${r}`);
    await sleep(6000);
  }
  clearInterval(timer);
  await sleep(5000);
  unlisten();
  await report({ event: "t03-queue", enqueued: at.enq, completed: at.done, maxDepth: at.maxQueue });
}

async function scenarioR04() {
  const ids = state.photos.filter((p) => p.id.startsWith("nef-")).map((p) => p.id);
  if (ids.length === 0) {
    await report({ event: "r04-error", msg: "no nef-* photos registered (rawdev missing?)" });
    return;
  }
  await setView("1080p", "B", "full100");
  for (const id of ids) {
    const t0 = performance.now();
    selectPhoto(id);
    await new Promise((res) => {
      const watch = setInterval(() => {
        if (sched.lastRenderedMeta && sched.lastRenderedMeta.photoId === id) {
          clearInterval(watch);
          res();
        }
      }, 5);
      setTimeout(res, 30000);
    });
    const firstFrameMs = Math.round(performance.now() - t0);
    for (let r = 1; r <= 3; r += 1) {
      await replay(`R04-${id}-r${r}`);
      await sleep(8000);
    }
    let cmp = { error: "skipped" };
    try {
      const out = await exportAndWaitOne(id, 0.5);
      cmp = await invoke("compare_crop", {
        req: { photoId: id, exposure: 0.5, x: 200, y: 150, width: 640, height: 400, exportName: out },
      });
    } catch (e) {
      cmp = { error: String(e), pass: false };
    }
    await report({ event: "r04", photoId: id, firstFrameMs, ...cmp });
  }
}

async function runAutoTest(scenCsv) {
  await sleep(1200);
  for (const s of scenCsv.split(",").map((x) => x.trim()).filter(Boolean)) {
    try {
      const m = /^T01([AB])(1080|hidpi)$/.exec(s);
      if (m) {
        await scenarioT01(m[1], m[2] === "1080" ? "1080p" : "viewport");
      } else if (s === "T01") {
        await scenarioT01("B", "1080p");
        await scenarioT01("A", "1080p");
        await scenarioT01("B", "viewport");
        await scenarioT01("A", "viewport");
      } else if (s === "T02") {
        await scenarioT02();
      } else if (s === "T03") {
        await scenarioT03();
      } else if (s === "R04") {
        await scenarioR04();
      } else {
        await report({ event: "autotest-scenario-error", scen: s, msg: "unknown scenario" });
      }
    } catch (e) {
      await report({ event: "autotest-scenario-error", scen: s, msg: String(e) });
    }
  }
  await report({ event: "autotest-complete", scen: scenCsv, ts: Date.now() });
}

// ── 启动 ──
async function boot() {
  state.photos = await invoke("list_photos");
  invoke("report_samples", {
    line: JSON.stringify({ event: "boot", photos: state.photos.length, photoId: state.photoId }),
  }).catch(() => {});
  for (const p of state.photos) {
    const b = document.createElement("button");
    b.textContent = `${p.id} ${p.width}×${p.height}`;
    b.dataset.photo = p.id;
    photoBar.appendChild(b);
  }
  const preferred = state.photos.find((p) => p.id.startsWith("real-")) || state.photos[1] || state.photos[0];
  if (preferred) {
    state.photoId = preferred.id;
    photoBar.querySelector(`button[data-photo="${CSS.escape(preferred.id)}"]`)?.classList.add("active");
  }
  applyResolution();
  requestPreview(performance.now());
  const cfg = await invoke("autotest_config").catch(() => null);
  if (cfg) runAutoTest(cfg);
}
boot();
