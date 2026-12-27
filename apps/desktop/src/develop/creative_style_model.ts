// V4-14 · 创意风格严格 TS 数据模型：稳定效果键、13 项完整首次参数、换序、
// 分项开关/强度/复位与参考匹配逐项采用。只处理 JSON 兼容的段结构，无 DOM/IPC 副作用。
// 参数字段与 Rust `lumicraft_core::CreativeStyleSegment` 的 serde 定义一一对应。

export interface StyleComponent {
  enabled: boolean;
  strength_percent: number;
}

export interface StyleRange {
  mask_id: string;
}

export interface StyleStop {
  position: number;
  color: [number, number, number];
}

export interface GradientMap {
  component: StyleComponent;
  range: StyleRange;
  stops: StyleStop[];
}

export interface Duotone {
  component: StyleComponent;
  range: StyleRange;
  shadow: [number, number, number];
  highlight: [number, number, number];
  balance: number;
  transition: number;
}

export interface SelectiveColor {
  component: StyleComponent;
  range: StyleRange;
  hue_center: number;
  width: number;
  feather: number;
}

export interface SplitTone {
  component: StyleComponent;
  range: StyleRange;
  shadow_hue: number;
  shadow_sat: number;
  highlight_hue: number;
  highlight_sat: number;
}

export interface MatchComponentSpec {
  component: StyleComponent;
  range: StyleRange;
  protection?: number;
}

export interface LuminancePair {
  input: number;
  output: number;
}

export interface LuminanceMap {
  spec: MatchComponentSpec;
  points: [LuminancePair, LuminancePair, LuminancePair];
}

export interface HueRegion {
  center: number;
  weight: number;
}

export interface HueMap {
  spec: MatchComponentSpec;
  shadow: HueRegion;
  mid: HueRegion;
  high: HueRegion;
}

export interface SaturationMap {
  spec: MatchComponentSpec;
  gain: number;
}

export interface ReferenceMatch {
  interpretation: number;
  luminance?: LuminanceMap | null;
  hue?: HueMap | null;
  saturation?: SaturationMap | null;
  protect_neutral?: boolean;
  protect_skin_range_id?: string;
}

export interface FadeEffect {
  component: StyleComponent;
  range: StyleRange;
}

export interface VignetteEffect {
  component: StyleComponent;
  inner: number;
  outer: number;
}

export interface LightShape {
  center_x: number;
  center_y: number;
  radius_x: number;
  radius_y: number;
  feather: number;
  rotation: number;
}

export interface LightSpot {
  component: StyleComponent;
  color: [number, number, number];
  shape: LightShape;
}

export interface LocalLight {
  component: StyleComponent;
  ev_tenths: number;
  shape: LightShape;
}

export interface SoftFocus {
  component: StyleComponent;
  radius: number;
}

export interface GlowExtension {
  component: StyleComponent;
  threshold: number;
  radius: number;
}

export interface GrainSize {
  component: StyleComponent;
  coarseness: number;
}

export interface ColorGrade {
  gradient?: GradientMap;
  duotone?: Duotone;
  selective?: SelectiveColor;
  split_tone?: SplitTone;
  film_tone?: SplitTone;
  reference_match?: ReferenceMatch;
}

export interface EffectStack {
  fade?: FadeEffect;
  vignette?: VignetteEffect;
  spot?: LightSpot;
  leak?: LightSpot;
  local_light?: LocalLight;
  soft_focus?: SoftFocus;
  glow_ext?: GlowExtension;
  grain_size?: GrainSize;
}

export interface CreativeStyleSegment {
  version: number;
  color_order: string[];
  color: ColorGrade | null;
  effects: EffectStack | null;
}

export type StyleGroup = "color" | "effects";
export type ComponentKey =
  | "gradient" | "duotone" | "selective" | "split_tone" | "film_tone"
  | "fade" | "vignette" | "spot" | "leak" | "local_light"
  | "soft_focus" | "glow_ext" | "grain_size";

export interface EffectDefinition {
  key: ComponentKey;
  group: StyleGroup;
  label: string;
  suggestedStrength: number;
  /** 每次返回一份全新的完整参数，避免分项之间共享可变引用。 */
  create(): unknown;
}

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
export const SUGGESTED_STRENGTH = 35;
// V4-14/7：新建与实际修改创意参数使用 v2（共享邻域 + 扩展接管）；v1 旧段原样保留。
export const CREATIVE_STYLE_SEGMENT_VERSION = 2;

