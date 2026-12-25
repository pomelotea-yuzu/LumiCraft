// V4-12/3 · 逐片显影摘要与文件详情投影（严格 TS，纯函数）。
// 输入是打开回执里的 developInfo 与当前确认文档；输出驱动「显影」摘要与「文件与色彩」详情。
// 能力与原因未知时按契约标明「未知」；只有服务实际给出可用的独立能力才给出可调控件。

export type WbBasis = "as_shot" | "estimated";
export type LensCorrectionBasis =
  | "independent"
  | "systemLinked"
  | "alreadyApplied"
  | "missingData"
  | "unknown";

export interface DevelopShootingView {
  exposureSeconds?: number | null;
  fNumber?: number | null;
  iso?: number | null;
  focalLengthMm?: number | null;
}

export interface DevelopInfoView {
  decoder?: string | null;
  wbBasis?: string | null;
  neutralTemperatureK?: number | null;
  highlightRecoverySupported?: boolean | null;
  luminanceDenoiseSupported?: boolean | null;
  colorDenoiseSupported?: boolean | null;
  sharpenSupported?: boolean | null;
  lensCorrectionSupported?: boolean | null;
  lensCorrectionBasis?: string | null;
  lateralCaSupported?: boolean | null;
  highlightRecoveryDefault?: boolean | null;
  luminanceDenoiseDefault?: number | null;
  colorDenoiseDefault?: number | null;
  sharpenDefault?: number | null;
  camera?: string | null;
  lensModel?: string | null;
  shooting?: DevelopShootingView | null;
}

export interface DevelopDocView {
  raw_develop?: RawDevelopDocView | null;
  rawDevelop?: RawDevelopDocView | null;
  global?: Record<string, number> | null;
}

export interface RawDevelopDocView {
  overrides?: Record<string, number | boolean | null> | null;
  lens?: Record<string, number | boolean | null> | null;
}

export interface DevelopItemView {
  key: string;
  label: string;
  kind: "toggle" | "slider";
  supported: boolean;
  initial: number | boolean;
  limit: string | null;
  note: string | null;
}

export interface DevelopSummaryView {
  decoder: string;
  wb: { basis: WbBasis; label: string; temperatureK: number; entry: string };
  style: string;
  base: DevelopItemView[];
  lens: DevelopItemView[];
  lensBasis: { code: LensCorrectionBasis; label: string; note: string };
  lateralCa: { supported: boolean; limit: string | null };
  baseSummary: string;
  extra: { items: Array<{ key: string; label: string; value: number }>; summary: string };
  limits: string[];
}

export interface DetailRow {
  label: string;
  value: string;
}

const LENS_BASIS_ALIASES: Record<string, LensCorrectionBasis> = {
  independent: "independent",
  systemLinked: "systemLinked",
  system_linked: "systemLinked",
  alreadyApplied: "alreadyApplied",
  already_applied: "alreadyApplied",
  missingData: "missingData",
  no_data: "missingData",
  unknown: "unknown",
};

export function normalizeLensBasis(value?: string | null): LensCorrectionBasis {
  if (!value) return "unknown";
  return LENS_BASIS_ALIASES[value] ?? "unknown";
}

const LENS_BASIS_LABEL: Record<LensCorrectionBasis, string> = {
  independent: "独立校正",
  systemLinked: "系统联动校正",
  alreadyApplied: "已处理（不重复施加）",
  missingData: "缺少校正依据",
  unknown: "未知（证据不足）",
};

const LENS_BASIS_NOTE: Record<LensCorrectionBasis, string> = {
  independent: "可独立应用的镜头校正",
  systemLinked: "与系统其它校正联动，改动会同时影响关联校正",
  alreadyApplied: "文件或解码器已施加校正，不重复施加",
  missingData: "缺少可靠的镜头校正数据",
  unknown: "仅确认解码器能力位，校正依据未知",
};

const LATERAL_CA_LIMIT = "缺少可靠的分通道色差数据，未启用自动校正";

const EXTRA_LABELS: ReadonlyArray<[string, string]> = [
  ["detail.sharpen", "额外锐化"],
  ["detail.denoise", "额外降噪"],
  ["detail.texture", "纹理"],
  ["detail.clarity", "清晰度"],
  ["detail.dehaze", "去雾"],
];

