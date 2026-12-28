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

// V3-07 构图扩展段：与 Rust `frame_extras.rs` 同一套中心归一化变换。
// 变换作用在固定的未裁网格 G 上：源→G 叠加正变换，G→源叠加逆变换。
const UNIT = 1000;

function extrasOf(composition) {
  const e = composition.frameExtras;
  if (!e) return null;
  const neutral =
    !e.flipH && !e.flipV && e.perspectivePMilli === 0 && e.perspectiveQMilli === 0 &&
    e.aspectMilli === UNIT && e.zoomMilli === UNIT &&
    e.offsetXMilli === 0 && e.offsetYMilli === 0;
  return neutral ? null : e;
}

function toUnit(point, grid) {
  return {
    x: (point.x - grid.width / 2) / (grid.width / 2),
    y: (point.y - grid.height / 2) / (grid.height / 2),
  };
}

function fromUnit(u, grid) {
  return {
    x: grid.width / 2 + u.x * (grid.width / 2),
    y: grid.height / 2 + u.y * (grid.height / 2),
  };
}

/** G0 → G：翻转 → 透视 → 长宽 → 缩放 → 位移。缺段/中性返回原点（逐字节旧路径）。 */
function extrasForward(composition, point) {
  const e = extrasOf(composition);
  if (!e) return point;
  let { x: u, y: v } = toUnit(point, composition.grid);
  if (e.flipH) u = -u;
  if (e.flipV) v = -v;
  const p = e.perspectivePMilli / UNIT;
  const q = e.perspectiveQMilli / UNIT;
  const den = 1 + p * u + q * v;
  u /= den;
  v /= den;
  u *= e.aspectMilli / UNIT;
  u *= e.zoomMilli / UNIT;
  v *= e.zoomMilli / UNIT;
  u += e.offsetXMilli / UNIT;
  v += e.offsetYMilli / UNIT;
  return fromUnit({ x: u, y: v }, composition.grid);
}