const whole = (): StyleRange => ({ mask_id: "" });
const component = (enabled = false, strength = SUGGESTED_STRENGTH): StyleComponent => ({
  enabled,
  strength_percent: clampStrength(strength, SUGGESTED_STRENGTH),
});
const lightShape = (overrides: Partial<LightShape> = {}): LightShape => ({
  center_x: 500,
  center_y: 500,
  radius_x: 360,
  radius_y: 300,
  feather: 260,
  rotation: 0,
  ...overrides,
});

// 一份分项定义负责显示建议初值、首次实例化与单项复位；强度统一从 35% 起步。
export const EFFECT_DEFINITIONS: readonly EffectDefinition[] = [
  {
    key: "gradient", group: "color", label: "渐变映射", suggestedStrength: SUGGESTED_STRENGTH,
    create: (): GradientMap => ({
      component: component(), range: whole(),
      // 暗靛 → 浅暖色，两端覆盖 0 / 1000，中间插值可辨。
      stops: [
        { position: 0, color: [28, 30, 72] },
        { position: 1000, color: [244, 224, 190] },
      ],
    }),
  },
  {
    key: "duotone", group: "color", label: "双色调", suggestedStrength: SUGGESTED_STRENGTH,
    create: (): Duotone => ({
      component: component(), range: whole(),
      shadow: [26, 32, 68], highlight: [242, 214, 178], balance: 500, transition: 320,
    }),
  },
  {
    key: "selective", group: "color", label: "选择性留色", suggestedStrength: SUGGESTED_STRENGTH,
    create: (): SelectiveColor => ({
      component: component(), range: whole(), hue_center: 0, width: 140, feather: 120,
    }),
  },
  {
    key: "split_tone", group: "color", label: "分区染色", suggestedStrength: SUGGESTED_STRENGTH,
    create: (): SplitTone => ({
      component: component(), range: whole(),
      shadow_hue: 215, shadow_sat: 38, highlight_hue: 38, highlight_sat: 32,
    }),
  },
  {
    key: "film_tone", group: "color", label: "胶片色调", suggestedStrength: SUGGESTED_STRENGTH,
    create: (): SplitTone => ({
      component: component(), range: whole(),
      shadow_hue: 200, shadow_sat: 30, highlight_hue: 42, highlight_sat: 24,
    }),
  },
  {
    key: "fade", group: "effects", label: "褪色", suggestedStrength: SUGGESTED_STRENGTH,
    create: (): FadeEffect => ({ component: component(), range: whole() }),
  },
  {
    key: "vignette", group: "effects", label: "创意暗角", suggestedStrength: SUGGESTED_STRENGTH,
    create: (): VignetteEffect => ({ component: component(), inner: 380, outer: 950 }),
  },
  {
    key: "spot", group: "effects", label: "光斑", suggestedStrength: SUGGESTED_STRENGTH,
    create: (): LightSpot => ({
      component: component(), color: [255, 226, 180],
      shape: lightShape({ center_x: 500, center_y: 440, radius_x: 340, radius_y: 240 }),
    }),
  },
  {
    key: "leak", group: "effects", label: "漏光", suggestedStrength: SUGGESTED_STRENGTH,
    create: (): LightSpot => ({
      component: component(), color: [255, 196, 140],
      shape: lightShape({ center_x: 80, center_y: 500, radius_x: 420, radius_y: 480, feather: 320 }),
    }),
  },
  {
    key: "local_light", group: "effects", label: "局部光照", suggestedStrength: SUGGESTED_STRENGTH,
    create: (): LocalLight => ({
      component: component(), ev_tenths: 40,
      shape: lightShape({ center_x: 500, center_y: 420, radius_x: 360, radius_y: 320 }),
    }),
  },
  {
    key: "soft_focus", group: "effects", label: "柔焦", suggestedStrength: SUGGESTED_STRENGTH,
    create: (): SoftFocus => ({ component: component(), radius: 6 }),
  },
  {
    key: "glow_ext", group: "effects", label: "辉光扩展", suggestedStrength: SUGGESTED_STRENGTH,
    create: (): GlowExtension => ({ component: component(), threshold: 720, radius: 12 }),
  },
  {
    key: "grain_size", group: "effects", label: "颗粒粗细", suggestedStrength: SUGGESTED_STRENGTH,
    create: (): GrainSize => ({ component: component(), coarseness: 3 }),
  },
];

export const EFFECT_BY_KEY: Record<ComponentKey, EffectDefinition> = Object.fromEntries(
  EFFECT_DEFINITIONS.map((def) => [def.key, def]),
) as Record<ComponentKey, EffectDefinition>;

export const COLOR_KEYS: readonly ComponentKey[] = EFFECT_DEFINITIONS
  .filter((def) => def.group === "color")
  .map((def) => def.key);
export const EFFECT_KEYS: readonly ComponentKey[] = EFFECT_DEFINITIONS
  .filter((def) => def.group === "effects")
  .map((def) => def.key);

