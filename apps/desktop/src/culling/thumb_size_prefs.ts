// V4-06/3.2 · 缩略图大小共享本机偏好。
// 设置面板与选片网格共用同一取值范围、默认值、渲染路径与持久键。

export const THUMB_SIZE_KEY = "lumicraft.culling.thumbSize";
export const THUMB_MIN = 120;
export const THUMB_MAX = 320;
export const THUMB_STEP = 20;
export const THUMB_DEFAULT = 180;

export interface PrefStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export function clampThumbSize(value: number): number {
  if (!Number.isFinite(value)) return THUMB_DEFAULT;
  return Math.max(THUMB_MIN, Math.min(THUMB_MAX, Math.round(value / THUMB_STEP) * THUMB_STEP));
}

/** 双指捏合：scale 为相对手势起点的倍率（>1 放大、<1 缩小）。 */
export function pinchThumbSize(base: number, scale: number): number {
  if (!Number.isFinite(scale) || scale <= 0) return clampThumbSize(base);
  return clampThumbSize(base * scale);
}

/** Ctrl+滚轮 / 合成捏合的累积滚动量：正 delta 放大，负 delta 缩小。 */
export function wheelZoomThumbSize(base: number, zoomDelta: number): number {
  if (!Number.isFinite(zoomDelta) || zoomDelta === 0) return clampThumbSize(base);
  const bounded = Math.max(-40, Math.min(40, zoomDelta));
  return clampThumbSize(base * Math.exp(bounded * 0.01));
}

export function loadThumbSize(storage: PrefStorage | null | undefined): number {
  try {
    const raw = Number(storage?.getItem(THUMB_SIZE_KEY));
    if (storage?.getItem(THUMB_SIZE_KEY) !== null && Number.isFinite(raw)) {
      return clampThumbSize(raw);
    }
  } catch {
    // 存储不可用按默认值处理。
  }
  return THUMB_DEFAULT;
}

export function saveThumbSize(storage: PrefStorage | null | undefined, size: number): boolean {
  try {
    storage?.setItem(THUMB_SIZE_KEY, String(clampThumbSize(size)));
    return true;
  } catch {
    return false;
  }
}
