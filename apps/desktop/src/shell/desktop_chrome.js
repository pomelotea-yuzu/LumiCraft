// FIX10 · 任务25：启动页、设置、主题与顶栏文件菜单/工作区导航装配。
import { createStartPage } from "./start_page.js";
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
      // V4-21/任务1：个人资源与导出设置引到现有工作区；先收起设置再切换。
      onOpenStyle: () => { startPage.closeSettings(); onSelectEditor?.(); },
      onOpenLayout: () => { startPage.closeSettings(); onSelectLayout?.(); },
      onOpenEditor: () => { startPage.closeSettings(); onSelectEditor?.(); },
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
