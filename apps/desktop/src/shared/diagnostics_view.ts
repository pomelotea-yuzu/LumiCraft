// V4-12/10–11 · 诊断包解码、接纳校验、警示叠层与标签投影（严格 TS，纯函数）。

export interface DiagnosticSelectionView {
  exposure: boolean;
  gamut: boolean;
}

export interface DiagnosticStatsView {
  width: number;
  height: number;
  scope?: string;
  referenceWhite?: number;
  ceiling?: number;
  tolerance?: number;
  valid: number;
  highlight: number;
  shadow: number;
  gamut: number;
  overlap: number;
}

export interface TargetStatsView {
  width: number;
  height: number;
  colorSpace?: string;
  transfer?: string;
  valid: number;
  lumaMin?: number;
  lumaMax?: number;
  lumaMean?: number;
  codeMin?: number[];
  codeMax?: number[];
  codeMean?: number[];
}

export interface TargetSampleView {
  x: number;
  y: number;
  alpha?: number;
  colorSpace?: string;
  transfer?: string;
  linear?: number[];
  code?: number[];
  inRange?: boolean;
}

export interface DiagnosticsMetaView {
  key?: string;
  tag?: string;
  seq?: number;
  sourceId?: string;
  photoId?: string;
  rowKey?: string;
  revision?: number;
  format?: string;
  size?: string;
  view?: string;
  region?: number[] | null;
  clip?: boolean;
  viewGeneration?: number;
  editGeneration?: number;
  activation?: number;
  displayGeneration?: number;
  stats?: DiagnosticStatsView | null;
  targetStats?: TargetStatsView | null;
  sample?: TargetSampleView | null;
  [key: string]: unknown;
}

export interface DecodedDiagnostics {
  meta: DiagnosticsMetaView;
  mask: Uint8Array;
}

export const DIAGNOSTIC_COLORS = {
  highlight: "rgba(255, 82, 82, 0.58)",
  shadow: "rgba(64, 156, 255, 0.58)",
  gamut: "rgba(255, 196, 64, 0.58)",
  overlap: "rgba(190, 92, 255, 0.66)",
} as const;

const RGB: Record<keyof typeof DIAGNOSTIC_COLORS, [number, number, number, number]> = {
  highlight: [255, 82, 82, 148],
  shadow: [64, 156, 255, 148],
  gamut: [255, 196, 64, 148],
  overlap: [190, 92, 255, 168],
};

export function selectionAny(selection?: DiagnosticSelectionView | null): boolean {
  return Boolean(selection?.exposure || selection?.gamut);
}

export function selectionKey(selection?: DiagnosticSelectionView | null): string {
  return `${selection?.exposure ? 1 : 0}${selection?.gamut ? 1 : 0}`;
}

/** 4B LE 元数据长度 + JSON 元数据 + nibble 掩码字节。 */
export function decodeDiagnosticsPacket(buffer: Uint8Array): DecodedDiagnostics | null {
  if (!buffer || buffer.byteLength < 4) return null;
  const view = new DataView(buffer.buffer, buffer.byteOffset, buffer.byteLength);
  const metaLen = view.getUint32(0, true);
  if (metaLen === 0 || metaLen > 256 * 1024 || 4 + metaLen > buffer.byteLength) return null;
  let meta: DiagnosticsMetaView;
  try {
    meta = JSON.parse(new TextDecoder().decode(buffer.subarray(4, 4 + metaLen))) as DiagnosticsMetaView;
  } catch {
    return null;
  }
  if (!meta || typeof meta !== "object") return null;
  return { meta, mask: buffer.subarray(4 + metaLen) };
}

function sameRegion(a?: number[] | null, b?: number[] | null): boolean {
  if (!a || !b) return !a && !b;
  return a.length === b.length && a.every((value, index) => Number(value) === Number(b[index]));
}

export interface WorkDiagnosticsExpected {
  seq: number;
  sourceId?: string | null;
  viewGeneration: number;
  editGeneration: number;
  displayGeneration: number;
}

