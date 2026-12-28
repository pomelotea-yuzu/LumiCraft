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
        const img = el.querySelector("img");
        void loader.load(key, path, sha, gen).then((url) => {
          if (!loader.isCurrent(gen) || !url || !img) return;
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
      const img = el.querySelector("img");
      if (!loader.isCurrent(gen) || !url || !img) return;
      img.src = url;
      img.hidden = false;
      el.querySelector(".recent-thumb-placeholder")?.setAttribute("hidden", "true");
    });
  }

  function makeThumb(card: RecentWorkCard): HTMLElement {
    const thumb = doc.createElement("div");
    thumb.className = "recent-card-thumb";
    thumb.dataset.recentKey = card.key;
    thumb.dataset.recentPath = card.primaryPath;
    thumb.dataset.recentSha = card.sourceSha256;
    const placeholder = doc.createElement("div");
    placeholder.className = "recent-thumb-placeholder";
    placeholder.textContent = typeLabel(card.kind);
    const img = doc.createElement("img");
    img.alt = `${card.name} ${ZH.recent.thumbnailAlt}`;
    img.hidden = true;
    const cached = loader.cached(card.key, card.primaryPath, card.sourceSha256);
    if (cached) {
      img.src = cached;
      img.hidden = false;
      placeholder.setAttribute("hidden", "true");
    }
    const badge = doc.createElement("span");
    badge.className = "recent-thumb-badge";
    badge.textContent = typeLabel(card.kind);
    thumb.append(placeholder, img, badge);
    if (card.kind === "photo" || card.kind === "single") {
      observeThumb(thumb);
    }
    return thumb;
  }

  /** V4-06/1.4：行操作用原生可聚焦按钮，键盘与辅助技术均可直接到达。 */
  function makeMenu(card: RecentWorkCard): HTMLElement {
    const box = doc.createElement("div");
    box.className = "recent-card-menu";
    box.setAttribute("role", "group");
    box.setAttribute("aria-label", `${card.name} ${ZH.recent.more}`);
    if (card.kind === "photo" || card.kind === "single" || card.kind === "folder") {
      const relink = doc.createElement("button");
      relink.type = "button";
      relink.textContent = ZH.recent.relocate;
      relink.setAttribute("aria-label", `${ZH.recent.relocate} ${card.name}`);
      relink.addEventListener("click", () => {
        const handler = card.kind === "folder" ? deps.onRelocateFolder : deps.onRelocatePhoto;
        void (handler ? handler(card) : deps.onOpen({ card, ...openFields(card) }))
          .catch((e) => fail(errorContextZh(errText(e), `${card.name} ${ZH.recent.relocate}`)));
      });
      box.append(relink);
    }
    const remove = doc.createElement("button");
    remove.type = "button";
    remove.textContent = ZH.recent.remove;
    remove.setAttribute("aria-label", `${ZH.recent.remove} ${card.name}`);
    remove.addEventListener("click", () => {
      void invoke("prod_recent_hide", { key: card.key })
        .then(() => {
          loader.release(card.key);
          status(`${ZH.recent.remove} ${card.name}；${ZH.errors.removeDone}`);
          return refresh();
        })
        .catch((e) => fail(`${errText(e)}：${ZH.errors.removeFailed}`));
    });
    box.append(remove);
    return box;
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
    el.append(makeThumb(card));
    const body = doc.createElement("div");
    body.className = "recent-card-body";
    const name = doc.createElement("div");
    name.className = "recent-card-name";
    name.textContent = card.name || card.displayPath;
    name.title = name.textContent;
    const meta = doc.createElement("div");
    meta.className = "recent-card-meta";
    const parts = [typeLabel(card.kind), formatActivity(card.lastActivityAt)];
    if (card.displayPath) parts.push(card.displayPath);
    meta.textContent = parts.join(" · ");
    meta.title = meta.textContent;
    body.append(name, meta);
    if (card.savedVariants.length > 0) {
      const versions = doc.createElement("div");
      versions.className = "recent-card-versions";
      for (const v of card.savedVariants.slice(0, 4)) {
        const btn = doc.createElement("button");
        btn.type = "button";
        btn.textContent = `${ZH.recent.variantLine}：${v.variantName || "默认方案"} · ${ZH.recent.revision} ${v.revision} · ${formatActivity(v.updatedAt)}`;
        btn.title = btn.textContent;
        btn.addEventListener("click", () => void openCard(card, v));
        versions.append(btn);
      }
      body.append(versions);
    }
    el.append(body);
    const actions = doc.createElement("div");
    actions.className = "recent-card-actions";
    const primary = doc.createElement("button");
    primary.type = "button";
    primary.className = "recent-primary";
    primary.textContent = primaryActionLabel(card);
    primary.addEventListener("click", () => void openCard(card));
    actions.append(primary);
    el.append(actions, makeMenu(card));
    const note = doc.createElement("div");
    note.className = "recent-card-note";
    if (!card.verified && !card.savedVariants.length) note.textContent = ZH.recent.legacyPathNote;
    else if (!card.verified) note.textContent = ZH.recent.unverifiedNote;
    if (note.textContent) el.append(note);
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
    disconnectObserver();
    loader.setGeneration(generation);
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
