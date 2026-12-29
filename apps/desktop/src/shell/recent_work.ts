// V4-06/1.3-1.4 · 最近工作卡片投影与交互。
// 读取合并后的最近打开与已保存活动；按来源与请求代次丢弃过期读取；
// 缩略图按可见范围后台取用，慢回、读失败或失联时卡片仍保留名称、类型与操作。

import { createRecentThumbLoader } from "./recent_thumb_loader.js";
import { ZH, errorContextZh, recentErrorZh, typeLabelZh } from "./i18n_zh.js";

export interface RecentSavedVariant {
  variantId: string;
  variantName: string;
  revision: number;
  revisionToken: string;
  sourcePath: string;
  sha256: string;
  sourceId: number;
  updatedAt: number;
}

export interface RecentWorkCard {
  key: string;
  kind: string;
  name: string;
  displayPath: string;
  lastActivityAt: number;
  openedAt: number | null;
  savedAt: number | null;
  primaryKind: string;
  primaryPath: string;
  primaryVariantId: string;
  primaryRevisionToken: string;
  verified: boolean;
  sourceSha256: string;
  sourceId: number;
  setId: string;
  assetId: string;
  savedVariants: RecentSavedVariant[];
  browse?: {
    query?: string | null;
    sort?: string | null;
    reverse?: boolean;
    filter?: string | null;
    scrollTop?: number;
    anchorPhotoId?: string;
    anchorRelPath?: string;
    updatedAt?: number;
  } | null;
  members?: Array<{ rel: string; sha256?: string }>;
  lastPhotoId?: string;
  /** FIX11：封面来源（文件夹取成员封面；组图/排版暂空）。 */
  coverPath?: string;
  coverSha256?: string;
}

export interface RecentWorkResponse {
  cards: RecentWorkCard[];
  localError: string | null;
  archiveError: string | null;
  empty: boolean;
}

export interface RecentOpenAction {
  card: RecentWorkCard;
  kind: string;
  path: string;
  variantId: string;
  revisionToken: string;
  sourceSha256: string;
  sourceId: number;
  setId: string;
  assetId: string;
}

export interface RecentWorkDeps {
  document: Document;
  invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
  status: (text: string) => void;
  fail: (text: string) => void;
  canLeave: () => Promise<boolean>;
  onOpen: (action: RecentOpenAction) => Promise<void>;
  onStartPageChange: (hasRecent: boolean, showEmpty: boolean) => void;
  onRelocatePhoto?: (card: RecentWorkCard) => Promise<void>;
  onRelocateFolder?: (card: RecentWorkCard) => Promise<void>;
}

export type RecentWorkView = {
  refresh: () => Promise<RecentWorkResponse | null>;
  invalidate: () => void;
  thumbStats: () => { inflight: number; cached: number; generation: number };
  dispose: () => void;
};

export function typeLabel(kind: string): string {
  return typeLabelZh(kind);
}

export function formatActivity(seconds: number | null | undefined): string {
  if (!seconds || seconds <= 0) return ZH.recent.timeUnknown;
  const ms = seconds * 1000;
  const delta = Date.now() - ms;
  if (delta >= 0 && delta < 60_000) return ZH.recent.justNow;
  if (delta >= 0 && delta < 3_600_000) return `${Math.floor(delta / 60_000)} ${ZH.recent.minutesAgo}`;
  if (delta >= 0 && delta < 86_400_000) return `${Math.floor(delta / 3_600_000)} ${ZH.recent.hoursAgo}`;
  if (delta >= 0 && delta < 7 * 86_400_000) return `${Math.floor(delta / 86_400_000)} ${ZH.recent.daysAgo}`;
  return new Date(ms).toLocaleString("zh-CN", { hour12: false });
}

export function primaryActionLabel(card: RecentWorkCard): string {
  if (card.kind === "folder") return ZH.recent.continueFolder;
  if (card.kind === "set") return ZH.recent.continueSet;
  if (card.kind === "layout") return ZH.recent.continueLayout;
  if (!card.verified && (card.primaryKind === "open" || !card.savedVariants.length)) return ZH.recent.openOriginal;
  return card.primaryKind === "saved" ? ZH.recent.continueSaved : ZH.recent.continueEdit;
}

