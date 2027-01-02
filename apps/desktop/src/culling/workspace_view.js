// 源码模块边界整理 · 桌面批：组图照片栏、网格与有界缩略图。
// V4-04/2.1：网格与照片带共用正式 TS 卡片组件；以「缩略图大小」替代「几张/屏」，
// 按实际宽度测量文件名单行显示并保留完整扩展名；缩放或重排不重建卡片，保留焦点、滚动与勾选。
import {
  isGroup,
  selectedCountLabel,
  selectedPhotoIds,
  starredPhotoIds,
  stepPhotoId,
  toggleSelection,
  clearSelection,
} from "./workspace_ui.js";
import { MARK_LABEL } from "./mark_controller.js";
import { createPhotoCard } from "./photo_card.js";
import { stripNeighbor } from "./strip_projection.js";
import { classifyCullingKey } from "./culling_keys.js";
import { createThumbnailLoader } from "./thumbnail_loader.js";
import { gridInitialFocus } from "../shared/focus_scope.js";
import { isMergedMember } from "./pairing_view.js";
import { compareButtonLabel } from "./compare_candidates.js";
import {
  buildPhotoIndex,
  buildRowWindow,
  buildStripWindow,
  estimateGridCardHeight,
  gridColumns,
  scrollOffsetForIndex,
} from "./visible_window.js";
import {
  THUMB_DEFAULT,
  clampThumbSize,
  loadThumbSize,
  pinchThumbSize,
  saveThumbSize,
  wheelZoomThumbSize,
} from "./thumb_size_prefs.js";

