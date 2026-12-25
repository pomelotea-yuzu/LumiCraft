// V4-12/8 · 导出成片预览取景纯逻辑：观察点交接、按行记忆、目标/物理像素映射与定位框几何。

export interface ExportHandoffInput {
  photoId?: string | null;
  bindingSha256?: string | null;
  variantId?: string | null;
  revision?: number | null;
  compositionId?: string | null;
  crop?: number[] | null;
  anchor?: number[] | null;
  draftOpen?: boolean;
}

export interface ExportHandoffView {
  photoId: string;
  bindingSha256: string;
  variantId: string;
  revision: number | null;
  compositionId: string;
  cropDimensions: [number, number];
  target: [number, number];
}

export interface ExportPreviewMetaView {
  rowKey: string;
  bindingSha256: string;
  compositionId: string;
  cropDimensions: [number, number];
  dimensions: [number, number];
}

export interface ExportObservationEntry {
  rowKey: string;
  bindingSha256: string;
  compositionId: string;
  cropDimensions: [number, number];
  target: [number, number];
}

export interface ObservationCompatibility {
  compatible: boolean;
  reason: "binding" | "geometry" | null;
}

export type Rect4 = [number, number, number, number];

function finite(value: unknown, fallback = 0): number {
  const n = Number(value);
  return Number.isFinite(n) ? n : fallback;
}

export function clampUnit(value: unknown, fallback = 0.5): number {
  const n = Number(value);
  if (!Number.isFinite(n)) return fallback;
  return Math.max(0, Math.min(1, n));
}

function pair(value: unknown): [number, number] | null {
  if (!Array.isArray(value) || value.length < 2) return null;
  const a = finite(value[0], NaN);
  const b = finite(value[1], NaN);
  if (!Number.isFinite(a) || !Number.isFinite(b)) return null;
  return [a, b];
}

/** 修图交接：仅接受已结算的裁后锚点（构图草稿/改框网格不可作为成片坐标）。 */
export function normalizeHandoff(input?: ExportHandoffInput | null): ExportHandoffView | null {
  if (!input || typeof input !== "object" || input.draftOpen) return null;
  const crop = pair(input.crop);
  const anchor = pair(input.anchor);
  if (!crop || !anchor || crop[0] <= 0 || crop[1] <= 0) return null;
  if (anchor[0] < 0 || anchor[1] < 0 || anchor[0] > crop[0] || anchor[1] > crop[1]) return null;
  return {
    photoId: String(input.photoId ?? ""),
    bindingSha256: String(input.bindingSha256 ?? ""),
    variantId: String(input.variantId ?? ""),
    revision: typeof input.revision === "number" ? input.revision : null,
    compositionId: String(input.compositionId ?? ""),
    cropDimensions: [crop[0], crop[1]],
    target: [anchor[0] / crop[0], anchor[1] / crop[1]],
  };
}

/** 从成片预览回执读取观察点核对所需身份（缺字段时按空值兼容旧回执）。 */
export function previewObservationMeta(
  identity: Record<string, unknown> | null | undefined,
  rowKey: string,
): ExportPreviewMetaView {
  const cropRaw = pair(Array.isArray(identity?.cropDimensions) ? identity?.cropDimensions as number[] : null);
  const crop = cropRaw ?? [0, 0];
  const dim = pair(Array.isArray(identity?.dimensions) ? identity?.dimensions as number[] : null)
    ?? crop;
  return {
    rowKey: String(identity?.rowKey ?? identity?.photoId ?? rowKey),
    bindingSha256: typeof identity?.bindingSha256 === "string" ? identity.bindingSha256 : "",
    compositionId: typeof identity?.compositionId === "string" ? identity.compositionId : "",
    cropDimensions: [Math.max(0, crop[0]), Math.max(0, crop[1])],
    dimensions: [Math.max(0, dim[0]), Math.max(0, dim[1])],
  };
}

export function entryFromMeta(
  meta: ExportPreviewMetaView,
  rowKey: string,
  target: [number, number],
): ExportObservationEntry {
  return {
    rowKey,
    bindingSha256: meta.bindingSha256,
    compositionId: meta.compositionId,
    cropDimensions: [meta.cropDimensions[0], meta.cropDimensions[1]],
    target: [clampUnit(target[0]), clampUnit(target[1])],
  };
}

/** 行修订/版本变化后核对绑定与几何身份能否承接旧取景。 */
export function reconcileEntryGeometry(
  entry: ExportObservationEntry,
  meta: ExportPreviewMetaView,
): ObservationCompatibility {
  if (entry.bindingSha256 && meta.bindingSha256 && entry.bindingSha256 !== meta.bindingSha256) {
    return { compatible: false, reason: "binding" };
  }
  if (entry.compositionId && meta.compositionId && entry.compositionId !== meta.compositionId) {
    return { compatible: false, reason: "geometry" };
  }
  const [ew, eh] = entry.cropDimensions;
  const [mw, mh] = meta.cropDimensions;
  if (ew > 0 && eh > 0 && mw > 0 && mh > 0 && (ew !== mw || eh !== mh)) {
    return { compatible: false, reason: "geometry" };
  }
  return { compatible: true, reason: null };
}

