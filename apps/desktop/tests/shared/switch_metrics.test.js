// V4-01/3.2 · 切换测量端点、操作 ID 与诊断边界回归。
import test from "node:test";
import assert from "node:assert/strict";
import {
  ENDPOINT_BOUNDARIES,
  createSwitchDiagnostics,
  diagnosticsEnabled,
} from "../../src/shared/switch_metrics.js";

function clock() {
  let t = 1000;
  return {
    now: () => (t += 10),
    wall: () => 1700000000000 + t,
  };
}

test("诊断默认不启用，不产生记录也不写入", () => {
  const c = clock();
  const d = createSwitchDiagnostics({ enabled: false, now: c.now, clock: c.wall });
  assert.equal(d.beginOperation({ kind: "panel" }), null);
  assert.equal(d.snapshot(), null);
  assert.equal(d.counts.started, 0);
  assert.equal(diagnosticsEnabled({}), false);
  assert.equal(diagnosticsEnabled({ flag: "1" }), true);
  assert.equal(diagnosticsEnabled({ search: "?diagnostics=1" }), true);
  assert.equal(diagnosticsEnabled({ host: { __LUMICRAFT_DIAGNOSTICS__: true } }), true);
});

test("同图重绘：面板与画面端点分别记录且按操作 ID 关联", () => {
  const c = clock();
  const d = createSwitchDiagnostics({ enabled: true, now: c.now, clock: c.wall });
  const op = d.beginOperation({ kind: "tool-switch", photoId: "p1", activation: 7, sessionId: "s1", requestId: "r1" });
  assert.equal(d.markPanelReady(op), true);
  assert.equal(d.markCanvasDrawn(op, { photoId: "p1", activation: 7, requestId: "r1" }), true);
  assert.equal(d.finish(op, "ok"), true);
  const rec = d.snapshot().records[0];
  assert.equal(rec.opId, op);
  assert.equal(rec.panelReadyMs, 10);
  assert.equal(rec.canvasDrawnMs, 20);
  assert.equal(rec.status, "ok");
  assert.equal(rec.boundaries.nativePresentation, "unmeasured");
  assert.equal(rec.boundaries.physicalDisplay, "unmeasured");
});

test("无画面更新与身份不符的迟到帧分别记录", () => {
  const c = clock();
  const d = createSwitchDiagnostics({ enabled: true, now: c.now, clock: c.wall });
  const op = d.beginOperation({ kind: "panel-only", photoId: "p1", activation: 7 });
  assert.equal(d.markPanelReady(op), true);
  assert.equal(d.markNoCanvasUpdate(op), true);
  assert.equal(d.markCanvasDrawn(op, { photoId: "p2", activation: 7 }), false, "旧照片帧不可采纳");
  assert.equal(d.finish(op, "ok"), true);
  const rec = d.snapshot().records[0];
  assert.equal(rec.canvasApplicable, false);
  assert.equal(rec.canvasDrawnMs, null);
  assert.equal(d.counts.mismatchedFrame, 1);
});

test("换片、失败、超时与被取代分别计数，不混入成功时延", () => {
  const c = clock();
  const d = createSwitchDiagnostics({ enabled: true, now: c.now, clock: c.wall });
  const first = d.beginOperation({ kind: "photo-switch", photoId: "p1", activation: 7 });
  d.markPanelReady(first);
  d.markCanvasDrawn(first, { photoId: "p1", activation: 7 });
  d.finish(first, "ok");

  const failed = d.beginOperation({ kind: "photo-switch", photoId: "p2", activation: 8 });
  d.finish(failed, "failed");

  const timedOut = d.beginOperation({ kind: "photo-switch", photoId: "p3", activation: 9 });
  d.finish(timedOut, "timeout");

  const superseded = d.beginOperation({ kind: "photo-switch", photoId: "p4", activation: 10 });
  d.markPanelReady(superseded);
  // 新操作开始会自动把仍在途的 superseded 记为被取代
  const last = d.beginOperation({ kind: "photo-switch", photoId: "p5", activation: 11 });
  d.markPanelReady(last);
  d.markCanvasDrawn(last, { photoId: "p5", activation: 11 });
  d.finish(last, "ok");

  const snap = d.snapshot();
  assert.deepEqual(snap.counts, { started: 5, ok: 2, failed: 1, timeout: 1, superseded: 1, mismatchedFrame: 0 });
  const byId = new Map(snap.records.map((r) => [r.opId, r]));
  assert.equal(byId.get(superseded).status, "superseded");
  assert.equal(byId.get(last).photoId, "p5");
  assert.equal(byId.get(last).activation, 11);
});

test("显式超时计入 timeout，且定时器在提前完成时清除", async () => {
  const c = clock();
  const d = createSwitchDiagnostics({ enabled: true, now: c.now, clock: c.wall });
  const op = d.beginOperation({ kind: "photo-switch", photoId: "p1", timeoutMs: 20 });
  assert.equal(d.finish(op, "ok"), true);
  await new Promise((r) => setTimeout(r, 35));
  assert.equal(d.counts.timeout, 0, "已完成的操作不会被超时定时器改写");

  const waiting = d.beginOperation({ kind: "photo-switch", photoId: "p2", timeoutMs: 20 });
  await new Promise((r) => setTimeout(r, 35));
  const rec = d.snapshot().records.find((r) => r.opId === waiting);
  assert.equal(rec.status, "timeout");
  assert.equal(d.counts.timeout, 1);
});

test("仅在显式启用时通过 sink 写有界本机记录", () => {
  const c = clock();
  const off = [];
  const dOff = createSwitchDiagnostics({ enabled: false, now: c.now, clock: c.wall, sink: (r) => off.push(r) });
  const offOp = dOff.beginOperation({ kind: "panel" });
  dOff.finish(offOp, "ok");
  assert.equal(off.length, 0);

  const on = [];
  const dOn = createSwitchDiagnostics({ enabled: true, now: c.now, clock: c.wall, sink: (r) => on.push(r) });
  const op = dOn.beginOperation({ kind: "tool-switch", photoId: "p1" });
  dOn.markPanelReady(op);
  dOn.finish(op, "ok");
  assert.equal(on.length, 1);
  assert.equal(on[0].photoId, "p1");
  assert.equal(on[0].status, "ok");
  assert.equal(on[0].panelReadyMs, 10);
});

test("记录有界，超出上限丢弃最旧但累计计数保留", () => {
  const c = clock();
  const d = createSwitchDiagnostics({ enabled: true, maxRecords: 3, now: c.now, clock: c.wall });
  for (let i = 0; i < 5; i++) {
    const op = d.beginOperation({ kind: "repeat", photoId: `p${i}` });
    d.finish(op, "ok");
  }
  const snap = d.snapshot();
  assert.equal(snap.records.length, 3);
  assert.equal(snap.dropped, 2);
  assert.equal(snap.counts.started, 5);
  assert.equal(snap.counts.ok, 5);
  assert.equal(ENDPOINT_BOUNDARIES.canvas, "canvas_draw_completed");
});
