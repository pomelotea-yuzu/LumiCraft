// V4-04/2.2 · 选片键盘统一解读与焦点移动（严格 TS，纯逻辑，可单测）。
// 网格、只读单张复核、多图比较激活格与选片双图浮层共用 1/2/X/D 与 ⌘Z；
// 文本/搜索/可编辑区域、输入法组合、已消费事件与修饰键组合交给所属控件。

import type { FlagCode } from "./contracts.js";
import { DEFAULT_MARK_KEYS, markKeyBindings } from "./mark_keys.js";

export type FocusDirection = "left" | "right" | "up" | "down";

export interface CullingKeyEvent {
  key: string;
  code?: string;
  keyCode?: number;
  repeat?: boolean;
  isComposing?: boolean;
  metaKey?: boolean;
  ctrlKey?: boolean;
  altKey?: boolean;
  shiftKey?: boolean;
  defaultPrevented?: boolean;
  target?: {
    tagName?: string;
    isContentEditable?: boolean;
    closest?: (selector: string) => unknown;
  } | null;
}

export type CullingKeyIntent =
  | { kind: "mark"; flag: FlagCode }
  | { kind: "undo" }
  | { kind: "focus"; direction: FocusDirection }
  | null;

/** 键位：1 初选、2 精选、X 淘汰、D 清除（移除旧的 0 清除）；作为默认与未自定义时的回退。 */
export const MARK_KEY_FLAGS: Record<string, FlagCode> = {
  "1": 1,
  "2": 2,
  x: 3,
  d: 0,
};

// FIX11：当前生效的打标键映射（设置中可自定义；默认与 MARK_KEY_FLAGS 一致）。
let activeMarkBindings: Record<string, FlagCode> = markKeyBindings(DEFAULT_MARK_KEYS);

/** FIX11：应用自定义打标键（单个字母或数字；无效或重复回退默认）。 */
export function setMarkKeys(keys: Record<string, string>): void {
  activeMarkBindings = markKeyBindings({ ...DEFAULT_MARK_KEYS, ...keys });
}

const EDITABLE_SELECTOR = "input, textarea, select, [contenteditable], [role='textbox'], [role='searchbox'], [role='combobox']";

/** 文本、数字、搜索、可编辑区域及其子节点由所属控件处理键盘。 */
export function isTypingTarget(target: CullingKeyEvent["target"]): boolean {
  if (!target) return false;
  const tag = String(target.tagName ?? "").toUpperCase();
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return true;
  if (target.isContentEditable) return true;
  if (typeof target.closest === "function" && target.closest(EDITABLE_SELECTOR)) return true;
  return false;
}

export function classifyCullingKey(event: CullingKeyEvent): CullingKeyIntent {
  if (event.defaultPrevented) return null;
  if (event.isComposing || event.keyCode === 229) return null;
  if (isTypingTarget(event.target)) return null;
  const key = typeof event.key === "string" ? event.key : "";
  const lower = key.toLowerCase();
  // 选片域 ⌘Z 撤回与按钮同一入口；⇧⌘Z 不在此域处理。
  if ((event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey && lower === "z") {
    return { kind: "undo" };
  }
  // 打标键忽略长按重复与组合修饰键。
  if (!event.metaKey && !event.ctrlKey && !event.altKey && !event.repeat) {
    const flag = activeMarkBindings[lower];
    if (flag !== undefined) return { kind: "mark", flag };
  }
  if (event.metaKey || event.ctrlKey || event.altKey) return null;
  if (key === "ArrowLeft") return { kind: "focus", direction: "left" };
  if (key === "ArrowRight") return { kind: "focus", direction: "right" };
  if (key === "ArrowUp") return { kind: "focus", direction: "up" };
  if (key === "ArrowDown") return { kind: "focus", direction: "down" };
  return null;
}

/** 按实际布局的行首位置估算列数（同排卡片 top 相差 2px 内视为同列数）。 */
export function gridColumnsFromTops(tops: number[]): number {
  if (!tops.length) return 1;
  const first = tops[0];
  let count = 0;
  for (const top of tops) {
    if (Math.abs(top - first) <= 2) count += 1;
    else break;
  }
  return Math.max(1, count);
}

/**
 * 网格方向键移动：左右前后移动一项；上下按布局列数移动一行；末端停在当前项不绕回。
 */
export function gridFocusStep(
  ids: string[],
  currentId: string | null,
  direction: FocusDirection,
  columns: number,
): string | null {
  if (!ids.length) return null;
  const index = currentId ? ids.indexOf(currentId) : -1;
  if (index < 0) return ids[0];
  const cols = Math.max(1, columns || 1);
  let next = index;
  if (direction === "left") next = index - 1;
  else if (direction === "right") next = index + 1;
  else if (direction === "up") next = index - cols;
  else next = index + cols < ids.length ? index + cols : index;
  if (next < 0 || next >= ids.length) return ids[index];
  return ids[next];
}

/** 只读单张复核前后浏览：按当前结果排序，首尾停在当前项。 */
export function singleReviewStep(
  ids: string[],
  currentId: string | null,
  direction: -1 | 1,
): string | null {
  if (!ids.length) return null;
  const index = currentId ? ids.indexOf(currentId) : -1;
  if (index < 0) return ids[0];
  const next = index + (direction < 0 ? -1 : 1);
  if (next < 0 || next >= ids.length) return currentId;
  return ids[next];
}
