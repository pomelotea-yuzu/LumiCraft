// V3-22 · 图层树的画布放置数学：手柄/数值/命中/多选对齐分布共用同一 O 投影。
// 与 core/layer_composition.rs 的 NodeTransform 口径一致：中心千分比、缩放百分比、
// 顺时针旋转毫度、翻转、蒙版链接。只算坐标与变换值，不做成像、不读像素。

export const SCALE_MIN = 1;
export const SCALE_MAX = 800;
export const ANGLE_MIN = -360000;
export const ANGLE_MAX = 360000;
export const CENTER_MIN = -2000;
export const CENTER_MAX = 3000;

export function defaultTransform() {
  return {
    center_x_permille: 500,
    center_y_permille: 500,
    scale_percent: 100,
    angle_millideg: 0,
    flip_h: false,
    flip_v: false,
    mask_linked: true,
  };
}

/** 夹紧到合法值域（整数）。 */
export function clampTransform(t) {
  const cx = Math.round(t.center_x_permille ?? 500);
  const cy = Math.round(t.center_y_permille ?? 500);
  const scale = Math.round(t.scale_percent ?? 100);
  const angle = Math.round(t.angle_millideg ?? 0);
  return {
    center_x_permille: Math.max(CENTER_MIN, Math.min(CENTER_MAX, cx)),
    center_y_permille: Math.max(CENTER_MIN, Math.min(CENTER_MAX, cy)),
    scale_percent: Math.max(SCALE_MIN, Math.min(SCALE_MAX, scale)),
    angle_millideg: Math.max(ANGLE_MIN, Math.min(ANGLE_MAX, angle)),
    flip_h: Boolean(t.flip_h),
    flip_v: Boolean(t.flip_v),
    mask_linked: t.mask_linked !== false,
  };
}

/** 中心千分比 → O 像素。 */
export function centerToO(t, width, height) {
  return {
    x: (t.center_x_permille / 1000) * width,
    y: (t.center_y_permille / 1000) * height,
  };
}

/** O 像素 → 中心千分比（四舍五入，与存档口径一致）。 */
export function oToCenter(o, width, height) {
  if (!width || !height) return null;
  return {
    center_x_permille: Math.round((o.x / width) * 1000),
    center_y_permille: Math.round((o.y / height) * 1000),
  };
}

/** 等比缩放：以锚点为固定点，按指针/锚点到中心的距离比求新 scale。 */
export function scaleFromAnchor(anchor, pointer, center, basePercent) {
  const d0 = Math.hypot(anchor.x - center.x, anchor.y - center.y);
  const d1 = Math.hypot(pointer.x - center.x, pointer.y - center.y);
  if (!d0 || !Number.isFinite(d0)) return basePercent;
  const value = Math.round(basePercent * (d1 / d0));
  return Math.max(SCALE_MIN, Math.min(SCALE_MAX, value));
}

/** 旋转毫度：以指针相对中心的角度增量叠加到基准角度。 */
export function angleFromPointer(pointer, center, baseMillideg) {
  const dx = pointer.x - center.x;
  const dy = pointer.y - center.y;
  if (!dx && !dy) return baseMillideg;
  const deg = (Math.atan2(dy, dx) * 180) / Math.PI;
  return Math.max(ANGLE_MIN, Math.min(ANGLE_MAX, Math.round(deg * 1000)));
}

/**
 * 旋转矩形的外接 O 框（用于命中与对齐）。内容默认按 contain 铺满 O，
 * 再按 scale 与 angle 变换；这里只取框，不做逐像素取样。
 */
export function placedBounds(t, width, height, contentW = width, contentH = height) {
  const base = Math.min(width / contentW, height / contentH);
  const factor = base * (t.scale_percent / 100);
  const w = contentW * factor;
  const h = contentH * factor;
  const rad = (t.angle_millideg / 1000) * (Math.PI / 180);
  const cos = Math.abs(Math.cos(rad));
  const sin = Math.abs(Math.sin(rad));
  const bw = w * cos + h * sin;
  const bh = w * sin + h * cos;
  const center = centerToO(t, width, height);
  return { x: center.x - bw / 2, y: center.y - bh / 2, width: bw, height: bh };
}

/** 点是否落在外接框内（重叠选层时按从上到下列出命中，由调用方排序）。 */
export function hitBounds(point, bounds) {
  return point.x >= bounds.x
    && point.x <= bounds.x + bounds.width
    && point.y >= bounds.y
    && point.y <= bounds.y + bounds.height;
}

/** 多选对齐：mode = top/bottom/left/right/hcenter/vcenter，返回每个 id 的新中心千分比。 */
export function align(items, mode, width, height) {
  if (!items.length) return [];
  const boxes = items.map((item) => ({
    id: item.id,
    bounds: placedBounds(item.transform, width, height),
  }));
  const minX = Math.min(...boxes.map((b) => b.bounds.x));
  const maxX = Math.max(...boxes.map((b) => b.bounds.x + b.bounds.width));
  const minY = Math.min(...boxes.map((b) => b.bounds.y));
  const maxY = Math.max(...boxes.map((b) => b.bounds.y + b.bounds.height));
  const targetX = mode === "left" ? minX
    : mode === "right" ? maxX - boxes[0].bounds.width
    : (minX + maxX) / 2 - boxes[0].bounds.width / 2;
  const targetY = mode === "top" ? minY
    : mode === "bottom" ? maxY - boxes[0].bounds.height
    : (minY + maxY) / 2 - boxes[0].bounds.height / 2;
  // 单选对齐画幅；多选按所选边界并集对齐。这里以并集为基准，把每项中心移到目标位置。
  return items.map((item, i) => {
    const box = boxes[i].bounds;
    if (mode === "left" || mode === "right" || mode === "hcenter") {
      const centerX = targetX + box.width / 2;
      return { id: item.id, center_x_permille: Math.round((centerX / width) * 1000) };
    }
    const centerY = targetY + box.height / 2;
    return { id: item.id, center_y_permille: Math.round((centerY / height) * 1000) };
  });
}

/** 分布：至少三个对象，首尾固定，沿轴按中心等距排列。 */
export function distribute(items, axis, width, height) {
  if (items.length < 3) return [];
  const sorted = [...items].sort((a, b) => {
    return axis === "h"
      ? centerToO(a.transform, width, height).x - centerToO(b.transform, width, height).x
      : centerToO(a.transform, width, height).y - centerToO(b.transform, width, height).y;
  });
  const first = centerToO(sorted[0].transform, width, height);
  const last = centerToO(sorted[sorted.length - 1].transform, width, height);
  const step = (axis === "h" ? last.x - first.x : last.y - first.y) / (sorted.length - 1);
  return sorted.map((item, i) => {
    if (i === 0 || i === sorted.length - 1) return { id: item.id, skip: true };
    const value = (axis === "h" ? first.x : first.y) + step * i;
    return axis === "h"
      ? { id: item.id, center_x_permille: Math.round((value / width) * 1000) }
      : { id: item.id, center_y_permille: Math.round((value / height) * 1000) };
  });
}

/**
 * 普通修图工具的落点守卫：只有同修订的「临时单看主图」工具帧画出后才接收落笔；
 * 旧合成帧/过期帧不接收，避免把衣领点修到别处。
 */
export function acceptsEditStroke(frame, identity) {
  if (!frame || !frame.drawn) return false;
  if (frame.kind !== "primary-tool") return false;
  if (!identity || !Number.isFinite(identity.activation) || !Number.isFinite(identity.revision)) return false;
  return frame.activation === identity.activation && frame.revision === identity.revision;
}
