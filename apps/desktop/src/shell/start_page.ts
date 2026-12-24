// V4-06/1.1 · 品牌启动页与统一设置入口。
// 只负责首屏入口状态、设置对话框的焦点层与启动检查可达性；
// 最近工作卡片与设置内容由各自模块提供，不在这里重算成像或工作区状态。

import { ZH } from "./i18n_zh.js";

export interface StartPageDeps {
  document: Document;
  openTopLayer: (el: HTMLElement, initial?: HTMLElement | null, dismiss?: () => void) => void;
  closeTopLayer: (el: HTMLElement) => void;
  onOpenSettings?: () => void;
}

export interface StartPage {
  openSettings: () => void;
  closeSettings: () => void;
  setHasRecent: (has: boolean, showEmpty?: boolean) => void;
}

export function createStartPage({ document, openTopLayer, closeTopLayer, onOpenSettings }: StartPageDeps): StartPage {
  const get = (id: string) => document.getElementById(id);
  const settings = get("settings-dialog");
  const recentWork = get("recent-work");
  const recentEmpty = get("recent-work-empty");
  const title = get("start-title");

  function closeSettings() {
    if (!settings || settings.hidden) return;
    settings.hidden = true;
    closeTopLayer(settings);
  }

  function openSettings() {
    if (!settings || !settings.hidden) return;
    settings.hidden = false;
    onOpenSettings?.();
    openTopLayer(settings, get("settings-close"), closeSettings);
  }

  function setHasRecent(has: boolean, showEmpty = false) {
    document.body.dataset.recent = has ? "has" : "none";
    if (recentWork) recentWork.hidden = !has && !showEmpty;
    if (recentEmpty) recentEmpty.hidden = has || !showEmpty;
    if (title) title.textContent = has ? ZH.brand.titleHasRecent : ZH.brand.titleEmpty;
  }

  for (const id of ["blank-settings", "settings-open", "topbar-settings"]) {
    get(id)?.addEventListener("click", openSettings);
  }
  get("settings-close")?.addEventListener("click", closeSettings);
  get("settings-done")?.addEventListener("click", closeSettings);

  return { openSettings, closeSettings, setHasRecent };
}
