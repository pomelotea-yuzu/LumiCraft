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
  dispose: () => void;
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
    openTopLayer(
      settings,
      settings.querySelector<HTMLElement>('.settings-nav-item[aria-current="true"]') ?? get("settings-back"),
      closeSettings,
    );
  }

  function setHasRecent(has: boolean, showEmpty = false) {
    document.body.dataset.recent = has ? "has" : "none";
    if (recentWork) recentWork.hidden = !has && !showEmpty;
    if (recentEmpty) recentEmpty.hidden = has || !showEmpty;
    if (title) title.textContent = has ? ZH.brand.titleHasRecent : ZH.brand.titleEmpty;
  }

  const cleanups: Array<() => void> = [];
  const on = (el: HTMLElement | null, event: string, fn: () => void) => {
    if (!el) return;
    el.addEventListener(event, fn);
    cleanups.push(() => el.removeEventListener(event, fn));
  };
  const iconText = () => {
    for (const id of ["topbar-settings"]) {
      on(get(id), "click", openSettings);
    }
    on(get("settings-back"), "click", closeSettings);
  };
  iconText();

  function dispose() {
    closeSettings();
    for (const cleanup of cleanups.splice(0).reverse()) cleanup();
    if (recentWork) recentWork.replaceChildren();
    if (recentEmpty) recentEmpty.hidden = true;
    if (title) title.textContent = "";
    delete document.body.dataset.recent;
  }

  return { openSettings, closeSettings, setHasRecent, dispose };
}
