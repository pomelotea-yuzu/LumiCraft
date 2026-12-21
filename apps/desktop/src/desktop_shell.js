const THEME_KEY = "lumicraft.theme";

export function bindDesktopShell(doc, { onSelectCulling, onSelectEditor, onSelectLayout, onThemeChange, onDirectJpeg }) {
  const get = (id) => doc.getElementById(id);
  const themeButton = get("theme");
  function applyTheme(theme) {
    const dark = theme === "dark";
    doc.body.dataset.theme = dark ? "dark" : "light";
    themeButton.textContent = dark ? "切换亮色" : "切换暗色";
  }
  try {
    applyTheme(doc.defaultView.localStorage.getItem(THEME_KEY));
  } catch {
    applyTheme("light");
  }
  themeButton.addEventListener("click", () => {
    const theme = doc.body.dataset.theme === "dark" ? "light" : "dark";
    applyTheme(theme);
    onThemeChange();
    try {
      doc.defaultView.localStorage.setItem(THEME_KEY, theme);
    } catch {
      // 本机存储不可用时，当前窗口仍应用所选主题。
    }
  });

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
}