/** G → G0：逆位移 → 逆缩放 → 逆长宽 → 逆透视 → 逆翻转（翻转自逆）。 */
function extrasInverse(composition, point) {
  const e = extrasOf(composition);
  if (!e) return point;
  let { x: u, y: v } = toUnit(point, composition.grid);
  u -= e.offsetXMilli / UNIT;
  v -= e.offsetYMilli / UNIT;
  u /= e.zoomMilli / UNIT;
  v /= e.zoomMilli / UNIT;
  u /= e.aspectMilli / UNIT;
  const p = e.perspectivePMilli / UNIT;
  const q = e.perspectiveQMilli / UNIT;
  const den = 1 - p * u - q * v;
  u /= den;
  v /= den;
  if (e.flipH) u = -u;
  if (e.flipV) v = -v;
  return fromUnit({ x: u, y: v }, composition.grid);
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

/** S → G（画覆盖层用）：整数转＋细转到 G0，再叠加 V3-07 扩展变换。 */
export function sourceToGrid(composition, point) {
  const inBaseGrid = baseToGrid(composition, sourceToBase(composition, point));
  return extrasForward(composition, inBaseGrid);
}

/** G → S（画布落点回源坐标用）：先逆扩展变换回 G0，再逆细转＋整数转。 */
export function gridToSource(composition, point) {
  const inBaseGrid = extrasInverse(composition, point);
  return baseToSource(composition, gridToBase(composition, inBaseGrid));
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

/**
 * 按比例锁把拖出来的框收成目标比例（只缩不放、保中心、落回网格内）。
 * 比例只是当前操作的约束，不入档——放开比例锁后下一次拖动回到自由框。
 *
 * @param {{x:number,y:number}} a 拖动起点（可见网格坐标）
 * @param {{x:number,y:number}} b 拖动终点
 * @param {{width:number,height:number}} grid 可见网格尺寸
 * @param {number|null} ratio 宽／高；null 表示自由
 * @param {number} minSize 最小边长（低于它视为误点）
 * @returns {{x:number,y:number,width:number,height:number}|null}
 */
export function cropWithAspect(a, b, grid, ratio, minSize = 2) {
  if (![a.x, a.y, b.x, b.y].every(Number.isFinite)) return null;
  let x0 = Math.max(0, Math.min(Math.floor(Math.min(a.x, b.x)), Math.max(0, grid.width - 1)));
  let y0 = Math.max(0, Math.min(Math.floor(Math.min(a.y, b.y)), Math.max(0, grid.height - 1)));
  const x1 = Math.max(x0, Math.min(Math.ceil(Math.max(a.x, b.x)), grid.width));
  const y1 = Math.max(y0, Math.min(Math.ceil(Math.max(a.y, b.y)), grid.height));
  let width = x1 - x0;
  let height = y1 - y0;
  // 误点：拖出来的框本来就小于最小边长，直接拒绝（与自由框同一判据）
  if (width < minSize || height < minSize) return null;
  if (ratio) {
    if (!Number.isFinite(ratio) || ratio <= 0) return null;
    // 保中心、只缩不放：超过比例就压长边
    if (width / height > ratio) width = Math.round(height * ratio);
    else height = Math.round(width / ratio);
    if (width < minSize || height < minSize) return null;
    width = Math.min(width, grid.width);
    height = Math.min(height, grid.height);
    const cx = (x0 + x1) / 2;
    const cy = (y0 + y1) / 2;
    x0 = Math.max(0, Math.min(grid.width - width, Math.round(cx - width / 2)));
    y0 = Math.max(0, Math.min(grid.height - height, Math.round(cy - height / 2)));
  }
  return { x: x0, y: y0, width, height };
}

/** 与服务 `FrameGeometry::contains` 同一数量级的四边形边界容差。 */
const QUAD_EPS = 1e-9;

const clampInt = (value, low, high) => Math.max(low, Math.min(Math.round(value), high));

/** G 上的点是否落在有效源四边形内（含边界），与 Rust 的叉积同号判定一致。 */
export function pointInQuad(point, quad, eps = QUAD_EPS) {
  if (!Array.isArray(quad) || quad.length !== 4) return false;
  let positive = false;
  let negative = false;
  for (let index = 0; index < 4; index += 1) {
    const a = quad[index];
    const b = quad[(index + 1) % 4];
    const cross = (b[0] - a[0]) * (point.y - a[1]) - (b[1] - a[1]) * (point.x - a[0]);
    if (cross > eps) positive = true;
    else if (cross < -eps) negative = true;
  }
  return !(positive && negative);
}

/** 整数半开裁框的四角是否都在有效源四边形内（细转时不能只看 G 外接矩形）。 */
export function cropInQuad(crop, quad) {
  if (!crop || !quad) return true;
  for (const point of [
    { x: crop.x, y: crop.y },
    { x: crop.x + crop.width, y: crop.y },
    { x: crop.x + crop.width, y: crop.y + crop.height },
    { x: crop.x, y: crop.y + crop.height },
  ]) {
    if (!pointInQuad(point, quad)) return false;
  }
  return true;
}

/**
 * 已有裁框的命中测试：四角优先缩放，框内移动，框外仍走新建。
 * `tolerance` 是 G 坐标里的半边长（由设备像素除以映射比例得到）。
 */
export function cropHitTest(crop, point, tolerance = 0) {
  if (!crop || !Number.isFinite(point?.x) || !Number.isFinite(point?.y)) return null;
  const corners = [
    ["nw", crop.x, crop.y],
    ["ne", crop.x + crop.width, crop.y],
    ["sw", crop.x, crop.y + crop.height],
    ["se", crop.x + crop.width, crop.y + crop.height],
  ];
  for (const [corner, x, y] of corners) {
    if (Math.abs(point.x - x) <= tolerance && Math.abs(point.y - y) <= tolerance) {
      return { mode: "resize", corner };
    }
  }
  if (
    point.x >= crop.x && point.x <= crop.x + crop.width &&
    point.y >= crop.y && point.y <= crop.y + crop.height
  ) {
    return { mode: "move" };
  }
  return null;
}

/** 把候选位置沿原框方向逐格收回，直到四角都进有效源四边形；守不住则返回 null。 */
function pullInsideQuad(build, original, quad, limit = 64) {
  for (let step = 0; step <= limit; step += 1) {
    const t = step / limit;
    const rect = build(t);
    if (rect && cropInQuad(rect, quad)) return rect;
  }
  return null;
}

/** 移动已有裁框：只改位置、不改尺寸；越界按实际显示的钳制框确认。 */
export function moveCropRect(crop, delta, grid, quad) {
  if (!crop || !grid || !Number.isFinite(delta?.x) || !Number.isFinite(delta?.y)) return null;
  const gx = clampInt(crop.x + delta.x, 0, Math.max(0, grid.width - crop.width));
  const gy = clampInt(crop.y + delta.y, 0, Math.max(0, grid.height - crop.height));
  if (cropInQuad({ ...crop, x: gx, y: gy }, quad)) {
    return { x: gx, y: gy, width: crop.width, height: crop.height };
  }
  // 细转时外接矩形内仍可能越出有效源四边形：沿原位置方向收回。
  return pullInsideQuad(
    (t) => ({
      x: clampInt(crop.x + (gx - crop.x) * t, 0, Math.max(0, grid.width - crop.width)),
      y: clampInt(crop.y + (gy - crop.y) * t, 0, Math.max(0, grid.height - crop.height)),
      width: crop.width,
      height: crop.height,
    }),
    crop,
    quad,
  );
}

/** 缩放已有裁框：对角锚定，锁比时按最终整数框收紧，末态退化返回 null。 */
export function resizeCropRect(crop, corner, target, grid, quad, ratio = null, minSize = 8) {
  if (!crop || !corner || !grid || !Number.isFinite(target?.x) || !Number.isFinite(target?.y)) {
    return null;
  }
  const west = corner.endsWith("w");
  const north = corner.startsWith("n");
  const anchorX = west ? crop.x + crop.width : crop.x;
  const anchorY = north ? crop.y + crop.height : crop.y;
  const build = (scale = 1) => {
    let x0 = west ? anchorX - (anchorX - target.x) * scale : anchorX + (target.x - anchorX) * scale;
    let y0 = north ? anchorY - (anchorY - target.y) * scale : anchorY + (target.y - anchorY) * scale;
    x0 = clampInt(x0, 0, grid.width);
    y0 = clampInt(y0, 0, grid.height);
    let width = west ? anchorX - x0 : x0 - anchorX;
    let height = north ? anchorY - y0 : y0 - anchorY;
    if (ratio && Number.isFinite(ratio) && ratio > 0) {
      if (width / Math.max(height, 1) > ratio) width = Math.round(height * ratio);
      else height = Math.round(width / ratio);
      if (west) x0 = anchorX - width;
      else x0 = anchorX;
      if (north) y0 = anchorY - height;
      else y0 = anchorY;
    }
    if (width < minSize || height < minSize) return null;
    const x = Math.min(x0, anchorX);
    const y = Math.min(y0, anchorY);
    if (x < 0 || y < 0 || x + width > grid.width || y + height > grid.height) return null;
    return { x, y, width, height };
  };
  const direct = build();
  if (direct && cropInQuad(direct, quad)) return direct;
  // 有效源四边形外不确认：保留对角，逐步收回移动角到合法框（锁比同时缩两轴）。
  for (let step = 1; step <= 32; step += 1) {
    const rect = build(1 - step / 32);
    if (rect && cropInQuad(rect, quad)) return rect;
  }
  return null;
}

/**
 * 一次裁框手势的当前候选：按下时定死的意图 + 本次指针位置 → 完整整数框。
 * 末态退化返回 `null`，调用方必须整手作废，不能沿用中途合法草稿。
 */
export function cropDragCandidate(drag, point) {
  if (!drag || !Number.isFinite(point?.x) || !Number.isFinite(point?.y)) return null;
  if (drag.mode === "move") {
    return moveCropRect(drag.startCrop, { x: point.x - drag.start.x, y: point.y - drag.start.y }, drag.grid, drag.quad);
  }
  if (drag.mode === "resize") {
    return resizeCropRect(drag.startCrop, drag.corner, point, drag.grid, drag.quad, drag.ratio, 8);
  }
  return cropWithAspect(drag.start, point, drag.grid, drag.ratio, 8);
}

/** 松手是否允许确认：只认最后一次有效候选，且手势期间编辑上下文未先失效。 */
export function cropDragShouldCommit(drag, editContext) {
  return Boolean(drag?.lastRect) && drag.context === editContext;
}

/**
 * 构图操作的结果 → 一批补丁：构图画角在前、裁框在后（`null` 写作 clear）。
 *
 * 同批提交是账本的硬约束（角度与为它收回的裁框一起校验、一起落地），所以这里
 * 只产出"一批"，调用方不得拆成两次提交。
 */
export function composePatches(result) {
  return [
    {
      kind: "framing",
      quarterTurns: result.framing.quarterTurns,
      angleTenths: result.framing.angleTenths,
    },
    result.crop
      ? {
          kind: "crop",
          x: result.crop.x,
          y: result.crop.y,
          width: result.crop.width,
          height: result.crop.height,
        }
      : { kind: "crop", clear: true },
  ];
}
