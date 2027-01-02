// V4-06/3.1-3.3 · 统一设置：外观、选片、快捷键与工作区常用工具。
// 设置与对应工作区共用同一份本机偏好；设置打开时由对话框层拦住编辑快捷键，
// 关闭后还原触发位置与编辑上下文。

import { loadAutoAdvance, saveAutoAdvance } from "../culling/auto_advance.js";
import { setMarkKeys } from "../culling/culling_keys.js";
import { loadMarkKeys, saveMarkKeys } from "../culling/mark_keys.js";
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
import { createSettingsLoader, type Settled } from "./settings_async.js";
import { createSettingsResources, type ResourceCatalogEntry } from "./settings_resources.js";
import { createSettingsStorage } from "./settings_storage.js";
import { createSettingsPreferences } from "./settings_preferences.js";
import { ZH } from "./i18n_zh.js";

const RESERVED_SHORTCUTS = ["⌘K", "⌘Z", "⌘⇧Z", "⌘Y", "⌘S", "⌘O", "⌘P", "⌘0", "⌘1", "⌘2"];

const MARK_ACTIONS: Array<{ flag: "0" | "1" | "2" | "3"; label: string }> = [
  { flag: "1", label: "初选" },
  { flag: "2", label: "精选" },
  { flag: "3", label: "淘汰" },
  { flag: "0", label: "清除" },
];

export interface WorkspacePrefsView {
  histogramVisible: boolean;
  endpointsVisible: boolean;
  historyOpen: boolean;
}

export type WorkspacePrefKey = "histogramVisible" | "endpointsVisible" | "historyOpen";

export interface SettingsDeps {
  document: Document;
  theme: ThemeController;
  readPanelModel: () => unknown;
  readWorkspaceView: () => { setThumbSize: (size: number) => void; thumbSize: () => number } | null;
  readCuration: () => { setAutoAdvance: (on: boolean) => void } | null;
  onOpen: () => void;
  onResetLayout?: () => void;
  invoke?: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
  readWorkspacePrefs?: () => WorkspacePrefsView | null;
  setWorkspacePref?: (key: WorkspacePrefKey, value: boolean) => void;
  /** 资源行「分享…」：打开分享对话框（携带完整条目身份）。 */
  onShareEntry?: (entry: ResourceCatalogEntry) => void;
  /** 「导入分享包…」：打开导入对话框。 */
  onImportPackage?: () => void;
  /** 「永久回收…」：打开回收确认对话框（携带完整条目身份）。 */
  onReclaimEntry?: (entry: ResourceCatalogEntry) => void;
  /** 存储页「更换位置…」：原生目录选择。 */
  pickCacheDirectory?: () => Promise<string | null>;
  /** 偏好快照的本机存储（实际消费者键值）。 */
  preferenceStorage?: { getItem: (key: string) => string | null; setItem: (key: string, value: string) => void; removeItem?: (key: string) => void } | null;
  /** 偏好应用后刷新消费者（主题/工作区/选片）。 */
  onPreferencesApplied?: () => void;
  /** 个人资源页「打开风格」：关闭设置并进入修图（风格所在）工作区。 */
  onOpenStyle?: () => void;
  /** 个人资源页「打开排版」：关闭设置并进入排版工作区。 */
  onOpenLayout?: () => void;
  /** 导出页「打开修图」：关闭设置并进入修图（导出面板所在）工作区。 */
  onOpenEditor?: () => void;
  /** V4-22/任务1：独立的选择性恢复入口（保留整库恢复入口不变）。 */
  onSelectiveRestore?: () => void;
}

