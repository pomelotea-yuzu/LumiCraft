// C08 修补工具的纯函数：ID 分配、像素中心口径、半径钳制、命中检测与补丁构造。
// 与 local_tools.js 同一分工：浏览器与 node:test 共用，不在 DOM 里藏算法。

/** 与 core 一致的上限。 */
export const MAX_REPAIR_SPOTS = 32;
export const MIN_REPAIR_RADIUS = 3;
export const MAX_REPAIR_RADIUS = 64;
export const DEFAULT_REPAIR_RADIUS = 12;

/** 修补点 ID 只增不减：撤销后同一会话不复用（C08 D1，沿用 C07 的会话 ID 策略）。 */
export function allocateSpotId(spots, current) {
  const max = (spots ?? []).reduce((value, spot) => Math.max(value, spot?.id ?? 0), 0);
  return Math.max(current ?? 0, max + 1);
}

/**
 * 连续源坐标 → 像素中心口径。
 *
 * core 的修补点用 `(px+0.5, py+0.5)` 记中心（像素中心），前端源坐标是像素边界的
 * 连续量，所以这里先取整到像素再回到中心。
 */
export function spotCenter(point) {
  return { x: Math.floor(point.x) + 0.5, y: Math.floor(point.y) + 0.5 };
}

/** 半径钳到 3…64 的整数；非法值回到默认半径。 */
export function clampRadius(radius) {
  const value = Math.round(Number(radius));
  if (!Number.isFinite(value)) return DEFAULT_REPAIR_RADIUS;
  return Math.min(MAX_REPAIR_RADIUS, Math.max(MIN_REPAIR_RADIUS, value));
}

/** 文档里的修补点表（存档是 snake_case，线上形态也认 camelCase）。 */
export function repairSpots(doc) {
  return doc?.repair_spots ?? doc?.repairSpots ?? [];
}

/** 落点是否落在源图内的某个像素上（像素索引 0…width-1）。 */
export function insideSourcePixel(point, source) {
  const px = Math.floor(point.x);
  const py = Math.floor(point.y);
  return px >= 0 && py >= 0 && px < source.width && py < source.height;
}

/** 源坐标是否落在该点的足迹内（含足迹半径）。 */
export function insideFootprint(spot, point) {
  const dx = point.x - (spot?.center?.x ?? 0);
  const dy = point.y - (spot?.center?.y ?? 0);
  return Math.hypot(dx, dy) <= (spot?.radius ?? 0);
}

/**
 * 命中检测：先按足迹，再按容差；取最近的一个。
 *
 * `tolerance` 是源像素单位的额外容差（屏幕上的点击余量按当前缩放折算）。
 */
export function hitSpot(spots, point, tolerance = 0) {
  let best = null;
  let bestDistance = Number.POSITIVE_INFINITY;
  for (const spot of spots ?? []) {
    const dx = point.x - (spot?.center?.x ?? 0);
    const dy = point.y - (spot?.center?.y ?? 0);
    const distance = Math.hypot(dx, dy);
    if (distance > Math.max(spot?.radius ?? 0, tolerance)) continue;
    if (distance < bestDistance) {
      best = spot;
      bestDistance = distance;
    }
  }
  return best;
}

/** 列表读数：`#3 修补 · 半径 12`。 */
export function spotLabel(spot, index) {
  const id = spot?.id ?? index + 1;
  return `#${id} 修补 · 半径 ${spot?.radius ?? DEFAULT_REPAIR_RADIUS}`;
}

/** 新建或整点替换一个修补点（按 ID 定位，替换不改顺序）。 */
export function spotPatch(spot) {
  return {
    kind: "repairSpot",
    id: spot.id,
    center: { x: spot.center.x, y: spot.center.y },
    radius: spot.radius,
  };
}

/** 删除一个修补点。 */
export function spotRemovePatch(id) {
  return { kind: "repairRemove", id };
}

/** 修补点的源像素半径（线上是整数，容错读数）。 */
export function spotRadius(spot) {
  return clampRadius(spot?.radius ?? DEFAULT_REPAIR_RADIUS);
}