function errText(error: unknown): string {
  if (error instanceof Error) return error.message;
  if (error && typeof error === "object" && "message" in error) return String(error.message);
  return String(error);
}

export function errorText(code: string | null): string {
  return recentErrorZh(code);
}

export function createRecentWork(deps: RecentWorkDeps): RecentWorkView {
  const { document: doc, invoke, status, fail, canLeave, onOpen } = deps;
  const listEl = doc.getElementById("recent-work-list");
  const wrapEl = doc.getElementById("recent-work");
  const statusEl = doc.getElementById("recent-work-status");
  const retryEl = doc.getElementById("recent-work-retry");
  const loader = createRecentThumbLoader({ invoke });
  let generation = 0;
  let observer: IntersectionObserver | null = null;
  const observed = new Set<Element>();
  let openMenuEl: HTMLElement | null = null;

  function closeCardMenu(focusReturn = false) {
    const el = openMenuEl;
    if (!el) return;
    openMenuEl = null;
    el.dataset.menu = "0";
    const face = el.querySelector<HTMLElement>(".recent-card-menu-face");
    if (face) face.hidden = true;
    const more = el.querySelector<HTMLElement>(".recent-card-more");
    more?.setAttribute("aria-expanded", "false");
    if (focusReturn) more?.focus?.();
  }

  function toggleCardMenu(el: HTMLElement, more: HTMLElement) {
    if (openMenuEl === el) {
      closeCardMenu(true);
      return;
    }
    closeCardMenu(false);
    openMenuEl = el;
    el.dataset.menu = "1";
    const face = el.querySelector<HTMLElement>(".recent-card-menu-face");
    if (face) {
      face.hidden = false;
      face.querySelector<HTMLElement>("button")?.focus?.();
    }
    more.setAttribute("aria-expanded", "true");
  }

  const onDocPointerDown = (event: Event) => {
    if (!openMenuEl) return;
    const target = event.target as Node | null;
    if (target && openMenuEl.contains(target)) return;
    closeCardMenu(false);
  };
  const onDocKeyDown = (event: KeyboardEvent) => {
    if (event.key !== "Escape" || !openMenuEl) return;
    event.preventDefault();
    event.stopPropagation();
    closeCardMenu(true);
  };
  doc.addEventListener("pointerdown", onDocPointerDown, true);
  doc.addEventListener("keydown", onDocKeyDown, true);

  function disconnectObserver() {
    if (observer) observer.disconnect();
    observer = null;
    observed.clear();
  }

  function ensureObserver() {
    if (observer) return observer;
    const View = doc.defaultView as (Window & typeof globalThis) | null;
    if (!View || typeof View.IntersectionObserver !== "function") return null;
    observer = new View.IntersectionObserver((entries) => {
      const gen = generation;
      for (const entry of entries) {
        if (!entry.isIntersecting) continue;
        const el = entry.target as HTMLElement;
        const key = el.dataset.recentKey;
        const path = el.dataset.recentPath;
        const sha = el.dataset.recentSha || "";
        if (observer) observer.unobserve(el);
        observed.delete(el);
        if (!key || !path || !loader.isCurrent(gen)) continue;
        void loader.load(key, path, sha, gen).then((url) => {
          if (!loader.isCurrent(gen)) return;
          if (!url) {
            markThumbUnavailable(el);
            return;
          }
          const img = el.querySelector("img");
          if (!img) return;
          img.src = url;
          img.hidden = false;
          el.querySelector(".recent-thumb-placeholder")?.setAttribute("hidden", "true");
        });
      }
    }, { rootMargin: "120px" });
    return observer;
  }

  function observeThumb(el: HTMLElement) {
    const obs = ensureObserver();
    if (obs) {
      obs.observe(el);
      observed.add(el);
      return;
    }
    const key = el.dataset.recentKey;
    const path = el.dataset.recentPath;
    const sha = el.dataset.recentSha || "";
    const gen = generation;
    if (!key || !path) return;
    void loader.load(key, path, sha, gen).then((url) => {
      if (!loader.isCurrent(gen)) return;
      if (!url) {
        markThumbUnavailable(el);
        return;
      }
      const img = el.querySelector("img");
      if (!img) return;
      img.src = url;
      img.hidden = false;
      el.querySelector(".recent-thumb-placeholder")?.setAttribute("hidden", "true");
    });
  }

  /** FIX11：文件夹封面读取失败或没有可用成员时，明确显示图片不存在（其余类型保留类型占位）。 */
  function markThumbUnavailable(el: HTMLElement) {
    if (el.dataset.recentKind !== "folder") return;
    const img = el.querySelector<HTMLImageElement>("img");
    if (img) img.hidden = true;
    const placeholder = el.querySelector<HTMLElement>(".recent-thumb-placeholder");
    if (!placeholder) return;
    placeholder.hidden = false;
    placeholder.dataset.missing = "1";
    placeholder.textContent = ZH.recent.folderImageMissing;
  }

  function coverSource(card: RecentWorkCard): { path: string; sha: string } | null {
    const sha = card.coverSha256 ?? card.sourceSha256 ?? "";
    if (card.coverPath) return { path: card.coverPath, sha };
    if (card.kind === "photo" || card.kind === "single") {
      return { path: card.primaryPath, sha: card.sourceSha256 ?? "" };
    }
    return null;
  }

  function makeThumb(card: RecentWorkCard, onMore: (button: HTMLElement) => void): HTMLElement {
    const thumb = doc.createElement("div");
    thumb.className = "recent-card-thumb";
    const cover = coverSource(card);
    thumb.dataset.recentKey = card.key;
    thumb.dataset.recentPath = cover?.path ?? "";
    thumb.dataset.recentSha = cover?.sha ?? "";
    thumb.dataset.recentKind = card.kind;
    const placeholder = doc.createElement("div");
    placeholder.className = "recent-thumb-placeholder";
    placeholder.textContent = typeLabel(card.kind);
    const img = doc.createElement("img");
    img.alt = `${card.name} ${ZH.recent.thumbnailAlt}`;
    img.hidden = true;
    const cached = cover ? loader.cached(card.key, cover.path, cover.sha) : null;
    if (cached) {
      img.src = cached;
      img.hidden = false;
      placeholder.setAttribute("hidden", "true");
    }
    const badge = doc.createElement("span");
    badge.className = "recent-thumb-badge";
    badge.textContent = typeLabel(card.kind);
    const more = doc.createElement("button");
    more.type = "button";
    more.className = "recent-card-more";
    more.textContent = "⋯";
    more.title = ZH.recent.more;
    more.setAttribute("aria-label", `${ZH.recent.more} ${card.name}`);
    more.setAttribute("aria-haspopup", "true");
    more.setAttribute("aria-expanded", "false");
    more.addEventListener("click", (event) => {
      event.stopPropagation();
      onMore(more);
    });
    thumb.append(placeholder, img, badge, more);
    if (cover) observeThumb(thumb);
    else markThumbUnavailable(thumb);
    return thumb;
  }

  /** FIX11：就地菜单卡片——与原卡片同位置同尺寸，两个操作并排在上，下方显示完整路径。 */
  function makeMenuFace(card: RecentWorkCard, onDone: (focusReturn: boolean) => void): HTMLElement {
    const face = doc.createElement("div");
    face.className = "recent-card-menu-face";
    face.hidden = true;
    const actions = doc.createElement("div");
    actions.className = "recent-card-menu-actions";
    if (card.kind === "photo" || card.kind === "single" || card.kind === "folder") {
      const relink = doc.createElement("button");
      relink.type = "button";
      relink.className = "recent-card-menu-action";
      relink.textContent = ZH.recent.relocate;
      relink.setAttribute("aria-label", `${ZH.recent.relocate} ${card.name}`);
      relink.addEventListener("click", (event) => {
        event.stopPropagation();
        onDone(false);
        const handler = card.kind === "folder" ? deps.onRelocateFolder : deps.onRelocatePhoto;
        void (handler ? handler(card) : deps.onOpen({ card, ...openFields(card) }))
          .catch((e) => fail(errorContextZh(errText(e), `${card.name} ${ZH.recent.relocate}`)));
      });
      actions.append(relink);
    }
    const remove = doc.createElement("button");
    remove.type = "button";
    remove.className = "recent-card-menu-action";
    remove.textContent = ZH.recent.remove;
    remove.setAttribute("aria-label", `${ZH.recent.remove} ${card.name}`);
    remove.addEventListener("click", (event) => {
      event.stopPropagation();
      onDone(false);
      void invoke("prod_recent_hide", { key: card.key })
        .then(() => {
          loader.release(card.key);
          status(`${ZH.recent.remove} ${card.name}；${ZH.errors.removeDone}`);
          return refresh();
        })
        .catch((e) => fail(`${errText(e)}：${ZH.errors.removeFailed}`));
    });
    actions.append(remove);
    const close = doc.createElement("button");
    close.type = "button";
    close.className = "recent-card-menu-close";
    close.textContent = "✕";
    close.title = ZH.recent.closeMenu;
    close.setAttribute("aria-label", ZH.recent.closeMenu);
    close.addEventListener("click", (event) => {
      event.stopPropagation();
      onDone(true);
    });
    actions.append(close);
    const path = doc.createElement("div");
    path.className = "recent-card-menu-path";
    path.textContent = card.displayPath || card.primaryPath;
    face.append(path);
    const noteText = !card.verified && !card.savedVariants.length
      ? ZH.recent.legacyPathNote
      : (!card.verified ? ZH.recent.unverifiedNote : "");
    if (noteText) {
      const note = doc.createElement("div");
      note.className = "recent-card-note";
      note.textContent = noteText;
      face.append(note);
    }
    // 按钮沉底：路径与说明在上，操作行贴在卡片底部。
    face.append(actions);
    return face;
  }

  function openFields(card: RecentWorkCard): Omit<RecentOpenAction, "card"> {
    return {
      kind: card.kind,
      path: card.primaryPath,
      variantId: card.primaryVariantId,
      revisionToken: card.primaryRevisionToken,
      sourceSha256: card.sourceSha256,
      sourceId: card.sourceId,
      setId: card.setId,
      assetId: card.assetId,
    };
  }

  async function openCard(card: RecentWorkCard, variant?: RecentSavedVariant) {
    const gen = generation;
    if (!(await canLeave())) return;
    if (!loader.isCurrent(gen)) return;
    const action: RecentOpenAction = {
      card,
      ...openFields(card),
      ...(variant
        ? {
            variantId: variant.variantId,
            revisionToken: variant.revisionToken,
            path: variant.sourcePath,
            sourceSha256: variant.sha256,
            sourceId: variant.sourceId,
          }
        : {}),
    };
    try {
      await onOpen(action);
      if (loader.isCurrent(gen)) await refresh();
    } catch (e) {
      const code = errText(e);
      fail(code.includes("variant_updated")
        ? ZH.errors.variantUpdated
        : `${ZH.errors.openFailed} ${card.name}：${code}。${ZH.errors.openFailedNext}`);
    }
  }

  function makeCard(card: RecentWorkCard): HTMLElement {
    const el = doc.createElement("article");
    el.className = "recent-card";
    el.setAttribute("role", "listitem");
    el.dataset.recentCard = card.key;
    el.dataset.menu = "0";
    el.tabIndex = 0;
    el.addEventListener("click", (event) => {
      const target = event.target as Element | null;
      if (el.dataset.menu === "1" || target?.closest("button")) return;
      void openCard(card);
    });
    el.addEventListener("keydown", (event) => {
      if (event.target !== el) return;
      if (event.key === "Enter" || event.key === " ") {
        event.preventDefault();
        void openCard(card);
      }
    });
    const main = doc.createElement("div");
    main.className = "recent-card-main";
    main.append(makeThumb(card, (more) => toggleCardMenu(el, more)));
    const body = doc.createElement("div");
    body.className = "recent-card-body";
    const name = doc.createElement("div");
    name.className = "recent-card-name";
    name.textContent = card.name || card.displayPath;
    name.title = card.displayPath || name.textContent;
    const meta = doc.createElement("div");
    meta.className = "recent-card-meta";
    meta.textContent = [typeLabel(card.kind), formatActivity(card.lastActivityAt)].join(" · ");
    meta.title = meta.textContent;
    body.append(name, meta);
    if (card.savedVariants.length > 0) {
      const versions = doc.createElement("div");
      versions.className = "recent-card-versions";
      versions.hidden = true;
      for (const v of card.savedVariants.slice(0, 4)) {
        const btn = doc.createElement("button");
        btn.type = "button";
        btn.textContent = `${ZH.recent.variantLine}：${v.variantName || "默认方案"} · ${ZH.recent.revision} ${v.revision} · ${formatActivity(v.updatedAt)}`;
        btn.title = btn.textContent;
        btn.addEventListener("click", (event) => {
          event.stopPropagation();
          void openCard(card, v);
        });
        versions.append(btn);
      }
      const toggle = doc.createElement("button");
      toggle.type = "button";
      toggle.className = "recent-card-versions-toggle";
      toggle.setAttribute("aria-expanded", "false");
      const label = (open: boolean) => `${ZH.recent.variantLine} ${card.savedVariants.length} 版 ${open ? "▴" : "▾"}`;
      toggle.textContent = label(false);
      toggle.addEventListener("click", (event) => {
        event.stopPropagation();
        versions.hidden = !versions.hidden;
        toggle.setAttribute("aria-expanded", String(!versions.hidden));
        toggle.textContent = label(!versions.hidden);
      });
      body.append(toggle, versions);
    }
    main.append(body);
    el.append(main);
    el.append(makeMenuFace(card, (focusReturn) => closeCardMenu(focusReturn)));
    return el;
  }

  function renderErrorRow(code: string, onRetry: () => void): HTMLElement {
    const row = doc.createElement("div");
    row.className = "recent-work-error";
    row.setAttribute("role", "alert");
    row.textContent = `${errorText(code)}。`;
    const btn = doc.createElement("button");
    btn.type = "button";
    btn.textContent = ZH.recent.retry;
    btn.addEventListener("click", onRetry);
    row.append(btn);
    return row;
  }

  async function refresh(): Promise<RecentWorkResponse | null> {
    generation += 1;
    const gen = generation;
    disconnectObserver();
    loader.setGeneration(gen);
    let data: RecentWorkResponse;
    try {
      data = await invoke("prod_recent_work") as RecentWorkResponse;
    } catch (e) {
      status(`最近工作暂时无法读取：${errText(e)}`);
      deps.onStartPageChange(false, false);
      return null;
    }
    if (!loader.isCurrent(gen)) return null;
    const cards = Array.isArray(data.cards) ? data.cards : [];
    closeCardMenu(false);
    if (listEl) {
      listEl.replaceChildren(...cards.map(makeCard));
    }
    const messages = [errorText(data.localError), errorText(data.archiveError)].filter(Boolean);
    if (statusEl) statusEl.textContent = messages.join("；");
    if (retryEl) retryEl.hidden = messages.length === 0;
    const hasAnyError = Boolean(data.localError || data.archiveError);
    deps.onStartPageChange(cards.length > 0, data.empty === true || (cards.length === 0 && !hasAnyError));
    if (hasAnyError && listEl) {
      for (const code of [data.localError, data.archiveError]) {
        if (code) listEl.prepend(renderErrorRow(code, () => void refresh()));
      }
    }
    return data;
  }

  const onRetry = () => {
    void refresh();
  };
  retryEl?.addEventListener("click", onRetry);
  let disposed = false;
  function dispose() {
    if (disposed) return;
    disposed = true;
    generation += 1;
    closeCardMenu(false);
    disconnectObserver();
    loader.setGeneration(generation);
    doc.removeEventListener("pointerdown", onDocPointerDown, true);
    doc.removeEventListener("keydown", onDocKeyDown, true);
    retryEl?.removeEventListener("click", onRetry);
    listEl?.replaceChildren();
    if (statusEl) statusEl.textContent = "";
    if (retryEl) retryEl.hidden = true;
  }
  return {
    refresh,
    invalidate: () => {
      generation += 1;
      disconnectObserver();
      loader.setGeneration(generation);
    },
    thumbStats: loader.stats,
    dispose,
  };
}