const OVERRIDE_FIELDS: Record<string, string> = {
  highlightRecovery: "highlight_recovery",
  luminanceDenoise: "luminance_denoise",
  colorDenoise: "color_denoise",
  sharpen: "sharpen",
};
const LENS_FIELDS: Record<string, string> = {
  distortionCorrection: "distortion_correction",
  lateralCa: "lateral_ca",
  vignette: "vignette",
  defringe: "defringe",
};

function wireField(
  record: Record<string, number | boolean | null> | null | undefined,
  camel: string,
  snake: string,
): number | boolean | null | undefined {
  if (!record) return undefined;
  if (record[camel] !== undefined) return record[camel];
  return record[snake];
}

export function lensBasisLabel(value?: string | null): string {
  return LENS_BASIS_LABEL[normalizeLensBasis(value)];
}

function num(value: unknown, fallback = 0): number {
  const n = Number(value);
  return Number.isFinite(n) ? n : fallback;
}

function formatShooting(shooting?: DevelopShootingView | null): string {
  if (!shooting) return "未知";
  const parts: string[] = [];
  const exposure = Number(shooting.exposureSeconds);
  if (Number.isFinite(exposure) && exposure > 0) {
    if (exposure >= 1) parts.push(`${Math.round(exposure * 10) / 10} s`);
    else parts.push(`1/${Math.round(1 / exposure)} s`);
  }
  const aperture = Number(shooting.fNumber);
  if (Number.isFinite(aperture) && aperture > 0) {
    parts.push(`f/${Math.round(aperture * 10) / 10}`);
  }
  const iso = Number(shooting.iso);
  if (Number.isFinite(iso) && iso > 0) parts.push(`ISO ${Math.round(iso)}`);
  const focal = Number(shooting.focalLengthMm);
  if (Number.isFinite(focal) && focal > 0) {
    parts.push(`${Math.round(focal * 10) / 10} mm`);
  }
  return parts.length ? parts.join(" · ") : "未知";
}

function extraDetail(document?: DevelopDocView | null): DevelopSummaryView["extra"] {
  const global = document?.global ?? {};
  const items: Array<{ key: string; label: string; value: number }> = [];
  for (const [key, label] of EXTRA_LABELS) {
    const value = Number(global[key]);
    if (Number.isFinite(value) && Math.abs(value) > 1e-9) items.push({ key, label, value });
  }
  const summary = items.length
    ? items.map((item) => `${item.label} ${Math.round(item.value * 100) / 100}`).join(" · ")
    : "未启用（可在光色中调整）";
  return { items, summary };
}

