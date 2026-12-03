// C05 圆盘轴映射：三盘共用一套死区、相对位移、量化、限幅与标记投影。
// 这里只做纯计算；参数值永远从文档（候选或确认）回填，不从标记反算。

export const DEAD_ZONE_PX = 3;

export function quantize(value, step) {
  if (!(step > 0)) return value;
  const magnitude = Math.round(Math.abs(value) / step) * step;
  // 平局远离零（Math.round 对绝对值即如此），再按 6 位小数收敛浮点尾差
  const rounded = Number(magnitude.toFixed(6));
  return Math.sign(value) < 0 ? -rounded : rounded;
}

export function clamp(value, min, max) {
  return Math.min(max, Math.max(min, value));
}

/** 单轴：起值 + 位移比例 × 到该侧的满幅，再量化、夹限；死区内沿用起值。 */
export function axisTarget(start, deltaPx, radius, spec) {
  const travel = Math.max(radius - DEAD_ZONE_PX, 1);
  if (Math.abs(deltaPx) <= DEAD_ZONE_PX) return start;
  const proportion =
    Math.sign(deltaPx) * Math.min((Math.abs(deltaPx) - DEAD_ZONE_PX) / travel, 1);
  const span = proportion >= 0 ? spec.max : Math.abs(spec.min);
  return clamp(quantize(start + proportion * span, spec.step), spec.min, spec.max);
}

/** 值 → [-1,1]：正值除以 max，负值除以 |min|。 */
export function normalized(value, spec) {
  const v = Number.isFinite(value) ? value : 0;
  if (v >= 0) return spec.max > 0 ? Math.min(v / spec.max, 1) : 0;
  return spec.min < 0 ? Math.max(v / Math.abs(spec.min), -1) : 0;
}

/** 标记投影：两轴先各自归一化，再按 (x,y)/max(1,hypot) 压回圆内。 */
export function markerPosition(xValue, xSpec, yValue, ySpec) {
  const x = normalized(xValue, xSpec);
  const y = normalized(yValue, ySpec);
  const length = Math.max(1, Math.hypot(x, y));
  return { x: x / length, y: y / length };
}

/**
 * 一次圆盘手势的完整目标：两轴各自独立求值，不改伴随项、不把饱和量转给另一轴。
 * `start.x/y` 与 `current.x/y` 是相对圆心的 CSS 像素（屏幕 y 向下）。
 */
export function discGesture({ startValues, start, current, radius, xSpec, ySpec }) {
  const dx = current.x - start.x;
  const dy = start.y - current.y;
  return {
    x: axisTarget(startValues.x, dx, radius, xSpec),
    y: axisTarget(startValues.y, dy, radius, ySpec),
  };
}