export function createWorkspaceView({
  document: doc,
  window: win,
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
  onViewLarge,
  onChooseJpeg,
  onPairConfirm,
  onMark,
  readFlag,
  readStrip,
  onRetryStrip,
  onExpandFolder,
  onStar,
  readComparePlan,
  openTopLayer,
  closeTopLayer,
}) {
  const prefStorage = () => win?.localStorage ?? doc.defaultView?.localStorage ?? null;
  const el = {
    bar: doc.getElementById("workspace-bar"),
    strip: doc.getElementById("strip-slot"),
    stripNote: doc.getElementById("strip-note"),
    stripRetry: doc.getElementById("strip-retry"),
    stripMore: doc.getElementById("strip-more"),
    expandFolder: doc.getElementById("strip-expand-folder"),
    grid: doc.getElementById("grid-view"),
    gridSlot: doc.getElementById("grid-slot"),
    selectedCount: doc.getElementById("selected-count"),
    syncOpen: doc.getElementById("sync-open"),
    gridCount: doc.getElementById("grid-count"),
    prev: doc.getElementById("photo-prev"),
    next: doc.getElementById("photo-next"),
    gridOpen: doc.getElementById("grid-open"),
    gridBack: doc.getElementById("grid-back"),
    gridViewLarge: doc.getElementById("grid-view-large"),
    gridEnterEdit: doc.getElementById("grid-enter-edit"),
    gridFilter: doc.getElementById("grid-filter"),
    gridThumbSize: doc.getElementById("grid-thumb-size"),
    gridCompare: doc.getElementById("grid-compare"),
    gridCompareLabel: doc.getElementById("grid-compare-label"),
    gridMore: doc.getElementById("grid-more"),
    gridMoreSummary: doc.querySelector?.("#grid-more > summary") ?? null,
    browseContext: doc.getElementById("browse-context"),
    saveSlot: doc.getElementById("save-slot"),
    selectedClear: doc.getElementById("selected-clear"),
  };
  // V4-07/3.1-3.4：卡片按照片 ID 复用，只挂载当前视口的行/横向项；
  // 完整筛选、排序、勾选、配对标记仍由数据层持有，不受挂载窗口影响。
  const cards = new Map();
  let photoIndex = buildPhotoIndex(null);
  let gridEntries = [];
  let stripEntries = [];
  let gridRowHeights = new Map();
  let stripItemWidths = new Map();
  let gridWindow = null;
  let stripWindow = null;
  let windowTimer = null;
  let windowSource = null;
  let cardsSource = "";
  // 网格实测行高模板与持久占位节点：滚动时不重建卡片、不重设滚动位置。
  let gridLayoutKey = "";
  let gridRowHeightSample = 0;
  let gridTopSpacer = null;
  let gridBottomSpacer = null;
  let stripLeftSpacer = null;
  let stripRightSpacer = null;
  const thumbLoader = createThumbnailLoader({
    invoke: (cmd, args) => invoke(cmd, args),
    createObjectUrl: (bytes) => URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: "image/png" })),
    revokeObjectUrl: (url) => URL.revokeObjectURL(url),
    onState: (photoId, state) => applyThumbState(photoId, state),
    readSource: () => {
      const ws = readWorkspace();
      return ws?.workspaceId
        ? { workspaceId: ws.workspaceId, bindingGeneration: ws.bindingGeneration ?? 0 }
        : null;
    },
    isRaw: (photoId) => /\.(nef|cr[23]|arw|raf|dng|orf|rw2|nrw)$/i.test(
      photoIndex.byId.get(photoId)?.name ?? "",
    ),
    maxConcurrent: 4,
    maxCache: 64,
  });
  let thumbTimer = null;
  // V4-04/2.2：网格条目焦点身份——点击工具条按钮时活动元素已离开卡片，仍按最近卡片焦点定位。
  let lastGridFocusId = null;

  function thumbFields(photoId, fallbackName) {
    const state = thumbLoader.stateOf(photoId);
    if (state?.status === "ready") return { thumbUrl: state.url, thumbPlaceholder: fallbackName, thumbRetry: false };
    if (state?.status === "temporary") return { thumbUrl: null, thumbPlaceholder: state.label, thumbRetry: true };
    if (state?.status === "missing") return { thumbUrl: null, thumbPlaceholder: state.label, thumbRetry: false };
    return { thumbUrl: null, thumbPlaceholder: fallbackName, thumbRetry: false };
  }

  function applyThumbState(photoId, state) {
    const handle = cards.get(photoId);
    if (!handle) return;
    const failed = Boolean(readWorkspace()?.entries?.find((entry) => entry.photoId === photoId)?.failed);
    if (failed && state.status !== "ready") {
      handle.setThumb(null, "打不开", false);
      return;
    }
    if (state.status === "ready") handle.setThumb(state.url);
    else if (state.status === "temporary") handle.setThumb(null, state.label, true);
    else if (state.status === "missing") handle.setThumb(null, state.label, false);
    else handle.setThumb(null, undefined, false);
  }
  function failureReasonOf(photoId, entry) {
    if (entry?.reason) return entry.reason;
    return readWorkspace()?.entries?.find((item) => item.photoId === photoId)?.reason ?? null;
  }
  function gridThumbFields(photoId, name, failed) {
    const thumb = thumbFields(photoId, failed ? "打不开" : name);
    if (failed && !thumb.thumbUrl) return { thumbUrl: null, thumbPlaceholder: "打不开", thumbRetry: false };
    return thumb;
  }
  // C22：网格仅显示筛选；只影响可视卡片，不改组范围、星标或勾选。
  let gridFilter = "all";
  let thumbSize = loadThumbSize(prefStorage());
  let measureCtx = null;
  let measureFont = "";
  let refitTimer = null;

  function measureText(text, font) {
    if (!measureCtx) return text.length * 8;
    if (measureFont !== font) {
      measureCtx.font = font;
      measureFont = font;
    }
    return measureCtx.measureText(text).width;
  }

  function ensureMeasure() {
    if (measureCtx) return;
    try {
      const canvas = doc.createElement("canvas");
      measureCtx = typeof canvas.getContext === "function" ? canvas.getContext("2d") : null;
    } catch {
      measureCtx = null;
    }
  }

  function readFont(node) {
    const view = win ?? doc.defaultView;
    if (!view?.getComputedStyle) return "12px sans-serif";
    const style = view.getComputedStyle(node);
    if (style?.font) return style.font;
    return `${style?.fontSize || "12px"} ${style?.fontFamily || "sans-serif"}`;
  }

  const cardHandlers = {
    onMark: (id) => onMark?.(id),
    onRetryOpen: (id) => onActivate?.(id),
    onChooseJpeg: (id) => onChooseJpeg?.(id),
    onPairConfirm: (rawId, jpegId) => onPairConfirm?.(rawId, jpegId),
    onPairToggle: (anchorId, open) => onPairToggle?.(anchorId, open),
    onChooseSide: (photoId) => onChooseJpeg?.(photoId),
    measure: measureText,
    readFont,
    readWidth: (node) => node.clientWidth || 0,
  };

  function clear() {
    thumbLoader.releaseAll();
    cards.clear();
    gridEntries = [];
    stripEntries = [];
    gridWindow = null;
    stripWindow = null;
    gridRowHeights = new Map();
    stripItemWidths = new Map();
    gridLayoutKey = "";
    gridRowHeightSample = 0;
    windowSource = null;
    cardsSource = "";
  }

  function reset() {
    clear();
    lastGridFocusId = null;
    if (refitTimer) { clearTimeout(refitTimer); refitTimer = null; }
    if (thumbTimer) { clearTimeout(thumbTimer); thumbTimer = null; }
    if (windowTimer) { clearTimeout(windowTimer); windowTimer = null; }
    gridFilter = "all";
    thumbSize = loadThumbSize(prefStorage());
    if (el.gridSlot?.style?.setProperty) {
      el.gridSlot.style.setProperty("--thumb-size", `${thumbSize}px`);
    }
  }

  /** C22：可见卡片按视图与筛选决定；修图照片带改用精选投影（不再按星标投影）。 */
  function visibleEntries() {
    const group = readWorkspace();
    if (!isGroup(group)) return [];
    if (!readGridOpen()) return [];
    // V3-05/3.1：合并卡片只保留锚点（RAW），被合并的 JPEG 不单独显示。
    const pairView = readGridOpen() ? readPairView?.() : null;
    const merged = (e) => !pairView || !isMergedMember(pairView, e.photoId)
      || pairView.byAnchor?.get(e.photoId)?.anchorId === e.photoId;
    if (readGridEntries) return readGridEntries();
    if (gridFilter === "starred") {
      const stars = new Set(starredPhotoIds(group));
      return group.entries.filter((e) => stars.has(e.photoId) && merged(e));
    }
    return group.entries.filter(merged);
  }

  /** V4-04/3.4：只给实际显示的视图挂接小图请求；可见/定位项优先，有限预读邻项。 */
  function refreshThumbs() {
    const group = readWorkspace();
    if (!isGroup(group) || !group.workspaceId) return;
    if (readGridOpen()) {
      const gridRect = el.gridSlot.getBoundingClientRect?.() ?? { top: 0, bottom: 0 };
      const cardEls = [...el.gridSlot.querySelectorAll("[data-photo-card]")];
      const rects = cardEls.map((card) => card.getBoundingClientRect?.() ?? { top: 0, bottom: 0 });
      const visible = cardEls.filter((_, i) => rects[i].top < gridRect.bottom + 120 && rects[i].bottom > gridRect.top - 120)
        .map((card) => card.dataset.photoCard);
      const cardIds = new Set(cardEls.map((card) => card.dataset.photoCard));
      const focus = doc.activeElement?.closest?.("[data-photo-card]")?.dataset?.photoCard
        ?? lastGridFocusId
        ?? readWorkspace()?.currentId ?? null;
      const primary = (focus ? [focus, ...visible] : visible).filter((id) => cardIds.has(id));
      const visibleSet = new Set(visible);
      // 放大缩略图后可见卡片变少、行更少：预热已挂载的其余卡片与窗口相邻两行，
      // 避免滚动时新进入视野的卡片才开始请求/重建图片而闪白。
      const prefetch = [];
      const seenPrefetch = new Set([...primary, ...visibleSet]);
      const addPrefetch = (id) => {
        if (!id || seenPrefetch.has(id)) return;
        seenPrefetch.add(id);
        prefetch.push(id);
      };
      for (const card of cardEls) {
        const id = card.dataset.photoCard;
        if (!visibleSet.has(id)) addPrefetch(id);
      }
      const columns = gridWindow?.columns ?? 1;
      if (gridWindow) {
        const nextEnd = Math.min(gridEntries.length, gridWindow.endIndex + columns * 6);
        for (let i = gridWindow.endIndex; i < nextEnd; i += 1) addPrefetch(gridEntries[i]?.photoId);
        for (let i = gridWindow.startIndex - 1; i >= Math.max(0, gridWindow.startIndex - columns * 6); i -= 1) {
          addPrefetch(gridEntries[i]?.photoId);
        }
      }
      thumbLoader.setNeeds(primary, prefetch.slice(0, 40));
      return;
    }
    const stripRect = el.strip.getBoundingClientRect?.() ?? { left: 0, right: 0 };
    const cardEls = [...el.strip.querySelectorAll("[data-photo-card]")];
    const rects = cardEls.map((card) => card.getBoundingClientRect?.() ?? { left: 0, right: 0 });
    const visible = cardEls
      .filter((_, i) => rects[i].right > stripRect.left - 80 && rects[i].left < stripRect.right + 80)
      .map((card) => card.dataset.photoCard);
    const cardIds = new Set(cardEls.map((card) => card.dataset.photoCard));
    const current = readWorkspace()?.currentId ?? null;
    const primary = (current ? [current, ...visible] : visible).filter((id) => cardIds.has(id));
    const visibleSet = new Set(visible);
    const ids = cardEls.map((card) => card.dataset.photoCard);
    let lastVisible = -1;
    ids.forEach((id, index) => { if (visibleSet.has(id)) lastVisible = index; });
    // 有限预读：横向视口后方的少量邻项。
    const prefetch = ids.slice(lastVisible + 1, lastVisible + 3);
    thumbLoader.setNeeds(primary, prefetch);
  }

  function scheduleThumbRefresh(delay = 100) {
    if (thumbTimer) clearTimeout(thumbTimer);
    thumbTimer = setTimeout(() => {
      thumbTimer = null;
      refreshThumbs();
    }, delay);
  }

  /** 构造卡片模型：照片区与独立信息栏所需的状态、配对提示与辅助名称。 */
  function buildModel(entry, curated, index = photoIndex) {
    const group = readWorkspace();
    const entryOf = (id) => index.byId.get(id) ?? null;
    const flag = curated ? (entry.flag ?? 0) : (readFlag?.(entry.photoId) ?? entry.flag ?? 0);
    const confirmed = curated && entry.pair && entry.pair.rawId && entry.pair.jpegId
      ? entry.pair
      : null;
    const collapsedPair = confirmed && !entry.explicitSide
      ? { rawId: confirmed.rawId, jpegId: confirmed.jpegId, collapsed: true }
      : confirmed ? { rawId: confirmed.rawId, jpegId: confirmed.jpegId, collapsed: false } : null;
    const pairGroup = collapsedPair?.collapsed ? collapsedPair : null;
    const suggested = curated && !entry.pair && entry.suggestedPair
      ? {
        rawId: entry.suggestedPair.rawId,
        jpegId: entry.suggestedPair.jpegId,
        otherName: entryOf(entry.suggestedPair.rawId === entry.photoId ? entry.suggestedPair.jpegId : entry.suggestedPair.rawId)?.name
          ?? entry.suggestedPair.rawId,
      }
      : null;
    const memberChecked = Array.isArray(entry.members)
      && entry.members.some((member) => index.selected.has(member.photoId));
    const checked = pairGroup
      ? (Boolean(readCardSelection?.(entry.photoId)) || memberChecked)
      : index.selected.has(entry.photoId);
    const isCurrent = entry.photoId === group.currentId
      || Boolean(pairGroup && pairGroup.jpegId === group.currentId);
    const currentIsJpeg = Boolean(pairGroup && group.currentId === pairGroup.jpegId);
    const failed = Boolean(entry.failed)
      || Boolean(readWorkspace()?.entries?.find((item) => item.photoId === entry.photoId)?.failed);
    return {
      photoId: entry.photoId,
      name: entry.name,
      failed,
      failReason: failed ? failureReasonOf(entry.photoId, entry) : null,
      ...gridThumbFields(entry.photoId, entry.name, failed),
      isCurrent,
      editingLabel: isCurrent ? (currentIsJpeg ? "当前 · JPEG" : "当前") : "",
      starred: index.starred.has(entry.photoId),
      checked,
      flag,
      markLabel: MARK_LABEL[flag] ?? "未标记",
      selectPair: Boolean(pairGroup && readCardSelection),
      pairMembers: pairGroup ? [pairGroup.rawId, pairGroup.jpegId] : [],
      pair: collapsedPair,
      jpegName: confirmed ? (entryOf(confirmed.jpegId)?.name ?? null) : null,
      suggested,
      explicitSide: Boolean(curated && entry.explicitSide),
      compareSide: null,
    };
  }

  /** 修图照片带卡片模型：来自 TS 精选投影条目，显示当前/勾选/选片状态与配对续修侧。 */
  function buildStripModel(entry, index = photoIndex) {
    const group = readWorkspace();
    const flag = entry.flag ?? 0;
    const currentId = group.currentId;
    const isCurrent = currentId != null
      && (entry.photoId === currentId || (entry.memberIds ?? []).includes(currentId));
    const pairBoth = entry.sides && entry.sides.length > 1 && entry.rawId && entry.jpegId;
    const pair = null;
    const checked = (entry.memberIds?.length ? entry.memberIds : [entry.photoId])
      .some((id) => index.selected.has(id));
    const otherSide = pairBoth ? entry.sides.find((side) => side.photoId !== entry.photoId) : null;
    const sideSwitch = otherSide
      ? { photoId: otherSide.photoId, label: /\.(nef|cr[23]|arw|raf|dng|orf|rw2|nrw)$/i.test(otherSide.name) ? "修 RAW" : "修 JPEG" }
      : null;
    const jpegSide = pairBoth ? entry.sides.find((side) => side.photoId === entry.jpegId) : null;
    const failed = Boolean(entry.failed);
    return {
      photoId: entry.photoId,
      name: entry.name,
      failed,
      failReason: failed ? failureReasonOf(entry.photoId, entry) : null,
      ...gridThumbFields(entry.photoId, entry.name, failed),
      isCurrent,
      editingLabel: isCurrent ? "当前" : "",
      starred: false,
      checked,
      flag,
      markLabel: MARK_LABEL[flag] ?? "未标记",
      selectPair: false,
      pairMembers: [],
      pair,
      sideSwitch,
      jpegName: jpegSide?.name ?? null,
      suggested: null,
      explicitSide: false,
      compareSide: null,
    };
  }

  function spacer(kind, px, side) {
    const node = doc.createElement("div");
    node.className = kind === "grid" ? "grid-spacer" : "strip-spacer";
    node.dataset[`${kind}Spacer`] = side;
    node.setAttribute("aria-hidden", "true");
    // 占位自身与相邻卡片之间也占一个 gap，因此减去该 gap 才与全长偏移一致。
    const size = Math.max(0, px - (kind === "grid" ? 8 : 6));
    if (kind === "grid") node.style.height = `${Math.round(size)}px`;
    else node.style.width = `${Math.round(size)}px`;
    return node;
  }

  function ensureSpacers() {
    if (gridTopSpacer) return;
    gridTopSpacer = spacer("grid", 0, "top");
    gridBottomSpacer = spacer("grid", 0, "bottom");
    stripLeftSpacer = spacer("strip", 0, "left");
    stripRightSpacer = spacer("strip", 0, "right");
    for (const node of [gridTopSpacer, gridBottomSpacer, stripLeftSpacer, stripRightSpacer]) {
      node.hidden = true;
    }
  }

  function setSpacer(node, px, kind, side) {
    const gap = kind === "grid" ? 8 : 6;
    if (px > 0) {
      const size = Math.max(0, px - gap);
      if (kind === "grid") node.style.height = `${Math.round(size)}px`;
      else node.style.width = `${Math.round(size)}px`;
      node.hidden = false;
    } else {
      if (kind === "grid") node.style.height = "0px";
      else node.style.width = "0px";
      node.hidden = true;
    }
    return node;
  }

  /** 增量对齐节点序列：只移除/插入变化项，重叠卡片保持原位，避免整批重插导致掉帧。 */
  function syncChildren(container, desired) {
    let changed = false;
    const desiredSet = new Set(desired);
    for (const child of [...container.children]) {
      if (!desiredSet.has(child)) {
        child.remove();
        changed = true;
      }
    }
    desired.forEach((node, index) => {
      const current = container.children[index];
      if (current !== node) {
        container.insertBefore(node, current ?? null);
        changed = true;
      }
    });
    return changed;
  }

  /** 已离屏的卡片留在缓存里复用节点（保留已解码图片），超过上限才淘汰不在窗口内的旧句柄。 */
  function pruneCardCache(keep) {
    const limit = 96;
    if (cards.size <= limit) return;
    for (const id of [...cards.keys()]) {
      if (cards.size <= limit) break;
      if (!keep.has(id)) cards.delete(id);
    }
  }

  const ALL_MOUNT_LIMIT = 60;

  /** 小网格直接全部挂载：滚动期间不增删卡片，避免重建/解码造成闪烁与高度变化。 */
  function mountAllGridCards({ light, columns, layoutChanged }) {
    if (light && !layoutChanged && gridWindow?.allMounted
      && gridWindow.columns === columns && gridWindow.endIndex === gridEntries.length) return;
    const curated = Boolean(readGridEntries);
    const keep = new Set(gridEntries.map((entry) => entry.photoId));
    const entering = new Set();
    let nodesChanged = false;
    const handles = gridEntries.map((entry) => {
      let handle = cards.get(entry.photoId);
      if (handle) {
        if (!light) handle.update(buildModel(entry, curated, photoIndex));
      } else {
        handle = createPhotoCard(doc, buildModel(entry, curated, photoIndex), cardHandlers);
        cards.set(entry.photoId, handle);
        nodesChanged = true;
      }
      if (handle.el.parentNode !== el.gridSlot) entering.add(handle);
      return handle;
    });
    const nodes = handles.map((handle) => handle.el);
    if (gridTopSpacer) gridTopSpacer.hidden = true;
    if (gridBottomSpacer) gridBottomSpacer.hidden = true;
    if (syncChildren(el.gridSlot, [gridTopSpacer, ...nodes, gridBottomSpacer])) nodesChanged = true;
    for (const handle of entering) {
      handle.refitName();
      const image = handle.el.querySelector?.("img");
      try {
        void image?.decode?.()?.catch?.(() => {});
      } catch {
        // 无 decode 时忽略。
      }
    }
    if (!light) refitNames();
    const rows = Math.ceil(gridEntries.length / columns);
    gridWindow = {
      allMounted: true,
      columns,
      rowCount: rows,
      startRow: 0,
      endRow: rows,
      startIndex: 0,
      endIndex: gridEntries.length,
      heights: [],
      offsets: [],
      totalHeight: 0,
      topSpacer: 0,
      bottomSpacer: 0,
    };
    pruneCardCache(keep);
    if (!light || nodesChanged) refreshThumbs();
  }

  /** 网格行窗口：按实际行高校正偏移，用上下占位保持全长和可拖动滚动条。 */
  function mountGridWindow({ light = false } = {}) {
    const curated = Boolean(readGridEntries);
    const viewportWidth = el.gridSlot.clientWidth || 640;
    const columns = gridColumns(viewportWidth, thumbSize);
    const layoutKey = `${viewportWidth}|${columns}|${thumbSize}`;
    const layoutChanged = layoutKey !== gridLayoutKey;
    if (layoutChanged) {
      gridLayoutKey = layoutKey;
      gridRowHeights = new Map();
      gridRowHeightSample = 0;
    }
    ensureSpacers();
    if (gridEntries.length > 0 && gridEntries.length <= ALL_MOUNT_LIMIT) {
      mountAllGridCards({ light, columns, layoutChanged });
      return;
    }
    let estimateHeight = gridRowHeightSample > 0
      ? gridRowHeightSample
      : estimateGridCardHeight(viewportWidth, columns);
    let windowNow = null;
    let wanted = [];
    let nodesChanged = false;
    let lastKeep = new Set();
    const entering = new Set();
    for (let pass = 0; pass < 3; pass += 1) {
      windowNow = buildRowWindow({
        count: gridEntries.length,
        columns,
        scrollTop: el.gridSlot.scrollTop || 0,
        viewportHeight: el.gridSlot.clientHeight || 600,
        gap: 8,
        measuredHeights: gridRowHeights,
        estimateHeight,
        overscan: 4,
      });
      if (pass === 0 && light && !layoutChanged && gridWindow
        && windowNow.startIndex === gridWindow.startIndex
        && windowNow.endIndex === gridWindow.endIndex
        && windowNow.columns === gridWindow.columns
        && windowNow.topSpacer === gridWindow.topSpacer
        && windowNow.bottomSpacer === gridWindow.bottomSpacer
        && windowNow.totalHeight === gridWindow.totalHeight) {
        gridWindow = windowNow;
        return;
      }
      wanted = gridEntries.slice(windowNow.startIndex, windowNow.endIndex);
      const keep = new Set(wanted.map((entry) => entry.photoId));
      lastKeep = keep;
      const handles = wanted.map((entry) => {
        let handle = cards.get(entry.photoId);
        if (handle) {
          if (!light) handle.update(buildModel(entry, curated, photoIndex));
        } else {
          handle = createPhotoCard(doc, buildModel(entry, curated, photoIndex), cardHandlers);
          cards.set(entry.photoId, handle);
          nodesChanged = true;
        }
        if (handle.el.parentNode !== el.gridSlot) entering.add(handle);
        return handle;
      });
      const nodes = handles.map((handle) => handle.el);
      setSpacer(gridTopSpacer, windowNow.topSpacer, "grid", "top");
      setSpacer(gridBottomSpacer, windowNow.bottomSpacer, "grid", "bottom");
      if (syncChildren(el.gridSlot, [gridTopSpacer, ...nodes, gridBottomSpacer])) nodesChanged = true;
      // 实测正在挂载的行高：滚动中只测新进入的行，数据/布局变化时全量重测。
      let changed = false;
      const samples = [];
      for (let row = windowNow.startRow; row < windowNow.endRow; row += 1) {
        if (light && gridRowHeights.has(row)) continue;
        let height = 0;
        for (let i = row * columns; i < Math.min(gridEntries.length, (row + 1) * columns); i += 1) {
          const node = cards.get(gridEntries[i].photoId)?.el;
          height = Math.max(height, node?.getBoundingClientRect?.().height ?? 0);
        }
        if (height > 0) {
          samples.push(height);
          if (Math.abs((gridRowHeights.get(row) ?? estimateHeight) - height) > 1) {
            gridRowHeights.set(row, height);
            changed = true;
          }
        }
      }
      if (samples.length) {
        samples.sort((a, b) => a - b);
        const median = samples[Math.floor(samples.length / 2)];
        if (Math.abs(median - gridRowHeightSample) > 1) {
          gridRowHeightSample = median;
          changed = true;
        }
        estimateHeight = gridRowHeightSample;
      }
      gridWindow = windowNow;
      if (!changed) break;
    }
    for (const handle of entering) {
      handle.refitName();
      const image = handle.el.querySelector?.("img");
      try {
        void image?.decode?.()?.catch?.(() => {});
      } catch {
        // 无 decode 时忽略。
      }
    }
    if (!light) refitNames();
    pruneCardCache(lastKeep);
    if (!light || nodesChanged) refreshThumbs();
  }

  /** 照片带横向窗口：打开修图时只挂载照片带卡片，全长占位保留拖动能力。 */
  function mountStripWindow({ light = false } = {}) {
    const estimateWidth = 118;
    ensureSpacers();
    let windowNow = null;
    let wanted = [];
    let nodesChanged = false;
    let lastKeep = new Set();
    const entering = new Set();
    for (let pass = 0; pass < 3; pass += 1) {
      windowNow = buildStripWindow({
        count: stripEntries.length,
        scrollLeft: el.strip.scrollLeft || 0,
        viewportWidth: el.strip.clientWidth || 400,
        gap: 6,
        measuredWidths: stripItemWidths,
        estimateWidth,
        overscan: 3,
      });
      if (pass === 0 && light && stripWindow
        && windowNow.start === stripWindow.start
        && windowNow.end === stripWindow.end
        && windowNow.leftSpacer === stripWindow.leftSpacer
        && windowNow.rightSpacer === stripWindow.rightSpacer
        && windowNow.totalWidth === stripWindow.totalWidth) {
        stripWindow = windowNow;
        return;
      }
      wanted = stripEntries.slice(windowNow.start, windowNow.end);
      const keep = new Set(wanted.map((entry) => entry.photoId));
      lastKeep = keep;
      const handles = wanted.map((entry) => {
        let handle = cards.get(entry.photoId);
        if (handle) {
          if (!light) handle.update(buildStripModel(entry, photoIndex));
        } else {
          handle = createPhotoCard(doc, buildStripModel(entry, photoIndex), cardHandlers);
          cards.set(entry.photoId, handle);
          nodesChanged = true;
        }
        if (handle.el.parentNode !== el.strip) entering.add(handle);
        return handle;
      });
      const nodes = handles.map((handle) => handle.el);
      setSpacer(stripLeftSpacer, windowNow.leftSpacer, "strip", "left");
      setSpacer(stripRightSpacer, windowNow.rightSpacer, "strip", "right");
      if (syncChildren(el.strip, [stripLeftSpacer, ...nodes, stripRightSpacer])) nodesChanged = true;
      let changed = false;
      wanted.forEach((entry, offset) => {
        const index = windowNow.start + offset;
        if (light && stripItemWidths.has(index)) return;
        const width = cards.get(entry.photoId)?.el?.getBoundingClientRect?.().width ?? 0;
        if (width > 0 && Math.abs((stripItemWidths.get(index) ?? estimateWidth) - width) > 1) {
          stripItemWidths.set(index, width);
          changed = true;
        }
      });
      stripWindow = windowNow;
      if (!changed) break;
    }
    for (const handle of entering) {
      handle.refitName();
      const image = handle.el.querySelector?.("img");
      try {
        void image?.decode?.()?.catch?.(() => {});
      } catch {
        // 无 decode 时忽略。
      }
    }
    if (!light) refitNames();
    pruneCardCache(lastKeep);
    if (!light || nodesChanged) refreshThumbs();
  }

  function mountWindow(gridOpen) {
    if (gridOpen) {
      el.strip.replaceChildren();
      mountGridWindow();
    } else {
      el.gridSlot.replaceChildren();
      if (stripEntries.length === 0) {
        const empty = doc.createElement("span");
        empty.className = "strip-empty";
        const status = readStrip?.()?.status;
        empty.textContent = status === "loading"
          ? "正在读取精选…"
          : status === "failed"
            ? "精选读取失败，可重试"
            : "暂无精选";
        el.strip.replaceChildren(empty);
        stripWindow = null;
        refreshThumbs();
      } else {
        mountStripWindow();
      }
    }
  }

  // 合并而不推迟：连续滚动事件间隔常小于 16ms，重置定时器会让窗口挂载一直拖到停止滚动才发生。
  function scheduleWindowRefresh(delay = 16) {
    if (windowTimer) return;
    windowTimer = setTimeout(() => {
      windowTimer = null;
      if (!readGridOpen()) mountStripWindow({ light: true });
      else mountGridWindow({ light: true });
    }, delay);
  }

  /** 跨未挂载行导航：先滚到目标行并挂载，再聚焦该卡片。 */
  function focusCard(photoId) {
    const index = gridEntries.findIndex((entry) => entry.photoId === photoId);
    if (index < 0) return false;
    const win = gridWindow ?? buildRowWindow({
      count: gridEntries.length,
      columns: gridColumns(el.gridSlot.clientWidth || 640, thumbSize),
      scrollTop: el.gridSlot.scrollTop || 0,
      viewportHeight: el.gridSlot.clientHeight || 600,
      gap: 8,
      measuredHeights: gridRowHeights,
      estimateHeight: Math.round(thumbSize * 0.75) + 86,
    });
    const row = Math.min(win.rowCount - 1, Math.floor(index / win.columns));
    const top = win.offsets[row];
    const bottom = top + (gridRowHeights.get(row) ?? (Math.round(thumbSize * 0.75) + 86));
    if (top < (el.gridSlot.scrollTop || 0)) el.gridSlot.scrollTop = top;
    else if (bottom > (el.gridSlot.scrollTop || 0) + (el.gridSlot.clientHeight || 600)) {
      el.gridSlot.scrollTop = Math.max(0, bottom - (el.gridSlot.clientHeight || 600));
    }
    mountGridWindow();
    const target = el.gridSlot.querySelector(`[data-photo-card="${CSS.escape(photoId)}"] [data-open-photo]`);
    target?.focus?.({ preventScroll: true });
    return Boolean(target);
  }

  /** 渲染卡片；缩放/重排只重新测量名称，不重建卡片。 */
  function render() {
    const group = readWorkspace();
    // V3-05/2.1：纯浏览清单（尚未激活任何照片）也显示选片网格。
    const active = isGroup(group) && (Boolean(readSourceId()) || Boolean(readBrowseMode?.()));
    const gridOpen = readGridOpen();
    const browsing = active && Boolean(readBrowseMode?.()) && !readSourceId();
    if (el.browseContext) {
      el.browseContext.hidden = !browsing;
      if (browsing) el.browseContext.textContent = `选片：${group.entries.length} 张照片`;
    }
    if (el.saveSlot) el.saveSlot.hidden = browsing;
    if (el.gridBack) el.gridBack.hidden = !readSourceId();
    el.bar.hidden = !active;
    el.grid.hidden = !active || !gridOpen;
    doc.body.dataset.grid = active && gridOpen ? "1" : "0";
    if (!active) {
      clear();
      el.strip.replaceChildren();
      el.gridSlot.replaceChildren();
      return;
    }
    const count = selectedCountLabel(group);
    const chosen = selectedPhotoIds(group).length;
    el.selectedCount.textContent = count;
    el.selectedCount.hidden = chosen === 0;
    el.gridCount.textContent = count;
    if (el.selectedClear) el.selectedClear.hidden = chosen === 0;
    if (el.syncOpen) el.syncOpen.disabled = chosen === 0;
    const focusSnap = captureCardFocus();
    const scrollTop = el.gridSlot.scrollTop;
    const scrollLeft = el.strip.scrollLeft;
    const source = `${group.workspaceId ?? ""}|${group.bindingGeneration ?? 0}|${gridOpen ? "grid" : "strip"}|${thumbSize}`;
    if (windowSource !== null && windowSource !== source) {
      gridRowHeights = new Map();
      stripItemWidths = new Map();
    }
    windowSource = source;
    const cacheSource = `${group.workspaceId ?? ""}|${group.bindingGeneration ?? 0}`;
    if (cardsSource !== cacheSource) {
      cards.clear();
      cardsSource = cacheSource;
    }
    photoIndex = buildPhotoIndex(group);
    gridEntries = gridOpen ? visibleEntries() : [];
    const stripProjection = gridOpen ? null : (readStrip?.() ?? null);
    stripEntries = gridOpen ? [] : (stripProjection?.entries ?? []);
    if (el.gridSlot.style?.setProperty) el.gridSlot.style.setProperty("--thumb-size", `${thumbSize}px`);
    mountWindow(gridOpen);
    el.gridSlot.scrollTop = scrollTop ?? 0;
    el.strip.scrollLeft = scrollLeft ?? 0;
    restoreCardFocus(focusSnap);
    if (el.stripNote) {
      if (gridOpen) {
        el.stripNote.hidden = true;
        el.stripNote.textContent = "";
      } else {
        el.stripNote.hidden = false;
        el.stripNote.textContent = stripProjection?.note ?? "正在读取精选…";
        el.stripNote.dataset.status = stripProjection?.status ?? "loading";
      }
    }
    if (el.stripRetry) el.stripRetry.hidden = gridOpen || stripProjection?.status !== "failed";
    if (el.expandFolder) {
      const canExpand = !gridOpen && group.entries.length === 1 && !group.projectId && Boolean(onExpandFolder);
      el.expandFolder.hidden = !canExpand;
      if (el.stripMore) el.stripMore.hidden = !canExpand;
      if (!canExpand) el.stripMore?.removeAttribute?.("open");
    }
    el.gridFilter.setAttribute("aria-pressed", gridFilter === "starred" ? "true" : "false");
    const filterLabel = gridFilter === "starred" ? "显示全部照片" : "只看星标";
    el.gridFilter.title = filterLabel;
    el.gridFilter.setAttribute("aria-label", filterLabel);
    if (el.gridThumbSize) {
      el.gridThumbSize.value = String(thumbSize);
      el.gridThumbSize.setAttribute("aria-valuetext", `缩略图大小 ${thumbSize} 像素`);
    }
    // V4-07/2.1：比较所选按实际匹配成员统计，按钮上显示可比较数；不足时只在点击后提示。
    const plan = readComparePlan?.() ?? { comparableCount: 0, hiddenSelectedCount: 0, missingCount: 2 };
    const compareLabel = compareButtonLabel(plan);
    if (el.gridCompareLabel) el.gridCompareLabel.textContent = compareLabel;
    else el.gridCompare.textContent = compareLabel;
    el.gridCompare.title = compareLabel;
    el.gridCompare.setAttribute("aria-label", compareLabel);
    if (!gridOpen) {
      const strip = stripProjection;
      el.prev.disabled = !strip || !stripNeighbor(strip, -1, group.currentId);
      el.next.disabled = !strip || !stripNeighbor(strip, 1, group.currentId);
    } else {
      el.prev.disabled = !stepPhotoId(group, -1);
      el.next.disabled = !stepPhotoId(group, 1);
    }
  }

  /** 只更新已挂载卡片的状态与名称（O(1) 查表，不重建 DOM，保留焦点与滚动）。 */
  function syncCards() {
    if (!cards.size) return;
    photoIndex = buildPhotoIndex(readWorkspace());
    const gridOpen = readGridOpen();
    if (!gridOpen) {
      const byId = new Map((readStrip?.()?.entries ?? []).map((entry) => [entry.photoId, entry]));
      for (const [id, handle] of cards) {
        const entry = byId.get(id);
        if (entry) handle.update(buildStripModel(entry, photoIndex));
      }
      refitNames();
      return;
    }
    const curated = Boolean(readGridEntries);
    const byId = new Map(visibleEntries().map((entry) => [entry.photoId, entry]));
    for (const [id, handle] of cards) {
      const entry = byId.get(id);
      if (entry) handle.update(buildModel(entry, curated, photoIndex));
    }
    refitNames();
  }

  function captureCardFocus() {
    const active = doc.activeElement;
    const card = active?.closest?.("[data-photo-card]");
    if (!card) return null;
    const cls = typeof active.className === "string"
      ? active.className.split(/\s+/).find((name) => name.length > 0)
      : null;
    return { cardId: card.dataset.photoCard, controlClass: cls ?? null, tagName: active.tagName };
  }

  function restoreCardFocus(snap) {
    if (!snap) return;
    const container = readGridOpen() ? el.gridSlot : el.strip;
    const card = container.querySelector(`[data-photo-card="${CSS.escape(snap.cardId)}"]`);
    if (!card) return;
    const control = (snap.controlClass && card.querySelector(`.${snap.controlClass}`))
      ?? card.querySelector(snap.tagName === "INPUT" ? "[data-select-photo]" : "[data-open-photo]");
    control?.focus?.({ preventScroll: true });
  }

  function refitNames() {
    for (const handle of cards.values()) handle.refitName();
  }

  /** 统一改缩略图大小：同步网格 CSS、滑杆读数、本机偏好与虚拟行高重测。 */
  function applyThumbSize(value, { persist = true } = {}) {
    const next = clampThumbSize(Number(value) || THUMB_DEFAULT);
    if (el.gridThumbSize) {
      el.gridThumbSize.value = String(next);
      el.gridThumbSize.setAttribute("aria-valuetext", `缩略图大小 ${next} 像素`);
    }
    if (next === thumbSize) return next;
    thumbSize = next;
    if (persist) saveThumbSize(prefStorage(), next);
    el.gridSlot.style?.setProperty?.("--thumb-size", `${thumbSize}px`);
    gridRowHeights = new Map();
    scheduleWindowRefresh(16);
    scheduleRefit();
    return next;
  }

  function scheduleRefit() {
    if (refitTimer) clearTimeout(refitTimer);
    refitTimer = setTimeout(() => {
      refitTimer = null;
      refitNames();
    }, 50);
  }

  function setGridEnabled(on) {
    for (const control of photoControls) control.disabled = on || doc.body.dataset.blank === "1";
  }

  for (const container of [el.strip, el.gridSlot]) {
    container.addEventListener("click", (event) => {
      // V4-04/3.4：临时读失败占位点击重试，不触发打开照片。
      const retry = event.target.closest("[data-thumb-retry]");
      if (retry) {
        event.stopPropagation();
        event.preventDefault();
        thumbLoader.retry(retry.dataset.thumbRetry);
        return;
      }
      // 勾选框与星标按钮各有自己的处理，不能冒泡成「打开这张」。
      if (event.target.closest("[data-select-photo]")) return;
      const star = event.target.closest("[data-star-photo]");
      if (star) {
        const id = star.dataset.starPhoto;
        onStar(id, star.getAttribute("aria-pressed") !== "true");
        return;
      }
      const card = event.target.closest("[data-photo-card]");
      const id = card?.dataset.photoCard;
      if (!id) return;
      const open = event.target.closest("[data-open-photo]");
      if (container === el.gridSlot) {
        // 选片网格：单击先聚焦卡片（配合快捷键），双击或回车进入照片；照片带保持单击切换。
        if (event.detail >= 2) {
          onActivate(id);
          return;
        }
        if (event.detail === 0 && open) {
          onActivate(open.dataset.openPhoto);
          return;
        }
        const control = open ?? card.querySelector?.("[data-open-photo]");
        control?.focus?.({ preventScroll: true });
        return;
      }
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
        if (!check.checked && check.dataset.pairMembers) {
          // 取消整组勾选时同时清掉展开后单侧勾选的成员，收起卡片不再残留勾选。
          let ws = readWorkspace();
          for (const memberId of check.dataset.pairMembers.split(",").filter(Boolean)) {
            if (ws.selected.includes(memberId)) ws = toggleSelection(ws, memberId);
          }
          if (ws !== readWorkspace()) onWorkspaceChange(ws);
        }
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
    scheduleWindowRefresh(16);
    clearTimeout(scrollTimer);
    scrollTimer = setTimeout(() => { refreshThumbs(); }, 80);
  }, { passive: true });
  el.strip?.addEventListener("scroll", () => {
    scheduleWindowRefresh(16);
    scheduleThumbRefresh(80);
  }, { passive: true });
  for (const container of [el.strip, el.gridSlot]) {
    container.addEventListener("focusin", (event) => {
      const card = event.target?.closest?.("[data-photo-card]");
      if (container === el.gridSlot && card?.dataset?.photoCard) lastGridFocusId = card.dataset.photoCard;
      scheduleThumbRefresh(80);
    });
  }
  el.prev.addEventListener("click", () => {
    if (!readGridOpen()) {
      const strip = readStrip?.();
      const next = strip ? stripNeighbor(strip, -1, readWorkspace()?.currentId ?? null) : null;
      if (next) onActivate(next);
      return;
    }
    const next = stepPhotoId(readWorkspace(), -1);
    if (next) onActivate(next);
  });
  el.next.addEventListener("click", () => {
    if (!readGridOpen()) {
      const strip = readStrip?.();
      const next = strip ? stripNeighbor(strip, 1, readWorkspace()?.currentId ?? null) : null;
      if (next) onActivate(next);
      return;
    }
    const next = stepPhotoId(readWorkspace(), 1);
    if (next) onActivate(next);
  });
  el.stripRetry?.addEventListener("click", () => onRetryStrip?.());
  el.expandFolder?.addEventListener("click", () => {
    el.stripMore?.removeAttribute?.("open");
    onExpandFolder?.();
  });
  doc.addEventListener?.("click", (event) => {
    if (!el.stripMore?.hasAttribute?.("open")) return;
    if (el.stripMore.contains?.(event.target)) return;
    el.stripMore.removeAttribute?.("open");
  });
  // V4-04/3.2：照片带焦点域的左右键与缩略图/前后按钮读同一序列与同一激活入口。
  el.bar?.addEventListener("keydown", (event) => {
    if (readGridOpen()) return;
    const target = event.target;
    if (!target?.closest?.("#strip-slot, #photo-prev, #photo-next, #strip-note")) return;
    const intent = classifyCullingKey(event);
    if (!intent || intent.kind !== "focus") return;
    if (intent.direction !== "left" && intent.direction !== "right") return;
    const strip = readStrip?.();
    if (!strip) return;
    const currentId = readWorkspace()?.currentId ?? null;
    const next = stripNeighbor(strip, intent.direction === "left" ? -1 : 1, currentId);
    if (next) onActivate(next);
    event.preventDefault();
    event.stopPropagation();
  });
  // C22 R01：清空勾选在网格工具区常驻，不依赖照片条是否有星标。
  el.selectedClear.addEventListener("click", () => {
    onClearSelection?.();
    onWorkspaceChange(clearSelection(readWorkspace()));
    render();
  });
  el.gridOpen.addEventListener("click", () => onGridChange(true));
  el.gridBack.addEventListener("click", () => onGridChange(false));
  el.gridMore?.addEventListener("click", (event) => {
    const button = event.target?.closest?.("button");
    if (!button) return;
    // 对话框类动作（同步/导出/组图）保持菜单打开以承接关闭后的焦点；内联视图切换则收起。
    if (button.id === "grid-compare" || button.id === "culling-open") {
      el.gridMore.removeAttribute?.("open");
    }
  });
  doc.addEventListener?.("click", (event) => {
    if (!el.gridMore?.hasAttribute?.("open")) return;
    if (el.gridMore.contains?.(event.target)) return;
    el.gridMore.removeAttribute?.("open");
  });
  doc.addEventListener?.("keydown", (event) => {
    if (event.key !== "Escape" || !el.gridMore?.hasAttribute?.("open")) return;
    el.gridMore.removeAttribute?.("open");
    el.gridMoreSummary?.focus?.({ preventScroll: true });
  });
  // V4-04/2.2：查看大图（只读单张复核）与进入修图都针对当前网格焦点项。
  function focusedPhotoId() {
    const active = doc.activeElement;
    const card = active?.closest?.("[data-photo-card]");
    if (card?.dataset?.photoCard) return card.dataset.photoCard;
    if (lastGridFocusId) return lastGridFocusId;
    const ws = readWorkspace();
    if (ws?.currentId) return ws.currentId;
    const first = el.gridSlot?.querySelector?.("[data-open-photo]");
    return first?.dataset?.openPhoto ?? null;
  }
  function focusFirstResult() {
    const entries = visibleEntries();
    const target = entries.find((entry) => !entry.failed) ?? entries[0] ?? null;
    if (target && focusCard(target.photoId)) return;
    (el.gridEnterEdit && !el.gridEnterEdit.hidden ? el.gridEnterEdit : el.gridViewLarge ?? el.gridBack)?.focus?.({ preventScroll: true });
  }
  el.gridViewLarge?.addEventListener("click", () => {
    const id = focusedPhotoId();
    if (id) onViewLarge?.(id);
  });
  el.gridEnterEdit?.addEventListener("click", () => {
    const id = focusedPhotoId();
    if (id) onActivate(id);
  });
  el.gridFilter.addEventListener("click", () => {
    gridFilter = gridFilter === "starred" ? "all" : "starred";
    onGridFilter?.(gridFilter === "starred");
    render();
    // 焦点跟随可见卡片；筛选后当前图不可见时落在筛选控件本身。
    const focusTarget = gridInitialFocus(el.gridSlot, readWorkspace().currentId, doc) ?? el.gridFilter;
    focusTarget.focus?.();
  });
  // V4-04/2.1：缩略图大小替换「几张/屏」；只改 CSS 网格与重测名称，不重建卡片、保留焦点与滚动。
  el.gridThumbSize?.addEventListener("input", () => {
    applyThumbSize(el.gridThumbSize.value);
  });
  // FIX11：选片页双指捏合缩放缩略图（放大=每页更少更大，缩小=更多更小）；
  // 兼容 WebKit GestureEvent（触控板捏合）与 Ctrl+滚轮（含合成捏合事件）。
  let gestureBase = null;
  let gestureCooldownUntil = 0;
  let wheelBase = null;
  let wheelAccum = 0;
  let wheelTimer = null;
  const gridZoomTarget = el.grid ?? el.gridSlot;
  const canZoomGrid = () => Boolean(el.grid) && !el.grid.hidden
    && !el.grid.hasAttribute?.("data-review");
  function resetWheelZoom() {
    if (wheelTimer) {
      clearTimeout(wheelTimer);
      wheelTimer = null;
    }
    wheelBase = null;
    wheelAccum = 0;
  }
  gridZoomTarget?.addEventListener?.("gesturestart", (event) => {
    if (!canZoomGrid()) return;
    event.preventDefault?.();
    resetWheelZoom();
    gestureBase = thumbSize;
  }, { passive: false });
  gridZoomTarget?.addEventListener?.("gesturechange", (event) => {
    if (!canZoomGrid()) return;
    event.preventDefault?.();
    if (gestureBase === null) gestureBase = thumbSize;
    const next = pinchThumbSize(gestureBase, Number(event.scale));
    if (next !== thumbSize) applyThumbSize(next);
  }, { passive: false });
  const finishGesture = (event) => {
    if (gestureBase === null) return;
    event?.preventDefault?.();
    gestureBase = null;
    gestureCooldownUntil = Date.now() + 150;
  };
  gridZoomTarget?.addEventListener?.("gestureend", finishGesture, { passive: false });
  gridZoomTarget?.addEventListener?.("gesturecancel", finishGesture, { passive: false });
  gridZoomTarget?.addEventListener?.("wheel", (event) => {
    if (!event.ctrlKey || !canZoomGrid()) return;
    event.preventDefault?.();
    if (gestureBase !== null || Date.now() < gestureCooldownUntil) return;
    if (wheelBase === null) {
      wheelBase = thumbSize;
      wheelAccum = 0;
    }
    wheelAccum = Math.max(-40, Math.min(40, wheelAccum - (Number(event.deltaY) || 0)));
    if (wheelTimer) clearTimeout(wheelTimer);
    wheelTimer = setTimeout(() => {
      wheelTimer = null;
      wheelBase = null;
      wheelAccum = 0;
    }, 220);
    const next = wheelZoomThumbSize(wheelBase, wheelAccum);
    if (next !== thumbSize) applyThumbSize(next);
  }, { passive: false });
  // 缩放或重排后重新测量文件名额，不重建卡片。
  let resizeObserver = null;
  if (typeof win?.addEventListener === "function") {
    win.addEventListener("resize", () => { scheduleWindowRefresh(16); scheduleRefit(); scheduleThumbRefresh(120); });
  }
  if (typeof ResizeObserver === "function" && el.gridSlot) {
    try {
      resizeObserver = new ResizeObserver(() => { scheduleWindowRefresh(16); scheduleRefit(); scheduleThumbRefresh(120); });
      resizeObserver.observe(el.gridSlot);
    } catch {
      // 无 ResizeObserver 的环境由窗口 resize 兜底。
    }
  }

  /** 比较退出后回到网格、聚焦发起控件；不切图。 */
  function returnFromCompareView() {
    render();
    el.gridCompare.focus?.();
  }

  return {
    clear, reset, refreshThumbs, render, setGridEnabled, syncCards, refitNames, focusFirstResult,
    gridEl: el.grid, returnFromCompareView,
    thumbStats: () => thumbLoader.stats(),
    /** V4-06/3.2：设置面板修改缩略图大小时即时同步网格与本机偏好。 */
    setThumbSize: (value) => {
      applyThumbSize(value);
    },
    thumbSize: () => thumbSize,
    focusCard,
    focusedPhotoId,
    gridScrollTop: () => el.gridSlot?.scrollTop ?? 0,
    restoreGridAnchor(anchor) {
      if (!anchor || !readGridOpen()) return false;
      if (typeof anchor.scrollTop === "number" && Number.isFinite(anchor.scrollTop)) {
        el.gridSlot.scrollTop = anchor.scrollTop;
      }
      return Boolean(anchor.photoId && focusCard(anchor.photoId));
    },
    mountedCount: () => cards.size,
    gridColumns: () => gridWindow?.columns ?? 1,
    dispose: () => {
      clear();
      if (refitTimer) clearTimeout(refitTimer);
      if (thumbTimer) clearTimeout(thumbTimer);
      if (scrollTimer) clearTimeout(scrollTimer);
      if (windowTimer) clearTimeout(windowTimer);
      if (wheelTimer) clearTimeout(wheelTimer);
      resizeObserver?.disconnect?.();
    },
  };
}
