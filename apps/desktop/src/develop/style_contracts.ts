// V4-13 · 风格目录、导入报告与有序 LUT 栈的纯逻辑契约（严格 TS）。

export interface StyleCatalogEntry {
  id: string;
  kind: string;
  resourceId: string;
  name: string;
  originalName: string;
  categories: string[];
  favorite: boolean;
  shortDigest: string;
  digest: string;
  patchId: string;
  usable: boolean;
  reason: string | null;
  defaultKeys: string[];
  missingValues: boolean;
  partial: boolean;
}

export interface StyleCatalogPage {
  total: number;
  offset: number;
  limit: number;
  entries: StyleCatalogEntry[];
  categories: string[];
  favoriteCount: number;
}

export interface ReportRow {
  sourceKey: string;
  compatibility: string;
  targetKey: string | null;
  reason: string | null;
  selectedByDefault: boolean;
  value: number | null;
}

export interface StackEntryModel {
  id: number;
  contentSha256: string;
  shortDigest: string;
  displayName: string;
  interpretation: string;
  strengthPercent: number;
  enabled: boolean;
  maskId: number | null;
  effective: boolean;
  available: boolean | null;
}

export interface StackView {
  entries: Array<{
    id: number;
    contentSha256: string;
    shortDigest: string;
    displayName: string;
    interpretation: string;
    strengthPercent: number;
    enabled: boolean;
    maskId: number | null;
    effective: boolean;
    available: boolean | null;
  }>;
  legacy: boolean;
  recovery: boolean;
  colorAnchor: number;
  colorOrder: string[];
}

export interface ImportRow {
  label: string;
  kind: string;
  status: string;
  reason: string;
  resourceId: string;
  displayName: string;
  shortDigest: string;
  usable: boolean;
  reports: ReportRow[];
}

export interface ImportStatus {
  jobId: number;
  phase: string;
  total: number;
  processed: number;
  rows: ImportRow[];
  warnings: Array<{ label: string; reason: string }>;
  stopped: boolean;
  archiveSwitched: boolean;
}

export const LUT_INTERPRETATIONS: Array<{ value: string; label: string }> = [
  { value: "style.lut.srgb.v1", label: "sRGB 色域 · sRGB 曲线 · 0–1" },
  { value: "style.lut.srgb_linear.v1", label: "sRGB 色域 · 线性" },
  { value: "style.lut.p3_srgb.v1", label: "Display P3 色域 · sRGB 曲线" },
];

const KEY_LABELS: Record<string, string> = {
  "exposure.ev": "曝光",
  "color.temperature": "色温",
  "color.tint": "色调",
  "tone.brightness": "明暗",
  "tone.highlights": "高光",
  "tone.shadows": "阴影",
  "tone.whites": "白色色阶",
  "tone.blacks": "黑色色阶",
  "tone.contrast": "对比度",
  "color.vibrance": "自然饱和度",
  "color.saturation": "饱和度",
  "detail.texture": "纹理",
  "detail.clarity": "清晰度",
  "detail.dehaze": "去雾",
  "detail.sharpen": "锐化",
  "detail.denoise": "降噪",
};

export function keyLabel(key: string | null, fallback = ""): string {
  if (!key) return fallback;
  return KEY_LABELS[key] ?? (fallback || key);
}

export function reportSelectedByDefault(reports: ReportRow[]): string[] {
  const keys: string[] = [];
  for (const row of reports) {
    if (row.selectedByDefault && row.targetKey && !keys.includes(row.targetKey)) {
      keys.push(row.targetKey);
    }
  }
  return keys;
}

export interface ReportChoice {
  key: string;
  label: string;
  compatibility: string;
  value: number | null;
  defaultSelected: boolean;
  disabled: boolean;
  hint: string;
}

