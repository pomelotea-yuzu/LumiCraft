// V3-11 · 手动蒙版的纯函数：蒙版/组件构造、ID 分配、组合读数、套索与画笔预设。
// 与 region.js / local_tools.js 同一分工：浏览器与 node:test 共用，不在 DOM 里藏算法。
// 数据结构与 core::manual_mask 的 serde 形态逐字段对应（snake_case）。

/** 与 core 一致的上限。 */
export const MAX_MASKS = 8;
export const MAX_COMPONENTS = 16;
export const MAX_LASSO_POINTS = 512;
export const MAX_STROKE_POINTS = 512;

export const SEGMENT_VERSION = 1;
export const NEUTRAL_EDGE = Object.freeze({ inset: 0, smooth: 0, feather: 0 });

/** 蒙版 ID 只增不减：撤销后同一会话不复用。 */
export function allocateMaskId(masks, current) {
  const max = (masks ?? []).reduce((value, mask) => Math.max(value, mask.id ?? 0), 0);
  return Math.max(current ?? 0, max + 1);
}

/** 组件 ID 在单个蒙版内只增不减。 */
export function allocateComponentId(mask, current) {
  const max = (mask?.components ?? []).reduce((value, c) => Math.max(value, c.id ?? 0), 0);
  return Math.max(current ?? 0, max + 1);
}

/** 六项局部参数 key，顺序与 core 一致。 */
export const MASK_PARAM_KEYS = Object.freeze([
  "exposure.ev",
  "tone.highlights",
  "tone.shadows",
  "color.temperature",
  "color.tint",
  "color.saturation",
]);

/** 新建一个空蒙版（无组件，可继续补画）。 */
export function createMask(id, name) {
  return {
    id,
    name: name || `蒙版 ${id}`,
    enabled: true,
    components: [],
    edge: { ...NEUTRAL_EDGE },
    refine: [],
    inverted: false,
    params: {},
  };
}

/** 空段。 */
export function emptySegment() {
  return { version: SEGMENT_VERSION, masks: [] };
}

/** 段是否为空：只看有没有蒙版。新建空蒙版可继续补画，必须保留。 */
export function segmentIsEmpty(segment) {
  return (segment?.masks ?? []).length === 0;
}

/** 蒙版是否有可贡献覆盖的来源。 */
export function maskHasSource(mask) {
  const hasComponent = (mask?.components ?? []).some(
    (c) => c.enabled !== false && componentIsEffective(c),
  );
  return hasComponent || (mask?.refine ?? []).length > 0;
}

/** 组件是否含可生效的形状。 */
export function componentIsEffective(component) {
  const g = component?.geometry;
  if (!g) return false;
  switch (g.kind) {
    case "linear":
    case "radial":
      return true;
    case "lasso":
      return (g.points ?? []).length >= 3;
    case "brush":
      return (g.strokes ?? []).length > 0;
    case "color_range":
    case "luminance_range":
      return Boolean(g.object_id);
    default:
      return false;
  }
}

/** 新建一个线性渐变组件。 */
export function linearComponent(id, start, end) {
  return {
    id,
    enabled: true,
    blend: "add",
    inverted: false,
    geometry: { kind: "linear", start, end },
  };
}

/** 新建一个径向渐变组件。 */
export function radialComponent(id, center, radiusX, radiusY, feather = 0.5) {
  return {
    id,
    enabled: true,
    blend: "add",
    inverted: false,
    geometry: {
      kind: "radial",
      center,
      radius_x: Math.max(1, Math.abs(radiusX)),
      radius_y: Math.max(1, Math.abs(radiusY)),
      feather: clamp01(feather),
    },
  };
}

/**
 * V3-14/2.6：新建一个自动组成区组件（挂已确认的 auto_* 范围对象）。
 * `selection` 是 AutoSelectKind 的 snake_case，`personId` 是本片内稳定人物标识
 * （人物/部位区必填，其余为空）；`rule` 是选择规则摘要，`ruleVersion` 是解释版本。
 * 只存引用与规则，不复制轮廓/笔迹。
 */
