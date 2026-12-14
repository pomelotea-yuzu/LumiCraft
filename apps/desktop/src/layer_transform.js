// C19/T10 · 图层拖拽 / 等比缩放的 O 投影与工具帧身份守卫。
// 画面显示的是合成帧（O 网格），层变换值存在相对 O 的千分比；落点要把 O 像素
// 换成中心千分比。修主体边时只能用未叠 C19 变换的同修订工具帧，旧合成帧不接笔迹。

export const SCALE_MIN = 1;
export const SCALE_MAX = 800;

/** O 像素坐标 → 层中心千分比。纯函数、四舍五入到整数，与后端存档口径一致。 */
export function oPointToCenter(o, width, height) {
  if (!width || !height) return null;
  return {
    center_x_permille: Math.round((o.x / width) * 1000),
    center_y_permille: Math.round((o.y / height) * 1000),
  };
}

/** 层中心千分比 → O 像素坐标。 */
export function centerToOPoint(transform, width, height) {
  return {
    x: (transform.center_x_permille / 1000) * width,
    y: (transform.center_y_permille / 1000) * height,
  };
}

/** 等比缩放：以锚点为固定点，按指针到中心的距离比求新 scale（百分比，整数）。 */
export function scaleFromAnchor(anchor, pointer, center, basePercent) {
  const d0 = Math.hypot(anchor.x - center.x, anchor.y - center.y);
  const d1 = Math.hypot(pointer.x - center.x, pointer.y - center.y);
  if (!d0 || !Number.isFinite(d0)) return basePercent;
  const value = Math.round(basePercent * (d1 / d0));
  return Math.max(SCALE_MIN, Math.min(SCALE_MAX, value));
}

/**
 * 一次手势只确认一个可撤销步：保持起点基准，逐帧给出候选变换，松手才提交。
 */
export function createLayerGesture({ width, height, base }) {
  const start = {
    center_x_permille: base.center_x_permille,
    center_y_permille: base.center_y_permille,
    scale_percent: base.scale_percent,
  };
  const startCenter = centerToOPoint(base, width, height);

  function move(o) {
    const c = oPointToCenter(o, width, height);
    return c ? { ...start, ...c } : { ...start };
  }

  function scale(pointer, anchor) {
    return { ...start, scale_percent: scaleFromAnchor(anchor, pointer, startCenter, start.scale_percent) };
  }

  return { start, move, scale };
}

/**
 * C18 修边工具帧守卫：只有「同方案、同修订、未叠 C19 变换」的工具帧已真实绘制且
 * 身份有效时，才接受源坐标落点；旧合成帧 / 过期工具帧 / 无帧一律拒绝。
 *
 * frame 形如 { kind, activation, revision, drawn, hasLayerTransform }。
 */
export function acceptsEdgeStroke(frame, identity) {
  if (!frame || !frame.drawn) return false;
  if (frame.kind !== "c18-tool") return false;
  if (frame.hasLayerTransform) return false;
  if (!identity || !Number.isFinite(identity.activation) || !Number.isFinite(identity.revision)) return false;
  return frame.activation === identity.activation && frame.revision === identity.revision;
}

/** 合成帧的 O 投影把图层拖拽换回层变换；修边工具帧不得被当成合成帧。 */
export function isCompositeFrame(frame) {
  return Boolean(frame && frame.kind === "composite" && frame.drawn);
}

/**
 * FIX08/R03：把已绘制帧的身份投影成 `acceptsEdgeStroke` 的 frame 参数。
 * 四项身份都取自帧本身（服务端随帧下发），不从 UI 状态补算，避免"看起来同修订"的误判。
 */
export function strokeFrameFromPaint(paint) {
  if (!paint) return null;
  return {
    kind: paint.frameKind,
    activation: paint.frameActivation,
    revision: paint.frameRevision,
    drawn: Boolean(paint.drawn),
    hasLayerTransform: Boolean(paint.hasLayerTransform),
  };
}