/** 预设报告 → 可选项目：近似项默认不选；缺值的旧条目提示重导原文件。 */
export function reportChoices(reports: ReportRow[]): ReportChoice[] {
  const out: ReportChoice[] = [];
  const seen = new Set<string>();
  for (const row of reports) {
    if (row.compatibility === "unsupported" || !row.targetKey) continue;
    if (seen.has(row.targetKey)) continue;
    seen.add(row.targetKey);
    const approximate = row.compatibility === "approximate";
    const missing = row.value == null;
    const label = keyLabel(row.targetKey, row.sourceKey);
    out.push({
      key: row.targetKey,
      label,
      compatibility: row.compatibility,
      value: row.value,
      defaultSelected: row.selectedByDefault && !missing,
      disabled: missing,
      hint: missing
        ? "旧导入缺少这一项的转换值，请重导原文件"
        : approximate
          ? "近似换算，需主动选用"
          : "",
    });
  }
  return out;
}

export function importReasonText(code: string): string {
  const map: Record<string, string> = {
    "cube.binary_content": "不是标准 .cube 文本（像压缩或加密的容器），请从原应用导出标准 .cube",
    "cube.invalid_encoding": "文件编码无法识别（只支持 UTF-8 文本，不支持 UTF-16）",
    "cube.line_too_long": "单行超出长度上限",
    "cube.file_too_large": "文件超出 32 MiB 上限",
    "cube.unknown_directive": "含无法识别的 .cube 指令",
    "cube.duplicate_header": "头部字段重复",
    "cube.header_after_sample": "头部字段出现在样点之后",
    "cube.missing_size": "缺少 LUT_3D_SIZE",
    "cube.invalid_size": "LUT_3D_SIZE 需在 2–65 之间",
    "cube.unsupported_table": "不支持 1D 或混合表",
    "cube.incomplete_domain": "DOMAIN_MIN / DOMAIN_MAX 只出现一半",
    "cube.mixed_domain": "域声明混用两种写法",
    "cube.unsupported_domain": "只支持 0–1 单位域",
    "cube.invalid_sample": "样点不是三个有限数字",
    "cube.sample_count_mismatch": "样点行数与表尺寸不符",
    "cube.read_failed": "文件无法读取",
    "preset.unreadable": "预设文件无法读取",
    "preset.too_large": "预设文件超出 256 KiB 上限",
    "preset.bad_syntax": "预设语法无法解析",
    "preset.unsupported_type": "不支持的预设文件类型",
    "preset.missing_identity": "缺少可识别的预设身份",
    "preset.per_photo": "逐片 XMP 属于单张照片调整，不是可复用的显影预设",
    "preset.no_usable_items": "没有任何可转换的调整项",
    "preset.dtd": "包含禁止的 DTD 声明",
    "preset.line": "单行超出长度上限",
    "preset.depth": "嵌套层级过深",
    "preset.fields": "字段数量超出上限",
    "preset.string": "字符串超出长度上限",
    "preset.type": "字段类型不支持",
    "preset.identity": "身份字段不完整",
    "style.import.unreadable": "文件无法读取",
    "style.import.unreadable_dir": "子目录无法读取，已跳过",
    "style.import.symlink": "符号链接已跳过",
    "style.import.unsupported_file": "不支持的文件类型",
    "style.preset_name_race": "同名条目创建冲突，请重试",
    "style.lut.missing": "本机 LUT 资源缺失",
    "service.budget": "当前预算不足，请稍后重试",
    "service.external.lut_library_unavailable": "档库未就绪",
  };
  if (map[code]) return map[code];
  if (code.startsWith("service.budget")) return "预算不足，请稍后重试";
  if (code.startsWith("service.cube.")) {
    const inner = code.slice("service.cube.".length);
    return map[inner] ?? map[`cube.${inner}`] ?? "LUT 文件无法读取";
  }
  return code || "未知原因";
}

export function importStatusLabel(status: string): string {
  switch (status) {
    case "imported":
      return "可用";
    case "duplicate":
      return "重复";
    case "partial":
      return "部分兼容";
    case "failed":
      return "失败";
    case "skipped":
      return "已跳过";
    case "pending":
      return "等待中";
    default:
      return status;
  }
}

export function stackEntryFromView(view: StackView["entries"][number]): StackEntryModel {
  return {
    id: view.id,
    contentSha256: view.contentSha256,
    shortDigest: view.shortDigest,
    displayName: view.displayName,
    interpretation: view.interpretation,
    strengthPercent: view.strengthPercent,
    enabled: view.enabled,
    maskId: view.maskId,
    effective: view.effective,
    available: view.available,
  };
}