function finiteInt(value: unknown, fallback: number): number {
  const n = Number(value);
  return Number.isFinite(n) ? Math.round(n) : fallback;
}

export function clampStrength(value: unknown, fallback = 0): number {
  return Math.max(0, Math.min(STRENGTH_MAX, finiteInt(value, fallback)));
}

export function clampTicks(value: unknown, fallback = 0): number {
  return Math.max(0, Math.min(STYLE_TICKS, finiteInt(value, fallback)));
}

export function initialSegment(): CreativeStyleSegment {
  return {
    version: CREATIVE_STYLE_SEGMENT_VERSION,
    color_order: [...DEFAULT_COLOR_ORDER],
    color: null,
    effects: null,
  };
}

export function cloneSegment<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

function normalizeComponent(item: Record<string, unknown>): Record<string, unknown> {
  const raw = item.component && typeof item.component === "object"
    ? (item.component as Record<string, unknown>) : {};
  return {
    ...item,
    component: {
      enabled: Boolean(raw.enabled),
      strength_percent: clampStrength(raw.strength_percent, 0),
    },
  };
}

function normalizeMatch(item: unknown): Record<string, unknown> | null {
  if (!item || typeof item !== "object") return null;
  const record = item as Record<string, unknown>;
  const spec = record.spec && typeof record.spec === "object"
    ? (record.spec as Record<string, unknown>) : {};
  const raw = spec.component && typeof spec.component === "object"
    ? (spec.component as Record<string, unknown>) : {};
  return {
    ...record,
    spec: {
      ...spec,
      component: {
        enabled: Boolean(raw.enabled),
        strength_percent: clampStrength(raw.strength_percent, 0),
      },
    },
  };
}

// 从已确认段回填，完整保留分项参数（含显式 0、范围、色标与形状）；只规范化开关与强度。
export function segmentFromConfirmed(confirmed: unknown): CreativeStyleSegment {
  const base = initialSegment();
  if (!confirmed || typeof confirmed !== "object") return base;
  const src = confirmed as Partial<CreativeStyleSegment>;
  base.version = finiteInt(src.version, CREATIVE_STYLE_SEGMENT_VERSION);
  const order = Array.isArray(src.color_order) ? src.color_order : [];
  base.color_order = isValidOrder(order) ? [...order] : [...DEFAULT_COLOR_ORDER];
  if (src.color && typeof src.color === "object") {
    const color: ColorGrade = {};
    for (const key of COLOR_KEYS) {
      const item = (src.color as Record<string, unknown>)[key];
      if (item && typeof item === "object") {
        (color as Record<string, unknown>)[key] = normalizeComponent(item as Record<string, unknown>);
      }
    }
    const match = src.color.reference_match;
    if (match && typeof match === "object") {
      color.reference_match = {
        interpretation: finiteInt(match.interpretation, 1),
        luminance: normalizeMatch(match.luminance) as unknown as LuminanceMap | null,
        hue: normalizeMatch(match.hue) as unknown as HueMap | null,
        saturation: normalizeMatch(match.saturation) as unknown as SaturationMap | null,
        protect_neutral: Boolean(match.protect_neutral),
        protect_skin_range_id: typeof match.protect_skin_range_id === "string"
          ? match.protect_skin_range_id : "",
      };
    }
    base.color = color;
  }
  if (src.effects && typeof src.effects === "object") {
    const effects: EffectStack = {};
    for (const key of EFFECT_KEYS) {
      const item = (src.effects as Record<string, unknown>)[key];
      if (item && typeof item === "object") {
        (effects as Record<string, unknown>)[key] = normalizeComponent(item as Record<string, unknown>);
      }
    }
    base.effects = effects;
  }
  return base;
}

export function isValidOrder(order: unknown): order is string[] {
  if (!Array.isArray(order) || order.length !== DEFAULT_COLOR_ORDER.length) return false;
  const counts = new Map<string, number>();
  for (const key of order) counts.set(String(key), (counts.get(String(key)) ?? 0) + 1);
  return DEFAULT_COLOR_ORDER.every((key) => counts.get(key) === 1);
}

// 上移/下移一个调色槽。越界或无效顺序原样返回，不改动入参。
export function moveColorStep(order: readonly string[], key: string, delta: number): string[] {
  if (!isValidOrder(order)) return [...DEFAULT_COLOR_ORDER];
  const index = order.indexOf(key);
  const target = index + delta;
  if (index < 0 || target < 0 || target >= order.length) return [...order];
  const next = [...order];
  [next[index], next[target]] = [next[target], next[index]];
  return next;
}

