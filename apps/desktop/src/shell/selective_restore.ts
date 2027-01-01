// V4-22/任务1、3 · 选择性恢复：独立于整库替换的入口、近期副本选择与备份目录/按需预览。
// 只从备份取回选定的照片方案或排版作品；入口列近期副本（日常自动副本），也可改用
// 原生面板选择其他完整备份目录或旧单文件。候选打开后列出其中已保存的照片方案与排版
// 作品，支持按名称查找、分页与按需预览。所有在途回执（打开候选、目录、预览）都挂代次：
// 关闭、重开、换候选、换查找词或换选中项后到达的旧结果一律丢弃，不写入当前界面。

import { decodePreviewReply } from "../culling/photo_set_preview_loader.js";

export interface SelectiveRecentryEntry {
  fileName?: string;
  createdAt?: number;
  dbVersion?: number;
  sizeBytes?: number;
  kind?: string;
  path?: string;
}

export interface SelectiveCandidateView {
  candidateId: string;
  kind: string;
  createdAt?: number;
  photoCount?: number;
  workCount?: number;
  variantCount?: number;
  targetLibraryName?: string;
  targetLibraryPath?: string;
  [key: string]: unknown;
}

export interface SelectivePickResult {
  path: string;
  kind?: "bundle" | "legacy" | "auto";
}

/** 备份目录中的一条已保存照片方案或排版作品。 */
export interface SelectiveCatalogItem {
  itemId: string;
  itemKind: string;
  displayName: string;
  sourceName: string;
  variantId: string;
  revision: number;
  revisionToken: string;
  savedAt: number;
  sourceSha256: string;
}

/** 目录分页回执（含备份时间、照片总数与匹配总数）。 */
export interface SelectiveCatalogPage {
  candidateId: string;
  kind: string;
  createdAt: number;
  photoCount: number;
  workCount: number;
  variantCount: number;
  totalItems: number;
  matchedItems: number;
  offset: number;
  limit: number;
  hasMore: boolean;
  query: string;
  items: SelectiveCatalogItem[];
}

/** 按需预览回执元数据（与实际 PNG 字节同回）。 */
export interface SelectivePreviewMeta {
  itemId: string;
  itemKind: string;
  displayName: string;
  sourceName: string;
  revision: number;
  revisionToken: string;
  savedAt: number;
  previewSource: string;
  outputWidth: number;
  outputHeight: number;
}

export interface SelectiveCatalogState {
  query: string;
  items: SelectiveCatalogItem[];
  totalItems: number;
  matchedItems: number;
  hasMore: boolean;
  loading: boolean;
  error: string;
  selectedItemId: string | null;
}

export interface SelectivePreviewState {
  itemId: string | null;
  phase: "idle" | "loading" | "ready" | "failed";
  url: string | null;
  meta: SelectivePreviewMeta | null;
  message: string;
}

export interface SelectiveRestoreDeps {
  document: Document;
  invoke?: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
  openTopLayer?: (el: HTMLElement, initial?: HTMLElement | null, dismiss?: () => void) => void;
  closeTopLayer?: (el: HTMLElement) => void;
  pickBackup?: () => Promise<SelectivePickResult | null>;
  /** 候选打开成功后通知外层（后续目录与选择面板挂接）。 */
  onCandidateOpened?: (candidate: SelectiveCandidateView) => void;
  /** 候选关闭后通知外层清理面板状态。 */
  onCandidateClosed?: () => void;
  onStatus?: (text: string) => void;
  /** 预览 PNG 对象 URL 的创建与释放（单测注入；默认使用 URL.createObjectURL）。 */
  createObjectUrl?: (bytes: Uint8Array) => string;
  revokeObjectUrl?: (url: string) => void;
  /** 预览请求的最大边（默认 320）。 */
  previewMaxEdge?: number;
  /** 单页目录条数（默认 80，服务端上限 200）。 */
  pageLimit?: number;
}

export interface SelectiveRestoreState {
  phase: "closed" | "recents" | "opening" | "catalog" | "error";
  recents: SelectiveRecentryEntry[];
  selectedIndex: number;
  busy: boolean;
  candidate: SelectiveCandidateView | null;
  catalog: SelectiveCatalogState;
  preview: SelectivePreviewState;
  error: string;
  generation: number;
}

