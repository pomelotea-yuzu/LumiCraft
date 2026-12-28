import { createThemeController } from "./theme_prefs.js";

export function bindDesktopShell(doc, { onSelectCulling, onSelectEditor, onSelectLayout, onThemeChange, onDirectJpeg, themeController }) {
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
  on(get("theme"), "click", () => theme.toggle());

  const file = get("file-menu-wrap");
  const toggle = get("file-menu-btn");
  const menu = get("file-menu");
  function setMenuOpen(open, focus = false) {
    file?.classList.toggle("open", open);
    toggle?.setAttribute("aria-expanded", String(open));
    if (focus) (open ? menu?.querySelector("button:not([hidden])") : toggle)?.focus?.();
  }
  on(toggle, "click", () => setMenuOpen(!file?.classList.contains("open"), true));
  on(menu, "click", (event) => {
    if (event.target.closest("button")) setMenuOpen(false, true);
  }, true);
  on(file, "focusout", (event) => {
    if (!file?.contains(event.relatedTarget)) setMenuOpen(false);
  });
  on(file, "keydown", (event) => {
    if (event.key === "Escape" && file?.classList.contains("open")) {
      event.stopPropagation();
      setMenuOpen(false, true);
    }
  });

  const variants = get("variant-actions");
  const summary = variants?.querySelector("summary");
  const closeVariants = () => {
    summary?.focus?.();
    if (variants) variants.open = false;
  };
  on(variants, "click", (event) => {
    if (event.target.closest("button")) closeVariants();
  }, true);
  on(variants, "focusout", (event) => {
    if (!variants?.contains(event.relatedTarget) && variants) variants.open = false;
  });
  on(variants, "keydown", (event) => {
    if (event.key === "Escape" && variants?.open) {
      event.stopPropagation();
      closeVariants();
    }
  });
  on(doc, "pointerdown", (event) => {
    if (!file?.contains(event.target)) setMenuOpen(false);
    if (variants && !variants.contains(event.target)) variants.open = false;
  });
  on(get("ws-cull"), "click", onSelectCulling);
  on(get("ws-edit"), "click", onSelectEditor);
  on(get("ws-layout"), "click", onSelectLayout);
  on(get("view-direct"), "click", onDirectJpeg);

  function dispose() {
    controller.abort();
    setMenuOpen(false);
    closeVariants();
  }

  return { theme, dispose };
}
