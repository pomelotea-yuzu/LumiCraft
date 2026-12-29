// V4-06/3.1 · 外观偏好（浅色／深色／跟随系统）与系统外观订阅。
// 沿用 `lumicraft.theme` 的 light/dark 值，新增 system；新档或无有效值跟随系统。
// 本机存储不可用时本次切换仍生效，并返回失败让设置面板就地说明。

export const THEME_KEY = "lumicraft.theme";
export type ThemeMode = "light" | "dark" | "system";
export type ResolvedTheme = "light" | "dark";

export interface ThemeStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export interface ThemeController {
  readonly mode: ThemeMode;
  readonly warning: string;
  readonly resolved: ResolvedTheme;
  setMode: (mode: ThemeMode) => boolean;
  toggle: () => boolean;
  setSystemDark: (dark: boolean) => void;
  syncNative: () => void;
  refresh: () => void;
  dispose: () => void;
}

export const THEME_STORAGE_WARNING =
  "本机存储不可用，本次外观已生效，但下次启动可能恢复旧值";

export function loadThemeMode(storage: ThemeStorage | null | undefined): ThemeMode {
  try {
    const raw = storage?.getItem(THEME_KEY);
    if (raw === "light" || raw === "dark" || raw === "system") return raw;
  } catch {
    // 存储不可用按新档处理。
  }
  return "system";
}

export function saveThemeMode(
  storage: ThemeStorage | null | undefined,
  mode: ThemeMode,
): boolean {
  try {
    storage?.setItem(THEME_KEY, mode);
    return true;
  } catch {
    return false;
  }
}

export function resolveTheme(mode: ThemeMode, systemDark: boolean): ResolvedTheme {
  if (mode === "system") return systemDark ? "dark" : "light";
  return mode;
}

function systemPrefersDark(view: Window | null): boolean {
  try {
    return Boolean(view?.matchMedia?.("(prefers-color-scheme: dark)").matches);
  } catch {
    return false;
  }
}

export function createThemeController({
  document,
  onThemeChange,
  onNativeTheme,
}: {
  document: Document;
  onThemeChange?: (resolved: ResolvedTheme) => void;
  onNativeTheme?: (mode: ThemeMode) => void;
}): ThemeController {
  const view = document.defaultView;
  const storage = (): ThemeStorage | null => {
    try {
      return view?.localStorage ?? null;
    } catch {
      return null;
    }
  };
  let mode = loadThemeMode(storage());
  let systemDark = systemPrefersDark(view);
  let warning = "";

  function apply() {
    const resolved = resolveTheme(mode, systemDark);
    if (document.body.dataset.theme !== resolved) {
      document.body.dataset.theme = resolved;
    }
    // FIX11：顶栏快捷切换按钮的提示与可访问名称随生效外观变化（图标由 body[data-theme] 控制）。
    const quick = document.getElementById("theme-toggle");
    if (quick) {
      const label = resolved === "dark" ? "切换亮色" : "切换暗色";
      quick.title = label;
      quick.setAttribute("aria-label", label);
    }
    // 原生标题栏与交通灯按钮必须和界面外观同步，避免浅色界面配深色标题栏。
    onNativeTheme?.(mode);
    onThemeChange?.(resolved);
  }

  function setMode(next: ThemeMode): boolean {
    const ok = saveThemeMode(storage(), next);
    warning = ok ? "" : THEME_STORAGE_WARNING;
    const changed = resolveTheme(mode, systemDark) !== resolveTheme(next, systemDark)
      || mode !== next;
    mode = next;
    if (changed) apply();
    return ok;
  }

  function toggle(): boolean {
    return setMode(resolveTheme(mode, systemDark) === "dark" ? "light" : "dark");
  }

  function setSystemDark(dark: boolean) {
    if (systemDark === dark) return;
    systemDark = dark;
    if (mode === "system") apply();
    else onNativeTheme?.(mode);
  }

  let mediaQuery: MediaQueryList | null = null;
  let mediaListener: ((event: MediaQueryListEvent) => void) | null = null;
  try {
    mediaQuery = view?.matchMedia?.("(prefers-color-scheme: dark)") ?? null;
    mediaListener = (event: MediaQueryListEvent) => {
      systemDark = event.matches;
      if (mode === "system") apply();
    };
    mediaQuery?.addEventListener?.("change", mediaListener);
  } catch {
    // WebView 不支持 matchMedia 时仍可由原生主题事件驱动。
  }

  function dispose() {
    if (mediaQuery && mediaListener) {
      try {
        mediaQuery.removeEventListener?.("change", mediaListener);
      } catch {
        // 已卸载的媒体查询无需额外处理。
      }
    }
    mediaQuery = null;
    mediaListener = null;
  }

  apply();
  return {
    get mode() { return mode; },
    get warning() { return warning; },
    get resolved() { return resolveTheme(mode, systemDark); },
    setMode,
    toggle,
    setSystemDark,
    syncNative: () => onNativeTheme?.(mode),
    refresh: apply,
    dispose,
  };
}
