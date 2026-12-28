// V4-04/3.4 · 缩略图加载器（严格 TS，可单测）。
// 只给实际显示的一侧挂接请求；可见/定位项优先、后台有限预读；合并重复请求并限制在途数量；
// 小范围 LRU 缓存，淘汰/换来源/销毁时释放对象 URL；迟到回执按来源、绑定代次与图片身份核对后丢弃；
// 临时读失败可重试，预算压力时先暂停预读；RAW 缺图/坏图以占位继续使用。

export interface ThumbnailSource {
  workspaceId: string | null;
  bindingGeneration: number;
}

export type ThumbState =
  | { status: "loading" }
  | { status: "ready"; url: string }
  | { status: "missing"; label: string }
  | { status: "temporary"; label: string; retry: true };

export interface ThumbnailLoaderDeps {
  invoke: (cmd: string, args: Record<string, unknown>) => Promise<ArrayBuffer | Uint8Array>;
  createObjectUrl: (bytes: Uint8Array) => string;
  revokeObjectUrl: (url: string) => void;
  onState: (photoId: string, state: ThumbState) => void;
  readSource: () => ThumbnailSource | null;
  isRaw?: (photoId: string) => boolean;
  maxConcurrent?: number;
  maxCache?: number;
}

export interface ThumbnailLoaderStats {
  requests: number;
  completed: number;
  failedTemporary: number;
  failedMissing: number;
  deduped: number;
  superseded: number;
  releases: number;
  cacheSize: number;
  inflight: number;
  prefetchPaused: boolean;
}

export interface ThumbnailLoader {
  /** primary：当前可见项与定位项（优先）；prefetch：有限邻项预读。 */
  setNeeds(primary: Iterable<string>, prefetch?: Iterable<string>): void;
  retry(photoId: string): void;
  retryAll(): void;
  releaseAll(): void;
  stateOf(photoId: string): ThumbState | undefined;
  stats(): ThumbnailLoaderStats;
  pendingCount(): number;
}

export function isRawFileName(name: string): boolean {
  return /\.(nef|cr[23]|arw|raf|dng|orf|rw2|nrw)$/i.test(name);
}

function errorCode(error: unknown): string {
  if (typeof error === "string") return error;
  if (error && typeof error === "object" && "message" in error) {
    return String((error as { message?: unknown }).message ?? error);
  }
  return String(error);
}

/** 区分类失败：临时读/预算压力可重试；缺内嵌小图与坏图以占位继续使用。 */
export function classifyThumbnailError(error: unknown, raw: boolean): ThumbState {
  const code = errorCode(error);
  if (/service\.budget|service\.busy|service\.cancelled|io\.read|timeout|unavailable/i.test(code)) {
    return { status: "temporary", label: "读取失败 · 点击重试", retry: true };
  }
  return { status: "missing", label: raw ? "RAW · 暂无缩略图" : "预览不可用" };
}

interface CacheEntry {
  url: string;
  sourceKey: string;
  lastUsed: number;
}

