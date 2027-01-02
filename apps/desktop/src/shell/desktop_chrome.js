// FIX10 · 任务25：启动页、设置、主题与顶栏文件菜单/工作区导航装配。
import { createStartPage } from "./start_page.js";
import { createResourceShareDialog } from "./settings_share.js";
import { createResourceImportDialog } from "./settings_import.js";
import { createResourceReclaimDialog } from "./settings_reclaim.js";
import { createThemeController } from "./theme_prefs.js";
import { createSettingsDialog } from "./settings_dialog.js";
import { bindDesktopShell } from "./desktop_shell.js";

export function createDesktopChrome({
  document,
  invoke,
  listen,
  lifecycle,
  openTopLayer,
  closeTopLayer,
  refreshAppearance,
  readPanelModel,
  readWorkspaceView,
  readCuration,
  readWorkspacePrefs,
  setWorkspacePref,
  resetWorkspaceLayout,
  onSelectCulling,
  onSelectEditor,
  onSelectLayout,
  onDirectJpeg,
  onGoHome,
  onSelectiveRestore,
}) {
  let settingsDialog = null;
  let theme = null;
  let shell = null;
  const startPage = createStartPage({
    document,
    openTopLayer,
    closeTopLayer,
    onOpenSettings: () => settingsDialog?.sync(),
  });
  lifecycle?.add(() => startPage.dispose?.());
  startPage.setHasRecent(false);
  lifecycle?.subscribe(listen, "prod-open-settings", () => startPage.openSettings());
  // V4-24/1.1：工具入口把用户导向指定设置页（本机打开，不触发任何外部请求）。
  const onOpenSettingsPage = (event) => {
    const page = event?.detail?.page;
    startPage.openSettings();
    if (page) settingsDialog?.openPage?.(page);
  };
  document.addEventListener("lumicraft:open-settings", onOpenSettingsPage);
  lifecycle?.add(() => document.removeEventListener("lumicraft:open-settings", onOpenSettingsPage));

  function bindAppearance() {
    if (theme) return { theme, settingsDialog, shell };
    theme = createThemeController({
      document,
      onThemeChange: () => { refreshAppearance?.(); },
      onNativeTheme: (mode) => {
        void invoke("prod_set_window_theme", { mode }).catch(() => {});
      },
    });
    lifecycle?.add(() => theme.dispose?.());
    lifecycle?.subscribe(listen, "prod-system-theme", (event) => {
      theme.setSystemDark(Boolean(event?.payload?.dark));
    });
    // V4-21/任务4-5：资源分享对话框（独立顶层；从资源行分享按钮打开）。
    const shareDialog = createResourceShareDialog({
      document,
      invoke,
      openTopLayer,
      closeTopLayer,
      pickDirectory: async () => {
        const hint = await invoke("prod_boot_hint").catch(() => ({}));
        if (hint?.v421ShareDir) return hint.v421ShareDir;
        const chosen = await invoke("plugin:dialog|open", {
          options: { title: "选择发布位置", directory: true, multiple: false },
        }).catch(() => null);
        return typeof chosen === "string" ? chosen : (Array.isArray(chosen) ? chosen[0] : null);
      },
    });
    lifecycle?.add(() => shareDialog?.dispose?.());
    const importDialog = createResourceImportDialog({
      document,
      invoke,
      openTopLayer,
      closeTopLayer,
      pickDirectory: async () => {
        const hint = await invoke("prod_boot_hint").catch(() => ({}));
        if (hint?.v421ImportDir) return hint.v421ImportDir;
        const chosen = await invoke("plugin:dialog|open", {
          options: { title: "选择分享包目录", directory: true, multiple: false },
        }).catch(() => null);
        return typeof chosen === "string" ? chosen : (Array.isArray(chosen) ? chosen[0] : null);
      },
    });
    lifecycle?.add(() => importDialog?.dispose?.());
    const reclaimDialog = createResourceReclaimDialog({
      document,
      invoke,
      openTopLayer,
      closeTopLayer,
    });
    lifecycle?.add(() => reclaimDialog?.dispose?.());
    settingsDialog = createSettingsDialog({
      document,
      invoke,
      theme,
      readPanelModel,
      readWorkspaceView,
      readCuration,
      readWorkspacePrefs,
      setWorkspacePref,
      onOpen: () => {},
      onResetLayout: resetWorkspaceLayout,
      onShareEntry: (entry) => {
        startPage.closeSettings();
        shareDialog.open(entry);
      },
      onImportPackage: () => {
        startPage.closeSettings();
        importDialog.open();
      },
      onReclaimEntry: (entry) => {
        startPage.closeSettings();
        reclaimDialog.open(entry);
      },
      preferenceStorage: document.defaultView?.localStorage ?? null,
      onPreferencesApplied: () => {
        theme.refresh();
      },
      pickCacheDirectory: async () => {
        const chosen = await invoke("plugin:dialog|open", {
          options: { title: "选择缓存位置", directory: true, multiple: false },
        }).catch(() => null);
        return typeof chosen === "string" ? chosen : (Array.isArray(chosen) ? chosen[0] : null);
      },
      // V4-21/任务1：个人资源与导出设置引到现有工作区；先收起设置再切换。
      onOpenStyle: () => { startPage.closeSettings(); onSelectEditor?.(); },
      onOpenLayout: () => { startPage.closeSettings(); onSelectLayout?.(); },
      onOpenEditor: () => { startPage.closeSettings(); onSelectEditor?.(); },
      // V4-22/任务1：选择性恢复独立入口；先收起设置再打开顶层对话框。
      onSelectiveRestore: () => { startPage.closeSettings(); onSelectiveRestore?.(); },
    });
    lifecycle?.add(() => settingsDialog?.dispose?.());
    shell = bindDesktopShell(document, {
      themeController: theme,
      onSelectCulling,
      onSelectEditor,
      onSelectLayout,
      onThemeChange: () => { refreshAppearance?.(); },
      onDirectJpeg,
      onGoHome,
    });
    lifecycle?.add(() => shell?.dispose?.());
    return { theme, settingsDialog, shell };
  }

  function dispose() {
    shell?.dispose?.();
    settingsDialog?.dispose?.();
    theme?.dispose?.();
    startPage.dispose?.();
  }

  return {
    startPage,
    get theme() {
      return theme;
    },
    get settingsDialog() {
      return settingsDialog;
    },
    get shell() {
      return shell;
    },
    bindAppearance,
    sync() {
      settingsDialog?.sync();
    },
    dispose,
  };
}