export function automaticComponent(id, objectId, developPrefix, selection, {
  personId = "",
  rule = "",
  ruleVersion = 1,
} = {}) {
  return {
    id,
    enabled: true,
    blend: "add",
    inverted: false,
    geometry: {
      kind: "automatic",
      object_id: objectId,
      develop_prefix: developPrefix ?? "",
      selection,
      person_id: personId,
      rule,
      rule_version: ruleVersion,
    },
  };
}

/** 新建一个套索组件。 */
export function lassoComponent(id, points, feather = 0.5) {
  return {
    id,
    enabled: true,
    blend: "add",
    inverted: false,
    geometry: { kind: "lasso", points: points.slice(0, MAX_LASSO_POINTS), feather: clamp01(feather) },
  };
}

const clamp01 = (v) => Math.max(0, Math.min(1, Number(v) || 0));

/** 套索顶点过稀时按最小间距抽稀，避免长笔撑爆点数上限。 */
export function simplifyLasso(points, minDistance = 1) {
  if (points.length <= 2) return points.slice();
  const out = [points[0]];
  for (let i = 1; i < points.length - 1; i += 1) {
    const prev = out[out.length - 1];
    const p = points[i];
    if (Math.hypot(p.x - prev.x, p.y - prev.y) >= minDistance) out.push(p);
  }
  out.push(points[points.length - 1]);
  return out.slice(0, MAX_LASSO_POINTS);
}

/** 复制一个蒙版并分配新 ID；组件、边缘、修边与参数独立。 */
export function duplicateMask(segment, maskId) {
  const masks = segment?.masks ?? [];
  const source = masks.find((m) => m.id === maskId);
  if (!source) return segment;
  const newId = allocateMaskId(masks, 0);
  const copy = structuredClone(source);
  copy.id = newId;
  copy.name = `${source.name} 副本`;
  // 组件 ID 在蒙版内仍唯一；复制后重新编号，避免与源在同一蒙版比较时混淆。
  let next = 1;
  for (const component of copy.components) {
    component.id = next;
    next += 1;
  }
  return { ...(segment ?? emptySegment()), masks: [...masks, copy] };
}

/** 删除一个蒙版，返回新段。 */
export function removeMask(segment, maskId) {
  return {
    ...(segment ?? emptySegment()),
    masks: (segment?.masks ?? []).filter((m) => m.id !== maskId),
  };
}

/** 更新一个蒙版（按 id 定位，不改数组顺序）。 */
export function updateMask(segment, maskId, updater) {
  const masks = (segment?.masks ?? []).map((m) => (m.id === maskId ? updater(structuredClone(m)) : m));
  return { ...(segment ?? emptySegment()), masks };
}

/** 设置一个蒙版的单个局部参数，写 typed 形态。 */
export function setMaskParam(segment, maskId, key, value) {
  return updateMask(segment, maskId, (mask) => {
    mask.params = { ...(mask.params ?? {}), [key]: { f32: Number(value) } };
    return mask;
  });
}

/** 读一个蒙版的局部参数。 */
export function maskParam(mask, key) {
  const value = mask?.params?.[key];
  if (typeof value === "number") return value;
  return value?.f32 ?? 0;
}

/** 蒙版是否六项参数全为中性（LUT 可单独驱动时不看这个）。 */
export function maskParamsNeutral(mask) {
  return MASK_PARAM_KEYS.every((key) => maskParam(mask, key) === 0);
}

/**
 * V3-14/3.3：给蒙版追加一笔人工补擦（加画/擦除），只改指定蒙版的 refine 数组。
 * 笔画形态与 core::BrushStroke 对齐：{erase, radius, feather, paths}。
 * 首笔必须加画——与 core 校验一致；擦除作为首笔时返回原段（拒绝）。
 */
export function addRefineStroke(segment, maskId, stroke) {
  if (!stroke || !Array.isArray(stroke.paths) || stroke.paths.length === 0) return segment;
  return updateMask(segment, maskId, (mask) => {
    const refine = [...(mask.refine ?? [])];
    if (refine.length === 0 && stroke.erase === true && !mask.components.some((component) => component.enabled)) return mask;
    refine.push({
      erase: Boolean(stroke.erase),
      radius: Number(stroke.radius) || 1,
      feather: Number(stroke.feather) || 0,
      paths: stroke.paths.map((path) => path.map((p) => ({ ...p }))),
    });
    mask.refine = refine;
    return mask;
  });
}

