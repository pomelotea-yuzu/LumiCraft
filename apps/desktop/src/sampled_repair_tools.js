// V3-12 取样修复工具的纯函数：四种工具、有序修复段的构造、稳定 ID、手势基线与补丁。
// 与 repair_tool.js 同一分工：浏览器与 node:test 共用，不在 DOM 里藏算法。

export const SAMPLED_REPAIR_SEGMENT_VERSION = 1;
export const SAMPLED_REPAIR_OPERATOR_VERSION = 1;
export const MAX_SAMPLED_REPAIRS = 32;
export const MIN_BRUSH_RADIUS = 1;
export const MAX_BRUSH_RADIUS = 1024;

export const TOOL_KINDS = Object.freeze({
  point: "point",
  brush: "brush",
  clone: "clone",
  area: "area",
});

export const TOOL_LABELS = Object.freeze({
  point: "点修",
  brush: "修复画笔",
  clone: "仿制图章",
  area: "区域修补",
});

/** 段（存档 snake_case 与线上 camelCase 都认）。 */
export function sampledSegment(doc) {
  return doc?.sampled_repairs ?? doc?.sampledRepairs ?? null;
}

export function segmentItems(doc) {
  const seg = sampledSegment(doc);
  return seg?.items ?? [];
}

/** 稳定 ID 只增不减：撤销后同一会话不复用。 */
export function allocateRepairId(items, current) {
  let max = current ?? 0;
  for (const item of items ?? []) {
    max = Math.max(max, Number(item?.id ?? 0));
  }
  return max + 1;
}

/** 连续源坐标 → 像素中心口径（与 core 一致）。 */
export function anchorCenter(point) {
  return { x: Math.floor(point.x) + 0.5, y: Math.floor(point.y) + 0.5 };
}

/** 半径/强度钳制。 */
export function clampBrushRadius(value) {
  const v = Math.round(Number(value));
  if (!Number.isFinite(v)) return 12;
  return Math.min(MAX_BRUSH_RADIUS, Math.max(MIN_BRUSH_RADIUS, v));
}

export function clampStrength(value) {
  const v = Number(value);
  if (!Number.isFinite(v)) return 1;
  return Math.min(1, Math.max(0, v));
}

/** 来源方式：自动/手动。 */
export function sourceMode(auto) {
  return auto ? "auto" : "manual";
}

/** 点修目标形状（圆）。 */
export function circleShape(center, radius, feather = 0.4) {
  return { kind: "circle", center: anchorCenter(center), radius, feather };
}

/** 画笔/仿制目标形状（笔迹）。 */
export function brushShape(strokes) {
  return { kind: "brush", strokes };
}

/** 单点笔迹：按下即成的最小笔画（后续落点追加到 paths[0]）。 */
export function singlePointStroke(center, radius, feather = 0.5) {
  return {
    erase: false,
    radius,
    feather,
    paths: [[anchorCenter(center)]],
  };
}

/** 区域目标形状：套索组件（点至少三个才有效）。 */
export function lassoShape(points, feather = 0.25, id = 1) {
  return {
    kind: "area",
    components: [
      {
        id,
        enabled: true,
        blend: "add",
        inverted: false,
        geometry: { kind: "lasso", points: points.map(anchorCenter), feather },
      },
    ],
    inverted: false,
  };
}

/** 区域目标形状（组合形状 + 反选）。 */
export function areaShape(components, inverted = false) {
  return { kind: "area", components, inverted };
}

/** 一层覆盖的边缘补擦（空值给默认）。 */
export function refine(edge = { inset: 0, smooth: 0, feather: 0 }, strokes = []) {
  return { edge, strokes };
}

/** 新建一处取样修复项。 */
export function newRepair({
  id,
  kind,
  target,
  targetAnchor,
  sourceAnchor,
  auto = true,
  strength = 1,
  rangeRefs = [],
  boundary = null,
  protectionCover = null,
}) {
  if (!TOOL_KINDS[kind]) throw new Error("unknown repair kind");
  return {
    id,
    kind,
    enabled: true,
    strength: clampStrength(strength),
    algorithm_version: SAMPLED_REPAIR_OPERATOR_VERSION,
    target,
    target_refine: refine(),
    protection: null,
    target_anchor: anchorCenter(targetAnchor),
    source_anchor: anchorCenter(sourceAnchor),
    source_mode: sourceMode(auto),
    range_refs: [...rangeRefs],
    ...(boundary ? { boundary } : {}),
    ...(protectionCover ? { protection_cover: protectionCover } : {}),
  };
}

