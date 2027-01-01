// V4-21/任务2 · 具名文字水印的表单换算（纯逻辑，可单测）。
// 保存与取回共用同一换算：字号以千分比存储、以百分比展示；不透明度以 0..255 存储、
// 以 0..100 展示。导出请求字段与档库资源行共用同一 wire 形状（camelCase）。

export interface NamedWatermarkRecord {
  watermarkId: string;
  name: string;
  watermarkText: string;
  corner: string;
  relativeSizePermille: number;
  opacity: number;
}

export interface WatermarkFormFields {
  text: string;
  corner: string;
  /** 表单展示用的字号百分比（如 7 表示 7%）。 */
  sizePercent: string;
  /** 表单展示用的不透明度百分比（0..100）。 */
  opacityPercent: string;
}

export interface WatermarkSaveRequest {
  name: string;
  watermarkText: string;
  corner: string;
  relativeSizePermille: number;
  opacity: number;
}

const PERMILLE_PER_PERCENT = 10;
const OPACITY_FULL = 255;

/** 具名水印 → 表单字段（选用时回填）。 */
export function watermarkToFormFields(record: NamedWatermarkRecord): WatermarkFormFields {
  return {
    text: record.watermarkText,
    corner: record.corner,
    sizePercent: String(record.relativeSizePermille / PERMILLE_PER_PERCENT),
    opacityPercent: String(Math.round((record.opacity * 100) / OPACITY_FULL)),
  };
}

/** 表单当前值 → 另存请求（字号/不透明度按同一换算还原到存储形状）。 */
export function watermarkSaveRequest(
  name: string,
  text: string,
  corner: string,
  sizePercent: string,
  opacityPercent: string,
): WatermarkSaveRequest {
  return {
    name,
    watermarkText: text,
    corner,
    relativeSizePermille: Math.round(Number(sizePercent) * PERMILLE_PER_PERCENT),
    opacity: Math.round((Number(opacityPercent) * OPACITY_FULL) / 100),
  };
}