export function stackViewEntries(view: StackView): StackEntryModel[] {
  return (view.entries ?? []).map(stackEntryFromView);
}

/** 构造发给服务的有序栈段（snake_case 字段与 Rust 段结构一致）；空段返回 null。 */
export function stackSegmentPayload(
  entries: StackEntryModel[],
): { version: number; entries: Array<Record<string, unknown>> } | null {
  if (!entries.length) return null;
  return {
    version: 1,
    entries: entries.map((entry) => {
      const payload: Record<string, unknown> = {
        id: entry.id,
        content_sha256: entry.contentSha256,
        interpretation: entry.interpretation,
        strength_percent: entry.strengthPercent,
        enabled: entry.enabled,
      };
      if (entry.maskId != null) payload.mask_id = entry.maskId;
      return payload;
    }),
  };
}

export function nextStackEntryId(entries: StackEntryModel[]): number {
  return entries.reduce((max, entry) => Math.max(max, entry.id), 0) + 1;
}

export function appendStackEntry(
  entries: StackEntryModel[],
  add: { digest: string; shortDigest: string; displayName: string; interpretation: string; strengthPercent: number },
): StackEntryModel[] {
  const id = nextStackEntryId(entries);
  return [
    ...entries,
    {
      id,
      contentSha256: add.digest,
      shortDigest: add.shortDigest,
      displayName: add.displayName,
      interpretation: add.interpretation,
      strengthPercent: add.strengthPercent,
      enabled: true,
      maskId: null,
      effective: add.strengthPercent > 0,
      available: null,
    },
  ];
}

export function replaceStackEntryTable(
  entries: StackEntryModel[],
  id: number,
  replacement: { digest: string; shortDigest: string; displayName: string; interpretation: string; strengthPercent: number },
): StackEntryModel[] {
  return entries.map((entry) =>
    entry.id === id
      ? {
          ...entry,
          contentSha256: replacement.digest,
          shortDigest: replacement.shortDigest,
          displayName: replacement.displayName,
          interpretation: replacement.interpretation,
          strengthPercent: replacement.strengthPercent,
          effective: entry.enabled && replacement.strengthPercent > 0,
        }
      : entry,
  );
}

function recompute(entry: StackEntryModel): StackEntryModel {
  return { ...entry, effective: entry.enabled && entry.strengthPercent > 0 };
}

export function setEntryEnabled(entries: StackEntryModel[], id: number, enabled: boolean): StackEntryModel[] {
  return entries.map((entry) => (entry.id === id ? recompute({ ...entry, enabled }) : entry));
}

export function setEntryStrength(entries: StackEntryModel[], id: number, strengthPercent: number): StackEntryModel[] {
  const clamped = Math.max(0, Math.min(100, Math.round(strengthPercent)));
  return entries.map((entry) => (entry.id === id ? recompute({ ...entry, strengthPercent: clamped }) : entry));
}

export function setEntryInterpretation(entries: StackEntryModel[], id: number, interpretation: string): StackEntryModel[] {
  if (!LUT_INTERPRETATIONS.some((item) => item.value === interpretation)) return entries;
  return entries.map((entry) => (entry.id === id ? { ...entry, interpretation } : entry));
}

export function setEntryMask(entries: StackEntryModel[], id: number, maskId: number | null): StackEntryModel[] {
  return entries.map((entry) => (entry.id === id ? { ...entry, maskId } : entry));
}

export function moveStackEntry(entries: StackEntryModel[], id: number, delta: number): StackEntryModel[] {
  const index = entries.findIndex((entry) => entry.id === id);
  const target = index + delta;
  if (index < 0 || target < 0 || target >= entries.length) return entries;
  const next = entries.slice();
  const [item] = next.splice(index, 1);
  next.splice(target, 0, item);
  return next;
}

export function removeStackEntry(entries: StackEntryModel[], id: number): StackEntryModel[] {
  return entries.filter((entry) => entry.id !== id);
}
