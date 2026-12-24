import { createThemeController } from "./theme_prefs.js";

export function bindDesktopShell(doc, { onSelectCulling, onSelectEditor, onSelectLayout, onThemeChange, onDirectJpeg, themeController }) {
  const get = (id) => doc.getElementById(id);
  // V4-06/3.1：外观偏好统一由 theme_prefs 管理；文件菜单与设置面板共用同一份状态。
  const theme = themeController ?? createThemeController({ document: doc, onThemeChange });
  get("theme").addEventListener("click", () => theme.toggle());

  const file = get("file-menu-wrap");
  const toggle = get("file-menu-btn");
  const menu = get("file-menu");
  function setMenuOpen(open, focus = false) {
    file.classList.toggle("open", open);
    toggle.setAttribute("aria-expanded", String(open));
    if (focus) (open ? menu.querySelector("button:not([hidden])") : toggle)?.focus();
  }
  toggle.addEventListener("click", () => setMenuOpen(!file.classList.contains("open"), true));
  menu.addEventListener("click", (event) => {
    if (event.target.closest("button")) setMenuOpen(false, true);
  }, true);
  file.addEventListener("focusout", (event) => {
    if (!file.contains(event.relatedTarget)) setMenuOpen(false);
  });
  file.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && file.classList.contains("open")) {
      event.stopPropagation();
      setMenuOpen(false, true);
    }
  });

  const variants = get("variant-actions");
  const summary = variants.querySelector("summary");
  const closeVariants = () => {
    summary.focus();
    variants.open = false;
  };
  variants.addEventListener("click", (event) => {
    if (event.target.closest("button")) closeVariants();
  }, true);
  variants.addEventListener("focusout", (event) => {
    if (!variants.contains(event.relatedTarget)) variants.open = false;
  });
  variants.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && variants.open) {
      event.stopPropagation();
      closeVariants();
    }
  });
  doc.addEventListener("pointerdown", (event) => {
    if (!file.contains(event.target)) setMenuOpen(false);
    if (!variants.contains(event.target)) variants.open = false;
  });
  get("ws-cull").addEventListener("click", onSelectCulling);
  get("ws-edit").addEventListener("click", onSelectEditor);
  get("ws-layout").addEventListener("click", onSelectLayout);
  get("view-direct").addEventListener("click", onDirectJpeg);
  return { theme };
}