// 整段是否中性（无分项），用于 clear 时回落为空段。
export function isSegmentEmpty(segment: unknown): boolean {
  if (!segment || typeof segment !== "object") return true;
  const seg = segment as CreativeStyleSegment;
  const colorEmpty = !seg.color
    || (COLOR_KEYS.every((key) => !(seg.color as Record<string, unknown>)[key]) && !seg.color.reference_match);
  const effectsEmpty = !seg.effects
    || EFFECT_KEYS.every((key) => !(seg.effects as Record<string, unknown>)[key]);
  return colorEmpty && effectsEmpty;
}

export function definitionOf(group: StyleGroup, key: ComponentKey): EffectDefinition {
  const def = EFFECT_BY_KEY[key];
  if (!def || def.group !== group) throw new Error(`creativeStyle.unknown_component (${group}.${key})`);
  return def;
}

// 从空白构造某一分项首次启用所需的完整参数；已存在的分项沿用保存值（含显式 0）。
export function createComponent(
  segment: CreativeStyleSegment,
  group: StyleGroup,
  key: ComponentKey,
  enabled: boolean,
  strength = SUGGESTED_STRENGTH,
): CreativeStyleSegment {
  const next = segmentFromConfirmed(segment);
  const bag = group === "color" ? (next.color ??= {}) : (next.effects ??= {});
  const record = bag as Record<string, unknown>;
  const existing = record[key];
  const item = existing && typeof existing === "object"
    ? normalizeComponent(existing as Record<string, unknown>)
    : normalizeComponent(definitionOf(group, key).create() as Record<string, unknown>);
  const comp = item.component as StyleComponent;
  comp.enabled = enabled;
  if (enabled) comp.strength_percent = clampStrength(strength, SUGGESTED_STRENGTH);
  record[key] = item;
  return next;
}

// 修改某个调色/光效分量的开关或强度，不触碰其余参数与其他分项。
export function setComponent(
  segment: CreativeStyleSegment,
  group: StyleGroup,
  key: ComponentKey,
  patch: Partial<StyleComponent>,
): CreativeStyleSegment {
  const next = segmentFromConfirmed(segment);
  const bag = group === "color" ? (next.color ??= {}) : (next.effects ??= {});
  const record = bag as Record<string, unknown>;
  const existing = record[key];
  const item = existing && typeof existing === "object"
    ? normalizeComponent(existing as Record<string, unknown>)
    : normalizeComponent(definitionOf(group, key).create() as Record<string, unknown>);
  const comp = item.component as StyleComponent;
  if (patch && "enabled" in patch && patch.enabled !== undefined) {
    comp.enabled = Boolean(patch.enabled);
  }
  if (patch && "strength_percent" in patch && patch.strength_percent !== undefined) {
    comp.strength_percent = clampStrength(patch.strength_percent, comp.strength_percent);
  }
  record[key] = item;
  return next;
}

// 复位某分项：关闭并恢复建议初值与建议强度（可撤销）。
export function resetComponent(
  segment: CreativeStyleSegment,
  group: StyleGroup,
  key: ComponentKey,
  suggested = definitionOf(group, key).suggestedStrength,
): CreativeStyleSegment {
  const next = segmentFromConfirmed(segment);
  const bag = group === "color" ? (next.color ??= {}) : (next.effects ??= {});
  (bag as Record<string, unknown>)[key] = normalizeComponent({
    ...(definitionOf(group, key).create() as Record<string, unknown>),
    component: { enabled: false, strength_percent: clampStrength(suggested, SUGGESTED_STRENGTH) },
  });
  return next;
}

// 采用参考匹配：把分析给出的三项建议合并进已有段，未选项保持原值。
export function adoptMatch(
  segment: CreativeStyleSegment,
  analysis: Record<string, unknown> | null | undefined,
  selected: Record<string, boolean> | null | undefined,
): CreativeStyleSegment {
  const next = segmentFromConfirmed(segment);
  const color = (next.color ??= {});
  const base = color.reference_match ?? {
    interpretation: finiteInt(analysis?.interpretation, 1),
    luminance: null, hue: null, saturation: null,
    protect_neutral: false, protect_skin_range_id: "",
  };
  const merged: ReferenceMatch = {
    interpretation: finiteInt(analysis?.interpretation, base.interpretation),
    luminance: base.luminance,
    hue: base.hue,
    saturation: base.saturation,
    protect_neutral: Boolean(base.protect_neutral),
    protect_skin_range_id: base.protect_skin_range_id,
  };
  for (const key of ["luminance", "hue", "saturation"] as const) {
    if (selected?.[key] && analysis?.[key]) {
      (merged as unknown as Record<string, unknown>)[key] = normalizeMatch(analysis[key]);
    }
  }
  color.reference_match = merged;
  return next;
}
