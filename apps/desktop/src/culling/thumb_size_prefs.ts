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