export interface SelectiveRestoreController {
  open: () => void;
  close: () => void;
  state: () => SelectiveRestoreState;
  openCandidateAt: (index: number) => Promise<void>;
  chooseOther: () => Promise<void>;
  search: (query: string) => Promise<void>;
  loadMore: () => Promise<void>;
  selectItem: (itemId: string) => Promise<void>;
  handleKey: (event: KeyboardEvent) => void;
  dispose: () => void;
}

const STALE_CODES = [
  "service.backup.stale",
  "service.backup.bundle.stale",
  "selective_restore.stale",
  "selective.candidate_stale",
  "selective.no_candidate",
  "selective.preview_stale",
];

const DEFAULT_PAGE_LIMIT = 80;
const DEFAULT_PREVIEW_EDGE = 320;

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error ?? "");
}

function isStaleError(error: unknown): boolean {
  const text = errorText(error);
  return STALE_CODES.some((code) => text.includes(code)) || /stale|ticket_expired|plan_expired/i.test(text);
}

function formatTime(seconds: number | undefined): string {
  if (!Number.isFinite(seconds)) return "时间未知";
  const date = new Date(Number(seconds) * 1000);
  return Number.isNaN(date.getTime()) ? "时间未知" : date.toLocaleString();
}

function formatBytes(bytes: number | undefined): string {
  if (!Number.isFinite(bytes) || Number(bytes) < 0) return "";
  const value = Number(bytes);
  if (value < 1024) return `${value} B`;
  const units = ["KiB", "MiB", "GiB"];
  let scaled = value / 1024;
  let unit = 0;
  while (scaled >= 1024 && unit < units.length - 1) {
    scaled /= 1024;
    unit += 1;
  }
  return `${scaled.toFixed(scaled >= 100 ? 0 : 1)} ${units[unit]}`;
}

export function recentEntryLabel(entry: SelectiveRecentryEntry): string {
  const when = formatTime(entry.createdAt);
  const kind = entry.kind === "legacy" ? "旧封装" : "目录包";
  const size = formatBytes(entry.sizeBytes);
  const name = entry.fileName || entry.path || "未命名副本";
  return size ? `${when} · ${kind} · ${name} · ${size}` : `${when} · ${kind} · ${name}`;
}

/** 解析近期副本的命令回执；坏项跳过，不因单个坏项拖垮列表。 */
export function parseRecents(payload: unknown): SelectiveRecentryEntry[] {
  const value = payload as { entries?: unknown } | null;
  const list = Array.isArray(value?.entries) ? value.entries : Array.isArray(payload) ? payload : [];
  const out: SelectiveRecentryEntry[] = [];
  for (const item of list) {
    if (!item || typeof item !== "object") continue;
    const entry = item as SelectiveRecentryEntry;
    const path = typeof entry.path === "string" ? entry.path : "";
    const fileName = typeof entry.fileName === "string" ? entry.fileName : "";
    if (!path && !fileName) continue;
    out.push({
      fileName,
      path,
      createdAt: typeof entry.createdAt === "number" ? entry.createdAt : undefined,
      sizeBytes: typeof entry.sizeBytes === "number" ? entry.sizeBytes : undefined,
      kind: entry.kind === "legacy" ? "legacy" : "bundle",
      dbVersion: typeof entry.dbVersion === "number" ? entry.dbVersion : undefined,
    });
  }
  return out;
}

/** 解析目录分页回执；结构不合法返回 null，坏条目跳过。 */
export function parseCatalogPage(payload: unknown): SelectiveCatalogPage | null {
  if (!payload || typeof payload !== "object") return null;
  const raw = payload as Record<string, unknown>;
  if (typeof raw.candidateId !== "string") return null;
  const items: SelectiveCatalogItem[] = [];
  if (Array.isArray(raw.items)) {
    for (const entry of raw.items) {
      if (!entry || typeof entry !== "object") continue;
      const item = entry as Record<string, unknown>;
      if (typeof item.itemId !== "string" || !item.itemId) continue;
      const revision = typeof item.revision === "number" ? item.revision : 0;
      items.push({
        itemId: item.itemId,
        itemKind: typeof item.itemKind === "string" ? item.itemKind : "",
        displayName: typeof item.displayName === "string" ? item.displayName : "",
        sourceName: typeof item.sourceName === "string" ? item.sourceName : "",
        variantId: typeof item.variantId === "string" ? item.variantId : "",
        revision: Number.isFinite(revision) ? revision : 0,
        revisionToken: typeof item.revisionToken === "string" ? item.revisionToken : "",
        savedAt: typeof item.savedAt === "number" && Number.isFinite(item.savedAt) ? item.savedAt : 0,
        sourceSha256: typeof item.sourceSha256 === "string" ? item.sourceSha256 : "",
      });
    }
  }
  const num = (key: string): number => {
    const value = raw[key];
    return typeof value === "number" && Number.isFinite(value) ? value : 0;
  };
  return {
    candidateId: raw.candidateId,
    kind: typeof raw.kind === "string" ? raw.kind : "",
    createdAt: num("createdAt"),
    photoCount: num("photoCount"),
    workCount: num("workCount"),
    variantCount: num("variantCount"),
    totalItems: num("totalItems"),
    matchedItems: num("matchedItems"),
    offset: num("offset"),
    limit: num("limit"),
    hasMore: raw.hasMore === true,
    query: typeof raw.query === "string" ? raw.query : "",
    items,
  };
}

