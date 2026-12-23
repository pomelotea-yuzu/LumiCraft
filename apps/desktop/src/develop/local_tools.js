/** 与 core 一致的整笔点数上限。 */
export const MAX_STROKE_POINTS = 512;

// C07 局部选区的纯函数：ID 分配、几何构造、读数与手柄。
// 与 region.js 同一分工：浏览器与 node:test 共用，不在 DOM 里藏算法。

/** 选区 ID 只增不减：撤销后同一会话不复用（C07 D1）。 */
export function allocateRegionId(regions, current) {
  const max = (regions ?? []).reduce((value, region) => Math.max(value, region.id ?? 0), 0);
  return Math.max(current ?? 0, max + 1);
}

/** 源坐标钳到图像内（含边界）。 */
export function clampSourcePoint(point, source) {
  return {
    x: Math.max(0, Math.min(source.width, point.x)),
    y: Math.max(0, Math.min(source.height, point.y)),
  };
}

/** 拖拽方向决定横纵半轴；两端都至少 1 源像素，且不超过源宽高。 */
export function radialFromDrag(center, edge, source, feather = 0.5) {
  const radiusX = Math.max(1, Math.min(source.width, Math.abs(edge.x - center.x)));
  const radiusY = Math.max(1, Math.min(source.height, Math.abs(edge.y - center.y)));
  return {
    kind: "radial",
    center: { x: center.x, y: center.y },
    radius_x: radiusX,
    radius_y: radiusY,
    feather: Math.max(0, Math.min(1, feather)),
  };
}

/** 选中径向选区的四个轴把手（源坐标）。 */
export function radialHandles(region) {
  const g = region?.geometry;
  if (!g || g.kind !== "radial") return [];
  const { center, radius_x: rx, radius_y: ry } = g;
  return [
    { which: "x+", x: center.x + rx, y: center.y },
    { which: "x-", x: center.x - rx, y: center.y },
    { which: "y+", x: center.x, y: center.y + ry },
    { which: "y-", x: center.x, y: center.y - ry },
    { which: "center", x: center.x, y: center.y },
  ];
}

/** 选区类型的中文名。 */
export function regionKindLabel(kind) {
  return {
    linear: "线性",
    radial: "径向",
    brush: "画笔",
    person: "人物",
    subject: "主体",
    sky: "天空",
  }[kind] ?? kind;
}

/** 列表里的读数：`#3 线性 · 开`。 */
export function regionLabel(region, index) {
  const id = region?.id ?? index + 1;
  const kind = regionKindLabel(region?.geometry?.kind);
  return `#${id} ${kind} · ${region?.enabled === false ? "停用" : "开"}`;
}

/** typed JSON 的局部参数读数（`{f32: 1}` 或缺席）。 */
export function regionParam(region, key) {
  const value = region?.params?.[key];
  if (typeof value === "number") return value;
  return value?.f32 ?? 0;
}

/** 只改一个局部参数，返回新的 typed 参数表；零值仍显式写入，归一化交给服务。 */
export function withRegionParam(region, key, value) {
  return { ...(region?.params ?? {}), [key]: { f32: Number(value) } };
}

/** 一笔的点数（所有子路径合计）。 */
export function strokePointCount(stroke) {
  return (stroke?.paths ?? []).reduce((sum, path) => sum + path.length, 0);
}

/** 画笔选区总点数。 */
export function regionPointCount(region) {
  const strokes = region?.geometry?.strokes ?? [];
  return strokes.reduce((sum, stroke) => sum + strokePointCount(stroke.stroke ?? stroke), 0);
}

/** 源坐标点是否落在源图内（含边界）；出图再进入要另起子路径。 */
export function insideSource(point, source) {
  return point.x >= 0 && point.y >= 0 && point.x <= source.width && point.y <= source.height;
}