/** 逐片显影摘要；普通图（无 developInfo）返回 null。 */
export function developSummary(
  info?: DevelopInfoView | null,
  document?: DevelopDocView | null,
): DevelopSummaryView | null {
  if (!info || typeof info !== "object") return null;
  const segment = document?.raw_develop ?? document?.rawDevelop ?? null;
  const overrides = segment?.overrides ?? {};
  const lensValues = segment?.lens ?? {};
  const basis = normalizeLensBasis(info.lensCorrectionBasis);
  const basisLabel = LENS_BASIS_LABEL[basis];
  const wbBasis: WbBasis = info.wbBasis === "as_shot" ? "as_shot" : "estimated";
  const temperatureK = Math.max(0, Math.round(num(info.neutralTemperatureK)));

  const limits: string[] = [];
  const knob = (
    key: string,
    label: string,
    kind: "toggle" | "slider",
    supported: boolean,
    fallback: number | boolean,
    limit: string | null,
  ): DevelopItemView => {
    const override = wireField(overrides, key, OVERRIDE_FIELDS[key] ?? key);
    const initial = override === undefined || override === null ? fallback : override;
    if (!supported && limit) limits.push(limit);
    return {
      key, label, kind, supported, initial: kind === "toggle" ? Boolean(initial) : num(initial),
      limit: supported ? null : limit, note: null,
    };
  };

  const base: DevelopItemView[] = [
    knob(
      "highlightRecovery", "高光恢复", "toggle",
      info.highlightRecoverySupported === true,
      info.highlightRecoveryDefault === true,
      "当前解码器不支持单独控制高光恢复",
    ),
    knob(
      "luminanceDenoise", "亮度降噪", "slider",
      info.luminanceDenoiseSupported === true,
      num(info.luminanceDenoiseDefault),
      "当前解码器不允许单独调节亮度降噪",
    ),
    knob(
      "colorDenoise", "彩色降噪", "slider",
      info.colorDenoiseSupported === true,
      num(info.colorDenoiseDefault),
      "当前解码器不允许单独调节彩色降噪",
    ),
    knob(
      "sharpen", "基础锐化", "slider",
      info.sharpenSupported === true,
      num(info.sharpenDefault),
      "当前解码器不允许单独调节基础锐化",
    ),
  ];

  let distortionSupported = info.lensCorrectionSupported === true;
  let distortionLimit: string | null = null;
  if (basis === "alreadyApplied") {
    distortionSupported = false;
    distortionLimit = "镜头校正已处理，不重复施加";
  } else if (basis === "missingData") {
    distortionSupported = false;
    distortionLimit = "缺少可靠的镜头校正数据，此项不可用";
  } else if (!distortionSupported) {
    distortionLimit = "当前解码器未提供镜头校正（原因未知）";
  }
  const distortionNote = distortionSupported ? LENS_BASIS_NOTE[basis] : null;
  if (!distortionSupported && distortionLimit) limits.push(distortionLimit);

  const lensItem = (
    key: string,
    label: string,
    kind: "toggle" | "slider",
    supported: boolean,
    fallback: number | boolean,
    limit: string | null,
    note: string | null,
  ): DevelopItemView => {
    const override = wireField(lensValues, key, LENS_FIELDS[key] ?? key);
    const initial = override === undefined || override === null ? fallback : override;
    return {
      key, label, kind, supported,
      initial: kind === "toggle" ? Boolean(initial) : num(initial),
      limit: supported ? null : limit, note,
    };
  };

  const lateralSupported = info.lateralCaSupported === true;
  const lens: DevelopItemView[] = [
    lensItem(
      "distortionCorrection", "畸变校正", "toggle",
      distortionSupported, false, distortionLimit, distortionNote,
    ),
    lensItem(
      "lateralCa", "横向色差", "toggle",
      lateralSupported, false, lateralSupported ? null : LATERAL_CA_LIMIT, null,
    ),
    lensItem("vignette", "暗角提亮", "slider", true, 0, null, "LumiCraft 独立算子"),
    lensItem("defringe", "去紫边", "slider", true, 0, null, "LumiCraft 独立算子"),
  ];
  if (!lateralSupported) limits.push(LATERAL_CA_LIMIT);

  const baseSummary = base.map((item) => (
    item.kind === "toggle"
      ? `${item.label}${item.initial ? "开" : "关"}`
      : `${item.label} ${Math.round(Number(item.initial))}`
  )).join(" · ");

  return {
    decoder: info.decoder ?? "",
    wb: {
      basis: wbBasis,
      label: wbBasis === "as_shot" ? "拍摄值" : "估算值",
      temperatureK,
      entry: "前往光色",
    },
    style: "无",
    base,
    lens,
    lensBasis: { code: basis, label: basisLabel, note: LENS_BASIS_NOTE[basis] },
    lateralCa: { supported: lateralSupported, limit: lateralSupported ? null : LATERAL_CA_LIMIT },
    baseSummary: `本片基础：${baseSummary}`,
    extra: extraDetail(document),
    limits,
  };
}

/** 「文件与色彩」详情里的显影/拍摄数据行；普通图返回空数组。 */
export function developDetailRows(
  info?: DevelopInfoView | null,
  document?: DevelopDocView | null,
): DetailRow[] {
  const summary = developSummary(info, document);
  if (!summary || !info) return [];
  const rows: DetailRow[] = [
    { label: "显影来源（解码器）", value: summary.decoder || "未知" },
    { label: "白平衡依据", value: `${summary.wb.label} · ${summary.wb.temperatureK}K` },
    { label: "拍摄设备", value: info.camera || "未知" },
    { label: "镜头型号", value: info.lensModel || "未知" },
    { label: "拍摄数据", value: formatShooting(info.shooting) },
    { label: "镜头校正依据", value: summary.lensBasis.label },
    { label: "已知限制", value: summary.limits.length ? summary.limits.join("；") : "无" },
  ];
  return rows;
}
