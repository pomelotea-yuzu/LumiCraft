// C06 T07：构图回执的纯函数。前端不重算旋转——G／O 尺寸、四角与 cos/sin 都由服务给出，
// 这里只做取舍与换算。node:test 直接跑这些函数，生产页也只走它们。
//
// 四层坐标（与 Rust `FrameGeometry` 一一对应）：
//   S 源网格（方向校正后、未裁）→ B 整数四分之一转 → G 细转后的构图网格 → O 裁框内成片。

/** G（未裁构图网格）尺寸。 */
export function gridSize(composition) {
  return { width: composition.grid.width, height: composition.grid.height };
}

/** O（成片网格）尺寸；无裁框时就是 G。 */
export function outputSize(composition) {
  return { width: composition.output.width, height: composition.output.height };
}

/**
 * 该视图实际展示的网格：构图工具看完整 G，其余看成片 O。
 * 100% 取片与覆盖层映射都必须用这个尺寸，不能用源尺寸代替。
 */
export function visibleGrid(composition, mode) {
  return mode === "cropview" ? gridSize(composition) : outputSize(composition);
}

/**
 * 100% 视图的裁片区域：钳在 **O** 内（不是源网格，也不是 G）。
 * 与 Rust 侧 `validate_region` 同口径：半开区间、右/下边界严格落在图内。
 */
export function clampOutputRegion(composition, canvas, x, y) {
  const output = outputSize(composition);
  const maxPanX = Math.max(0, output.width - canvas.width);
  const maxPanY = Math.max(0, output.height - canvas.height);
  const sx = Math.max(0, Math.min(Math.trunc(x), maxPanX));
  const sy = Math.max(0, Math.min(Math.trunc(y), maxPanY));
  return {
    x: sx,
    y: sy,
    width: Math.max(1, Math.min(canvas.width, output.width - sx)),
    height: Math.max(1, Math.min(canvas.height, output.height - sy)),
  };
}

function turnsOf(composition) {
  return ((composition.framing.quarterTurns % 4) + 4) % 4;
}

/** S → B：整数四分之一转（顺时针），只交换、不插值。 */
export function sourceToBase(composition, point) {
  const sw = composition.source.width;
  const sh = composition.source.height;
  switch (turnsOf(composition)) {
    case 1:
      return { x: sh - point.y, y: point.x };
    case 2:
      return { x: sw - point.x, y: sh - point.y };
    case 3:
      return { x: point.y, y: sw - point.x };
    default:
      return { x: point.x, y: point.y };
  }
}

/** B → S：上面那条的解析逆。 */
export function baseToSource(composition, point) {
  const sw = composition.source.width;
  const sh = composition.source.height;
  switch (turnsOf(composition)) {
    case 1:
      return { x: point.y, y: sh - point.x };
    case 2:
      return { x: sw - point.x, y: sh - point.y };
    case 3:
      return { x: sw - point.y, y: point.x };
    default:
      return { x: point.x, y: point.y };
  }
}

/** B → G：绕 B 中心细转，B 中心对齐到 G 中心。 */
export function baseToGrid(composition, point) {
  if (composition.framing.angleTenths === 0) return { x: point.x, y: point.y };
  const dx = point.x - composition.base.width / 2;
  const dy = point.y - composition.base.height / 2;
  return {
    x: composition.grid.width / 2 + composition.cos * dx - composition.sin * dy,
    y: composition.grid.height / 2 + composition.sin * dx + composition.cos * dy,
  };
}

/** G → B：细转的解析逆。 */
export function gridToBase(composition, point) {
  if (composition.framing.angleTenths === 0) return { x: point.x, y: point.y };
  const dx = point.x - composition.grid.width / 2;
  const dy = point.y - composition.grid.height / 2;
  return {
    x: composition.base.width / 2 + composition.cos * dx + composition.sin * dy,
    y: composition.base.height / 2 - composition.sin * dx + composition.cos * dy,
  };
}

/** S → G（画覆盖层用）。 */
export function sourceToGrid(composition, point) {
  return baseToGrid(composition, sourceToBase(composition, point));
}

/** G → S（画布落点回源坐标用）。 */
export function gridToSource(composition, point) {
  return baseToSource(composition, gridToBase(composition, point));
}

/** G → O：减去裁框左上角。 */
export function gridToOutput(composition, point) {
  const ox = composition.crop ? composition.crop.x : 0;
  const oy = composition.crop ? composition.crop.y : 0;
  return { x: point.x - ox, y: point.y - oy };
}

/** O → G：加上裁框左上角。 */
export function outputToGrid(composition, point) {
  const ox = composition.crop ? composition.crop.x : 0;
  const oy = composition.crop ? composition.crop.y : 0;
  return { x: point.x + ox, y: point.y + oy };
}

/** S → 当前可见网格（构图工具视图里可见网格就是 G）。 */
export function sourceToVisible(composition, point, mode) {
  const grid = sourceToGrid(composition, point);
  return mode === "cropview" ? grid : gridToOutput(composition, grid);
}

/** 当前可见网格 → S（指针落点换回源坐标）。 */
export function visibleToSource(composition, point, mode) {
  const grid = mode === "cropview" ? point : outputToGrid(composition, point);
  return gridToSource(composition, grid);
}

/**
 * 指针（O 坐标，已扣掉原点）→ S。旋转与裁框都在这里一次性扣掉，
 * 调用方不许自己再做"减 crop"或"反旋转"。
 */
export function pointerToSource(composition, point, mode) {
  return visibleToSource(composition, point, mode);
}
