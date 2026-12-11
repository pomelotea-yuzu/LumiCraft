// C03 6.2：100% 视图的裁片区域钳制。纯函数，浏览器与 node:test 共用。
// 画布是视口物理像素，可能与源图有效尺寸差异很大（小图 320×192 vs 画布 2560×1280）。
// 服务按契约只接受落在源图内的半开区间，越界必须报 geometry.invalid_region，
// 所以钳制只能在前端发请求前做，不能放宽服务侧校验。

/**
 * @param {{width:number,height:number}} canvas 画布物理尺寸
 * @param {{width:number,height:number}} source 源图有效尺寸（方向调整后）
 * @param {number} x 水平 pan
 * @param {number} y 垂直 pan
 * @param {"fit"|"full100"} mode 视图模式
 * @returns {{x:number,y:number,width:number,height:number}}
 */
export function clampRegion(canvas, source, x, y, mode) {
  if (mode !== "full100") {
    return { x: 0, y: 0, width: canvas.width, height: canvas.height };
  }
  // 源图比画布小的时候可平移范围是 0：整图 1:1 居中显示，不放大。
  const maxPanX = Math.max(0, source.width - canvas.width);
  const maxPanY = Math.max(0, source.height - canvas.height);
  const sx = Math.max(0, Math.min(Math.trunc(x), maxPanX));
  const sy = Math.max(0, Math.min(Math.trunc(y), maxPanY));
  return {
    x: sx,
    y: sy,
    width: Math.max(1, Math.min(canvas.width, source.width - sx)),
    height: Math.max(1, Math.min(canvas.height, source.height - sy)),
  };
}

// ---- C04 2.2：指针 ⇄ 源坐标的可独立计算映射 ----
//
// 唯一锚点是"方向校正后、未裁剪的源网格"；裁剪只改变成片网格的原点，
// 渐变端点永远存源坐标。前端所有换算都必须走下面这几个纯函数：
// 反过来（先设渐变再改裁剪）不会把端点拖走。

/** 成片（裁后）网格尺寸：无裁剪时就是源尺寸。 */
export function composedSize(source, crop) {
  if (!crop) return { width: source.width, height: source.height };
  return { width: crop.width, height: crop.height };
}

/**
 * 由"实际交付的帧"反推画布上的映射，而不是自己再算一遍缩放：
 * 服务侧的 fit 取整与居中才是画面真正所在的位置。
 *
 * @param {{width:number,height:number}} canvas 画布物理尺寸
 * @param {{width:number,height:number}} frame  本帧交付的像素尺寸
 * @param {{width:number,height:number}} grid 本帧覆盖到的网格尺寸：fit 时是整张成片，
 *   100% 时是那块裁片（否则缩放会被算成"裁片/整图"而错位）
 * @param {{x:number,y:number}} origin 本帧网格在成片网格上的原点（fit 时为 0,0）
 * @param {number} backing 画布物理像素 / CSS 像素（实测值，不是 window.devicePixelRatio）
 */
export function frameMapping({ canvas, frame, grid, origin, backing }) {
  if (!frame.width || !frame.height || !grid.width || !grid.height) {
    throw new Error("frame_and_grid_must_be_positive");
  }
  const scale = frame.width / grid.width;
  if (!Number.isFinite(scale) || scale <= 0) throw new Error("frame_scale_invalid");
  if (!Number.isFinite(backing) || backing <= 0) throw new Error("backing_scale_invalid");
  return {
    scale,
    scaleY: frame.height / grid.height,
    backing,
    dx: Math.round((canvas.width - frame.width) / 2),
    dy: Math.round((canvas.height - frame.height) / 2),
    originX: origin.x,
    originY: origin.y,
  };
}

/**
 * CSS 客户端坐标 → 成片网格坐标（可带小数）。
 * 依次扣掉：画布在页面里的位置、backing-store 实际比例、居中留白、本帧取片原点，
 * 最后除以缩放。任何一步用错基准，裁片与渐变就会整体偏移。
 */
export function pointerToComposed(mapping, rect, clientX, clientY) {
  const x = clientX - rect.left;
  const y = clientY - rect.top;
  return {
    x: mapping.originX + (x * mapping.backing - mapping.dx) / mapping.scale,
    y: mapping.originY + (y * mapping.backing - mapping.dy) / (mapping.scaleY ?? mapping.scale),
  };
}