/** V3-14/3.3：设置人物边界上限引用（P′，min(W,P′) 的 P′）。 */
export function setMaskBoundary(segment, maskId, ref) {
  return updateMask(segment, maskId, (mask) => {
    if (ref?.object_id) mask.boundary = { object_id: ref.object_id, develop_prefix: ref.develop_prefix ?? "" };
    else delete mask.boundary;
    return mask;
  });
}

/** V3-14/3.3：设置最终保护覆盖引用（全保护处保持原样）。 */
export function setMaskProtection(segment, maskId, ref) {
  return updateMask(segment, maskId, (mask) => {
    if (ref?.object_id) mask.protection = { object_id: ref.object_id, develop_prefix: ref.develop_prefix ?? "" };
    else delete mask.protection;
    return mask;
  });
}

/** 组件的中文名。 */
export function componentKindLabel(kind) {
  return {
    linear: "线性渐变",
    radial: "径向渐变",
    lasso: "套索",
    brush: "画笔",
    color_range: "颜色范围",
    luminance_range: "亮度范围",
    automatic: "自动选区",
  }[kind] ?? kind;
}

/** 组合运算的中文名。 */
export function blendLabel(blend) {
  return { add: "添加", subtract: "减去", intersect: "相交" }[blend] ?? blend;
}

/** 蒙版列表读数：`#2 天空 · 3 组件 · 开`。 */
export function maskLabel(mask, index) {
  const id = mask?.id ?? index + 1;
  const count = (mask?.components ?? []).length;
  return `#${id} ${mask?.name ?? "蒙版"} · ${count} 项 · ${mask?.enabled === false ? "停用" : "开"}`;
}

// ---- 画笔预设（本机偏好，JSON 序列化） ----

export const DEFAULT_BRUSH = Object.freeze({
  radius: 12,
  hardness: 0.6,
  flow: 1,
  opacity: 1,
  spacing: 0.25,
  smooth: true,
  pressureSize: false,
  pressureFlow: false,
});

const PRESET_KEY = "lumicraft.manualMask.brushPresets.v1";

/** 从 localStorage 读预设（无 DOM 时返回空数组，便于 node 测试）。 */
export function loadBrushPresets(storage) {
  const store = storage ?? (typeof localStorage !== "undefined" ? localStorage : null);
  if (!store) return [];
  try {
    const parsed = JSON.parse(store.getItem(PRESET_KEY) ?? "[]");
    return Array.isArray(parsed) ? parsed : [];
  } catch {
    return [];
  }
}

/** 写预设；名字唯一，重复名字覆盖。 */
export function saveBrushPresets(presets, storage) {
  const store = storage ?? (typeof localStorage !== "undefined" ? localStorage : null);
  if (!store) return presets;
  store.setItem(PRESET_KEY, JSON.stringify(presets));
  return presets;
}

/** 新增或重命名一个预设。 */
export function upsertPreset(presets, name, settings) {
  const list = (presets ?? []).slice();
  const index = list.findIndex((p) => p.name === name);
  const entry = { name, ...DEFAULT_BRUSH, ...settings };
  if (index >= 0) list[index] = entry;
  else list.push(entry);
  return list;
}

export function removePreset(presets, name) {
  return (presets ?? []).filter((p) => p.name !== name);
}

// ---- 单 LUT 作用范围（整张照片 / 同版本蒙版） ----

/** LUT 槽当前作用范围的可读描述。 */
export function lutScopeLabel(lutRef, masks) {
  const id = lutRef?.maskId ?? lutRef?.mask_id;
  if (id == null) return "整张照片";
  const mask = (masks ?? []).find((m) => m.id === id);
  if (!mask) return `蒙版 #${id}（已失联）`;
  return `${mask.name || `蒙版 #${id}`}${mask.enabled === false ? "（停用）" : ""}`;
}