/**
 * V3-14/3.4：从命名蒙版借用自动范围到一处取样修复（复制不可变对象引用，不复制笔迹）。
 * 借来的范围、人物边界上限与最终保护覆盖写进修复快照，原蒙版之后重算或删除都不影响这里。
 * 只取指向固定范围对象（object_id）的启用组件与 boundary/protection；无引用时保持原样。
 */
export function borrowMaskRange(repair, mask) {
  if (!repair || !mask) return repair;
  const refs = [];
  for (const component of mask.components ?? []) {
    if (component.enabled === false) continue;
    const objectId = component.geometry?.object_id;
    if (objectId) refs.push(objectId);
  }
  const copy = { ...repair, range_refs: [...new Set([...(repair.range_refs ?? []), ...refs])] };
  const boundary = mask.boundary?.object_id ? { ...mask.boundary } : null;
  const protection = mask.protection?.object_id ? { ...mask.protection } : null;
  if (boundary) copy.boundary = boundary;
  if (protection) copy.protection_cover = protection;
  return copy;
}

/** 按 ID 替换一项（不改顺序）；找不到返回 false。 */
export function replaceItem(items, item) {
  const index = items.findIndex((entry) => Number(entry?.id) === Number(item.id));
  if (index < 0) return false;
  items[index] = item;
  return true;
}

/** 按 ID 删除一项；找不到返回 false。 */
export function removeItem(items, id) {
  const index = items.findIndex((entry) => Number(entry?.id) === Number(id));
  if (index < 0) return false;
  items.splice(index, 1);
  return true;
}

/** 启停一项；找不到返回 false。 */
export function toggleItem(items, id, enabled) {
  const item = items.find((entry) => Number(entry?.id) === Number(id));
  if (!item || item.entry !== "sampled") return false;
  item.enabled = Boolean(enabled);
  return true;
}

/** 换源：只改取样锚点与来源方式，目标与其余项不动。 */
export function changeSource(items, id, sourceAnchor, auto = false) {
  const item = items.find((entry) => Number(entry?.id) === Number(id));
  if (!item || item.entry !== "sampled") return false;
  item.source_anchor = anchorCenter(sourceAnchor);
  item.source_mode = sourceMode(auto);
  return true;
}

/** 构造整段（线上形态）。前端所有编辑都构造整段提交，服务端按 ID 校验。 */
export function makeSegment(items) {
  return { version: SAMPLED_REPAIR_SEGMENT_VERSION, items };
}

/** 构造服务补丁：整段提交，clear 时移除整段。 */
export function segmentPatch(segment) {
  return {
    kind: "sampledRepairs",
    segmentJson: segment ? JSON.stringify(segment) : null,
    clear: !segment,
  };
}

/** 手势基线：绑定照片、版本、源网格、目标 ID 与手势序号。 */
export function gestureBaseline(sourceId, revision, targetId, seq) {
  return {
    sourceId,
    revision,
    targetId,
    seq,
    acceptedSeq: seq,
    generation: 0,
  };
}

/**
 * 迟到回执判定：只有源、版本、目标、手势序号与末次序号都一致才接受。
 * 取消或切上下文后调用方递增 seq 或换 generation，旧回执一律拒绝。
 */
export function acceptsResult(baseline, result, current) {
  if (!baseline || !result || !current) return false;
  return (
    baseline.sourceId === current.sourceId &&
    baseline.revision === current.revision &&
    baseline.targetId === current.targetId &&
    baseline.seq === current.seq &&
    result.seq === baseline.acceptedSeq &&
    result.generation === baseline.generation
  );
}

/** 工具的查找关键词：命中后定位对应控件，不修改照片。 */
export function toolMatches(query) {
  const q = String(query ?? "").trim().toLowerCase();
  if (!q) return [];
  const words = {
    point: ["点修", "修补", "污点", "灰尘", "点"],
    brush: ["修复画笔", "画笔", "细线", "杂线"],
    clone: ["仿制图章", "仿制", "图章", "采样"],
    area: ["区域修补", "套索", "区域", "消除"],
  };
  return Object.entries(words)
    .filter(([, keys]) => keys.some((key) => key.toLowerCase().includes(q) || q.includes(key.toLowerCase())))
    .map(([kind]) => kind);
}

/** 列表读数。 */
export function repairLabel(item, index) {
  const id = Number(item?.id ?? index + 1);
  const kind = TOOL_LABELS[item?.kind] ?? "修复";
  const enabled = item?.enabled === false ? " · 已暂停" : "";
  const entry = item?.entry === "legacy" ? " · 原有点修" : "";
  return `#${id} ${kind}${enabled}${entry}`;
}
