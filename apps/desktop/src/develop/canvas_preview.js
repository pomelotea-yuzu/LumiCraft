import { frameRejection } from "../shared/frame_gate.js";
import { SRGB as DISPLAY_SRGB, probeDisplayP3 } from "../shared/display_mode.js";
import {
  chooseDisplayTargetSafe,
  displayEnvironmentSignature,
} from "./color_status.js";
import {
  acceptWorkDiagnostics,
  decodeDiagnosticsPacket,
} from "../shared/diagnostics_view.js";
import { contentKind } from "./layers_controller.js";
import { isAutoKind } from "./auto_mask_controller.js";
import { withFrameAck, withPreviewDeadline } from "../shared/frame_ack.js";
import { regionForZoom, scaledTargetSize } from "../shared/zoom_view.js";
import { compareTarget, frameMapping } from "../canvas/region.js";
import { buildPreviewRequest, gestureScopeIntent } from "./preview_request.js";
import { clampOutputRegion, outputSize, visibleGrid } from "../canvas/geometry.js";
import {
  decodeFrame as decodeFrameBuffer, frameDigest as digestFrame,
  recordFrontend as recordFrontendEvent, resizeSurfaces as resizeFrameSurfaces,
} from "../shared/frame_delivery.js";

export function createCanvasPreview({
  document: doc, canvas, overlay, state, invoke, frameProbe, showHistogram, syncFitZoom,
  drawOverlay, scheduleViewportRefresh, fix02, fail, clearError, nativeHeadroom, presentNative,
  onBeforePlan = null, onFrameAccepted = null, onDisplayEnvironmentChanged = null,
  onDiagnosticsUpdated = null, readPanelMode = () => "",
  onObservationMismatch = null, onFrameError = null,
}) {
  // V4-5.5/1.4：原生照片层模式下画布需可透明（露出下方原生层），其余保持不透明最快路径。
  let ctx = canvas.getContext("2d", { alpha: Boolean(state.nativePhoto), colorSpace: DISPLAY_SRGB });

  function resizeSurfaces() {
    return resizeFrameSurfaces(canvas, overlay, doc.defaultView.devicePixelRatio || 1);
  }

  function decodeFrame(buf) {
    return decodeFrameBuffer(buf, canvas, Boolean(state.nativePhoto));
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
  let lastDevicePixelRatio = doc.defaultView.devicePixelRatio || 1;
  // V4-12/9：显示环境快照签名（同 DPR/同 headroom 的换屏或配置变化也推进代次）。
  let lastDisplaySignature = null;
  function refreshDisplayEnvironment(options = {}) {
    const hasSnapshot = Object.prototype.hasOwnProperty.call(options, "snapshot");
    const snapshot = hasSnapshot ? options.snapshot : (state.displaySnapshot ?? null);
    state.displaySnapshot = snapshot;
    const dpr = doc.defaultView.devicePixelRatio || 1;
    const scaleChanged = dpr !== lastDevicePixelRatio;
    const probe = probeDisplayP3(() => doc.createElement("canvas"));
    const safe = chooseDisplayTargetSafe(probe, snapshot);
    const target = safe.target;
    const signature = displayEnvironmentSignature(snapshot);
    const previousSignature = lastDisplaySignature;
    const signatureChanged = previousSignature !== null && previousSignature !== signature;
    lastDisplaySignature = signature;
    const force = Boolean(options.force) || signatureChanged;
    const changed = state.displayMode.onEnvironmentChange(target, scaleChanged || force);
    lastDevicePixelRatio = dpr;
    state.displayEnvironment = {
      snapshot: snapshot ?? null,
      probe,
      target,
      fallbackReason: safe.reason,
      signature,
    };
    onDisplayEnvironmentChanged?.({
      changed,
      generation: state.displayMode.generation,
      target: state.displayMode.target,
      fallbackReason: safe.reason,
      signatureChanged,
      scaleChanged: scaleChanged || force,
      snapshot: snapshot ?? null,
    });
    if (changed) {
      // 环境代次推进后旧帧一律作废，按新目标/代次重取主图与各比较视图。
      ensureCanvasColorSpace(state.displayMode.target);
      scheduleViewportRefresh();
    }
    return changed;
  }

  /** 按送显目标确保主画布上下文色域匹配；返回是否重建过。 */
  function ensureCanvasColorSpace(target) {
    const wanted = target === "display-p3" ? "display-p3" : DISPLAY_SRGB;
    const alpha = Boolean(state.nativePhoto);
    const attrs = ctx?.canvas === canvas ? ctx.getContextAttributes?.() : null;
    if (attrs?.colorSpace === wanted && Boolean(attrs?.alpha) === alpha) {
      return false;
    }
    ctx = canvas.getContext("2d", { alpha, colorSpace: wanted });
    return true;
  }

  /** V4-5.5/1.4：原生照片层模式下的按需取色探针（真实呈现帧纹理 + 帧身份/色域核对）。 */
  async function runCanvasProbe(meta, imageData) {
    const presented = state.presentedFrame;
    if (!presented) return;
    const w = meta.width;
    const h = meta.height;
    // GPU 直出帧不再携带 CPU RGBA8 参照：从原生呈现纹理取值，核对长度、色域与不迟到；
    // 逐字节参照由测试套件对同一 GPU 显示纹理核对。
    const nativeOnly = !imageData?.data;
    const pts = [
      [Math.floor(w / 2), Math.floor(h / 2)],
      [Math.min(12, w - 1), Math.min(12, h - 1)],
      [Math.max(0, w - 13), Math.max(0, h - 13)],
    ];
    for (const [px, py] of pts) {
      const idx = (py * w + px) * 4;
      const ref = nativeOnly
        ? null
        : [imageData.data[idx], imageData.data[idx + 1], imageData.data[idx + 2], imageData.data[idx + 3]];
      try {
        const r = await invoke("prod_photo_sample", { req: { key: presented.key, x: px, y: py, width: 1, height: 1 } });
        if (nativeOnly) {
          const good = !r?.stale && Array.isArray(r?.rgba) && r.rgba.length === 4
            && r?.colorSpace === meta.colorSpace && r?.presentedKey === presented.key;
          fix02("sample", {
            phase: r?.stale ? "stale" : "native", seq: meta.seq, requestKey: presented.key,
            presentedKey: r?.presentedKey, colorSpace: r?.colorSpace, metaColorSpace: meta.colorSpace,
            x: px, y: py, sample: r?.rgba, good,
          });
        } else {
          fix02("sample", {
            phase: r?.stale ? "stale" : "ok", seq: meta.seq, requestKey: presented.key,
            presentedKey: r?.presentedKey, colorSpace: r?.colorSpace, metaColorSpace: meta.colorSpace,
            x: px, y: py, sample: r?.rgba, ref,
          });
        }
      } catch (error) {
        fix02("sample", { phase: "error", seq: meta.seq, x: px, y: py, error: String(error?.message || error).slice(0, 40) });
      }
    }
    if (state.presentedFrame?.key === presented.key && state.prevPresentedKey && state.prevPresentedKey !== presented.key) {
      try {
        const late = await invoke("prod_photo_sample", { req: { key: state.prevPresentedKey, x: 4, y: 4, width: 1, height: 1 } });
        fix02("sample", {
          phase: "late", seq: meta.seq, requestKey: state.prevPresentedKey,
          presentedKey: late?.presentedKey, stale: Boolean(late?.stale),
        });
      } catch {
        // 迟到/过期取样失败同理不影响画面。
      }
    }
    if (state.presentedFrame?.key === presented.key) state.prevPresentedKey = presented.key;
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
  // 视口发布串行化：开图末尾取景与窗口/布局刷新可能同时请求预览，并发发布意图
  // 若后发先至会被服务判成 stale.view_intent；排队后一次只有一个在途，意图单调到达。
  let publishChain = Promise.resolve();
  function publishViewport() {
    const run = async () => {
      const activation = state.activationId;
      const viewport = currentViewport();
      if (state.publishedView && viewportKey(state.publishedView.viewport) === viewportKey(viewport)) {
        return state.publishedView;
      }
      const intent = ++state.viewIntent;
      const ack = await invoke("prod_viewport_publish", { req: { intent, viewport, activation } });
      if (activation !== state.activationId || intent !== state.viewIntent) return state.publishedView;
      state.publishedView = ack;
      state.viewGeneration = ack.generation;
      return ack;
    };
    const next = publishChain.then(run, run);
    publishChain = next.then(() => {}, () => {});
    return next;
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

  // V4-17/13：当前应呈现的观察身份；迟到帧的观察与此不符即丢弃并要求重取。
  function expectedObserveKey() {
    if (state.compareOverlay || state.compare) return "before";
    if (state.generativeBefore) return "generative:before";
    if (state.featureCompare) return `features:${state.featureCompare}`;
    if (state.portraitCompare) return `portrait:${state.portraitCompare}`;
    if (state.repairCompare) return `repair:${state.repairCompare}`;
    if (state.tool === "view" && readPanelMode() === "style" && state.blurCompare) {
      return `blur:${state.blurCompare}`;
    }
    if (state.tool === "crop" && !state.checkingFinal) return "crop";
    const refineCompare = state.tool === "gradient"
      && ["bodyShape", "refineLiquify"].includes(state.localTool) && state.refineCompare;
    if (refineCompare) return `refine:${state.refineCompare}`;
    if (state.tool === "gradient"
      && (state.localTool === "brush" || isAutoKind(state.localTool))
      && photoLayerTransformed()) {
      return "edge-tool";
    }
    return "after";
  }

  function targetPlan(vp, report) {
    // 三种观察配方各自的几何由服务算好：构图工具看 G，其余看成片 O。
    // V3-07「检查成片」在草稿的裁后画面上用适窗/100%，返回继续改框。
    // V4-24/4.2：候选呈现期间按成片几何取景；扩图候选的画幅与构图工具 G 视图不同。
    const inCropView = state.tool === "crop" && !state.compare && !state.checkingFinal
      && !(Number(state.generativeCandidateGeneration ?? 0) > 0);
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
    // V3-16 · 五官/头发/妆容三组前后对照：沿当前视图几何，observe 换成 features 旁路配方。
    if (state.featureCompare) {
      const observe = `features:${state.featureCompare}`;
      if (state.view === "full100") {
        const region = clampOutputRegion(composition, vp, state.pan.x, state.pan.y);
        return { mode: "full100", observe, composition, grid: { width: region.width, height: region.height }, origin: { x: region.x, y: region.y } };
      }
      if (state.view === "custom") {
        const region = regionForZoom(output, vp, state.pan, state.zoom);
        state.pan.x = region.x;
        state.pan.y = region.y;
        return {
          mode: "scaled", observe, composition,
          grid: { width: region.width, height: region.height },
          origin: { x: region.x, y: region.y },
          region: { width: region.width, height: region.height },
          target: scaledTargetSize(region, vp, state.zoom),
        };
      }
      return { mode: "fit", observe, composition, grid: output, origin: { x: 0, y: 0 } };
    }
    // V3-15 补齐 · 人像单项/整人前后对照：沿用当前视图几何，只把 observe 换成
    // 临时旁路配方；composition 仍取 after（人像以外的全局/局部/调色照常）。
    if (state.portraitCompare) {
      const observe = `portrait:${state.portraitCompare}`;
      if (state.view === "full100") {
        const region = clampOutputRegion(composition, vp, state.pan.x, state.pan.y);
        return {
          mode: "full100", observe, composition,
          grid: { width: region.width, height: region.height },
          origin: { x: region.x, y: region.y },
        };
      }
      if (state.view === "custom") {
        const region = regionForZoom(output, vp, state.pan, state.zoom);
        state.pan.x = region.x;
        state.pan.y = region.y;
        return {
          mode: "scaled", observe, composition,
          grid: { width: region.width, height: region.height },
          origin: { x: region.x, y: region.y },
          region: { width: region.width, height: region.height },
          target: scaledTargetSize(region, vp, state.zoom),
        };
      }
      return { mode: "fit", observe, composition, grid: output, origin: { x: 0, y: 0 } };
    }
    // V4-17/13 · 单处修复对照：沿当前视图几何，只旁路指定修复项。
    if (state.repairCompare) {
      const observe = `repair:${state.repairCompare}`;
      if (state.view === "full100") {
        const region = clampOutputRegion(composition, vp, state.pan.x, state.pan.y);
        return {
          mode: "full100", observe, composition,
          grid: { width: region.width, height: region.height },
          origin: { x: region.x, y: region.y },
        };
      }
      if (state.view === "custom") {
        const region = regionForZoom(output, vp, state.pan, state.zoom);
        state.pan.x = region.x;
        state.pan.y = region.y;
        return {
          mode: "scaled", observe, composition,
          grid: { width: region.width, height: region.height },
          origin: { x: region.x, y: region.y },
          region: { width: region.width, height: region.height },
          target: scaledTargetSize(region, vp, state.zoom),
        };
      }
      return { mode: "fit", observe, composition, grid: output, origin: { x: 0, y: 0 } };
    }
    // V4-15/10 · 景深/动态模糊按住对照：沿用当前视图几何，只换观察配方旁路所选子效果。
    if (state.tool === "view" && readPanelMode() === "style" && state.blurCompare) {
      const observe = `blur:${state.blurCompare}`;
      if (state.view === "full100") {
        const region = clampOutputRegion(composition, vp, state.pan.x, state.pan.y);
        return {
          mode: "full100", observe, composition,
          grid: { width: region.width, height: region.height },
          origin: { x: region.x, y: region.y },
        };
      }
      if (state.view === "custom") {
        const region = regionForZoom(output, vp, state.pan, state.zoom);
        state.pan.x = region.x;
        state.pan.y = region.y;
        return {
          mode: "scaled", observe, composition,
          grid: { width: region.width, height: region.height },
          origin: { x: region.x, y: region.y },
          region: { width: region.width, height: region.height },
          target: scaledTargetSize(region, vp, state.zoom),
        };
      }
      return { mode: "fit", observe, composition, grid: output, origin: { x: 0, y: 0 } };
    }
    if (state.tool === "crop" && !state.checkingFinal) {
      // 整图工具视图：显示当前全局与局部效果，但不应用裁剪；可见网格就是 G。
      // V4-08/2.2：改框同样可显式放大/100% 并用抓手平移，复用区域/缩放计划。
      const grid = visibleGrid(composition, "cropview");
      if (state.view === "full100") {
        const region = regionForZoom(grid, vp, state.pan, 1);
        state.pan.x = region.x;
        state.pan.y = region.y;
        return {
          mode: "full100", observe: "crop", composition,
          grid: { width: region.width, height: region.height },
          origin: { x: region.x, y: region.y },
          compositionMode: "cropview",
        };
      }
      if (state.view === "custom") {
        const region = regionForZoom(grid, vp, state.pan, state.zoom);
        state.pan.x = region.x;
        state.pan.y = region.y;
        return {
          mode: "scaled", observe: "crop", composition,
          grid: { width: region.width, height: region.height },
          origin: { x: region.x, y: region.y },
          region: { width: region.width, height: region.height },
          target: scaledTargetSize(region, vp, state.zoom),
          compositionMode: "cropview",
        };
      }
      return { mode: "fit", observe: "crop", composition, grid, origin: { x: 0, y: 0 }, compositionMode: "cropview" };
    }
    const refineCompare = state.tool === "gradient"
      && ["bodyShape", "refineLiquify"].includes(state.localTool) && state.refineCompare;
    const observe = refineCompare ? `refine:${refineCompare}`
      : state.generativeBefore ? "generative:before" : "after";
    if (state.view === "full100") {
      const region = clampOutputRegion(composition, vp, state.pan.x, state.pan.y);
      return {
        mode: "full100",
        observe,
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
        observe,
        composition,
        // grid 用成片取样矩形：frameMapping 的 scale=画布物理/成片=倍率，命中测试才对齐。
        grid: { width: region.width, height: region.height },
        origin: { x: region.x, y: region.y },
        region: { width: region.width, height: region.height },
        target: scaledTargetSize(region, vp, state.zoom),
      };
    }
    // FIX08/R03：从变换过的合成层返回修边时，取未叠层变换的工具帧，落笔才落在正确 S 坐标。
    const edgeTool = state.tool === "gradient"
      && (state.localTool === "brush" || isAutoKind(state.localTool))
      && photoLayerTransformed();
    if (edgeTool) {
      return { mode: "fit", observe: "edge-tool", composition, grid: output, origin: { x: 0, y: 0 } };
    }
    return { mode: "fit", observe, composition, grid: output, origin: { x: 0, y: 0 } };
  }

  // FIX02/V4-5.5/3.3：前端最多保留五个在途任务（渲染/待办/呈现准备），
  // 输入只覆盖最新待办，不在指针事件里等待。后端调度器保证同一时刻只执行一帧，
  // 呈现（解码/绘制/原生层提交）与下一帧渲染可并行推进；有界槽数保证主线程
  // 正在提交呈现时渲染执行器仍持续有最新待办，不产生空转掉帧。
  const previewInFlight = new Set();
  let previewQueued = false;

  function requestPreview() {
    if (!state.sourceId || !canvas.clientWidth || !canvas.clientHeight) return Promise.resolve();
    // 连续取景（平移/缩放）改变视口时串行发布：在途视图样本可先完成并按序呈现，
    // 不因每次移动推进视代次而全部作废；新视口在上一帧收尾后立即取最新值。
    const viewChanging = Boolean(
      state.publishedView
      && viewportKey(state.publishedView.viewport) !== viewportKey(currentViewport()),
    );
    if ((viewChanging && previewInFlight.size >= 1) || previewInFlight.size >= 5) {
      previewQueued = true;
      return Promise.resolve();
    }
    previewQueued = false;
    let task;
    task = (async () => {
      try {
        await withPreviewDeadline(once, () => {
          // V3-01 / R2：超时不再直接隔离实例。后台排队／慢计算时帧包还没交给
          // 传输层，服务端 probe 只对已登记且确已到期的帧仲裁；普通慢帧可重试恢复。
          void invoke("prod_frame_probe", {}).catch(() => {});
        });
      } finally {
        previewInFlight.delete(task);
        if (previewQueued && state.sourceId) {
          previewQueued = false;
          void requestPreview().catch(() => {});
        }
      }
    })();
    previewInFlight.add(task);
    return task;

    async function once(deadline) {
      if (!state.sourceId || !canvas.clientWidth || !canvas.clientHeight) return;
      const activation = state.activationId;
      const published = await ensurePublishedView();
      if (deadline.expired || !published || activation !== state.activationId || !canvas.clientWidth || !canvas.clientHeight) return;
      const seq = ++state.seq;
      // 交互手势期间跳过全分辨率工作图诊断（会禁用 GPU 快路并逐像素扫描），
      // 松手后的清晰帧自动补算；警示叠层与统计在手势中沿用上一帧，避免闪烁。
      const diagRequested = state.gesture
        ? null
        : (state.diagnostics?.exposure || state.diagnostics?.gamut ? { ...state.diagnostics } : null);
      const diagActive = Boolean(diagRequested);
      if (diagActive) {
        onDiagnosticsUpdated?.({
          pending: true,
          selection: {
            exposure: Boolean(diagRequested.exposure),
            gamut: Boolean(diagRequested.gamut),
          },
          scope: state.view,
        });
      }
      const requestedSource = state.sourceId;
      const requestedActivation = state.activationId;
      const requestedContext = state.editContext;
      const requestedRevision = state.revision;
      const requestedTool = state.tool;
      const requestedLocalTool = state.localTool;
      const requestedView = published.generation;
      const vp = published.viewport;
      // 先有同代尺寸再取片：这份回执既是 100% 钳制与覆盖层映射的依据，
      // 也是帧是否属于"这次规划"的判据（旧回执直接被服务拒绝）。
      // 连续平移或视图工具手势（只改参数/取景，不改文档构图）复用几何回执，
      // 仅更新编辑代次；裁框/构图/换片等仍逐次查询服务权威回执。
      const reuseGeometry = state.geometryReport?.after
        && (state.geometryStable || (state.gesture && state.tool === "view"));
      const report = reuseGeometry
        ? { ...state.geometryReport, editGeneration: state.editGeneration }
        : await invoke("prod_geometry", { activation: requestedActivation });
      if (deadline.expired || requestedActivation !== state.activationId) {
        if (state.sourceId) previewQueued = true;
        return;
      }
      if (!report.after) throw new Error("构图回执缺失");
      state.geometryReport = report;
      state.editGeneration = report.editGeneration ?? state.editGeneration;
      // V4-12/7：新几何/畸变报告先核对目标观察点与锚点，再规划本帧取景。
      onBeforePlan?.(report, vp);
      const plan = targetPlan(vp, report);
      const edrHeadroom = !state.compare && plan.observe === "after" ? nativeHeadroom?.() : null;
      // V4-05/3.1：请求形状与手势候选作用域抽出到严格 TS 边界。
      const gestureIntent = gestureScopeIntent(state.gesture, {
        tool: state.tool, observe: plan.observe, compare: state.compare,
      });
      const backgroundGeneration = state.backgroundCandidateActive
        && !state.compare && plan.observe === "after"
        ? Number(state.backgroundCandidateGeneration ?? 0) : 0;
      // V4-24/3.1：生成候选只在正常「后」观察注入；「前」对照看操作前画面。
      const generativeGeneration = !state.compare && plan.observe === "after"
        ? Number(state.generativeCandidateGeneration ?? 0) : 0;
      const req = buildPreviewRequest({
        seq,
        viewGeneration: published.generation,
        viewport: published.viewport,
        plan,
        editGeneration: report.editGeneration,
        activation: state.activationId,
        ...displayReqFields(),
        gestureIntent,
        edrHeadroom,
        diagnostics: diagRequested,
        // V4-15/4：候选景深预览——用服务端候选段 + 临时深度附件替换确认配方。
        blurCandidate: Boolean(state.blurCandidateActive && !state.compare && plan.observe !== "before"),
        backgroundCandidate: backgroundGeneration > 0,
        backgroundCandidateGeneration: backgroundGeneration > 0 ? backgroundGeneration : undefined,
        generativeCandidateGeneration: generativeGeneration > 0 ? generativeGeneration : undefined,
      });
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
        const width = Math.round(canvas.clientWidth * (doc.defaultView.devicePixelRatio || 1));
        const height = Math.round(canvas.clientHeight * (doc.defaultView.devicePixelRatio || 1));
        if (width !== vp.width || height !== vp.height) {
          scheduleViewportRefresh();
          return;
        }
        const { meta, imageData } = decodeFrame(buf);
        const stillCurrent = () => !deadline.expired
          && !state.compareOverlay
          // V4-15/10：松手/失焦/切工具后，迟到的对照帧不得覆盖恢复帧。
          && !(plan.observe.startsWith("blur:")
            && state.blurCompare !== plan.observe.slice("blur:".length))
          && requestedActivation === state.activationId
          && requestedView === state.viewGeneration
          && requestedDisplay.displayGeneration === state.displayMode.snapshot().generation
          && seq > state.lastFrameSeq
          && (!backgroundGeneration || backgroundGeneration === Number(state.backgroundCandidateGeneration ?? 0))
          && (!generativeGeneration || generativeGeneration === Number(state.generativeCandidateGeneration ?? 0))
          // V4-17/13：等待中改选/换目标后，旧观察身份的帧不得覆盖当前画面。
          && plan.observe === expectedObserveKey();
        const rejection = frameRejection(
          meta,
          {
            sourceId: state.sourceId,
            viewGeneration: state.viewGeneration,
            editGeneration: state.editGeneration,
            // V4-24/4.2：生成候选（尤其扩图）以临时配方改变画幅，其构图身份与确认文档不同；
            // 候选帧改由来源、视图与呈现代次把关，不按确认画幅的 compositionId 拒绝。
            compositionId: generativeGeneration > 0 ? "" : plan.composition.compositionId,
            displayGeneration: requestedDisplay.displayGeneration,
            colorSpace: requestedDisplay.displayTarget,
            // 当前活跃手势（确认/取消/换片/切版后为 null，旧候选严格拒绝）。
            gestureIntent: gestureScopeIntent(state.gesture, {
              tool: state.tool, observe: plan.observe, compare: state.compare,
            }),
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

        if (!stillCurrent()) {
          if (plan.observe !== expectedObserveKey()) {
            onObservationMismatch?.();
            previewQueued = true;
          }
          return;
        }
        // V3-03/3.4：按接纳帧的色域确保画布上下文匹配，再绘制。P3 帧落 display-p3 上下文，
        // 由系统做最后一次屏幕适配；sRGB 回退落 sRGB 上下文。覆盖层坐标系不变。
        ensureCanvasColorSpace(meta.colorSpace);
        let nativePresented = false;
        if (state.nativePhoto) {
          // V4-5.5/1.4 + V4-06：照片由 WebView 下方的原生照片层呈现；
          // 画布留边由 canvas 自身绘制深灰，只清空照片矩形露出原生层；
          // 同步把画布底色交给原生层作宿主兜底，画布重建/层切换的透明间隙不露窗口白底。
          const rectCss = canvas.getBoundingClientRect();
          // 画布离屏尺寸为物理像素，原生层矩形与清空后的照片矩形都按 CSS 点提交。
          const cssPerBacking = rectCss.width ? rectCss.width / canvas.width : 1;
          const px = Math.round((canvas.width - meta.width) / 2);
          const py = Math.round((canvas.height - meta.height) / 2);
          const fx = rectCss.left + px * cssPerBacking;
          const fy = rectCss.top + py * cssPerBacking;
          const canvasBg = doc.defaultView.getComputedStyle(doc.body).getPropertyValue("--canvas-bg").trim();
          ctx.fillStyle = canvasBg;
          ctx.fillRect(0, 0, canvas.width, canvas.height);
          ctx.clearRect(px, py, meta.width, meta.height);
          nativePresented = Boolean(await invoke("prod_photo_present", {
            req: {
              key: `preview:${meta.seq}`,
              rect: {
                x: fx,
                y: fy,
                width: meta.width * cssPerBacking,
                height: meta.height * cssPerBacking,
              },
              background: canvasBg,
              owner: `editor:${state.activationId}:${state.sessionToken}`,
              displayGeneration: requestedDisplay.displayGeneration,
            },
          }).catch(() => false));
          if (!stillCurrent()) {
            if (plan.observe !== expectedObserveKey()) {
              onObservationMismatch?.();
              previewQueued = true;
            }
            return;
          }
          if (nativePresented) {
            state.presentedFrame = {
              key: `preview:${meta.seq}`, width: meta.width, height: meta.height,
              colorSpace: meta.colorSpace, seq: meta.seq,
            };
            if (state.canvasProbe) void runCanvasProbe(meta, imageData);
          }
          if (!nativePresented && !imageData) {
            // GPU 直出帧呈现失败（如窗口暂不可见）：原生层已标记需回退，重新取一帧像素回退路径。
            scheduleViewportRefresh();
            return;
          }
        }
        if (!nativePresented) {
          ctx.fillStyle = doc.defaultView.getComputedStyle(doc.body).getPropertyValue("--canvas-bg").trim();
          ctx.fillRect(0, 0, canvas.width, canvas.height);
          ctx.putImageData(imageData, Math.round((canvas.width - meta.width) / 2), Math.round((canvas.height - meta.height) / 2));
        }
        // V4-01/3.2：画面端点与面板端点独立记录，按操作 ID 与照片/激活/请求配对。
        if (state.switchDiagnostics?.enabled && state.switchOpId) {
          state.switchDiagnostics.markCanvasDrawn(state.switchOpId, {
            photoId: state.sourceId,
            activation: requestedActivation,
            requestId: String(seq),
          });
          state.switchDiagnostics.finish(state.switchOpId, "ok");
        }
        state.switchExpectCanvas = false;
        if (edrHeadroom && nativeHeadroom?.() === edrHeadroom) {
          const rect = canvas.getBoundingClientRect();
          const scale = rect.width / canvas.width;
          await presentNative?.(key, {
            x: rect.left + Math.round((canvas.width - meta.width) / 2) * scale,
            y: rect.top + Math.round((canvas.height - meta.height) / 2) * scale,
            width: meta.width * scale,
            height: meta.height * scale,
          }, edrHeadroom);
          if (!stillCurrent()) return;
        }
        if (!stillCurrent()) return;
        state.frame = { width: meta.width, height: meta.height };
        onFrameAccepted?.({
          meta,
          requestedDisplay,
          edrHeadroom,
          nativePhotoPresented: state.nativePhoto ? nativePresented : false,
          frameColorSpace: meta.colorSpace,
          backgroundGeneration,
          generativeCandidateGeneration: generativeGeneration,
          planId: meta.planId,
          frameSeq: meta.seq,
          frameRevision: meta.revision,
          editGeneration: meta.editGeneration ?? report.editGeneration,
          activation: requestedActivation,
        });
        if (plan.mode === "fit" && state.view === "fit") syncFitZoom(plan.grid, vp);
        state.composition = plan.composition;
        state.compositionMode = plan.compositionMode ?? plan.mode;
        // V4-12/7：记录服务实际求值区域，与用户目标观察点分开保存。
        state.viewActual = {
          mode: plan.mode,
          x: plan.origin.x,
          y: plan.origin.y,
          width: plan.grid.width,
          height: plan.grid.height,
          targetWidth: plan.target?.width ?? null,
          targetHeight: plan.target?.height ?? null,
          compositionId: plan.composition.compositionId ?? "",
        };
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
          generation: meta.editGeneration ?? report.editGeneration, mode: plan.compositionMode ?? plan.mode,
          observe: plan.observe, mapping: state.mapping, composition: state.composition,
          grid: plan.grid, origin: plan.origin, width: canvas.width, height: canvas.height,
          // FIX08/R03：帧自证身份，修边落笔据此守卫（kind/层变换以帧为准，不用-plan 推断）。
          frameKind: meta.kind, frameActivation: meta.activation, frameRevision: meta.revision,
          hasLayerTransform: meta.hasLayerTransform, drawn: true,
          // V4-15/4：采用凭据取自已呈现正常效果帧的计划身份与版本。
          planId: meta.planId, frameSeq: meta.seq,
        };
        drawOverlay();
        const tDrawn = performance.now();
        state.lastFrameSeq = meta.seq;
        // V3-08：直方图随帧到达，按双开关与对照状态绘制。
        state.lastHistogram = meta.histogram ?? null;
        showHistogram(meta);
        if (diagActive && diagRequested) {
          const selection = {
            exposure: Boolean(diagRequested.exposure),
            gamut: Boolean(diagRequested.gamut),
          };
          const diagKey = `${selection.exposure ? 1 : 0}${selection.gamut ? 1 : 0}`;
          const diagSeq = meta.seq;
          void invoke("prod_preview_diagnostics", { key: `preview:${diagSeq}` })
            .then((buffer) => {
              const decoded = decodeDiagnosticsPacket(new Uint8Array(buffer));
              const current = {
                exposure: Boolean(state.diagnostics?.exposure),
                gamut: Boolean(state.diagnostics?.gamut),
              };
              const currentKey = `${current.exposure ? 1 : 0}${current.gamut ? 1 : 0}`;
              const editGen = meta.editGeneration ?? report.editGeneration;
              if (
                !decoded
                || requestedActivation !== state.activationId
                || requestedView !== state.viewGeneration
                || requestedDisplay.displayGeneration !== state.displayMode.snapshot().generation
                || state.lastFrameSeq !== diagSeq
                || currentKey !== diagKey
                || !acceptWorkDiagnostics(decoded.meta, {
                  seq: diagSeq,
                  sourceId: state.sourceId,
                  viewGeneration: requestedView,
                  editGeneration: editGen,
                  displayGeneration: requestedDisplay.displayGeneration,
                })
              ) {
                return;
              }
              const stats = decoded.meta.stats;
              if (!stats || decoded.mask.length === 0) return;
              const workDiagnostics = {
                meta: decoded.meta,
                stats,
                mask: decoded.mask,
                selection: current,
                seq: diagSeq,
                viewGeneration: requestedView,
                editGeneration: editGen,
                displayGeneration: requestedDisplay.displayGeneration,
                width: stats.width,
                height: stats.height,
                frameWidth: meta.width,
                frameHeight: meta.height,
                scope: plan.mode,
              };
              state.workDiagnostics = workDiagnostics;
              onDiagnosticsUpdated?.({ pending: false, selection: current, diagnostics: workDiagnostics });
            })
            .catch(() => {
              if (state.lastFrameSeq === diagSeq) {
                state.workDiagnostics = null;
                onDiagnosticsUpdated?.({ pending: false, selection, diagnostics: null, failed: true });
              }
            });
        }
        await frameProbe.capture(key, meta, imageData);
        fix02("draw", {
          intent: state.gesture?.intent ?? 0, seq: meta.seq,
          phase: state.gesture ? "candidate" : "confirmed",
          generation: meta.editGeneration ?? report.editGeneration,
          planId: meta.planId, revision: requestedRevision, viewGeneration: meta.viewGeneration,
          digest: nativePresented ? `native:${meta.seq}` : frameDigest(),
          bytesMs: Math.round(tBytes - tSent), paintMs: Math.round(tDrawn - tBytes),
        });
        clearError();
        // 帧尺寸、序号与耗时只写 production.jsonl（ipc/draw 行），不占用户状态区
        // 请求形状与帧尺寸写进同一条 ipc 行：100% 切「前」是否仍取同一块裁片，
        // 只有落盘的取景＋观察＋尺寸＋原点说得住，事后截图说不清（B04）。
        if (state.traceFrontend) {
          void recordFrontend(
            "ipc",
            state.sourceId,
            seq,
            Math.round(tBytes - tSent),
            `bytes ${req.mode}+${req.observe} ${req.width}x${req.height}@${req.x},${req.y} frame ${meta.width}x${meta.height}`,
          );
          void recordFrontend("draw", state.sourceId, seq, Math.round(tDrawn - tBytes), "putImageData");
        }
      } catch (error) {
        if (deadline.expired) return;
        // V4-05/3.2：被更新待办替换的请求由调度回传受控作废结果，安静忽略。
        if (String(error?.message || error).includes("preview.superseded")) return;
        if (backgroundGeneration || generativeGeneration) {
          onFrameError?.({ seq, backgroundGeneration, generativeCandidateGeneration: generativeGeneration, error });
        }
        fix02("preview", {
          intent: state.gesture?.intent ?? 0, seq, phase: "error",
          generation: state.editGeneration, reason: String(error?.message || error).slice(0, 80),
        });
        // 迟到错误不得覆盖当前正常画面
        if (
          requestedSource === state.sourceId &&
          requestedView === state.viewGeneration &&
          req.editGeneration === state.editGeneration &&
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
    previewQueued = false;
    while (previewInFlight.size) {
      await Promise.allSettled([...previewInFlight]);
    }
    await requestPreview();
  }

  return {
    requestPreview, requestPreviewFinal, publishViewport, resizeSurfaces, displayReqFields,
    refreshDisplayEnvironment, frameDigest, photoLayerTransformed,
  };
}
