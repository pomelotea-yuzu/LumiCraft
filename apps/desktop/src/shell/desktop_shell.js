import { createThemeController } from "./theme_prefs.js";

export function bindDesktopShell(doc, { onSelectCulling, onSelectEditor, onSelectLayout, onThemeChange, onDirectJpeg, onGoHome, themeController }) {
  const get = (id) => doc.getElementById(id);
  // V4-06/3.1：外观偏好统一由 theme_prefs 管理；文件菜单与设置面板共用同一份状态。
  const theme = themeController ?? createThemeController({ document: doc, onThemeChange });
  const controller = new AbortController();
  const { signal } = controller;
  const on = (target, type, handler, options) => {
    if (!target?.addEventListener) return;
    const opts = typeof options === "boolean" ? { capture: options, signal } : { ...(options ?? {}), signal };
    target.addEventListener(type, handler, opts);
  };
  on(get("theme-toggle"), "click", () => theme.toggle());
  // FIX11：顶栏快捷外观切换（后台任务入口之前），与设置共用同一偏好。
  // FIX11：顶栏品牌按钮与系统「文件」菜单「返回首页」共用同一离页守门入口。
  on(get("home-btn"), "click", onGoHome);
  on(get("home-menu-item"), "click", onGoHome);

  const variants = get("variant-actions");
  const summary = variants?.querySelector("summary");
  const closeVariants = () => {
    summary?.focus?.();
    if (variants) variants.open = false;
  };
  on(variants, "click", (event) => {
    // 冒泡阶段再收起菜单：目标按钮的 click 已先处理。
    if (event.target.closest("button")) closeVariants();
  });
  on(variants, "focusout", (event) => {
    // relatedTarget 为空（焦点落到 body/窗口）在 WKWebView 点击菜单项时就会触发，
    // 直接收起 <details> 会把按钮从渲染树里撤掉、click 不派发；外部点击交给 pointerdown。
    if (event.relatedTarget && !variants?.contains(event.relatedTarget) && variants) variants.open = false;
  });
  on(variants, "keydown", (event) => {
    if (event.key === "Escape" && variants?.open) {
      event.stopPropagation();
      closeVariants();
    }
  });
  on(doc, "pointerdown", (event) => {
    if (variants && !variants.contains(event.target)) variants.open = false;
  });
  on(get("ws-cull"), "click", onSelectCulling);
  on(get("ws-edit"), "click", onSelectEditor);
  on(get("ws-layout"), "click", onSelectLayout);
  on(get("view-direct"), "click", onDirectJpeg);

  function dispose() {
    controller.abort();
    closeVariants();
  }

  return { theme, dispose };
}
