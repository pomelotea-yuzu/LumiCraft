// V3-11 · 画布绘制到命名蒙版的桥接纯函数。
// 画布手势仍产出与旧局部区同形的 region（几何 + 参数），这里把它投影成
// 蒙版组件，并生成 manualMasks 整段补丁；提交走手势账本（一笔一撤销）。
// 不承载像素；与 manual_mask_tools.js 的段构造口径一致。

import { allocateComponentId } from "./manual_mask_tools.js";

/** 把画布 region 的几何规范成蒙版组件几何（当前二者 wire 同形，显式拷贝防串改）。 */
export function componentGeometryFromRegion(geometry) {
  const g = geometry ?? {};
  switch (g.kind) {
    case "linear":
      return { kind: "linear", start: { ...g.start }, end: { ...g.end } };
    case "radial":
      return {
        kind: "radial",
        center: { ...g.center },
        radius_x: g.radius_x,
        radius_y: g.radius_y,
        feather: g.feather ?? 0.5,
      };
    case "lasso":
      return {
        kind: "lasso",
        points: (g.points ?? []).map((p) => ({ ...p })),
        feather: g.feather ?? 0.5,
      };
    case "brush":
      return {
        kind: "brush",
        strokes: (g.strokes ?? []).map((s) => ({
          erase: Boolean(s.erase),
          radius: s.radius,
          feather: s.feather,
          paths: (s.paths ?? []).map((path) => path.map((p) => ({ ...p }))),
        })),
      };
    default:
      return null;
  }
}

/** 把蒙版组件投影成画布 region 视图，供手柄命中与覆盖层复用现有逻辑。 */
export function regionViewFromComponent(component) {
  if (!component) return null;
  return {
    id: component.id,
    enabled: component.enabled !== false,
    geometry: component.geometry,
    params: component.params ?? {},
  };
}

/** 在指定蒙版中找组件（按稳定 ID），没有则返回 null。 */
export function findComponent(segment, maskId, componentId) {
  const mask = (segment?.masks ?? []).find((m) => m.id === maskId);
  return (mask?.components ?? []).find((c) => c.id === componentId) ?? null;
}

/**
 * 生成 manualMasks 整段补丁：把一次画布提交的 region 写到指定蒙版。
 * - 有 componentId 且组件存在 → 更新其几何；
 * - 否则在蒙版内新建组件（分配唯一 ID）。
 * 段里其他蒙版/组件逐项保留；无目标蒙版时返回 null（调用方不提交）。
 * 返回 { segment, componentId }。
 */
export function applyRegionToSegment(segment, maskId, region, componentId) {
  const masks = segment?.masks ?? [];
  const maskIndex = masks.findIndex((m) => m.id === maskId);
  if (maskIndex < 0) return null;
  const geometry = componentGeometryFromRegion(region?.geometry);
  if (!geometry) return null;

  const mask = masks[maskIndex];
  const components = (mask.components ?? []).map((c) => ({ ...c }));
  let targetId = componentId;
  const foundAt = components.findIndex((c) => c.id === componentId);
  if (foundAt >= 0) {
    components[foundAt] = { ...components[foundAt], geometry };
  } else {
    targetId = allocateComponentId(mask, componentId ?? 0);
    components.push({
      id: targetId,
      enabled: true,
      blend: "add",
      inverted: false,
      geometry,
    });
  }
  const nextMasks = masks.slice();
  nextMasks[maskIndex] = { ...mask, components };
  return {
    segment: { version: segment.version ?? 1, masks: nextMasks },
    componentId: targetId,
  };
}

/** 把段包成 manualMasks 补丁 wire；调用方交给 applyPatches。 */
export function maskPatch(segment) {
  return { kind: "manualMasks", segmentJson: JSON.stringify(segment) };
}