/** 是否整图 LUT（无 mask_id）。旧档无字段即整图。 */
export function isFullImageLut(lutRef) {
  const id = lutRef?.maskId ?? lutRef?.mask_id;
  return id == null;
}

/** 把 LUT 槽切到整图（显式操作）；返回新槽。 */
export function lutToFullImage(lutRef) {
  const next = { ...(lutRef ?? {}) };
  delete next.maskId;
  delete next.mask_id;
  return next;
}

/** 把 LUT 槽限定到蒙版；返回新槽。 */
export function lutToMask(lutRef, maskId) {
  return { ...(lutRef ?? {}), maskId: maskId };
}

/**
 * 三类 LUT 补丁采集结果（审阅 R4）：
 * - skip：参考槽用蒙版 → 跨照片不适用，保留目标；
 * - reset：明确同步「无 LUT」→ 清掉目标槽与范围；
 * - set：全图 LUT → 写入表/解释/强度，作用范围整图。
 */
export function captureLutPatch(kind, lutRef) {
  if (kind === "skip") return { kind: "skip" };
  if (kind === "reset") return { kind: "reset" };
  if (kind === "set" && lutRef) {
    return {
      kind: "set",
      contentSha256: lutRef.contentSha256 ?? lutRef.content_sha256,
      interpretation: lutRef.interpretation,
      strengthPercent: lutRef.strengthPercent ?? lutRef.strength_percent,
      scope: "full",
    };
  }
  return { kind: "skip" };
}

/** 采集参考槽时：整图 LUT 为 set，蒙版 LUT 为 skip（跨照片不适用），无槽为 reset。 */
export function captureLutFromReference(lutRef) {
  if (!lutRef) return captureLutPatch("reset");
  return captureLutPatch(isFullImageLut(lutRef) ? "set" : "skip", lutRef);
}

/** 应用 LUT 补丁前的范围影响预告（确认面板用）。 */
export function lutScopeImpact(patch, targetLut, masks) {
  if (patch.kind === "skip") return "目标 LUT 与范围保持不变";
  if (patch.kind === "reset") return isFullImageLut(targetLut) ? "清除 LUT" : "清除 LUT 及其蒙版范围";
  const before = targetLut ? lutScopeLabel(targetLut, masks) : "无 LUT";
  return `作用范围：${before} → 整张照片`;
}

/**
 * V3-14/2.2：把服务确认出的 auto_* 范围对象挂到一张新命名蒙版，返回新段与新 ID。
 * 只存 object_id/develop_prefix/selection 引用，不复制轮廓；人像与点选物体共用同一入口。
 * 不改传入段，调用方负责提交与选中。
 */
export function attachAutoMask(segment, confirmed, { name, selection, personId = "", targetMaskId, replaceComponentId, blend = "add", rule = "" } = {}) {
  if (!confirmed?.object_id || !selection) return null;
  const seg = segment?.masks ? segment : emptySegment();
  const target = seg.masks.find((mask) => mask.id === targetMaskId);
  if (targetMaskId != null && !target) return null;
  if (target) {
    const existing = target.components.find((component) => component.id === replaceComponentId);
    if (replaceComponentId != null && !existing) return null;
    const id = existing?.id ?? Math.max(0, ...target.components.map((component) => component.id)) + 1;
    const component = automaticComponent(id, confirmed.object_id, confirmed.develop_prefix ?? "", selection, { personId, rule });
    const next = updateMask(seg, target.id, (mask) => {
      if (existing) {
        mask.components = mask.components.map((item) => item.id === id ? { ...item, geometry: component.geometry } : item);
      } else {
        mask.components.push({ ...component, blend });
      }
      return mask;
    });
    return { segment: next, maskId: target.id };
  }
  const maskId = allocateMaskId(seg.masks, 0);
  const mask = createMask(maskId, name || `自动选区 ${maskId}`);
  mask.components = [automaticComponent(1, confirmed.object_id, confirmed.develop_prefix ?? "", selection, {
    personId, rule,
  })];
  return {
    segment: { ...seg, masks: [...(seg.masks ?? []), mask] },
    maskId,
  };
}
