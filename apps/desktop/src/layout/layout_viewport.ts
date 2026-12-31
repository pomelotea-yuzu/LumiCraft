// V4-19 任务7 · 画布视口：适窗、连续缩放与平移（纯逻辑，严格 TS）。
// 只持有倍率与平移，不进修订；窗口或侧栏变化后保留手动倍率与可见观察位置。
// 设计像素 → 视口坐标映射与 layout_canvas.js 的口径一致。

/** 视口状态：设计像素倍率与平移（视口原点到画布原点的偏移，视口像素）。 */
export interface ViewportState {
  zoom: number;
  panX: number;
  panY: number;
}

/** 缩放边界：短边接近一像素到 8 倍放大。 */
export const ZOOM_MIN = 0.02;
export const ZOOM_MAX = 8;

export function createViewport(): ViewportState {
  return { zoom: 1, panX: 0, panY: 0 };
}

/** 适窗：按中央可见区计算倍率并居中（留 16px 边距）。 */
export function fitViewport(
  state: ViewportState,
  canvasWidth: number,
  canvasHeight: number,
  viewWidth: number,
  viewHeight: number,
): ViewportState {
  if (canvasWidth <= 0 || canvasHeight <= 0 || viewWidth <= 0 || viewHeight <= 0) {
    return { ...state };
  }
  const margin = 16;
  const zoom = Math.min(
    (viewWidth - margin * 2) / canvasWidth,
    (viewHeight - margin * 2) / canvasHeight,
    ZOOM_MAX,
  );
  const safe = Math.max(zoom, ZOOM_MIN);
  return {
    zoom: safe,
    panX: (viewWidth - canvasWidth * safe) / 2,
    panY: (viewHeight - canvasHeight * safe) / 2,
  };
}

/**
 * 连续缩放：以视口内锚点（通常是指针）为中心。
 * `factor` > 1 放大；结果钳制到 [ZOOM_MIN, ZOOM_MAX]。
 */
export function zoomAt(
  state: ViewportState,
  factor: number,
  anchorX: number,
  anchorY: number,
): ViewportState {
  const next = Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, state.zoom * factor));
  // 保持锚点下的设计像素不动：pan' = anchor - (anchor - pan) * (next/prev)。
  const ratio = next / state.zoom;
  return {
    zoom: next,
    panX: anchorX - (anchorX - state.panX) * ratio,
    panY: anchorY - (anchorY - state.panY) * ratio,
  };
}

/** 平移（视口像素）。 */
export function panBy(state: ViewportState, dx: number, dy: number): ViewportState {
  return { zoom: state.zoom, panX: state.panX + dx, panY: state.panY + dy };
}

/** 显示倍率（如「150%」）。 */
export function zoomPercent(state: ViewportState): number {
  return Math.round(state.zoom * 100);
}

/** 设计像素 → 视口坐标。 */
export function designToViewport(
  state: ViewportState,
  x: number,
  y: number,
): { x: number; y: number } {
  return { x: x * state.zoom + state.panX, y: y * state.zoom + state.panY };
}

/** 视口坐标 → 设计像素（命中与拖动的统一切换点）。 */
export function viewportToDesign(
  state: ViewportState,
  x: number,
  y: number,
): { x: number; y: number } {
  if (state.zoom <= 0) return { x: 0, y: 0 };
  return { x: (x - state.panX) / state.zoom, y: (y - state.panY) / state.zoom };
}

/** 框内取景的一次拖动增量：把视口位移换算成归一化中心（千分比）。 */
export function framingCenterDelta(
  dxDesign: number,
  dyDesign: number,
  innerWidth: number,
  innerHeight: number,
): { dxPermille: number; dyPermille: number } {
  if (innerWidth <= 0 || innerHeight <= 0) {
    return { dxPermille: 0, dyPermille: 0 };
  }
  return {
    dxPermille: Math.round((-dxDesign / innerWidth) * 1000) || 0,
    dyPermille: Math.round((-dyDesign / innerHeight) * 1000) || 0,
  };
}

/** 钳制取景中心到 [0,1000]‰（中心零值是合法输入，原样保留）。 */
export function clampCenter(value: number): number {
  return Math.min(1000, Math.max(0, value));
}
