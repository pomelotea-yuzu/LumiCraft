// V3-18/2.6 · 本机命名导出预设（纯逻辑，持久化由调用方注入 storage）。
// 预设只保存成片规格与文件规则；目录、来源清单、版本和重名处置由本次面板确认，不写入。
// 失效配置保留供用户修订并可另存；应用预设只填面板，按当前能力校验（由调用方负责）。

const STORAGE_KEY = "lumicraft.export.presets.v1";

export interface ExportNamingPreset {
  mode: string;
  prefix: string;
  suffix: string;
}

export interface ExportPresetSettings {
  format: string;
  size: string;
  maxEdge: string;
  depth: string;
  color: string;
  background: string;
  quality: number;
  compression: number;
  sharpen: boolean;
  watermark: string;
  privacyKeep: string[];
  naming: ExportNamingPreset;
  customSize?: string;
  height?: string | number;
  upscale?: boolean;
  watermarkCorner?: string;
  watermarkSize?: string | number;
  watermarkOpacity?: string | number;
  [key: string]: unknown;
}

export interface ExportPreset {
  name: string;
  settings: ExportPresetSettings;
}

export interface PresetStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

/** 一份预设的默认规格；字段与面板读取的 buildEncodeOptions 对齐。 */
export const DEFAULT_EXPORT_PRESET: Readonly<ExportPresetSettings> = Object.freeze({
  format: "png",
  size: "original",
  maxEdge: "",
  depth: "eight",
  color: "srgb",
  background: "keepAlpha",
  quality: 92,
  compression: 6,
  sharpen: false,
  watermark: "",
  privacyKeep: [],
  naming: { mode: "original", prefix: "", suffix: "" },
});

function defaultStorage(): PresetStorage | null {
  return typeof localStorage !== "undefined" ? localStorage : null;
}

/** 从存储读预设列表；无存储或坏数据返回空数组，便于 node 测试。 */
export function loadExportPresets(storage?: PresetStorage | null): ExportPreset[] {
  const store = storage ?? defaultStorage();
  if (!store) return [];
  try {
    const parsed: unknown = JSON.parse(store.getItem(STORAGE_KEY) ?? "[]");
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(
      (p): p is ExportPreset =>
        Boolean(p) && typeof (p as ExportPreset).name === "string" && Boolean((p as ExportPreset).settings),
    );
  } catch {
    return [];
  }
}

/** 写回整份预设列表。 */
export function saveExportPresets(presets: readonly ExportPreset[], storage?: PresetStorage | null): readonly ExportPreset[] {
  const store = storage ?? defaultStorage();
  if (!store) return presets;
  try {
    store.setItem(STORAGE_KEY, JSON.stringify(presets));
  } catch {
    // 存储不可用（隐私模式/配额）：仅保留内存态，不影响本次出片。
  }
  return presets;
}

/** 新增或更新一份预设（同名覆盖）。返回新列表。 */
export function upsertExportPreset(
  presets: readonly ExportPreset[] | null | undefined,
  name: string,
  settings?: Partial<ExportPresetSettings> | null,
): ExportPreset[] {
  const list = (presets ?? []).slice();
  const trimmed = String(name ?? "").trim();
  if (!trimmed) return list;
  const entry: ExportPreset = {
    name: trimmed,
    settings: { ...DEFAULT_EXPORT_PRESET, ...(settings ?? {}) },
  };
  const index = list.findIndex((p) => p.name === trimmed);
  if (index >= 0) list[index] = entry;
  else list.push(entry);
  return list;
}

/** 重命名一份预设；目标名已存在时拒绝（返回原列表）。 */
export function renameExportPreset(
  presets: readonly ExportPreset[] | null | undefined,
  from: string,
  to: string,
): readonly ExportPreset[] {
  const target = String(to ?? "").trim();
  const source = presets ?? [];
  if (!target) return source;
  if (source.some((p) => p.name === target)) return source;
  const index = source.findIndex((p) => p.name === from);
  if (index < 0) return source;
  const list = source.slice();
  list[index] = { ...list[index], name: target };
  return list;
}

/** 删除一份预设；不存在时返回原列表。 */
export function removeExportPreset(
  presets: readonly ExportPreset[] | null | undefined,
  name: string,
): ExportPreset[] {
  return (presets ?? []).filter((p) => p.name !== name);
}

/** 取一份预设的规格；不存在返回 null。 */
export function findExportPreset(
  presets: readonly ExportPreset[] | null | undefined,
  name: string,
): ExportPresetSettings | null {
  return (presets ?? []).find((p) => p.name === name)?.settings ?? null;
}

export interface ExportPresetForm {
  format: string;
  size: string;
  maxEdge: string;
  depth: string;
  color: string;
  background: string;
  quality: number;
  compression: number;
  sharpen: boolean;
  watermark: string;
  privacyKeep: string[];
  naming: ExportNamingPreset;
}

/** 把规格投影为面板控件值（应用预设只填面板，不碰目录/来源）。 */
export function presetToForm(settings?: Partial<ExportPresetSettings> | null): ExportPresetForm {
  const s: ExportPresetSettings = { ...DEFAULT_EXPORT_PRESET, ...(settings ?? {}) };
  return {
    format: s.format,
    size: s.size,
    maxEdge: s.maxEdge,
    depth: s.depth,
    color: s.color,
    background: s.background,
    quality: s.quality,
    compression: s.compression,
    sharpen: s.sharpen,
    watermark: s.watermark,
    privacyKeep: [...(s.privacyKeep ?? [])],
    naming: { ...s.naming },
  };
}
