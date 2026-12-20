// V3-20 · 光效画布手柄（纯函数）：椭圆中心/半径/羽化/转向的归一坐标换算。
// 位置按构图后画幅归一坐标（0…1000）存储，改变裁框/倍率/平移后仍在画幅相对位置。
// 只产出归一形状数据，不含 DOM/IPC 副作用；手柄本身不进入出片。

export const STYLE_TICKS = 1000;

export function clampTick(value, fallback = 0) {
  const n = Number(value);
  if (!Number.isFinite(n)) return fallback;
  return Math.max(0, Math.min(STYLE_TICKS, Math.round(n)));
}

export function defaultShape() {
  return {
    center_x: 500, center_y: 500,
    radius_x: 400, radius_y: 400,
    feather: 300, rotation: 0,
  };
}

export function normalizeShape(shape) {
  const base = defaultShape();
  if (!shape || typeof shape !== "object") return base;
  return {
    center_x: clampTick(shape.center_x, base.center_x),
    center_y: clampTick(shape.center_y, base.center_y),
    radius_x: clampTick(shape.radius_x, base.radius_x),
    radius_y: clampTick(shape.radius_y, base.radius_y),
    feather: clampTick(shape.feather, base.feather),
    rotation: (() => {
      const n = Number(shape.rotation);
      return Number.isFinite(n) ? Math.max(0, Math.min(360, Math.round(n))) : base.rotation;
    })(),
  };
}

// 画布像素坐标 → 归一坐标（0…1000）。rect 为画布矩形，point 为指针位置。
export function toNormalized(point, rect) {
  if (!rect || !rect.width || !rect.height) return null;
  const x = (point.clientX - rect.left) / rect.width;
  const y = (point.clientY - rect.top) / rect.height;
  if (!Number.isFinite(x) || !Number.isFinite(y)) return null;
  return {
    center_x: clampTick(x * STYLE_TICKS),
    center_y: clampTick(y * STYLE_TICKS),
  };
}

// 归一坐标 → 画布像素坐标（绘制手柄用）。
export function toCanvas(shape, rect) {
  const s = normalizeShape(shape);
  if (!rect || !rect.width || !rect.height) return null;
  return {
    x: rect.left + (s.center_x / STYLE_TICKS) * rect.width,
    y: rect.top + (s.center_y / STYLE_TICKS) * rect.height,
    radiusX: (s.radius_x / STYLE_TICKS) * rect.width,
    radiusY: (s.radius_y / STYLE_TICKS) * rect.height,
  };
}

// 拖动中心：按起点与位移更新位置，夹在画幅内。
export function dragCenter(shape, deltaX, deltaY) {
  const s = normalizeShape(shape);
  return {
    ...s,
    center_x: clampTick(s.center_x + deltaX),
    center_y: clampTick(s.center_y + deltaY),
  };
}

// 拖动半径手柄：用中心到指针的归一距离设半轴，半径最小 10。
export function dragRadius(shape, point, rect) {
  const s = normalizeShape(shape);
  const norm = toNormalized(point, rect);
  if (!norm) return s;
  const rx = Math.abs(norm.center_x - s.center_x);
  const ry = Math.abs(norm.center_y - s.center_y);
  return {
    ...s,
    radius_x: Math.max(10, clampTick(rx * 2)),
    radius_y: Math.max(10, clampTick(ry * 2)),
  };
}