/** 目录条目文字：类型、显示名、原片名（如有）与确切修订。 */
export function catalogItemLabel(item: SelectiveCatalogItem): string {
  const kind = item.itemKind === "layout" ? "排版作品" : "照片方案";
  const source = item.sourceName ? ` · 原片 ${item.sourceName}` : "";
  return `${kind} · ${item.displayName}${source} · 修订 ${item.revision}`;
}

/** 预览失败提示：区分过期、缺件与暂时不可用；文字目录始终保留。 */
export function previewFailureMessage(error: unknown): string {
  const text = errorText(error);
  if (/preview_source_missing|source_missing/i.test(text)) {
    return "预览不可用：备份内缺少原片且原片位置不可用；仍可查看文字列表与其他条目。";
  }
  if (/preview_missing|preview_item|preview_invalid/i.test(text)) {
    return "预览不可用：条目不存在或内容无法预览；仍可查看文字列表与其他条目。";
  }
  if (/stale|candidate_stale|no_candidate|preview_stale/i.test(text)) {
    return "条目或候选已变化，预览暂不可用；请重新选择条目或备份。";
  }
  if (/budget|busy/i.test(text)) {
    return "预览暂时不可用：资源紧张，稍后可重试；文字列表仍可用。";
  }
  return "预览不可用；仍可查看文字列表与其他条目。";
}