export function acceptWorkDiagnostics(
  meta: DiagnosticsMetaView | null | undefined,
  expected: WorkDiagnosticsExpected,
): boolean {
  if (!meta) return false;
  if (Number(meta.seq) !== expected.seq) return false;
  if (expected.sourceId && meta.sourceId && meta.sourceId !== expected.sourceId) return false;
  if (meta.viewGeneration != null && Number(meta.viewGeneration) !== expected.viewGeneration) return false;
  if (meta.editGeneration != null && Number(meta.editGeneration) !== expected.editGeneration) return false;
  if (meta.displayGeneration != null && Number(meta.displayGeneration) !== expected.displayGeneration) return false;
  return true;
}

export interface ExportDiagnosticsExpected {
  tag: string;
  photoId: string;
  revision: number;
  view: "fit" | "region";
  region?: number[] | null;
  clip: boolean;
  displayGeneration: number;
}

export function acceptExportDiagnostics(
  meta: DiagnosticsMetaView | null | undefined,
  expected: ExportDiagnosticsExpected,
): boolean {
  if (!meta) return false;
  if (String(meta.tag ?? "") !== expected.tag) return false;
  if (String(meta.photoId ?? "") !== expected.photoId) return false;
  if (meta.revision != null && Number(meta.revision) !== expected.revision) return false;
  if (meta.view != null && String(meta.view) !== expected.view) return false;
  if (meta.clip != null && Boolean(meta.clip) !== Boolean(expected.clip)) return false;
  if (!sameRegion(Array.isArray(meta.region) ? meta.region : null, expected.region ?? null)) return false;
  if (meta.displayGeneration != null && Number(meta.displayGeneration) !== expected.displayGeneration) return false;
  return true;
}

export type DiagnosticCategory = "none" | "highlight" | "shadow" | "gamut" | "overlap";

export function pixelCategory(
  bits: number,
  selection?: DiagnosticSelectionView | null,
): DiagnosticCategory {
  const exposureBits = (selection?.exposure ? bits & 0x03 : 0);
  const gamut = Boolean(selection?.gamut && bits & 0x04);
  if (gamut && exposureBits) return "overlap";
  if (gamut) return "gamut";
  if (exposureBits & 0x01) return "highlight";
  if (exposureBits & 0x02) return "shadow";
  return "none";
}

export function maskBits(mask: Uint8Array, index: number): number {
  const byte = mask[index >> 1] ?? 0;
  return index % 2 === 0 ? byte & 0x0f : byte >> 4;
}

/** 生成与预览像素一一对应的 RGBA 叠层（透明=无警示）。 */
export function overlayPixels(
  mask: Uint8Array,
  width: number,
  height: number,
  selection?: DiagnosticSelectionView | null,
): Uint8ClampedArray {
  const pixels = new Uint8ClampedArray(Math.max(0, width * height * 4));
  if (!selectionAny(selection)) return pixels;
  for (let index = 0; index < width * height; index += 1) {
    const category = pixelCategory(maskBits(mask, index), selection);
    if (category === "none") continue;
    const [r, g, b, a] = RGB[category];
    const offset = index * 4;
    pixels[offset] = r;
    pixels[offset + 1] = g;
    pixels[offset + 2] = b;
    pixels[offset + 3] = a;
  }
  return pixels;
}

/** 只列出当前开关实际会着色的类别，避免单独开启一个开关时图例出现无关项。 */
export function legendItems(selection?: DiagnosticSelectionView | null): Array<{ kind: DiagnosticCategory; label: string; color: string }> {
  const items: Array<{ kind: DiagnosticCategory; label: string; color: string }> = [];
  if (selection?.exposure) {
    items.push(
      { kind: "highlight" as const, label: "高光/超白", color: DIAGNOSTIC_COLORS.highlight },
      { kind: "shadow" as const, label: "暗部", color: DIAGNOSTIC_COLORS.shadow },
    );
  }
  if (selection?.gamut) {
    items.push({ kind: "gamut" as const, label: "色域越界", color: DIAGNOSTIC_COLORS.gamut });
  }
  if (selection?.exposure && selection?.gamut) {
    items.push({ kind: "overlap" as const, label: "重叠", color: DIAGNOSTIC_COLORS.overlap });
  }
  return items;
}

function percent(count: number, valid: number): string {
  if (!(valid > 0)) return "0.0%";
  return `${((Number(count) / Number(valid)) * 100).toFixed(1)}%`;
}