export interface SettingsDialog {
  sync: () => void;
  /** V4-24/1.1：从工具入口导向指定设置页（如生成式处理）。 */
  openPage: (page: string) => void;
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
  invoke,
  readWorkspacePrefs,
  setWorkspacePref,
  onShareEntry,
  onImportPackage,
  onReclaimEntry,
  pickCacheDirectory,
  preferenceStorage,
  onPreferencesApplied,
  onOpenStyle,
  onOpenLayout,
  onOpenEditor,
  onSelectiveRestore,
}: SettingsDeps): SettingsDialog {
  // V4-21/任务1：设置页异步状态统一挂请求代次；重开（sync）或离页（dispose）作废在途结果，
  // 晚到的预览、用量与状态只补记已执行的写操作，不覆盖新上下文。
  const loader = createSettingsLoader();
  // V4-21/任务12：持久偏好快照（首次迁入、白名单提交、按组恢复默认值）。
  const preferences = createSettingsPreferences({
    document: doc,
    invoke,
    storage: preferenceStorage ?? null,
    onApplied: onPreferencesApplied,
  });
  // V4-21/任务9：存储页控制器（分类占用 + 缓存管理）。
  const storage = createSettingsStorage({ document: doc, invoke, pickDirectory: pickCacheDirectory });
  // V4-21/任务2：个人资源目录控制器（随设置页生命周期释放）。
  const resources = createSettingsResources({
    document: doc,
    invoke,
    onShareEntry: (entry) => onShareEntry?.(entry),
    onImportPackage: () => onImportPackage?.(),
    onReclaimEntry: (entry) => onReclaimEntry?.(entry),
  });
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
  const histogramVisible = get("settings-histogram-visible") as HTMLInputElement | null;
  const endpointsVisible = get("settings-endpoints-visible") as HTMLInputElement | null;
  const historyOpen = get("settings-history-open") as HTMLInputElement | null;
  const backupAuto = get("settings-backup-auto");
  const bootStatus = get("settings-boot-status");
  const modelsStatus = get("settings-models-status");
  const markKeysContainer = get("settings-mark-keys");
  const markKeyRowList = get("settings-mark-key-list");
  const pageTitle = get("settings-title");
  const search = get("settings-search") as HTMLInputElement | null;
  const searchEmpty = get("settings-search-empty");
  const navItems = Array.from(doc.querySelectorAll<HTMLButtonElement>(".settings-nav-item"));
  const panels = Array.from(doc.querySelectorAll<HTMLElement>("[data-settings-panel]"));
  let activePage = navItems.find((item) => item.getAttribute("aria-current") === "true")?.dataset.settingsPage ?? "appearance";

  function activatePage(page: string) {
    if (!panels.some((panel) => panel.dataset.settingsPanel === page)) return;
    activePage = page;
    for (const item of navItems) {
      item.setAttribute("aria-current", String(item.dataset.settingsPage === page));
    }
    for (const panel of panels) {
      panel.hidden = panel.dataset.settingsPanel !== page;
    }
    const label = navItems.find((item) => item.dataset.settingsPage === page)?.textContent ?? "";
    if (pageTitle) pageTitle.textContent = label;
    if (page === "generative") {
      doc.dispatchEvent(new CustomEvent("lumicraft:settings-generative"));
    }
  }

  function applySearch() {
    const query = (search?.value ?? "").trim().toLowerCase();
    let visible = 0;
    for (const item of navItems) {
      const page = item.dataset.settingsPage ?? "";
      const panel = panels.find((candidate) => candidate.dataset.settingsPanel === page);
      const haystack = `${item.textContent ?? ""}\n${panel?.textContent ?? ""}`.toLowerCase();
      const match = !query || haystack.includes(query);
      item.hidden = !match;
      if (match) visible += 1;
    }
    for (const group of Array.from(doc.querySelectorAll<HTMLElement>(".settings-nav-group"))) {
      const anyVisible = Array.from(group.querySelectorAll<HTMLButtonElement>(".settings-nav-item"))
        .some((item) => !item.hidden);
      group.hidden = !anyVisible;
    }
    if (searchEmpty) searchEmpty.hidden = visible > 0;
    if (visible === 0) {
      for (const panel of panels) panel.hidden = true;
      return;
    }
    const currentVisible = navItems.some((item) => item.dataset.settingsPage === activePage && !item.hidden);
    const next = currentVisible ? activePage : (navItems.find((item) => !item.hidden)?.dataset.settingsPage ?? activePage);
    activatePage(next);
  }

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
    const themeOut = get("settings-about-theme");
    if (themeOut) {
      const resolved = theme.resolved === "dark" ? ZH.settings.dark : ZH.settings.light;
      themeOut.textContent = theme.mode === "system" ? `${resolved}（${ZH.settings.system}）` : resolved;
    }
  }

  async function renderBootHint() {
    const version = get("settings-about-version");
    const engineVersion = get("settings-about-engine-version");
    const dataDir = get("settings-about-data-dir");
    const storageDataDir = get("settings-storage-data-dir");
    if (!invoke) return;
    try {
      const boot = await loader.run(() => invoke("prod_boot_hint")) as
        | Settled<{ version?: string; engineVersion?: string; dataDir?: string } | null>;
      if (!boot.current) return;
      const hint = boot.value;
      if (version) version.textContent = hint?.version || "未知";
      if (engineVersion) engineVersion.textContent = hint?.engineVersion || "未知";
      if (dataDir) dataDir.textContent = hint?.dataDir || "未知";
      if (storageDataDir) storageDataDir.textContent = hint?.dataDir || "未知";
    } catch {
      if (version) version.textContent = "未知";
      if (engineVersion) engineVersion.textContent = "未知";
      if (dataDir) dataDir.textContent = "未知";
      if (storageDataDir) storageDataDir.textContent = "未知";
    }
  }

  function renderWorkspacePrefs() {
    const prefs = readWorkspacePrefs?.();
    if (!prefs) return;
    if (histogramVisible) histogramVisible.checked = prefs.histogramVisible;
    if (endpointsVisible) endpointsVisible.checked = prefs.endpointsVisible;
    if (historyOpen) historyOpen.checked = prefs.historyOpen;
  }

  async function renderBackupStatus() {
    if (!invoke) return;
    try {
      const status = await loader.run(() => invoke("prod_auto_backup_status")) as Settled<{
        lastSuccess?: { createdAt?: number } | null;
        lastFailure?: unknown;
        busy?: boolean;
      } | null>;
      if (!status.current) return;
      const state = status.value;
      if (backupAuto) {
        const when = state?.lastSuccess?.createdAt
          ? new Date(Number(state.lastSuccess.createdAt) * 1000).toLocaleString()
          : "";
        const parts = [state?.lastSuccess ? `最近成功 ${when || "刚刚"}` : "尚无已验证的自动副本"];
        if (state?.busy) parts.push("正在创建");
        if (state?.lastFailure) parts.push("最近尝试失败");
        backupAuto.textContent = parts.join(" · ");
      }
    } catch {
      if (backupAuto) backupAuto.textContent = "状态读取失败";
    }
    try {
      const boot = await loader.run(() => invoke("prod_boot_status")) as Settled<{
        blocked?: boolean;
        code?: string;
        archiveAttached?: boolean;
      } | null>;
      if (!boot.current) return;
      if (bootStatus) {
        bootStatus.textContent = boot.value?.blocked
          ? `未通过（${boot.value.code || "受阻"}）`
          : (boot.value?.archiveAttached ? "已通过，档库已接入" : "已通过");
      }
    } catch {
      if (bootStatus) bootStatus.textContent = "状态读取失败";
    }
  }

  async function renderModelsStatus() {
    if (!invoke || !modelsStatus) return;
    try {
      const result = await loader.run(() => invoke("prod_local_model_catalog")) as Settled<{
        capabilities?: Array<{ readiness?: string }>;
      } | null>;
      if (!result.current) return;
      const caps = Array.isArray(result.value?.capabilities) ? result.value.capabilities : [];
      const ready = caps.filter((cap) => cap.readiness === "ready").length;
      const pending = caps.filter((cap) => cap.readiness === "missing" || cap.readiness === "pending_verify").length;
      modelsStatus.textContent = caps.length
        ? `已就绪 ${ready} / ${caps.length} 项${pending ? ` · ${pending} 项待准备` : ""}`
        : "暂无能力条目";
    } catch {
      modelsStatus.textContent = "状态读取失败";
    }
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
    const occupied = Object.entries(prefs.shortcuts);
    if (!occupied.length) {
      const empty = doc.createElement("span");
      empty.className = "settings-help";
      empty.textContent = "暂无自定义工具定位键。";
      shortcutList.append(empty);
      return;
    }
    for (const [toolId, combo] of occupied) {
      const row = doc.createElement("div");
      row.className = "settings-key-row";
      row.setAttribute("role", "listitem");
      const name = doc.createElement("span");
      name.textContent = tools.find((t) => t.key === toolId)?.label ?? toolId;
      const key = doc.createElement("span");
      key.className = "settings-key-combo";
      key.textContent = combo;
      row.append(name, key);
      shortcutList.append(row);
    }
  }

  function onMarkKeyInput(action: { flag: string; label: string }, input: HTMLInputElement) {
    const raw = input.value.trim().toLowerCase();
    const current = loadMarkKeys(prefStorage());
    if (!/^[a-z0-9]$/.test(raw)) {
      if (note) note.textContent = "打标键只能是单个字母或数字";
      input.value = current[action.flag] ?? "";
      return;
    }
    const duplicate = MARK_ACTIONS.find((other) => other.flag !== action.flag && current[other.flag] === raw);
    if (duplicate) {
      if (note) note.textContent = `“${raw}” 已被「${duplicate.label}」使用`;
      input.value = current[action.flag] ?? "";
      return;
    }
    const next = { ...current, [action.flag]: raw };
    const ok = saveMarkKeys(prefStorage(), next);
    setMarkKeys(next);
    if (note) note.textContent = ok ? "" : ZH.settings.storageWarning;
    for (const other of Array.from(doc.querySelectorAll<HTMLInputElement>("[data-mark-flag]"))) {
      if (other === input) continue;
      const flag = other.dataset.markFlag ?? "";
      if (flag && next[flag]) other.value = next[flag];
    }
  }

  function renderMarkKeyInputs() {
    const keys = loadMarkKeys(prefStorage());
    const containers: Array<HTMLElement | null> = [markKeysContainer, markKeyRowList];
    for (const container of containers) {
      if (!container) continue;
      const asRow = container === markKeyRowList;
      container.replaceChildren();
      for (const action of MARK_ACTIONS) {
        const row = doc.createElement("label");
        row.className = asRow ? "settings-key-row" : "settings-mark-key";
        const name = doc.createElement("span");
        name.textContent = action.label;
        const input = doc.createElement("input");
        input.type = "text";
        input.maxLength = 1;
        input.size = 2;
        input.className = "settings-mark-key-input";
        input.value = keys[action.flag] ?? "";
        input.setAttribute("aria-label", `${action.label}快捷键`);
        input.title = `${action.label}快捷键，点击修改`;
        input.dataset.markFlag = action.flag;
        input.addEventListener("input", () => onMarkKeyInput(action, input));
        row.append(name, input);
        container.append(row);
      }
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
    // 每次重开设置都是新一轮：作废上一轮在途的预览/用量/状态请求。
    loader.begin();
    if (search) search.value = "";
    applySearch();
    activatePage(activePage);
    renderAppearance();
    renderCulling();
    renderWorkspacePrefs();
    renderMarkKeyInputs();
    renderShortcuts();
    renderFavorites();
    resources.refresh();
    storage.refresh();
    preferences.refresh();
    void renderBootHint();
    void renderBackupStatus();
    void renderModelsStatus();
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

  for (const item of navItems) {
    on(item, "click", () => activatePage(item.dataset.settingsPage ?? ""));
  }
  on(search, "input", () => applySearch());

  on(get("settings-reset-layout"), "click", () => {
    onResetLayout?.();
  });

  on(histogramVisible, "change", () => {
    if (histogramVisible) setWorkspacePref?.("histogramVisible", histogramVisible.checked);
  });
  on(endpointsVisible, "change", () => {
    if (endpointsVisible) setWorkspacePref?.("endpointsVisible", endpointsVisible.checked);
  });
  on(historyOpen, "change", () => {
    if (historyOpen) setWorkspacePref?.("historyOpen", historyOpen.checked);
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

  // V4-21/任务1：个人资源与导出入口引到现有工作区（由 chrome 先关闭设置再切换）。
  on(get("settings-open-style"), "click", () => onOpenStyle?.());
  on(get("settings-open-layout"), "click", () => onOpenLayout?.());
  on(get("settings-open-editor"), "click", () => onOpenEditor?.());
  // V4-22/任务1：选择性恢复独立入口；整库「打开备份与恢复…」入口保持原样。
  on(get("settings-selective-restore"), "click", () => onSelectiveRestore?.());

  function openPage(page: string) {
    if (!panels.some((panel) => panel.dataset.settingsPanel === page)) return;
    activatePage(page);
  }

  function dispose() {
    // 离页释放：页面监听随 AbortController 释放，在途异步结果一并作废。
    loader.invalidate();
    resources.dispose();
    preferences.dispose();
    storage.dispose();
    controller.abort();
    shortcutList?.replaceChildren();
    favoriteList?.replaceChildren();
  }

  onOpen();
  sync();
  return { sync, openPage, dispose };
}
