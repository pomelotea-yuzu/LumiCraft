// V4-08/1.1 · 构图参数的共用参数行规格与操作映射（严格 TS，纯函数）。
// 内部值沿用成像单位：细转 0.1°、透视/位移/长宽/缩放为千分数（1000=100%）。
// 显示换算（角度、百分比）由参数行在界面边界完成。

import type { ParamItem } from "../shared/param_row.js";

export const CROP_PARAM_ITEMS: readonly ParamItem[] = [
  { key: "angle", id: "angle", label: "角度", min: -450, max: 450, step: 1, default: 0, unit: "degree" },
  { key: "persp-p", id: "persp-p", label: "透视水平", min: -350, max: 350, step: 10, default: 0, unit: "raw" },
  { key: "persp-q", id: "persp-q", label: "透视垂直", min: -350, max: 350, step: 10, default: 0, unit: "raw" },
  { key: "geo-aspect", id: "geo-aspect", label: "长宽", min: 300, max: 3000, step: 50, default: 1000, unit: "percent" },
  { key: "geo-zoom", id: "geo-zoom", label: "缩放", min: 250, max: 4000, step: 50, default: 1000, unit: "percent" },
  { key: "geo-offset-x", id: "geo-offset-x", label: "位移 X", min: -1000, max: 1000, step: 50, default: 0, unit: "raw" },
  { key: "geo-offset-y", id: "geo-offset-y", label: "位移 Y", min: -1000, max: 1000, step: 50, default: 0, unit: "raw" },
];

export interface CropExtrasValues {
  perspectivePMilli: number;
  perspectiveQMilli: number;
  aspectMilli: number;
  zoomMilli: number;
  offsetXMilli: number;
  offsetYMilli: number;
}

export interface CropComposeOp {
  kind: string;
  tenths?: number;
  p_milli?: number;
  q_milli?: number;
  aspect_milli?: number;
  zoom_milli?: number;
  offset_x_milli?: number;
  offset_y_milli?: number;
}

export function cropParamDefault(key: string): number {
  const item = CROP_PARAM_ITEMS.find((entry) => entry.key === key);
  return Number(item?.default ?? 0);
}

export function normalizeCropExtras(extras?: Partial<CropExtrasValues> | null): CropExtrasValues {
  return {
    perspectivePMilli: Math.round(Number(extras?.perspectivePMilli ?? 0)),
    perspectiveQMilli: Math.round(Number(extras?.perspectiveQMilli ?? 0)),
    aspectMilli: Math.round(Number(extras?.aspectMilli ?? 1000)),
    zoomMilli: Math.round(Number(extras?.zoomMilli ?? 1000)),
    offsetXMilli: Math.round(Number(extras?.offsetXMilli ?? 0)),
    offsetYMilli: Math.round(Number(extras?.offsetYMilli ?? 0)),
  };
}

/** 当前候选的内部值表（供参数行回显；键与 CROP_PARAM_ITEMS 对应）。 */
export function cropParamValues(
  framing: { angleTenths?: number } | null | undefined,
  extras?: Partial<CropExtrasValues> | null,
): Record<string, number> {
  const e = normalizeCropExtras(extras);
  return {
    angle: Math.round(Number(framing?.angleTenths ?? 0)),
    "persp-p": e.perspectivePMilli,
    "persp-q": e.perspectiveQMilli,
    "geo-aspect": e.aspectMilli,
    "geo-zoom": e.zoomMilli,
    "geo-offset-x": e.offsetXMilli,
    "geo-offset-y": e.offsetYMilli,
  };
}

/** 单项参数改动 → prod_compose 操作（其余同组轴沿用当前候选值）。 */
export function composeOpForParam(
  key: string,
  value: number,
  extras?: Partial<CropExtrasValues> | null,
): CropComposeOp | null {
  const e = normalizeCropExtras(extras);
  const v = Math.round(Number(value));
  switch (key) {
    case "angle":
      return { kind: "angle", tenths: v };
    case "persp-p":
      return { kind: "perspective", p_milli: v, q_milli: e.perspectiveQMilli };
    case "persp-q":
      return { kind: "perspective", p_milli: e.perspectivePMilli, q_milli: v };
    case "geo-aspect":
      return { kind: "aspectScale", aspect_milli: v };
    case "geo-zoom":
      return { kind: "zoom", zoom_milli: v };
    case "geo-offset-x":
      return { kind: "offset", offset_x_milli: v, offset_y_milli: e.offsetYMilli };
    case "geo-offset-y":
      return { kind: "offset", offset_x_milli: e.offsetXMilli, offset_y_milli: v };
    default:
      return null;
  }
}
