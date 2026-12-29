// V3-08 · 光色段的纯逻辑：从候选文档读控件值、生成补丁值。
// 与 Rust light_color.rs 同口径：整数刻度、snake_case 字段、组开关默认全开。
// 本模块不碰 DOM、不发 IPC，只做可单测的数据变换。

export const GROUP_KEYS = [
  "base_tone",
  "vibrance_saturation",
  "curves",
  "split",
  "grading",
  "texture",
];

export const ZONE_KEYS = ["total", "shadows", "midtones", "highlights"];
export const AXIS_KEYS = ["hue_shift", "saturation", "lightness"];
export const HUE_BANDS = ["red", "orange", "yellow", "green", "cyan", "blue", "purple", "magenta"];

const AXIS_ZERO = Object.freeze({ hue_shift: 0, saturation: 0, lightness: 0 });

/** 段是否存在（中性文档视为无段）。 */
export function hasSegment(document) {
  return Boolean(document?.light_color);
}

/** 组是否启用：无段时全部启用。 */
export function groupEnabled(document, group) {
  const seg = document?.light_color;
  if (!seg) return true;
  return seg.groups?.[group] !== false;
}

/** 明度曲线控制点：无段/无曲线返回 null（编辑器回单位线）。 */
export function lumaPoints(document) {
  const points = document?.light_color?.luma_curve?.points;
  return Array.isArray(points) && points.length >= 2 ? points : null;
}

/** 分级某区三轴；无值返回全零。 */
export function gradingZone(document, zone) {
  return { ...AXIS_ZERO, ...(document?.light_color?.grading?.[zone] ?? {}) };
}

/** 分级平衡/混合（千分之一）。 */
export function gradingBalance(document) {
  return document?.light_color?.grading?.balance_milli ?? 0;
}

export function gradingMix(document) {
  return document?.light_color?.grading?.mix_milli ?? 500;
}

/** 自定义分色参数；无段返回全零（默认无效果）。 */
export function splitParams(document) {
  return {
    center_hue_deg: 0,
    width_deg: 0,
    softness_deg: 0,
    ...AXIS_ZERO,
    ...(document?.light_color?.split ?? {}),
  };
}

/** 黑白是否开启。 */
export function monoEnabled(document) {
  return Boolean(document?.light_color?.monochrome?.enabled);
}

/** 黑白八色域权重；无段返回全零。 */
export function monoWeights(document) {
  const weights = document?.light_color?.monochrome?.weights;
  return Array.isArray(weights) && weights.length === 8 ? [...weights] : Array(8).fill(0);
}

/** 一段是否整体中性（无有效编辑）。与 Rust is_neutral 同口径。 */
export function segmentIsNeutral(seg) {
  if (!seg) return true;
  if (seg.groups && GROUP_KEYS.some((key) => seg.groups[key] === false)) return false;
  const luma = seg.luma_curve?.points;
  if (Array.isArray(luma) && !(luma.length === 2 && luma[0].x === 0 && luma[0].y === 0 && luma[1].x === 4096 && luma[1].y === 4096)) {
    return false;
  }
  const split = seg.split;
  if (split && AXIS_KEYS.some((key) => (split[key] ?? 0) !== 0)) return false;
  const grading = seg.grading;
  if (grading) {
    if (ZONE_KEYS.some((zone) => AXIS_KEYS.some((key) => (grading[zone]?.[key] ?? 0) !== 0))) return false;
    if ((grading.balance_milli ?? 0) !== 0 || (grading.mix_milli ?? 500) !== 500) return false;
  }
  const mono = seg.monochrome;
  if (mono?.enabled || (mono?.weights ?? []).some((w) => w !== 0)) return false;
  return true;
}