export function createThumbnailLoader(deps: ThumbnailLoaderDeps): ThumbnailLoader {
  const maxConcurrent = Math.max(1, deps.maxConcurrent ?? 2);
  const maxCache = Math.max(1, deps.maxCache ?? 64);
  const states = new Map<string, ThumbState>();
  const cache = new Map<string, CacheEntry>();
  const queue: string[] = [];
  const queued = new Set<string>();
  const inflight = new Map<string, number>();
  // 实际执行中的请求槽：换来源/销毁清空的是可见状态与逻辑去重表，真实在途仍占并发上限。
  let activeRequests = 0;
  let requestSeq = 0;
  let primarySet = new Set<string>();
  let prefetchList: string[] = [];
  let sourceKey = "";
  let epoch = 0;
  let tick = 0;
  let prefetchPaused = false;
  const stats = {
    requests: 0,
    completed: 0,
    failedTemporary: 0,
    failedMissing: 0,
    deduped: 0,
    superseded: 0,
    releases: 0,
  };

  function currentSourceKey(): string | null {
    const source = deps.readSource();
    if (!source?.workspaceId) return null;
    return `${source.workspaceId}|${source.bindingGeneration ?? 0}`;
  }

  function emit(photoId: string, state: ThumbState): void {
    states.set(photoId, state);
    deps.onState(photoId, state);
  }

  function revokeAllCached(): void {
    for (const entry of cache.values()) {
      deps.revokeObjectUrl(entry.url);
      stats.releases += 1;
    }
    cache.clear();
  }

  function resetForSource(nextKey: string): void {
    epoch += 1;
    revokeAllCached();
    states.clear();
    queue.length = 0;
    queued.clear();
    inflight.clear();
    primarySet = new Set();
    prefetchList = [];
    prefetchPaused = false;
    sourceKey = nextKey;
  }

  function remember(photoId: string, url: string): void {
    tick += 1;
    cache.set(photoId, { url, sourceKey, lastUsed: tick });
    // 小范围 LRU：淘汰最久未用且不在当前可见/定位集合中的对象 URL。
    if (cache.size > maxCache) {
      const candidates = [...cache.entries()]
        .filter(([id]) => !primarySet.has(id))
        .sort((a, b) => a[1].lastUsed - b[1].lastUsed);
      for (const [id, entry] of candidates) {
        if (cache.size <= maxCache) break;
        deps.revokeObjectUrl(entry.url);
        stats.releases += 1;
        cache.delete(id);
        states.delete(id);
      }
    }
  }

  function touch(photoId: string): string | null {
    const entry = cache.get(photoId);
    if (!entry) return null;
    if (entry.sourceKey !== sourceKey) {
      deps.revokeObjectUrl(entry.url);
      stats.releases += 1;
      cache.delete(photoId);
      return null;
    }
    tick += 1;
    entry.lastUsed = tick;
    return entry.url;
  }

  function pump(): void {
    const key = currentSourceKey();
    if (key === null) return;
    if (key !== sourceKey) resetForSource(key);
    while (activeRequests < maxConcurrent) {
      let next: string | null = null;
      while (queue.length) {
        const candidate = queue.shift() as string;
        queued.delete(candidate);
        if (inflight.has(candidate) || cache.has(candidate)) continue;
        const state = states.get(candidate);
        if (state?.status === "missing" || state?.status === "temporary") continue;
        // 预算压力时暂停预读：只保留当前可见/定位项。
        if (prefetchPaused && !primarySet.has(candidate)) continue;
        next = candidate;
        break;
      }
      if (next === null) return;
      startRequest(next, key);
    }
  }

  function startRequest(photoId: string, key: string): void {
    const requestEpoch = epoch;
    const source = deps.readSource();
    if (!source?.workspaceId) return;
    const token = ++requestSeq;
    inflight.set(photoId, token);
    activeRequests += 1;
    let slotSettled = false;
    const settleInflight = () => {
      if (slotSettled) return;
      slotSettled = true;
      activeRequests -= 1;
      if (inflight.get(photoId) === token) inflight.delete(photoId);
    };
    stats.requests += 1;
    emit(photoId, { status: "loading" });
    let pending: Promise<ArrayBuffer | Uint8Array>;
    try {
      pending = Promise.resolve(deps.invoke("prod_workspace_thumbnail", {
        workspaceId: source.workspaceId,
        photoId,
      }));
    } catch (error) {
      pending = Promise.reject(error);
    }
    pending
      .then((bytes) => {
        settleInflight();
        // 迟到回执：按来源、绑定代次与图片身份核对后才接纳。
        if (requestEpoch !== epoch || key !== sourceKey || currentSourceKey() !== key) {
          stats.superseded += 1;
          pump();
          return;
        }
        const data = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes as ArrayBuffer);
        const url = deps.createObjectUrl(data);
        remember(photoId, url);
        stats.completed += 1;
        const wasPaused = prefetchPaused;
        prefetchPaused = false;
        emit(photoId, { status: "ready", url });
        if (wasPaused) enqueue(prefetchList, true);
        pump();
      })
      .catch((error) => {
        settleInflight();
        if (requestEpoch !== epoch || key !== sourceKey || currentSourceKey() !== key) {
          stats.superseded += 1;
          pump();
          return;
        }
        const raw = deps.isRaw ? deps.isRaw(photoId) : isRawFileName(photoId);
        const state = classifyThumbnailError(error, raw);
        if (state.status === "temporary") {
          stats.failedTemporary += 1;
          // 预算/临时失败先暂停预读，只保留可见与定位项。
          prefetchPaused = true;
          for (let i = queue.length - 1; i >= 0; i -= 1) {
            if (!primarySet.has(queue[i])) {
              queued.delete(queue[i]);
              queue.splice(i, 1);
            }
          }
        } else {
          stats.failedMissing += 1;
        }
        emit(photoId, state);
        pump();
      });
  }

  function enqueue(ids: Iterable<string>, allowPrefetch: boolean): void {
    for (const id of ids) {
      if (cache.has(id)) {
        const url = touch(id);
        if (url) {
          const current = states.get(id);
          if (!current || current.status !== "ready" || current.url !== url) {
            emit(id, { status: "ready", url });
          }
          continue;
        }
      }
      const state = states.get(id);
      if (state?.status === "loading") {
        stats.deduped += 1;
        continue;
      }
      if (state?.status === "missing" || state?.status === "temporary") continue;
      if (!allowPrefetch && !primarySet.has(id)) continue;
      if (queued.has(id) || inflight.has(id)) {
        stats.deduped += 1;
        continue;
      }
      queued.add(id);
      queue.push(id);
    }
  }

  return {
    setNeeds(primary, prefetch = []) {
      const key = currentSourceKey();
      if (key === null) return;
      if (key !== sourceKey) resetForSource(key);
      const primaryIds = [...new Set(primary)];
      primarySet = new Set(primaryIds);
      prefetchList = [...new Set(prefetch)].filter((id) => !primarySet.has(id));
      // 重建队列：可见/定位项优先，随后有限预读（预算压力时暂停预读）。
      queue.length = 0;
      queued.clear();
      enqueue(primaryIds, true);
      if (!prefetchPaused) enqueue(prefetchList, true);
      pump();
    },
    retry(photoId) {
      const state = states.get(photoId);
      if (state?.status !== "temporary") return;
      states.delete(photoId);
      prefetchPaused = false;
      if (!queued.has(photoId) && !inflight.has(photoId)) {
        queue.push(photoId);
        queued.add(photoId);
      }
      enqueue(prefetchList, true);
      pump();
    },
    retryAll() {
      for (const [id, state] of [...states.entries()]) {
        if (state.status === "temporary") states.delete(id);
      }
      prefetchPaused = false;
      queue.length = 0;
      queued.clear();
      enqueue(primarySet, true);
      if (!prefetchPaused) enqueue(prefetchList, true);
      pump();
    },
    releaseAll() {
      epoch += 1;
      revokeAllCached();
      states.clear();
      queue.length = 0;
      queued.clear();
      inflight.clear();
      primarySet = new Set();
      prefetchList = [];
      prefetchPaused = false;
      sourceKey = "";
    },
    stateOf(photoId) {
      return states.get(photoId);
    },
    stats() {
      return {
        ...stats,
        cacheSize: cache.size,
        inflight: activeRequests,
        prefetchPaused,
      };
    },
    pendingCount() {
      return queue.length + activeRequests;
    },
  };
}
