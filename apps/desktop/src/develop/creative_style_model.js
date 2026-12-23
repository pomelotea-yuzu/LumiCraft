// V3-20 · 创意风格的纯数据模型：稳定效果键、调色换序、分项开关/强度/复位、
// 参考匹配逐项采用与光效设置。只处理 JSON 友好的段结构，不含 DOM/IPC 副作用。

export const DEFAULT_COLOR_ORDER = [
  "style.color.lut",
  "style.color.match",
  "style.color.gradient",
  "style.color.duotone",
  "style.color.selective",
  "style.color.split_tone",
  "style.color.film_tone",
];

export const STYLE_TICKS = 1000;
export const STRENGTH_MAX = 100;

export function initialSegment() {
  return {
    version: 1,
    color_order: [...DEFAULT_COLOR_ORDER],
    color: null,
    effects: null,
  };
}

function finiteInt(value, fallback) {
  const n = Number(value);
  return Number.isFinite(n) ? Math.round(n) : fallback;
}

export function clampStrength(value, fallback = 0) {
  return Math.max(0, Math.min(STRENGTH_MAX, finiteInt(value, fallback)));
}

export function clampTicks(value, fallback = 0) {
  return Math.max(0, Math.min(STYLE_TICKS, finiteInt(value, fallback)));
}

// 从已确认段回填，缺省给出初值；只保留认识的字段，避免把草稿态带进权威值。
export function segmentFromConfirmed(confirmed) {
  const base = initialSegment();
  if (!confirmed || typeof confirmed !== "object") return base;
  const order = Array.isArray(confirmed.color_order) ? confirmed.color_order : [];
  base.color_order = isValidOrder(order) ? [...order] : [...DEFAULT_COLOR_ORDER];
  const color = confirmed.color && typeof confirmed.color === "object" ? confirmed.color : null;
  if (color) {
    base.color = {};
    for (const key of ["gradient", "duotone", "selective", "split_tone", "film_tone"]) {
      const item = color[key];
      if (item && typeof item === "object") base.color[key] = normalizeComponent(item);
    }
    if (color.reference_match && typeof color.reference_match === "object") {
      base.color.reference_match = {
        interpretation: finiteInt(color.reference_match.interpretation, 1),
        luminance: normalizeMatch(color.reference_match.luminance),
        hue: normalizeMatch(color.reference_match.hue),
        saturation: normalizeMatch(color.reference_match.saturation),
        protect_neutral: Boolean(color.reference_match.protect_neutral),
        protect_skin_range_id:
          typeof color.reference_match.protect_skin_range_id === "string"
            ? color.reference_match.protect_skin_range_id
            : "",
      };
    }
  }
  const effects = confirmed.effects && typeof confirmed.effects === "object" ? confirmed.effects : null;
  if (effects) {
    base.effects = {};
    for (const key of [
      "fade", "vignette", "spot", "leak", "local_light", "soft_focus", "glow_ext", "grain_size",
    ]) {
      const item = effects[key];
      if (item && typeof item === "object") base.effects[key] = normalizeComponent(item);
    }
  }
  return base;
}

function normalizeComponent(item) {
  const component = item.component && typeof item.component === "object" ? item.component : {};
  return {
    ...item,
    component: {
      enabled: Boolean(component.enabled),
      strength_percent: clampStrength(component.strength_percent, 0),
    },
  };
}

function normalizeMatch(item) {
  if (!item || typeof item !== "object") return null;
  return normalizeComponent(item);
}

export function isValidOrder(order) {
  if (!Array.isArray(order) || order.length !== DEFAULT_COLOR_ORDER.length) return false;
  const counts = new Map();
  for (const key of order) counts.set(key, (counts.get(key) ?? 0) + 1);
  return DEFAULT_COLOR_ORDER.every((key) => counts.get(key) === 1);
}

// 上移/下移一个调色槽。越界或无效顺序原样返回，不改动入参。
export function moveColorStep(order, key, delta) {
  if (!isValidOrder(order)) return [...order];
  const index = order.indexOf(key);
  const target = index + delta;
  if (index < 0 || target < 0 || target >= order.length) return [...order];
  const next = [...order];
  [next[index], next[target]] = [next[target], next[index]];
  return next;
}

// 整段是否中性（无分项），用于 clear 时回落为空段。
export function isSegmentEmpty(segment) {
  if (!segment || typeof segment !== "object") return true;
  const colorEmpty =
    !segment.color ||
    ["gradient", "duotone", "selective", "split_tone", "film_tone", "reference_match"].every(
      (key) => !segment.color[key],
    );
  const effectsEmpty =
    !segment.effects ||
    ["fade", "vignette", "spot", "leak", "local_light", "soft_focus", "glow_ext", "grain_size"].every(
      (key) => !segment.effects[key],
    );
  return colorEmpty && effectsEmpty;
}

// 修改某个调色/光效分量的开关或强度。
export function setComponent(segment, group, key, patch) {
  const next = segmentFromConfirmed(segment);
  const bag = group === "color" ? (next.color ??= {}) : (next.effects ??= {});
  const item = normalizeComponent(bag[key] ?? { component: {} });
  if (patch && "enabled" in patch) item.component.enabled = Boolean(patch.enabled);
  if (patch && "strength_percent" in patch) {
    item.component.strength_percent = clampStrength(patch.strength_percent, item.component.strength_percent);
  }
  bag[key] = item;
  return next;
}

// 复位某分项：关闭但保留建议强度。
export function resetComponent(segment, group, key, suggested = 0) {
  const next = segmentFromConfirmed(segment);
  const bag = group === "color" ? (next.color ??= {}) : (next.effects ??= {});
  bag[key] = normalizeComponent({ component: { enabled: false, strength_percent: suggested } });
  return next;
}

// 采用参考匹配：把分析给出的三项建议合并进已有段，未选项保持原值。
// `selected` 为 { luminance, hue, saturation } 的布尔表。
export function adoptMatch(segment, analysis, selected) {
  const next = segmentFromConfirmed(segment);
  const color = (next.color ??= {});
  const base = color.reference_match ?? {
    interpretation: analysis?.interpretation ?? 1,
    luminance: null, hue: null, saturation: null,
    protect_neutral: false, protect_skin_range_id: "",
  };
  const merged = {
    interpretation: finiteInt(analysis?.interpretation, base.interpretation),
    luminance: base.luminance,
    hue: base.hue,
    saturation: base.saturation,
    protect_neutral: Boolean(base.protect_neutral),
    protect_skin_range_id: base.protect_skin_range_id,
  };
  for (const key of ["luminance", "hue", "saturation"]) {
    if (selected?.[key] && analysis?.[key]) merged[key] = normalizeMatch(analysis[key]);
  }
  color.reference_match = merged;
  return next;
}