/** 把候选文档的段归一（去空子段）；用于避免提交无意义的中性段。 */
export function normalizeSegment(seg) {
  if (!seg || segmentIsNeutral(seg)) return null;
  // 与 Rust LightColorSegment.version 对齐：缺版本会被服务端判为 malformed 并拒绝整段补丁。
  const out = { version: 1, ...seg };
  if (out.luma_curve) {
    const pts = out.luma_curve.points;
    if (Array.isArray(pts) && pts.length === 2 && pts[0].x === 0 && pts[0].y === 0 && pts[1].x === 4096 && pts[1].y === 4096) {
      delete out.luma_curve;
    }
  }
  return out;
}

/** 生成"设置某组开关"的段补丁（保留其余字段）。 */
export function withGroup(document, group, enabled) {
  const seg = { ...(document?.light_color ?? {}) };
  seg.groups = { ...(seg.groups ?? {}) };
  for (const key of GROUP_KEYS) if (seg.groups[key] === undefined) seg.groups[key] = true;
  seg.groups[group] = enabled;
  return normalizeSegment(seg);
}

/** 生成"设置分级某区某轴"的段补丁。 */
export function withGradingAxis(document, zone, axis, value) {
  const seg = { ...(document?.light_color ?? {}) };
  const grading = { ...(seg.grading ?? {}) };
  grading[zone] = { ...AXIS_ZERO, ...(grading[zone] ?? {}), [axis]: value };
  seg.grading = grading;
  return normalizeSegment(seg);
}

/** 生成"设置分级平衡/混合"的段补丁。 */
export function withGradingField(document, field, value) {
  const seg = { ...(document?.light_color ?? {}) };
  seg.grading = { ...(seg.grading ?? {}), [field]: value };
  return normalizeSegment(seg);
}

/** 生成"设置分色某字段"的段补丁。 */
export function withSplitField(document, field, value) {
  const seg = { ...(document?.light_color ?? {}) };
  seg.split = { ...splitParams(document), [field]: value };
  return normalizeSegment(seg);
}

/** 一次写入整个分色候选（中心/宽度/过渡 + 当前三轴），采用时一步确认。 */
export function withSplitFields(document, fields) {
  const seg = { ...(document?.light_color ?? {}) };
  seg.split = { ...splitParams(document), ...fields };
  return normalizeSegment(seg);
}

/** 生成"设置明度曲线"的段补丁。points 为 null 表示移除曲线；interpolation 可带 "smooth"。 */
export function withLumaCurve(document, points, interpolation = null) {
  const seg = { ...(document?.light_color ?? {}) };
  if (points === null) {
    delete seg.luma_curve;
  } else {
    seg.luma_curve = interpolation === "smooth" ? { points, interpolation: "smooth" } : { points };
  }
  return normalizeSegment(seg);
}

/** 生成"设置黑白开关"的段补丁。 */
export function withMonoEnabled(document, enabled) {
  const seg = { ...(document?.light_color ?? {}) };
  seg.monochrome = { ...(seg.monochrome ?? {}), enabled };
  if (!seg.monochrome.weights) seg.monochrome.weights = Array(8).fill(0);
  return normalizeSegment(seg);
}

/** 生成"设置黑白某色域权重"的段补丁。 */
export function withMonoWeight(document, index, value) {
  const seg = { ...(document?.light_color ?? {}) };
  const mono = { ...(seg.monochrome ?? {}) };
  mono.weights = monoWeights(document);
  mono.weights[index] = value;
  seg.monochrome = mono;
  return normalizeSegment(seg);
}

/** 整组重置：只清目标子段到默认，其余组与开关保留（审阅 §1 组内重置）。 */
export function resetGroup(document, group) {
  const seg = { ...(document?.light_color ?? {}) };
  if (group === "grading") delete seg.grading;
  else if (group === "split") delete seg.split;
  else if (group === "mono") {
    // 黑白重置只清灰度权重，保留开关（开关另有独立控件）。
    seg.monochrome = { ...(seg.monochrome ?? {}), weights: Array(8).fill(0) };
  }
  return normalizeSegment(seg);
}
