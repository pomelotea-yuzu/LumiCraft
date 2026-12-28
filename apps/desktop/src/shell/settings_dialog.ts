// V4-06/3.1-3.3 · 统一设置：外观、选片、快捷键与工作区常用工具。
// 设置与对应工作区共用同一份本机偏好；设置打开时由对话框层拦住编辑快捷键，
// 关闭后还原触发位置与编辑上下文。

import { loadAutoAdvance, saveAutoAdvance } from "../culling/auto_advance.js";
import {
  THUMB_DEFAULT,
  THUMB_MAX,
  THUMB_MIN,
  THUMB_STEP,
  loadThumbSize,
  saveThumbSize,
} from "../culling/thumb_size_prefs.js";
import { buildCatalog, toolEntries } from "../shared/tool_catalog.js";
import {
  TOOL_PREFS_KEY,
  bindShortcut,
  clearShortcut,
  loadPrefs,
  toggleFavorite,
} from "../shared/tool_prefs.js";
import type { ThemeController, ThemeMode } from "./theme_prefs.js";
import { ZH } from "./i18n_zh.js";

const RESERVED_SHORTCUTS = ["⌘K", "⌘Z", "⌘⇧Z", "⌘Y", "⌘S", "⌘O", "⌘P", "⌘0", "⌘1", "⌘2"];

export interface SettingsDeps {
  document: Document;
  theme: ThemeController;
  readPanelModel: () => unknown;
  readWorkspaceView: () => { setThumbSize: (size: number) => void; thumbSize: () => number } | null;
  readCuration: () => { setAutoAdvance: (on: boolean) => void } | null;
  onOpen: () => void;
  onResetLayout?: () => void;
}

export interface SettingsDialog {
  sync: () => void;
  dispose: () => void;
}

