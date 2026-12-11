// 源码模块边界整理 · 桌面批：组图照片栏、网格与有界缩略图。
// 只持有缩略图缓存与请求代次；组图清单、勾选和当前照片仍由页面拥有。
import {
  isGroup,
  selectedCountLabel,
  stepPhotoId,
  toggleSelection,
  clearSelection,
} from "./workspace_ui.js";
import { gridInitialFocus } from "./focus_scope.js";

export function createWorkspaceView({
  document: doc,
  invoke,
  photoControls,
  readWorkspace,
  readGridOpen,
  readSourceId,
  onWorkspaceChange,
  onGridChange,
  onActivate,
  openTopLayer,
  closeTopLayer,
}) {
  const el = {
    bar: doc.getElementById("workspace-bar"),
    strip: doc.getElementById("strip-slot"),
    grid: doc.getElementById("grid-view"),
    gridSlot: doc.getElementById("grid-slot"),
    selectedCount: doc.getElementById("selected-count"),
    gridCount: doc.getElementById("grid-count"),
    prev: doc.getElementById("photo-prev"),
    next: doc.getElementById("photo-next"),
    gridOpen: doc.getElementById("grid-open"),
    gridBack: doc.getElementById("grid-back"),
    selectedClear: doc.getElementById("selected-clear"),
  };
  const thumbCache = new Map();
  let generation = 0;

  function clear() {
    for (const url of thumbCache.values()) URL.revokeObjectURL(url);
    thumbCache.clear();
  }

  function reset() {
    generation += 1;
    clear();
  }

  /** 照片栏只请求可见窗口；网格最多 64 张前端驻留，与 D5 上限一致。 */
  function visiblePhotoIds() {
    const group = readWorkspace();
    if (readGridOpen()) return group.entries.slice(0, 64).map((e) => e.photoId);
    const current = group.entries.findIndex((e) => e.photoId === group.currentId);
    const from = Math.max(0, Math.min(current < 0 ? 0 : current - 4, group.entries.length - 1));
    return group.entries.slice(from, from + 12).map((e) => e.photoId);
  }

  /** 串行 1 个工作位；换组/切视图时递增代次淘汰排队与迟到回包。 */
  async function refreshThumbs() {
    const group = readWorkspace();
    if (!isGroup(group) || !group.workspaceId) return;
    const ticket = ++generation;
    for (const photoId of visiblePhotoIds().slice(0, 32)) {
      if (ticket !== generation) return;
      if (thumbCache.has(photoId)) continue;
      try {
        const bytes = await invoke("prod_workspace_thumbnail", {
          workspaceId: group.workspaceId,
          photoId,
        });
        if (ticket !== generation) return;
        const url = URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: "image/png" }));
        thumbCache.set(photoId, url);
        updateThumb(photoId, url);
      } catch {
        // 缩略图失败只留占位，不影响开图与编辑。
      }
    }
  }

  function updateThumb(photoId, url) {
    for (const card of doc.querySelectorAll(`[data-photo-card="${photoId}"]`)) {
      const box = card.querySelector(".thumb-box");
      if (!box) continue;
      box.textContent = "";
      const image = doc.createElement("img");
      image.src = url;
      image.alt = "";
      box.append(image);
    }
  }

  function makePhotoCard(entry) {
    const group = readWorkspace();
    const card = doc.createElement("div");
    card.className = "photo-card";
    card.dataset.photoCard = entry.photoId;
    card.dataset.current = entry.photoId === group.currentId ? "1" : "0";
    card.dataset.selected = group.selected.includes(entry.photoId) ? "1" : "0";
    card.dataset.failed = entry.failed ? "1" : "0";
    card.setAttribute("role", "listitem");
    const isCurrent = entry.photoId === group.currentId;
    const open = doc.createElement("button");
    open.type = "button";
    open.className = "photo-open";
    open.dataset.openPhoto = entry.photoId;
    open.title = entry.name;
    // UI03 D1：当前正在编辑用文字与原生 aria-current 同时可辨，不只靠边框颜色。
    open.setAttribute("aria-label", `打开 ${entry.name}${isCurrent ? "（正在编辑）" : ""}`);
    if (isCurrent) open.setAttribute("aria-current", "true");
    else open.removeAttribute("aria-current");
    const box = doc.createElement("div");
    box.className = "thumb-box";
    const url = thumbCache.get(entry.photoId);
    if (url) {
      const image = doc.createElement("img");
      image.src = url;
      image.alt = "";
      box.append(image);
    } else {
      const placeholder = doc.createElement("span");
      placeholder.className = "thumb-placeholder";
      placeholder.textContent = entry.failed ? "打不开" : entry.name;
      box.append(placeholder);
    }
    const label = doc.createElement("span");
    label.className = "photo-name";
    label.textContent = entry.name;
    open.append(box, label);
    if (isCurrent) {
      const editing = doc.createElement("span");
      editing.className = "editing-flag";
      editing.textContent = "正在编辑";
      open.append(editing);
    }
    const check = doc.createElement("input");
    check.type = "checkbox";
    check.className = "photo-select";
    check.checked = group.selected.includes(entry.photoId);
    check.dataset.selectPhoto = entry.photoId;
    check.setAttribute("aria-label", `选择 ${entry.name}`);
    card.append(open, check);
    return card;
  }

  function render() {
    const group = readWorkspace();
    const active = isGroup(group) && Boolean(readSourceId());
    const gridOpen = readGridOpen();
    el.bar.hidden = !active;
    el.grid.hidden = !active || !gridOpen;
    doc.body.dataset.grid = active && gridOpen ? "1" : "0";
    if (!active) {
      el.strip.replaceChildren();
      el.gridSlot.replaceChildren();
      return;
    }
    const count = selectedCountLabel(group);
    el.selectedCount.textContent = count;
    el.gridCount.textContent = count;
    el.strip.replaceChildren(...group.entries.map(makePhotoCard));
    el.gridSlot.replaceChildren(...group.entries.map(makePhotoCard));
    el.prev.disabled = !stepPhotoId(group, -1);
    el.next.disabled = !stepPhotoId(group, 1);
  }

  function setGridEnabled(on) {
    for (const control of photoControls) control.disabled = on || doc.body.dataset.blank === "1";
    doc.getElementById("export-open").disabled = on;
  }

  for (const container of [el.strip, el.gridSlot]) {
    container.addEventListener("click", (event) => {
      // 勾选框的点击只走 change，不能冒泡成「打开这张」。
      if (event.target.closest("[data-select-photo]")) return;
      const open = event.target.closest("[data-open-photo]");
      if (open) {
        onActivate(open.dataset.openPhoto);
        return;
      }
      const id = event.target.closest("[data-photo-card]")?.dataset.photoCard;
      if (id) onActivate(id);
    });
    container.addEventListener("change", (event) => {
      const check = event.target.closest("[data-select-photo]");
      if (!check) return;
      onWorkspaceChange(toggleSelection(readWorkspace(), check.dataset.selectPhoto));
      render();
    });
  }
  el.prev.addEventListener("click", () => {
    const next = stepPhotoId(readWorkspace(), -1);
    if (next) onActivate(next);
  });
  el.next.addEventListener("click", () => {
    const next = stepPhotoId(readWorkspace(), 1);
    if (next) onActivate(next);
  });
  el.selectedClear.addEventListener("click", () => {
    onWorkspaceChange(clearSelection(readWorkspace()));
    render();
  });
  el.gridOpen.addEventListener("click", () => onGridChange(true));
  el.gridBack.addEventListener("click", () => onGridChange(false));

  return { clear, reset, refreshThumbs, render, setGridEnabled, gridEl: el.grid };
}
