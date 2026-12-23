// 源码模块边界整理 · 桌面批：组图照片栏、网格与有界缩略图。
// 只持有缩略图缓存与请求代次；组图清单、勾选、星标和当前照片仍由页面拥有。
import {
  isGroup,
  selectedCountLabel,
  starredPhotoIds,
  stepPhotoId,
  toggleSelection,
  clearSelection,
} from "./workspace_ui.js";
import { gridInitialFocus } from "../shared/focus_scope.js";
import { isMergedMember } from "./pairing_view.js";
import {
  compareReady,
  compareStatusText,
  createPhotoCompareState,
  pickForCompare,
  sideOf,
} from "./photo_compare.js";

export function createWorkspaceView({
  document: doc,
  invoke,
  photoControls,
  readWorkspace,
  readGridOpen,
  readSourceId,
  readBrowseMode,
  readPairView,
  readGridEntries,
  readCardSelection,
  onCardSelection,
  onPairToggle,
  onGridFilter,
  onClearSelection,
  onWorkspaceChange,
  onGridChange,
  onActivate,
  onChooseJpeg,
  onStar,
  onComparePick,
  onCompareView,
  onCompareCancel,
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
    gridFilter: doc.getElementById("grid-filter"),
    gridDensity: doc.getElementById("grid-density"),
    gridCompare: doc.getElementById("grid-compare"),
    gridCompareBar: doc.getElementById("grid-compare-bar"),
    gridCompareStatus: doc.getElementById("grid-compare-status"),
    gridCompareView: doc.getElementById("grid-compare-view"),
    gridCompareCancel: doc.getElementById("grid-compare-cancel"),
    selectedClear: doc.getElementById("selected-clear"),
  };
  const thumbCache = new Map();
  let generation = 0;
  // C22：网格仅显示筛选；只影响可视卡片，不改组范围、星标或勾选。默认 9（3×3）。
  let gridFilter = "all";
  let gridDensity = 9;
  // C22 D2：双图选取模式；left/right 由点选顺序决定，独立于星标与勾选。
  let compareSel = createPhotoCompareState();

  function clear() {
    for (const url of thumbCache.values()) URL.revokeObjectURL(url);
    thumbCache.clear();
  }

  function reset() {
    generation += 1;
    clear();
    gridFilter = "all";
    gridDensity = 9;
    compareSel = createPhotoCompareState();
  }

  /** C22：可见卡片按视图与筛选决定；星标投影只影响照片条，网格仍看全组或只看星标。 */
  function visibleEntries() {
    const group = readWorkspace();
    if (!isGroup(group)) return [];
    // V3-05/3.1：合并卡片只保留锚点（RAW），被合并的 JPEG 不单独显示；
    // 照片条（非网格）仍按星标投影，不额外合并，避免改动既有条带语义。
    const pairView = readGridOpen() ? readPairView?.() : null;
    const merged = (e) => !pairView || !isMergedMember(pairView, e.photoId)
      || pairView.byAnchor?.get(e.photoId)?.anchorId === e.photoId;
    if (!readGridOpen()) {
      const stars = new Set(starredPhotoIds(group));
      return group.entries.filter((e) => stars.has(e.photoId));
    }
    if (readGridEntries) return readGridEntries();
    if (gridFilter === "starred") {
      const stars = new Set(starredPhotoIds(group));
      return group.entries.filter((e) => stars.has(e.photoId) && merged(e));
    }
    return group.entries.filter(merged);
  }

  /** 照片栏只请求可见星标；网格最多 64 张前端驻留，与 D5 上限一致。 */
  function visiblePhotoIds() {
    const entries = visibleEntries();
    if (readGridOpen()) return entries.slice(0, 64).map((e) => e.photoId);
    return entries.map((e) => e.photoId);
  }

  /** 串行 1 个工作位；换组/切视图时递增代次淘汰排队与迟到回包。 */
  async function refreshThumbs() {
    const group = readWorkspace();
    if (!isGroup(group) || !group.workspaceId) return;
    const ticket = ++generation;
    const ids = readGridOpen()
      ? [...el.gridSlot.querySelectorAll("[data-photo-card]")].filter((card) => {
        const img = card.getBoundingClientRect();
        const grid = el.gridSlot.getBoundingClientRect();
        return img.top < grid.bottom + 120 && img.bottom > grid.top - 120;
      }).map((card) => card.dataset.photoCard).slice(0, 32)
      : visiblePhotoIds().slice(0, 32);
    for (const photoId of ids) {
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
        const cards = doc.querySelectorAll(`[data-photo-card="${CSS.escape(photoId)}"] .thumb-placeholder`);
        const entry = group.entries.find((item) => item.photoId === photoId);
        const isRaw = /\.(nef|cr[23]|arw|raf|dng|orf|rw2|nrw)$/i.test(entry?.name ?? "");
        for (const placeholder of cards) {
          placeholder.textContent = isRaw ? "RAW · 暂无缩略图" : "预览不可用";
        }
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
    const pairView = readPairView?.();
    const pairGroup = readGridOpen() && !entry.explicitSide ? pairView?.byAnchor?.get(entry.photoId) : null;
    const checked = pairGroup ? (readCardSelection?.(entry.photoId) ?? group.selected.includes(entry.photoId))
      : group.selected.includes(entry.photoId);
    // 合并卡片：修 RAW 或修其配对 JPEG 时都算「当前」，便于找回所选成员。
    const isCurrent = entry.photoId === group.currentId
      || Boolean(pairGroup && pairGroup.jpegId === group.currentId);
    const card = doc.createElement("div");
    card.className = "photo-card";
    card.dataset.photoCard = entry.photoId;
    card.dataset.current = isCurrent ? "1" : "0";
    card.dataset.selected = checked ? "1" : "0";
    card.dataset.starred = starredPhotoIds(group).includes(entry.photoId) ? "1" : "0";
    card.dataset.failed = entry.failed ? "1" : "0";
    const compareSide = compareSel.active ? sideOf(compareSel, entry.photoId) : null;
    if (compareSide) card.dataset.compareSide = compareSide;
    card.setAttribute("role", "listitem");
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
    const meta = doc.createElement("span");
    meta.className = "photo-meta";
    meta.append(label);
    open.append(box, meta);
    // V3-05/3.1：合并卡片标注双格式与文件数（默认修 RAW，点卡片即激活 RAW 锚点）。
    if (pairGroup) {
      const flag = doc.createElement("span");
      flag.className = "pair-flag";
      flag.textContent = "RAW + JPEG";
      flag.setAttribute("aria-label", "同一次拍摄的 RAW 与 JPEG，默认修 RAW");
      meta.append(flag);
      // V3-05/3.3：明确指定 JPEG 单独进修图（不改 RAW 的版本/历史）。
      const jpegBtn = doc.createElement("button");
      jpegBtn.type = "button";
      jpegBtn.className = "pair-choose-jpeg";
      jpegBtn.dataset.chooseJpeg = pairGroup.jpegId;
      jpegBtn.textContent = "修 JPEG";
      jpegBtn.setAttribute("aria-label", `单独修同组的 JPEG（${group.entries.find((e) => e.photoId === pairGroup.jpegId)?.name ?? "JPEG"}）`);
      card._jpegBtn = jpegBtn;
    }
    if (isCurrent) {
      const editing = doc.createElement("span");
      editing.className = "editing-flag";
      editing.textContent = pairGroup && group.currentId === pairGroup.jpegId
        ? "正在编辑 · JPEG" : "正在编辑";
      open.append(editing);
    }
    // C22：星标控件（左上）与勾选（右上）彼此独立；文字与 aria-pressed 可辨。
    const star = doc.createElement("button");
    star.type = "button";
    star.className = "photo-star";
    star.dataset.starPhoto = entry.photoId;
    star.textContent = card.dataset.starred === "1" ? "★" : "☆";
    star.setAttribute("aria-pressed", card.dataset.starred === "1" ? "true" : "false");
    star.setAttribute("aria-label", `${card.dataset.starred === "1" ? "取消星标" : "打星"} ${entry.name}`);
    const check = doc.createElement("input");
    check.type = "checkbox";
    check.className = "photo-select";
    check.checked = checked;
    if (pairGroup && readCardSelection) check.dataset.selectPair = "1";
    check.dataset.selectPhoto = entry.photoId;
    check.setAttribute("aria-label", `选择 ${entry.name}`);
    card.append(open, star, check);
    const actions = doc.createElement("div");
    actions.className = "photo-card-actions";
    if (card._jpegBtn) actions.append(card._jpegBtn);
    const fold = pairGroup ?? (entry.explicitSide ? pairView?.byAnchor?.get(pairView.anchorOf.get(entry.photoId)) : null);
    if (fold && onPairToggle) {
      const button = doc.createElement("button");
      button.type = "button";
      button.className = "pair-toggle";
      button.textContent = pairGroup ? "展开配对" : "收起配对";
      button.addEventListener("click", (event) => {
        event.stopPropagation();
        onPairToggle(fold.anchorId, Boolean(pairGroup));
      });
      actions.append(button);
    }
    card.append(actions);
    return card;
  }

  function render() {
    const group = readWorkspace();
    // V3-05/2.1：纯浏览清单（尚未激活任何照片）也显示选片网格。
    const active = isGroup(group) && (Boolean(readSourceId()) || Boolean(readBrowseMode?.()));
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
    // C22：照片条只投影星标；零星标只留可见的展开入口。
    const starEntries = visibleEntries();
    if (!gridOpen && starEntries.length === 0) {
      const empty = doc.createElement("span");
      empty.className = "strip-empty";
      empty.textContent = "暂无星标 · 点「展开选图」";
      el.strip.replaceChildren(empty);
    } else {
      el.strip.replaceChildren(...starEntries.map(makePhotoCard));
    }
    if (gridOpen) {
      el.gridSlot.dataset.density = String(gridDensity);
      el.gridSlot.replaceChildren(...starEntries.map(makePhotoCard));
    } else {
      el.gridSlot.replaceChildren();
    }
    el.gridFilter.setAttribute("aria-pressed", gridFilter === "starred" ? "true" : "false");
    el.gridFilter.textContent = gridFilter === "starred" ? "显示全部" : "只看星标";
    el.gridDensity.textContent = gridDensity === 9 ? "9 张/屏" : "16 张/屏";
    // C22 D2：选取模式的左右反馈与「查看比较」启用态。
    el.gridCompare.setAttribute("aria-pressed", compareSel.active ? "true" : "false");
    el.gridCompareBar.hidden = !compareSel.active;
    if (compareSel.active) {
      const group = readWorkspace();
      el.gridCompareStatus.textContent = compareStatusText(
        compareSel,
        (id) => group.entries.find((e) => e.photoId === id)?.name ?? id,
      );
      el.gridCompareView.disabled = !compareReady(compareSel);
    }
    el.prev.disabled = !stepPhotoId(group, -1);
    el.next.disabled = !stepPhotoId(group, 1);
  }

  function setGridEnabled(on) {
    for (const control of photoControls) control.disabled = on || doc.body.dataset.blank === "1";
  }

  for (const container of [el.strip, el.gridSlot]) {
    container.addEventListener("click", (event) => {
      // 勾选框与星标按钮各有自己的处理，不能冒泡成「打开这张」。
      if (event.target.closest("[data-select-photo]")) return;
      const star = event.target.closest("[data-star-photo]");
      if (star) {
        const id = star.dataset.starPhoto;
        onStar(id, star.getAttribute("aria-pressed") !== "true");
        return;
      }
      // V3-05/3.3：明确指定同组 JPEG 进修图（不冒泡成打开合并卡的 RAW）。
      const jpeg = event.target.closest("[data-choose-jpeg]");
      if (jpeg) {
        onChooseJpeg?.(jpeg.dataset.chooseJpeg);
        return;
      }
      const id = event.target.closest("[data-photo-card]")?.dataset.photoCard;
      if (!id) return;
      // C22 D2：选取模式内点卡片只改左右选择，不切图、不打星、不改勾选。
      if (compareSel.active) {
        compareSel = pickForCompare(compareSel, id);
        onComparePick?.(compareSel);
        render();
        return;
      }
      const open = event.target.closest("[data-open-photo]");
      if (open) {
        onActivate(open.dataset.openPhoto);
        return;
      }
      onActivate(id);
    });
    container.addEventListener("change", (event) => {
      const check = event.target.closest("[data-select-photo]");
      if (!check) return;
      if (check.dataset.selectPair) {
        onCardSelection?.(check.dataset.selectPhoto, check.checked);
      } else {
        onWorkspaceChange(toggleSelection(readWorkspace(), check.dataset.selectPhoto));
      }
      const id = check.dataset.selectPhoto;
      render();
      container.querySelector(`[data-select-photo="${CSS.escape(id)}"]`)?.focus({ preventScroll: true });
    });
  }
  let scrollTimer;
  el.gridSlot.addEventListener("scroll", () => {
    clearTimeout(scrollTimer);
    scrollTimer = setTimeout(() => { void refreshThumbs(); }, 120);
  }, { passive: true });
  el.prev.addEventListener("click", () => {
    const next = stepPhotoId(readWorkspace(), -1);
    if (next) onActivate(next);
  });
  el.next.addEventListener("click", () => {
    const next = stepPhotoId(readWorkspace(), 1);
    if (next) onActivate(next);
  });
  // C22 R01：清空勾选在网格工具区常驻，不依赖照片条是否有星标。
  el.selectedClear.addEventListener("click", () => {
    onClearSelection?.();
    onWorkspaceChange(clearSelection(readWorkspace()));
    render();
  });
  el.gridOpen.addEventListener("click", () => onGridChange(true));
  el.gridBack.addEventListener("click", () => onGridChange(false));
  el.gridFilter.addEventListener("click", () => {
    gridFilter = gridFilter === "starred" ? "all" : "starred";
    onGridFilter?.(gridFilter === "starred");
    render();
    // 焦点跟随可见卡片；筛选后当前图不可见时落在筛选控件本身。
    const focusTarget = gridInitialFocus(el.gridSlot, readWorkspace().currentId, doc) ?? el.gridFilter;
    focusTarget.focus?.();
  });
  el.gridDensity.addEventListener("click", () => {
    gridDensity = gridDensity === 9 ? 16 : 9;
    render();
    const focusTarget = gridInitialFocus(el.gridSlot, readWorkspace().currentId, doc) ?? el.gridDensity;
    focusTarget.focus?.();
  });
  // C22 D2/R03：独立双图比较模式；Esc 只退一层（查看层回网格、选取内只取消）。
  el.gridCompare.addEventListener("click", () => {
    compareSel = createPhotoCompareState();
    compareSel.active = true;
    render();
    el.gridCompareStatus.focus?.();
    onComparePick?.(compareSel);
  });
  el.gridCompareCancel.addEventListener("click", () => {
    compareSel = createPhotoCompareState();
    render();
    onCompareCancel?.();
    el.gridCompare.focus?.();
  });
  el.gridCompareView.addEventListener("click", () => {
    if (!compareReady(compareSel)) return;
    onCompareView?.(compareSel.left, compareSel.right);
  });

  /** 查看层退出后回到网格、聚焦双图比较按钮；不切图。 */
  function returnFromCompareView() {
    compareSel = createPhotoCompareState();
    render();
    el.gridCompare.focus?.();
  }

  return {
    clear, reset, refreshThumbs, render, setGridEnabled,
    gridEl: el.grid, returnFromCompareView,
    isCompareSelecting: () => compareSel.active,
    cancelCompareSelection: () => {
      compareSel = createPhotoCompareState();
      render();
    },
  };
}