export function createSettingsDialog({
  document: doc,
  theme,
  readPanelModel,
  readWorkspaceView,
  readCuration,
  onOpen,
  onResetLayout,
}: SettingsDeps): SettingsDialog {
  const get = (id: string) => doc.getElementById(id);
  const view = doc.defaultView;
  const note = get("settings-note");
  const shortcutHelp = get("settings-shortcut-help");
  const shortcutList = get("settings-shortcut-list");
  const shortcutTool = get("settings-shortcut-tool") as HTMLSelectElement | null;
  const shortcutInput = get("settings-shortcut-input") as HTMLInputElement | null;
  const favoriteList = get("settings-favorite-list");
  const autoAdvance = get("settings-auto-advance") as HTMLInputElement | null;
  const thumbSize = get("settings-thumb-size") as HTMLInputElement | null;
  const thumbValue = get("settings-thumb-size-value");

  const prefStorage = () => {
    try {
      return view?.localStorage ?? null;
    } catch {
      return null;
    }
  };

  function readToolPrefs() {
    try {
      const raw = prefStorage()?.getItem(TOOL_PREFS_KEY);
      return loadPrefs(raw ? JSON.parse(raw) : null);
    } catch {
      return loadPrefs(null);
    }
  }

  function saveToolPrefs(prefs: ReturnType<typeof loadPrefs>): boolean {
    try {
      prefStorage()?.setItem(TOOL_PREFS_KEY, JSON.stringify(prefs));
      return true;
    } catch {
      return false;
    }
  }

  function configurableTools(): Array<{ key: string; label: string }> {
    const catalog = [...buildCatalog(readPanelModel()), ...toolEntries()];
    const seen = new Set<string>();
    const out: Array<{ key: string; label: string }> = [];
    for (const entry of catalog) {
      if (!entry.key.startsWith("light.") && entry.group !== "light") continue;
      if (seen.has(entry.key)) continue;
      seen.add(entry.key);
      out.push({ key: entry.key, label: entry.label ?? entry.key });
    }
    return out;
  }

  function renderAppearance() {
    for (const mode of ["light", "dark", "system"] as ThemeMode[]) {
      const btn = get(`settings-theme-${mode}`);
      btn?.setAttribute("aria-checked", String(theme.mode === mode));
    }
    if (note) note.textContent = theme.warning;
  }

  function renderCulling() {
    const storage = prefStorage();
    const autoOn = loadAutoAdvance(storage);
    if (autoAdvance) autoAdvance.checked = autoOn;
    const size = loadThumbSize(storage);
    if (thumbSize) {
      thumbSize.min = String(THUMB_MIN);
      thumbSize.max = String(THUMB_MAX);
      thumbSize.step = String(THUMB_STEP);
      thumbSize.value = String(size);
    }
    if (thumbValue) thumbValue.textContent = `${size} px`;
  }

  function renderShortcuts() {
    const prefs = readToolPrefs();
    const tools = configurableTools();
    if (shortcutTool) {
      const current = shortcutTool.value;
      shortcutTool.replaceChildren();
      for (const tool of tools) {
        const option = doc.createElement("option");
        option.value = tool.key;
        option.textContent = `${tool.label}${prefs.shortcuts[tool.key] ? ` [${prefs.shortcuts[tool.key]}]` : ""}`;
        shortcutTool.append(option);
      }
      if (tools.some((t) => t.key === current)) shortcutTool.value = current;
    }
    if (!shortcutList) return;
    shortcutList.replaceChildren();
    const rows: Array<[string, string]> = [...ZH.shortcutRows];
    for (const [combo, label] of rows) {
      const row = doc.createElement("div");
      row.className = "settings-shortcut-item";
      row.setAttribute("role", "listitem");
      const name = doc.createElement("span");
      name.textContent = label;
      const key = doc.createElement("span");
      key.textContent = combo;
      row.append(name, key);
      shortcutList.append(row);
    }
    const occupied = Object.entries(prefs.shortcuts);
    for (const [toolId, combo] of occupied) {
      const row = doc.createElement("div");
      row.className = "settings-shortcut-item";
      row.setAttribute("role", "listitem");
      const name = doc.createElement("span");
      name.textContent = tools.find((t) => t.key === toolId)?.label ?? toolId;
      const key = doc.createElement("span");
      key.textContent = combo;
      row.append(name, key);
      shortcutList.append(row);
    }
  }

  function renderFavorites() {
    if (!favoriteList) return;
    const prefs = readToolPrefs();
    const tools = new Map(configurableTools().map((t) => [t.key, t.label]));
    favoriteList.replaceChildren();
    for (const id of prefs.favorites) {
      const row = doc.createElement("div");
      row.className = "settings-favorite-item";
      row.setAttribute("role", "listitem");
      const name = doc.createElement("span");
      name.textContent = tools.get(id) ?? id;
      const button = doc.createElement("button");
      button.type = "button";
      button.textContent = ZH.settings.unfavorite;
      button.setAttribute("aria-label", `解除固定 ${name.textContent}`);
      button.addEventListener("click", () => {
        const next = toggleFavorite(readToolPrefs(), id);
        const ok = saveToolPrefs(next);
        if (shortcutHelp) shortcutHelp.textContent = ok ? "" : ZH.settings.storageWarning;
        renderFavorites();
        renderShortcuts();
      });
      row.append(name, button);
      favoriteList.append(row);
    }
    if (!prefs.favorites.length) {
      const empty = doc.createElement("span");
      empty.className = "settings-help";
      empty.textContent = ZH.settings.favoritesEmpty;
      favoriteList.append(empty);
    }
  }

  function sync() {
    renderAppearance();
    renderCulling();
    renderShortcuts();
    renderFavorites();
    if (shortcutHelp) shortcutHelp.textContent = "";
  }

  const controller = new AbortController();
  const { signal } = controller;
  const on = (el: HTMLElement | null, event: string, fn: () => void) => {
    el?.addEventListener(event, fn, { signal });
  };

  for (const mode of ["light", "dark", "system"] as ThemeMode[]) {
    on(get(`settings-theme-${mode}`), "click", () => {
      theme.setMode(mode);
      renderAppearance();
    });
  }

  on(get("settings-reset-layout"), "click", () => {
    onResetLayout?.();
  });

  on(autoAdvance, "change", () => {
    if (!autoAdvance) return;
    const on = autoAdvance.checked;
    saveAutoAdvance(prefStorage(), on);
    readCuration()?.setAutoAdvance(on);
  });

  on(thumbSize, "input", () => {
    if (!thumbSize) return;
    const size = Number(thumbSize.value) || THUMB_DEFAULT;
    saveThumbSize(prefStorage(), size);
    readWorkspaceView()?.setThumbSize(size);
    if (thumbValue) thumbValue.textContent = `${size} px`;
  });

  on(get("settings-shortcut-apply"), "click", () => {
    const toolId = shortcutTool?.value;
    const combo = shortcutInput?.value.trim() ?? "";
    if (!toolId || !combo) {
      if (shortcutHelp) shortcutHelp.textContent = ZH.settings.shortcutEmpty;
      return;
    }
    const prefs = readToolPrefs();
    const occupied = Object.entries(prefs.shortcuts)
      .filter(([id]) => id !== toolId)
      .map(([, value]) => value);
    const result = bindShortcut(prefs, toolId, combo, [...RESERVED_SHORTCUTS, ...occupied]);
    if (!result.ok) {
      if (shortcutHelp) {
        shortcutHelp.textContent = result.reason === "conflict"
          ? ZH.settings.shortcutConflict
          : ZH.settings.shortcutInvalid;
      }
      return;
    }
    const ok = saveToolPrefs(result.prefs);
    if (shortcutHelp) shortcutHelp.textContent = ok
      ? `已绑定 ${combo}`
      : `已绑定 ${combo}；${ZH.settings.storageWarning}`;
    if (shortcutInput) shortcutInput.value = "";
    renderShortcuts();
  });

  on(get("settings-shortcut-clear"), "click", () => {
    const toolId = shortcutTool?.value;
    if (!toolId) return;
    saveToolPrefs(clearShortcut(readToolPrefs(), toolId));
    if (shortcutHelp) shortcutHelp.textContent = ZH.settings.shortcutCleared;
    renderShortcuts();
  });

  function dispose() {
    controller.abort();
    shortcutList?.replaceChildren();
    favoriteList?.replaceChildren();
  }

  onOpen();
  sync();
  return { sync, dispose };
}
