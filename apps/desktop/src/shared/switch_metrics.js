// V4-01/3.2 · 切换测量的两个独立端点与操作 ID（纯逻辑，可单测）。
//
// 端点定义：
//   起点：正式控件收到输入时的单调时间
//   面板端点：目标视图已接纳、可见且关键控件已能处理下一次输入
//   画面端点：正确照片身份、激活和预览请求对应的画面绘制完成（Canvas）
// 区分 Canvas 绘制完成、原生呈现回执与物理上屏；后两者本轮记为未测。
// 诊断由本次运行显式启用，默认不记录、不写入；记录有界，失败/超时/被取代各自计数。

export const ENDPOINT_BOUNDARIES = Object.freeze({
  panel: "target_view_accepted_and_controls_ready",
  canvas: "canvas_draw_completed",
  nativePresentation: "unmeasured",
  physicalDisplay: "unmeasured",
});

export function diagnosticsEnabled({ flag, search = "", host = {} } = {}) {
  if (flag === true || flag === "1") return true;
  if (host.__LUMICRAFT_DIAGNOSTICS__ === true) return true;
  return /(?:^|[?&])diagnostics=1(?:&|$)/.test(String(search ?? ""));
}

export function createSwitchDiagnostics({
  enabled = false,
  maxRecords = 500,
  now = () => (typeof performance !== "undefined" ? performance.now() : Date.now()),
  clock = () => Date.now(),
  sink = null,
} = {}) {
  const records = [];
  const byId = new Map();
  const timers = new Map();
  const counts = { started: 0, ok: 0, failed: 0, timeout: 0, superseded: 0, mismatchedFrame: 0 };
  let seq = 0;
  let dropped = 0;

  function push(record) {
    if (records.length >= maxRecords) {
      const removed = records.shift();
      byId.delete(removed.opId);
      dropped++;
    }
    records.push(record);
    byId.set(record.opId, record);
  }

  function requireRecord(opId) {
    if (!enabled) return null;
    return byId.get(opId) ?? null;
  }

  return {
    get enabled() { return enabled; },
    get counts() { return { ...counts }; },
    get dropped() { return dropped; },
    get records() { return records.map((r) => ({ ...r })); },

    beginOperation({ kind, photoId = null, activation = null, sessionId = null, requestId = null, source = "formal", timeoutMs = 0 } = {}) {
      if (!enabled) return null;
      // 新操作开始时，仍在途的旧操作若未收尾则记为被取代（不计入成功时延）。
      for (const rec of records) {
        if (rec.status === "pending") {
          rec.status = "superseded";
          rec.finishedAt = now();
          counts.superseded++;
          if (typeof sink === "function") sink({ ...rec });
          const oldTimer = timers.get(rec.opId);
          if (oldTimer) clearTimeout(oldTimer);
          timers.delete(rec.opId);
        }
      }
      const opId = `op-${++seq}`;
      const record = {
        opId,
        kind,
        source,
        photoId,
        activation,
        sessionId,
        requestId,
        startMono: now(),
        startedAt: clock(),
        panelReadyMono: null,
        panelReadyMs: null,
        canvasDrawnMono: null,
        canvasDrawnMs: null,
        canvasApplicable: null,
        status: "pending",
        boundaries: { ...ENDPOINT_BOUNDARIES },
      };
      counts.started++;
      push(record);
      if (timeoutMs > 0 && typeof setTimeout === "function") {
        timers.set(opId, setTimeout(() => {
          timers.delete(opId);
          this.finish(opId, "timeout");
        }, timeoutMs));
      }
      return opId;
    },

    markPanelReady(opId) {
      const rec = requireRecord(opId);
      if (!rec || rec.panelReadyMono !== null) return false;
      rec.panelReadyMono = now();
      rec.panelReadyMs = rec.panelReadyMono - rec.startMono;
      return true;
    },

    markCanvasDrawn(opId, { photoId, activation, requestId, stage = "canvas_draw_completed" } = {}) {
      const rec = requireRecord(opId);
      if (!rec || rec.canvasDrawnMono !== null) return false;
      if (rec.photoId != null && photoId !== rec.photoId
        || rec.activation != null && activation !== rec.activation
        || rec.requestId != null && requestId !== rec.requestId) {
        counts.mismatchedFrame++;
        return false;
      }
      rec.canvasDrawnMono = now();
      rec.canvasDrawnMs = rec.canvasDrawnMono - rec.startMono;
      rec.canvasStage = stage;
      rec.canvasApplicable = true;
      if (rec.requestId == null && requestId != null) rec.requestId = requestId;
      return true;
    },

    markNoCanvasUpdate(opId) {
      const rec = requireRecord(opId);
      if (!rec || rec.canvasDrawnMono !== null) return false;
      rec.canvasApplicable = false;
      return true;
    },

    finish(opId, status = "ok") {
      const rec = requireRecord(opId);
      if (!rec || rec.status !== "pending") return false;
      if (!["ok", "failed", "timeout", "superseded"].includes(status)) return false;
      const timer = timers.get(opId);
      if (timer) clearTimeout(timer);
      timers.delete(opId);
      rec.status = status;
      rec.finishedAt = now();
      counts[status]++;
      if (typeof sink === "function") sink({ ...rec });
      return true;
    },

    snapshot() {
      if (!enabled) return null;
      return {
        enabled: true,
        boundaries: { ...ENDPOINT_BOUNDARIES },
        counts: { ...counts },
        dropped,
        records: records.map((r) => ({ ...r })),
      };
    },
  };
}