/** 工作图统计标签：注明依据（工作图）与覆盖范围。 */
export function formatWorkStats(
  stats: DiagnosticStatsView | null | undefined,
  selection?: DiagnosticSelectionView | null,
  scopeLabel = "当前工作图",
): string {
  if (!stats) return "";
  const parts = [`工作图 · ${scopeLabel}`, `有效像素 ${Math.round(Number(stats.valid) || 0)}`];
  if (selection?.exposure) {
    parts.push(`高光 ${percent(stats.highlight, stats.valid)}`, `暗部 ${percent(stats.shadow, stats.valid)}`);
  }
  if (selection?.gamut) parts.push(`色域 ${percent(stats.gamut, stats.valid)}`);
  if (selection?.exposure && selection?.gamut) parts.push(`重叠 ${percent(stats.overlap, stats.valid)}`);
  if (stats.ceiling != null && Number.isFinite(Number(stats.ceiling))) {
    parts.push(`上界 ${Number(stats.ceiling).toFixed(3)}`);
  }
  return parts.join(" · ");
}

function fmtCode(values?: number[]): string {
  if (!Array.isArray(values) || values.length < 3) return "—";
  return values.slice(0, 3).map((v) => Math.round(Number(v) * 255)).join(" / ");
}

function fmtLinear(values?: number[]): string {
  if (!Array.isArray(values) || values.length < 3) return "—";
  return values.slice(0, 3).map((v) => Number(v).toFixed(3)).join(" / ");
}

/** 导出目标统计标签：注明目标色域/传递函数与覆盖范围。 */
export function formatTargetStats(
  targetStats: TargetStatsView | null | undefined,
  diagnosticStats?: DiagnosticStatsView | null,
  selection?: DiagnosticSelectionView | null,
  scopeLabel = "当前预览",
): string {
  if (!targetStats) return "";
  const parts = [
    `目标 · ${targetStats.colorSpace ?? "sRGB"} ${targetStats.transfer ?? "SDR"}`,
    `${Math.round(targetStats.width)}×${Math.round(targetStats.height)}`,
    `码值均值 ${fmtCode(targetStats.codeMean)}`,
    `亮度 ${Number(targetStats.lumaMin ?? 0).toFixed(3)}–${Number(targetStats.lumaMax ?? 0).toFixed(3)}`,
    scopeLabel,
  ];
  if (diagnosticStats && selectionAny(selection)) {
    const seg = [`有效 ${Math.round(Number(diagnosticStats.valid) || 0)}`];
    if (selection?.exposure) {
      seg.push(`高光 ${percent(diagnosticStats.highlight, diagnosticStats.valid)}`);
      seg.push(`暗部 ${percent(diagnosticStats.shadow, diagnosticStats.valid)}`);
    }
    if (selection?.gamut) seg.push(`色域 ${percent(diagnosticStats.gamut, diagnosticStats.valid)}`);
    if (selection?.exposure && selection?.gamut) {
      seg.push(`重叠 ${percent(diagnosticStats.overlap, diagnosticStats.valid)}`);
    }
    parts.push(`映射前 ${seg.join(" / ")}`);
  }
  return parts.join(" · ");
}

export function formatTargetSample(
  sample: TargetSampleView | null | undefined,
  scopeLabel = "当前预览",
): string {
  if (!sample) return "";
  const parts = [
    `目标取样 (${sample.x}, ${sample.y})`,
    `${sample.colorSpace ?? "sRGB"} ${sample.transfer ?? "SDR"}`,
    `码值 ${fmtCode(sample.code)}`,
    `线性 ${fmtLinear(sample.linear)}`,
    sample.inRange === false ? "超出目标范围" : "在目标范围内",
    scopeLabel,
  ];
  if (sample.alpha != null && Number(sample.alpha) < 1) {
    parts.push(`alpha ${Math.round(Number(sample.alpha) * 100)}%`);
  }
  return parts.join(" · ");
}

export function formatWorkSample(
  rgba: number[] | null | undefined,
  sourcePoint: { x: number; y: number } | null | undefined,
  colorSpace: string,
): string {
  if (!rgba || rgba.length < 4) return "";
  const pos = sourcePoint
    ? ` · 源(${Math.round(sourcePoint.x)}, ${Math.round(sourcePoint.y)})`
    : "";
  return `工作图取样 · ${colorSpace} 码值 ${rgba[0]} / ${rgba[1]} / ${rgba[2]} · alpha ${Math.round((rgba[3] / 255) * 100)}%${pos}`;
}