/** 让归一化观察点居中于物理视口：输出像素格仅对边界取整并夹紧，上限 1200×1200。 */
export function regionForTarget(
  target: [number, number],
  output: [number, number],
  viewport: [number, number],
): Rect4 {
  const outW = Math.max(1, finite(output[0], 1));
  const outH = Math.max(1, finite(output[1], 1));
  const width = Math.max(1, Math.min(Math.floor(finite(viewport[0], 1)), 1200, outW));
  const height = Math.max(1, Math.min(Math.floor(finite(viewport[1], 1)), 1200, outH));
  const centerX = clampUnit(target[0]) * outW;
  const centerY = clampUnit(target[1]) * outH;
  const maxX = Math.max(0, outW - width);
  const maxY = Math.max(0, outH - height);
  const left = Math.max(0, Math.min(Math.round(centerX - width / 2), maxX));
  const top = Math.max(0, Math.min(Math.round(centerY - height / 2), maxY));
  return [left, top, width, height];
}

/** 显式左边/上边像素输入与旧路径：按物理视口取宽高并夹进输出边界。 */
export function regionForCoords(
  x: number,
  y: number,
  viewport: [number, number],
  output: [number, number] | null,
): Rect4 {
  const known = output && output[0] > 0 && output[1] > 0;
  const outW = known ? Math.max(1, output![0]) : Number.MAX_SAFE_INTEGER;
  const outH = known ? Math.max(1, output![1]) : Number.MAX_SAFE_INTEGER;
  const width = Math.max(1, Math.min(Math.floor(finite(viewport[0], 1)), 1200, outW));
  const height = Math.max(1, Math.min(Math.floor(finite(viewport[1], 1)), 1200, outH));
  const maxX = known ? Math.max(0, outW - width) : Number.MAX_SAFE_INTEGER;
  const maxY = known ? Math.max(0, outH - height) : Number.MAX_SAFE_INTEGER;
  const left = Math.max(0, Math.min(Math.floor(finite(x, 0)), maxX));
  const top = Math.max(0, Math.min(Math.floor(finite(y, 0)), maxY));
  return [left, top, width, height];
}

/** 实际区域中心换算为裁后归一化观察点（保留未量化值）。 */
export function normalizedCenter(region: Rect4, output: [number, number]): [number, number] {
  const outW = finite(output[0], 0);
  const outH = finite(output[1], 0);
  if (outW <= 0 || outH <= 0) return [0.5, 0.5];
  return [
    clampUnit((region[0] + region[2] / 2) / outW),
    clampUnit((region[1] + region[3] / 2) / outH),
  ];
}

/** 键盘移动取景框：按输出像素平移，保留宽高并夹在输出内。 */
export function moveRegionBy(
  region: Rect4,
  dx: number,
  dy: number,
  output: [number, number],
): Rect4 {
  const [x, y, w, h] = region;
  const maxX = Math.max(0, output[0] - w);
  const maxY = Math.max(0, output[1] - h);
  return [
    Math.max(0, Math.min(Math.round(x + dx), maxX)),
    Math.max(0, Math.min(Math.round(y + dy), maxY)),
    w,
    h,
  ];
}

export interface FramePercent {
  left: number;
  top: number;
  width: number;
  height: number;
}

/** 定位框相对整幅成片的百分比位置；尺寸非法时返回 null。 */
export function framePercent(region: Rect4 | null, output: [number, number]): FramePercent | null {
  if (!region || output[0] <= 0 || output[1] <= 0) return null;
  const [x, y, w, h] = region;
  return {
    left: (x / output[0]) * 100,
    top: (y / output[1]) * 100,
    width: (w / output[0]) * 100,
    height: (h / output[1]) * 100,
  };
}

/** 有界会话记忆：按稳定行键保存观察点；绑定变化由身份核对处理。 */
export function createExportObservationMemory(limit = 16) {
  const max = Math.max(1, Math.floor(Number(limit)) || 16);
  const entries = new Map<string, ExportObservationEntry>();
  return {
    get(rowKey: string): ExportObservationEntry | null {
      const entry = entries.get(rowKey);
      if (!entry) return null;
      entries.delete(rowKey);
      entries.set(rowKey, entry);
      return entry;
    },
    put(entry: ExportObservationEntry): ExportObservationEntry {
      const normalized: ExportObservationEntry = {
        ...entry,
        cropDimensions: [entry.cropDimensions[0], entry.cropDimensions[1]],
        target: [clampUnit(entry.target[0]), clampUnit(entry.target[1])],
      };
      entries.delete(entry.rowKey);
      entries.set(entry.rowKey, normalized);
      while (entries.size > max) {
        const oldest = entries.keys().next().value;
        if (oldest === undefined) break;
        entries.delete(oldest);
      }
      return normalized;
    },
    clear(): void {
      entries.clear();
    },
    get size(): number {
      return entries.size;
    },
    keys(): string[] {
      return [...entries.keys()];
    },
  };
}
