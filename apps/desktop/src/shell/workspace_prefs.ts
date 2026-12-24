// V4-08/1.3 · 本机工作区偏好（严格 TS，纯逻辑 + storage 适配）。
// 记住右栏与历史区宽度、显隐、直方图高度和固定项目；读取异常或缺字段时回到默认值。
// 固定工具（常用）另由工具偏好管理，取消固定走各自入口。

import { PANEL_PROJECTS } from "../shared/panel_projects.js";

export const WORKSPACE_PREFS_KEY = "lumicraft.workspace.v1";

export const PANEL_WIDTH_MIN = 240;
export const PANEL_WIDTH_MAX = 520;
export const HISTORY_WIDTH_MIN = 180;
export const HISTORY_WIDTH_MAX = 420;
export const HISTOGRAM_HEIGHT_MIN = 40;
export const HISTOGRAM_HEIGHT_MAX = 260;

export interface WorkspacePrefs {
  /** 0 表示使用默认宽度。 */
  panelWidth: number;
  historyWidth: number;
  panelCollapsed: boolean;
  historyOpen: boolean;
  stripCollapsed: boolean;
  /** 0 表示默认高度。 */
  histogramHeight: number;
  histogramVisible: boolean;
  endpointsVisible: boolean;
  pinnedProjects: string[];
}

export interface PrefStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export function defaultWorkspacePrefs(): WorkspacePrefs {
  return {
    panelWidth: 0,
    historyWidth: 0,
    panelCollapsed: false,
    historyOpen: false,
    stripCollapsed: false,
    histogramHeight: 0,
    histogramVisible: true,
    endpointsVisible: false,
    pinnedProjects: [],
  };
}

function clampSize(value: unknown, min: number, max: number): number {
  if (value === null || value === undefined || value === "") return 0;
  const numeric = Number(value);
  if (!Number.isFinite(numeric) || numeric <= 0) return 0;
  return Math.max(min, Math.min(max, Math.round(numeric)));
}

export function normalizeWorkspacePrefs(raw: unknown): WorkspacePrefs {
  const source = raw && typeof raw === "object" ? (raw as Record<string, unknown>) : {};
  const pinned: string[] = [];
  if (Array.isArray(source.pinnedProjects)) {
    for (const id of source.pinnedProjects) {
      if (typeof id === "string" && PANEL_PROJECTS.includes(id) && !pinned.includes(id)) pinned.push(id);
    }
  }
  return {
    panelWidth: clampSize(source.panelWidth, PANEL_WIDTH_MIN, PANEL_WIDTH_MAX),
    historyWidth: clampSize(source.historyWidth, HISTORY_WIDTH_MIN, HISTORY_WIDTH_MAX),
    panelCollapsed: source.panelCollapsed === true,
    historyOpen: source.historyOpen === true,
    stripCollapsed: source.stripCollapsed === true,
    histogramHeight: clampSize(source.histogramHeight, HISTOGRAM_HEIGHT_MIN, HISTOGRAM_HEIGHT_MAX),
    histogramVisible: source.histogramVisible !== false,
    endpointsVisible: source.endpointsVisible === true,
    pinnedProjects: pinned,
  };
}

/** 从本机存储读回偏好；损坏、不可用或缺失时返回默认值。 */
export function loadWorkspacePrefs(storage: PrefStorage | null | undefined): WorkspacePrefs {
  if (!storage) return defaultWorkspacePrefs();
  try {
    const text = storage.getItem(WORKSPACE_PREFS_KEY);
    if (!text) return defaultWorkspacePrefs();
    return normalizeWorkspacePrefs(JSON.parse(text));
  } catch {
    return defaultWorkspacePrefs();
  }
}

/** 保存偏好；存储不可用时返回 false（界面继续使用内存态）。 */
export function saveWorkspacePrefs(storage: PrefStorage | null | undefined, prefs: WorkspacePrefs): boolean {
  if (!storage) return false;
  try {
    storage.setItem(WORKSPACE_PREFS_KEY, JSON.stringify(normalizeWorkspacePrefs(prefs)));
    return true;
  } catch {
    return false;
  }
}