export function createSelectiveRestore(deps: SelectiveRestoreDeps): SelectiveRestoreController {
  const doc = deps.document;
  const invoke = deps.invoke;
  const get = (id: string) => doc.getElementById(id);
  const dialog = get("selective-restore-dialog");
  const list = get("selective-restore-recents");
  const statusLine = get("selective-restore-status");
  const meta = get("selective-restore-meta");
  const chooseButton = get("selective-restore-choose") as HTMLButtonElement | null;
  const openButton = get("selective-restore-open") as HTMLButtonElement | null;
  const closeButton = get("selective-restore-close") as HTMLButtonElement | null;
  const catalogPanel = get("selective-restore-catalog");
  const searchInput = get("selective-restore-search") as HTMLInputElement | null;
  const catalogNote = get("selective-restore-catalog-note");
  const itemsList = get("selective-restore-items");
  const moreButton = get("selective-restore-more") as HTMLButtonElement | null;
  const previewBox = get("selective-restore-preview");
  const previewImg = get("selective-restore-preview-img") as HTMLImageElement | null;
  const previewNote = get("selective-restore-preview-note");

  const pageLimit = Math.min(200, Math.max(1, deps.pageLimit ?? DEFAULT_PAGE_LIMIT));
  const previewEdge = Math.max(96, Math.min(1024, deps.previewMaxEdge ?? DEFAULT_PREVIEW_EDGE));
  const createObjectUrl =
    deps.createObjectUrl ??
    ((bytes: Uint8Array) => URL.createObjectURL(new Blob([bytes as BlobPart], { type: "image/png" })));
  const revokeObjectUrl = deps.revokeObjectUrl ?? ((url: string) => URL.revokeObjectURL(url));

  let phase: SelectiveRestoreState["phase"] = "closed";
  let recents: SelectiveRecentryEntry[] = [];
  let selectedIndex = -1;
  let busy = false;
  let candidate: SelectiveCandidateView | null = null;
  let error = "";
  let generation = 0;
  let catalogSeq = 0;
  let previewSeq = 0;
  let disposed = false;

  let catalogQuery = "";
  let catalog: SelectiveCatalogState = {
    query: "",
    items: [],
    totalItems: 0,
    matchedItems: 0,
    hasMore: false,
    loading: false,
    error: "",
    selectedItemId: null,
  };
  let preview: SelectivePreviewState = { itemId: null, phase: "idle", url: null, meta: null, message: "" };
  let previewUrl: string | null = null;

  function setStatus(text: string): void {
    error = "";
    if (statusLine) statusLine.textContent = text;
    deps.onStatus?.(text);
  }

  function setError(text: string): void {
    error = text;
    if (statusLine) statusLine.textContent = text;
  }

  function renderMeta(): void {
    if (!meta) return;
    if (candidate) {
      const when = formatTime(candidate.createdAt);
      const parts = [`备份时间：${when}`];
      if (typeof candidate.photoCount === "number") parts.push(`照片 ${candidate.photoCount} 张`);
      if (typeof candidate.workCount === "number") parts.push(`排版作品 ${candidate.workCount} 个`);
      if (candidate.targetLibraryName) parts.push(`目标档库：${candidate.targetLibraryName}`);
      meta.textContent = parts.join(" · ");
      return;
    }
    meta.textContent = "从近期副本选择一份，查看其中已保存的照片方案和排版作品；整库恢复仍可在「备份与恢复」中使用。";
  }

  function renderList(): void {
    if (!list) return;
    list.replaceChildren();
    if (recents.length === 0) {
      const empty = doc.createElement("div");
      empty.setAttribute("role", "listitem");
      empty.className = "dlg-note";
      empty.textContent = "暂无近期副本；可点「选择其他备份…」挑选完整备份目录或旧单文件。";
      list.append(empty);
      if (openButton) openButton.disabled = true;
      return;
    }
    recents.forEach((entry, index) => {
      const row = doc.createElement("button");
      row.type = "button";
      row.setAttribute("role", "option");
      row.setAttribute("aria-selected", String(index === selectedIndex));
      row.className = "settings-key-row";
      row.dataset.index = String(index);
      row.textContent = recentEntryLabel(entry);
      row.addEventListener("click", () => {
        if (busy) return;
        select(index);
      });
      row.addEventListener("dblclick", () => {
        if (busy) return;
        void openCandidateAt(index);
      });
      list.append(row);
    });
    if (openButton) openButton.disabled = busy || selectedIndex < 0 || recents.length === 0;
  }

  function select(index: number): void {
    if (recents.length === 0) {
      selectedIndex = -1;
      renderList();
      return;
    }
    const clamped = Math.max(0, Math.min(recents.length - 1, index));
    selectedIndex = clamped;
    if (!list) return;
    const rows = Array.from(list.querySelectorAll<HTMLElement>("[role='option']"));
    rows.forEach((row, i) => {
      row.setAttribute("aria-selected", String(i === clamped));
      const maybeScroll = row as HTMLElement & { scrollIntoView?: (options?: { block?: string }) => void };
      if (i === clamped) maybeScroll.scrollIntoView?.({ block: "nearest" });
    });
  }

  function catalogNoteText(): string {
    if (catalog.error) return `读取备份目录失败：${catalog.error}`;
    if (catalog.loading && catalog.items.length === 0) return "正在读取备份目录…";
    if (catalog.totalItems === 0) return "此备份中没有已保存的照片方案或排版作品。";
    if (catalog.matchedItems === 0) return `没有匹配「${catalogQuery.trim()}」的条目。`;
    const shown = `已显示 ${catalog.items.length} 项`;
    if (catalogQuery.trim()) {
      return `匹配 ${catalog.matchedItems} 项 / 共 ${catalog.totalItems} 项 · ${shown}`;
    }
    return `共 ${catalog.totalItems} 项（照片方案与排版作品）· ${shown}`;
  }

  function renderCatalog(): void {
    if (catalogPanel) catalogPanel.hidden = !(candidate && phase === "catalog");
    if (catalogNote) catalogNote.textContent = candidate ? catalogNoteText() : "";
    if (moreButton) {
      const remaining = Math.max(0, catalog.matchedItems - catalog.items.length);
      moreButton.hidden = !catalog.hasMore;
      moreButton.disabled = catalog.loading;
      moreButton.textContent = remaining > 0 ? `加载更多（剩余 ${remaining} 项）` : "加载更多";
    }
    if (!itemsList) return;
    itemsList.replaceChildren();
    if (!candidate) return;
    if (catalog.items.length === 0) {
      const empty = doc.createElement("div");
      empty.setAttribute("role", "listitem");
      empty.className = "dlg-note";
      empty.textContent =
        catalog.totalItems === 0
          ? "此备份没有可恢复的已保存条目。"
          : catalog.matchedItems === 0
            ? "没有匹配的条目，可修改查找词。"
            : catalog.loading
              ? "正在读取…"
              : "";
      itemsList.append(empty);
      return;
    }
    catalog.items.forEach((item) => {
      const row = doc.createElement("button");
      row.type = "button";
      row.setAttribute("role", "option");
      row.setAttribute("aria-selected", String(item.itemId === catalog.selectedItemId));
      row.className = "settings-key-row";
      row.dataset.itemId = item.itemId;
      row.dataset.itemKind = item.itemKind;
      row.dataset.revision = String(item.revision);
      row.textContent = catalogItemLabel(item);
      row.addEventListener("click", () => {
        void selectItem(item.itemId);
      });
      itemsList.append(row);
    });
  }

  function renderCatalogSelection(): void {
    if (!itemsList) return;
    const rows = Array.from(itemsList.querySelectorAll<HTMLElement>("[role='option']"));
    rows.forEach((row) => {
      const selected = row.dataset.itemId === catalog.selectedItemId;
      row.setAttribute("aria-selected", String(selected));
      if (selected) {
        const maybeScroll = row as HTMLElement & { scrollIntoView?: (options?: { block?: string }) => void };
        maybeScroll.scrollIntoView?.({ block: "nearest" });
      }
    });
  }

  function renderPreview(): void {
    if (previewBox) previewBox.dataset.state = preview.phase;
    if (previewImg) {
      if (preview.phase === "ready" && preview.url) {
        previewImg.src = preview.url;
        previewImg.hidden = false;
        previewImg.alt = preview.meta ? `${preview.meta.displayName} 预览` : "备份条目预览";
      } else {
        previewImg.hidden = true;
        previewImg.alt = "";
        if (typeof previewImg.removeAttribute === "function") previewImg.removeAttribute("src");
      }
    }
    if (previewNote) previewNote.textContent = preview.message;
  }

  function releasePreviewUrl(): void {
    if (previewUrl) {
      revokeObjectUrl(previewUrl);
      previewUrl = null;
    }
  }

  function resetCatalog(clearSearch: boolean): void {
    catalogSeq += 1;
    previewSeq += 1;
    releasePreviewUrl();
    if (clearSearch) {
      catalogQuery = "";
      if (searchInput) searchInput.value = "";
    }
    catalog = {
      query: catalogQuery,
      items: [],
      totalItems: 0,
      matchedItems: 0,
      hasMore: false,
      loading: false,
      error: "",
      selectedItemId: null,
    };
    preview = { itemId: null, phase: "idle", url: null, meta: null, message: "" };
    renderCatalog();
    renderPreview();
  }

  async function loadCatalog(reset: boolean, myGeneration: number): Promise<void> {
    if (!invoke || !candidate) return;
    const candidateId = candidate.candidateId;
    const offset = reset ? 0 : catalog.items.length;
    const query = catalogQuery;
    const requestSeq = ++catalogSeq;
    if (reset) {
      previewSeq += 1;
      releasePreviewUrl();
      preview = { itemId: null, phase: "idle", url: null, meta: null, message: "" };
      catalog = {
        query,
        items: [],
        totalItems: 0,
        matchedItems: 0,
        hasMore: false,
        loading: true,
        error: "",
        selectedItemId: null,
      };
      renderPreview();
    } else {
      catalog = { ...catalog, loading: true, error: "" };
    }
    if (previewBox) previewBox.dataset.state = preview.phase;
    renderCatalog();
    try {
      const payload = await invoke("prod_selective_restore_catalog", {
        candidateId,
        query,
        offset,
        limit: pageLimit,
      });
      if (requestSeq !== catalogSeq || myGeneration !== generation) return;
      const page = parseCatalogPage(payload);
      if (!page) throw new Error("selective_restore.catalog_invalid");
      if (page.candidateId && page.candidateId !== candidateId) return;
      const merged = reset ? page.items : [...catalog.items, ...page.items];
      catalog = {
        query,
        items: merged,
        totalItems: page.totalItems,
        matchedItems: page.matchedItems,
        hasMore: page.hasMore,
        loading: false,
        error: "",
        selectedItemId: catalog.selectedItemId && merged.some((item) => item.itemId === catalog.selectedItemId)
          ? catalog.selectedItemId
          : null,
      };
      renderCatalog();
      renderCatalogSelection();
    } catch (catalogError) {
      if (requestSeq !== catalogSeq || myGeneration !== generation) return;
      catalog = {
        ...catalog,
        loading: false,
        error: isStaleError(catalogError) ? "候选已过期，请重新选择副本" : errorText(catalogError),
      };
      renderCatalog();
    }
  }

  async function requestPreview(item: SelectiveCatalogItem, myGeneration: number): Promise<void> {
    if (!invoke || !candidate) return;
    const candidateId = candidate.candidateId;
    const seq = ++previewSeq;
    releasePreviewUrl();
    preview = { itemId: item.itemId, phase: "loading", url: null, meta: null, message: "正在生成预览…" };
    renderPreview();
    try {
      const reply = await invoke("prod_selective_restore_preview", {
        req: {
          candidateId,
          itemId: item.itemId,
          expectedRevision: item.revision,
          expectedRevisionToken: item.revisionToken,
          maxEdge: previewEdge,
        },
      });
      // 迟到帧：换选中项、换查找词、换候选或关闭后到达的结果直接丢弃，不创建对象 URL。
      if (seq !== previewSeq || myGeneration !== generation) return;
      const decoded = decodePreviewReply(reply as ArrayBuffer | Uint8Array);
      const meta = decoded.meta as unknown as SelectivePreviewMeta;
      if (meta.itemId && meta.itemId !== item.itemId) return;
      if (meta.revision !== item.revision || (meta.revisionToken && meta.revisionToken !== item.revisionToken)) {
        preview = {
          itemId: item.itemId,
          phase: "failed",
          url: null,
          meta: null,
          message: "条目修订已变化，预览未采用；请重新查找后再选择。",
        };
        renderPreview();
        return;
      }
      const url = createObjectUrl(decoded.bytes);
      previewUrl = url;
      const summary = `${meta.displayName || item.displayName} · 修订 ${meta.revision} · ${meta.outputWidth}×${meta.outputHeight}`;
      preview = { itemId: item.itemId, phase: "ready", url, meta, message: `预览：${summary}` };
      renderPreview();
    } catch (previewError) {
      if (seq !== previewSeq || myGeneration !== generation) return;
      preview = {
        itemId: item.itemId,
        phase: "failed",
        url: null,
        meta: null,
        message: previewFailureMessage(previewError),
      };
      renderPreview();
    }
  }

  async function selectItemAt(index: number): Promise<void> {
    if (!candidate || catalog.items.length === 0) return;
    const clamped = Math.max(0, Math.min(catalog.items.length - 1, index));
    const item = catalog.items[clamped];
    catalog.selectedItemId = item.itemId;
    renderCatalogSelection();
    await requestPreview(item, generation);
  }

  async function selectItem(itemId: string): Promise<void> {
    const index = catalog.items.findIndex((item) => item.itemId === itemId);
    if (index < 0) return;
    await selectItemAt(index);
  }

  async function search(query: string): Promise<void> {
    if (!candidate) return;
    catalogQuery = typeof query === "string" ? query : "";
    if (searchInput && searchInput.value !== catalogQuery) searchInput.value = catalogQuery;
    await loadCatalog(true, generation);
  }

  async function loadMore(): Promise<void> {
    if (!candidate || catalog.loading || !catalog.hasMore) return;
    await loadCatalog(false, generation);
  }

  async function closeCandidate(): Promise<void> {
    if (!candidate) return;
    candidate = null;
    resetCatalog(true);
    renderMeta();
    renderList();
    deps.onCandidateClosed?.();
    if (!invoke) return;
    try {
      await invoke("prod_selective_restore_close");
    } catch {
      // 释放失败不阻断后续选择；下次打开候选会重新建立暂存。
    }
  }

  async function loadRecents(myGeneration: number): Promise<void> {
    if (!invoke) {
      setError("当前环境无法读取近期副本");
      return;
    }
    try {
      const payload = await invoke("prod_auto_backup_status");
      if (myGeneration !== generation) return;
      recents = parseRecents(payload);
      selectedIndex = recents.length > 0 ? 0 : -1;
      renderList();
      setStatus(recents.length > 0 ? "" : "暂无近期副本；请选择其他备份");
    } catch (loadError) {
      if (myGeneration !== generation) return;
      recents = [];
      selectedIndex = -1;
      renderList();
      setError(`读取近期副本失败：${loadError instanceof Error ? loadError.message : String(loadError)}`);
    }
  }

  async function openCandidate(path: string, kind: string): Promise<void> {
    if (!invoke) {
      setError("当前环境无法打开备份候选");
      return;
    }
    const myGeneration = generation;
    busy = true;
    phase = "opening";
    renderList();
    if (chooseButton) chooseButton.disabled = true;
    if (openButton) openButton.disabled = true;
    setStatus("正在核对备份候选…");
    try {
      const opened = (await invoke("prod_selective_restore_open", { path, kind })) as SelectiveCandidateView;
      if (myGeneration !== generation) {
        // 迟到回执：对话框已关闭或已换候选；只通知服务端释放刚建立的候选，不写入当前状态。
        if (opened && typeof opened.candidateId === "string") {
          void invoke("prod_selective_restore_close", { candidateId: opened.candidateId }).catch(() => {});
        }
        return;
      }
      if (!opened || typeof opened.candidateId !== "string") {
        throw new Error("selective_restore.open_invalid");
      }
      candidate = opened;
      phase = "catalog";
      busy = false;
      resetCatalog(true);
      renderMeta();
      renderList();
      if (chooseButton) chooseButton.disabled = false;
      setStatus("候选已核对，可查看其中的照片方案与排版作品");
      deps.onCandidateOpened?.(opened);
      void loadCatalog(true, myGeneration);
    } catch (openError) {
      if (myGeneration !== generation) return;
      busy = false;
      if (isStaleError(openError)) {
        phase = "recents";
        candidate = null;
        resetCatalog(true);
        await loadRecents(generation);
        if (myGeneration !== generation) return;
        setError("候选已过期或已失效，请重新选择副本");
      } else {
        phase = "error";
        setError(`打开候选失败：${openError instanceof Error ? openError.message : String(openError)}`);
      }
      renderMeta();
      renderList();
      if (chooseButton) chooseButton.disabled = false;
    }
  }

  async function openCandidateAt(index: number): Promise<void> {
    if (busy) return;
    const entry = recents[index];
    if (!entry) return;
    select(index);
    const path = entry.path || entry.fileName || "";
    if (!path) {
      setError("该副本缺少可读取的路径");
      return;
    }
    // 换候选：先使旧代与旧候选失效，再打开新副本。
    generation += 1;
    const myGeneration = generation;
    await closeCandidate();
    if (myGeneration !== generation) return;
    await openCandidate(path, entry.kind === "legacy" ? "legacy" : "bundle");
  }

  async function chooseOther(): Promise<void> {
    if (busy) return;
    let picked: SelectivePickResult | null = null;
    try {
      picked = deps.pickBackup ? await deps.pickBackup() : null;
    } catch (pickError) {
      if (isStaleError(pickError)) {
        setError("所选备份已变化，请重新选择");
      } else {
        setError(`选择备份失败：${pickError instanceof Error ? pickError.message : String(pickError)}`);
      }
      return;
    }
    if (!picked || !picked.path) return;
    generation += 1;
    const myGeneration = generation;
    await closeCandidate();
    if (myGeneration !== generation) return;
    await openCandidate(picked.path, picked.kind || "auto");
  }

  function open(): void {
    if (disposed || !dialog) return;
    generation += 1;
    const myGeneration = generation;
    phase = "recents";
    recents = [];
    selectedIndex = -1;
    busy = false;
    error = "";
    resetCatalog(true);
    renderMeta();
    renderList();
    if (statusLine) statusLine.textContent = "";
    dialog.hidden = false;
    deps.openTopLayer?.(dialog, list ?? closeButton, () => close());
    void loadRecents(myGeneration);
  }

  function close(): void {
    if (!dialog) return;
    generation += 1;
    busy = false;
    phase = "closed";
    dialog.hidden = true;
    deps.closeTopLayer?.(dialog);
    void closeCandidate();
    if (chooseButton) chooseButton.disabled = false;
    if (list) list.replaceChildren();
    resetCatalog(true);
  }

  function handleItemsKey(event: KeyboardEvent): void {
    if (!candidate || catalog.items.length === 0) {
      if (event.key === "Escape") {
        event.preventDefault?.();
        close();
      }
      return;
    }
    const key = event.key;
    if (key === "Escape") {
      event.preventDefault?.();
      close();
      return;
    }
    const current = catalog.items.findIndex((item) => item.itemId === catalog.selectedItemId);
    if (key === "ArrowDown") {
      event.preventDefault?.();
      event.stopPropagation?.();
      void selectItemAt(current < 0 ? 0 : current + 1);
    } else if (key === "ArrowUp") {
      event.preventDefault?.();
      event.stopPropagation?.();
      void selectItemAt(current < 0 ? 0 : current - 1);
    } else if (key === "Home") {
      event.preventDefault?.();
      event.stopPropagation?.();
      void selectItemAt(0);
    } else if (key === "End") {
      event.preventDefault?.();
      event.stopPropagation?.();
      void selectItemAt(catalog.items.length - 1);
    } else if (key === "Enter") {
      event.preventDefault?.();
      event.stopPropagation?.();
      if (current >= 0) void selectItemAt(current);
    }
  }

  function handleKey(event: KeyboardEvent): void {
    if (dialog && dialog.hidden) return;
    const key = event.key;
    if (key === "Escape") {
      event.preventDefault?.();
      close();
      return;
    }
    // 查找框内的方向键/输入交给输入控件本身，不移动近期副本选择。
    const target = event.target as { id?: string } | null | undefined;
    if (searchInput && target === searchInput) return;
    if (itemsList && target === itemsList) return;
    if (candidate && phase === "catalog") return;
    if (recents.length === 0) return;
    if (key === "ArrowDown") {
      event.preventDefault?.();
      select(selectedIndex + 1);
    } else if (key === "ArrowUp") {
      event.preventDefault?.();
      select(selectedIndex - 1);
    } else if (key === "Home") {
      event.preventDefault?.();
      select(0);
    } else if (key === "End") {
      event.preventDefault?.();
      select(recents.length - 1);
    } else if (key === "Enter") {
      event.preventDefault?.();
      if (selectedIndex >= 0) void openCandidateAt(selectedIndex);
    }
  }

  const abort = new AbortController();
  const on = (el: HTMLElement | null, type: string, fn: (event: Event) => void) => {
    el?.addEventListener(type, fn, { signal: abort.signal });
  };
  on(dialog, "keydown", (event) => handleKey(event as KeyboardEvent));
  on(list, "keydown", (event) => handleKey(event as KeyboardEvent));
  on(itemsList, "keydown", (event) => handleItemsKey(event as KeyboardEvent));
  on(searchInput, "input", () => {
    if (!candidate) return;
    void search(searchInput?.value ?? "");
  });
  on(searchInput, "keydown", (event) => {
    const key = (event as KeyboardEvent).key;
    if (key === "Enter") {
      event.preventDefault?.();
      if (candidate) void search(searchInput?.value ?? "");
    }
  });
  on(moreButton, "click", () => void loadMore());
  on(chooseButton, "click", () => void chooseOther());
  on(openButton, "click", () => {
    if (selectedIndex >= 0) void openCandidateAt(selectedIndex);
  });
  on(closeButton, "click", () => close());

  function dispose(): void {
    if (disposed) return;
    disposed = true;
    generation += 1;
    catalogSeq += 1;
    previewSeq += 1;
    abort.abort();
    releasePreviewUrl();
    void closeCandidate();
  }

  return {
    open,
    close,
    state: () => ({
      phase,
      recents: recents.map((entry) => ({ ...entry })),
      selectedIndex,
      busy,
      candidate: candidate ? { ...candidate } : null,
      catalog: {
        query: catalog.query,
        items: catalog.items.map((item) => ({ ...item })),
        totalItems: catalog.totalItems,
        matchedItems: catalog.matchedItems,
        hasMore: catalog.hasMore,
        loading: catalog.loading,
        error: catalog.error,
        selectedItemId: catalog.selectedItemId,
      },
      preview: { ...preview },
      error,
      generation,
    }),
    openCandidateAt,
    chooseOther,
    search,
    loadMore,
    selectItem,
    handleKey,
    dispose,
  };
}
