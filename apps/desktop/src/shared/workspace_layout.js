// V4-08/1.3 · 工作区栏宽计算（纯函数）：按当前窗口留出可操作画布，放宽后恢复首选尺寸。
import {
  HISTORY_WIDTH_MAX,
  HISTORY_WIDTH_MIN,
  PANEL_WIDTH_MAX,
  PANEL_WIDTH_MIN,
} from "../shell/workspace_prefs.js";

export const MIN_CANVAS_WIDTH = 320;
export const WIDTH_STEP = 16;

export function maxPanelWidth(windowWidth, historyWidth, historyOpen) {
  const reserved = historyOpen ? historyWidth : 0;
  const room = Math.floor(windowWidth) - reserved - MIN_CANVAS_WIDTH;
  return Math.max(PANEL_WIDTH_MIN, Math.min(PANEL_WIDTH_MAX, room));
}

export function maxHistoryWidth(windowWidth, panelWidth, panelCollapsed) {
  const reserved = panelCollapsed ? 0 : panelWidth;
  const room = Math.floor(windowWidth) - reserved - MIN_CANVAS_WIDTH;
  return Math.max(HISTORY_WIDTH_MIN, Math.min(HISTORY_WIDTH_MAX, room));
}

/** 首选宽度（0 交给 CSS 默认）→ 当前窗口下的实际宽度；0 表示保持 CSS 默认。 */
export function effectivePanelWidth(pref, windowWidth, historyWidth, historyOpen) {
  if (!pref) return 0;
  return Math.min(pref, maxPanelWidth(windowWidth, historyWidth, historyOpen));
}

export function effectiveHistoryWidth(pref, windowWidth, panelWidth, panelCollapsed) {
  if (!pref) return 0;
  return Math.min(pref, maxHistoryWidth(windowWidth, panelWidth, panelCollapsed));
}

export function clampPanelWidth(width, windowWidth, historyWidth, historyOpen) {
  const max = maxPanelWidth(windowWidth, historyWidth, historyOpen);
  return Math.max(PANEL_WIDTH_MIN, Math.min(max, Math.round(width)));
}

export function clampHistoryWidth(width, windowWidth, panelWidth, panelCollapsed) {
  const max = maxHistoryWidth(windowWidth, panelWidth, panelCollapsed);
  return Math.max(HISTORY_WIDTH_MIN, Math.min(max, Math.round(width)));
}