/** 成片网格坐标 → 源网格坐标（加裁剪原点）。 */
export function composedToSource(point, crop) {
  const ox = crop ? crop.x : 0;
  const oy = crop ? crop.y : 0;
  return { x: point.x + ox, y: point.y + oy };
}

/** 源网格坐标 → 成片网格坐标（减裁剪原点）。 */
export function sourceToComposed(point, crop) {
  const ox = crop ? crop.x : 0;
  const oy = crop ? crop.y : 0;
  return { x: point.x - ox, y: point.y - oy };
}

/**
 * 两个源坐标角点 → 整数半开裁剪矩形。
 *
 * 取整规则是有意不对称的：起点向下取整、终点向上取整，宁可多留一个像素也不让
 * 用户拖出来的框比手指范围小；越界夹回源边界；小于 `minSize` 视为误点而拒绝。
 *
 * @returns {{x:number,y:number,width:number,height:number}|null}
 */
export function cropFromPoints(a, b, source, minSize = 2) {
  if (![a.x, a.y, b.x, b.y].every(Number.isFinite)) return null;
  const x0 = Math.floor(Math.min(a.x, b.x));
  const y0 = Math.floor(Math.min(a.y, b.y));
  const x1 = Math.ceil(Math.max(a.x, b.x));
  const y1 = Math.ceil(Math.max(a.y, b.y));
  const cx0 = Math.max(0, Math.min(x0, source.width));
  const cy0 = Math.max(0, Math.min(y0, source.height));
  const cx1 = Math.max(cx0 + 1, Math.min(x1, source.width));
  const cy1 = Math.max(cy0 + 1, Math.min(y1, source.height));
  const width = cx1 - cx0;
  const height = cy1 - cy0;
  if (width < minSize || height < minSize) return null;
  return { x: cx0, y: cy0, width, height };
}

/** 端点是否可提交（与 Rust 侧 `LinearGradient::validate` 同判据，只做前置提示）。 */
export function gradientUsable(start, end, source) {
  if (![start.x, start.y, end.x, end.y].every(Number.isFinite)) return false;
  if (start.x < 0 || start.y < 0 || end.x < 0 || end.y < 0) return false;
  if (start.x > source.width || start.y > source.height) return false;
  if (end.x > source.width || end.y > source.height) return false;
  const dx = end.x - start.x;
  const dy = end.y - start.y;
  return dx * dx + dy * dy >= 1;
}

/** 渐变权重（与 core 同一公式）：前端只用它画覆盖层，像素仍由 Rust 生成。 */
export function gradientWeight(start, end, point) {
  const dx = end.x - start.x;
  const dy = end.y - start.y;
  const denom = dx * dx + dy * dy;
  if (denom <= 0) return 1;
  const t = ((point.x - start.x) * dx + (point.y - start.y) * dy) / denom;
  return Math.max(0, Math.min(1, t));
}

/**
 * 预览请求的目标尺寸：Fit／「前」／整图工具视图渲染到**画布设备像素**，
 * 只有 100% 按源坐标取那块裁片。把 grid（源尺寸）当目标送过去，大图会按原始
 * 分辨率出帧、回来被"帧比画布大"拒掉，画面永远空白（2026-12-03 真 GUI 复跑发现）。
 */
export function previewTarget(mode, grid, viewport) {
  if (mode === "full100") {
    return { width: grid.width, height: grid.height };
  }
  return { width: viewport.width, height: viewport.height };
}

/**
 * 「前」对比下的取景模式（B04）：比较只是观察配方，不得改写已确认视图。
 * 100% 切「前」仍取同一块裁片与平移，只有整图工具视图是未确认构图，
 * 切「前」时退回成片 Fit——不以整图工具帧当「前」。
 *
 * @param {{tool:string, view:string}} state 当前工具与视图选择
 * @returns {"fit"|"full100"}
 */
export function compareTarget({ tool, view }) {
  if (tool === "crop") return "fit";
  return view === "full100" ? "full100" : "fit";
}

/** 保存角标是否还没落定：只有这两种状态值得继续盯，其余都是终态。 */
export function savePending(state) {
  return state === "saving" || state === "unsaved";
}

/**
 * 历史按钮的可点性只由服务侧深度决定：
 * 重开无历史 ⇒ 两个都禁用；撤销后新提交清空 redo ⇒ 重做必须自己变灰。
 */
export function historyEnabled(history) {
  return { undo: Boolean(history?.undo > 0), redo: Boolean(history?.redo > 0) };
}
