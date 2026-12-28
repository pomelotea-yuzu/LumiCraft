// V4-09/2.3、4.1 · 组图小图请求队列（严格 TS，可单测）。
// 只给当前可见格与取景检查项请求小图；可见优先、有限预读、并发合并与有界缓存；
// 迟到回执按展示代次与被请求身份丢弃；换页/换组/替换/换版/关闭后释放对象 URL。
// 缓存按「确切来源身份 + 显式版本 + 实际修订 token + 尺寸 + 图像状态」识别，
// 重排复用内容身份相同的小图；RAW 内嵌参考与真实版本帧分开标记。

export interface PreviewMetaWire {
  source: "saved_version" | "baseline" | "embedded_preview";
  variantId: string;
  variantName: string;
  revision: number;
  revisionToken: string;
  displayName: string;
  sha256: string;
  effectiveWidth: number;
  effectiveHeight: number;
  outputWidth: number;
  outputHeight: number;
  previewCenter: [number, number] | null;
  rawEmbedded: boolean;
  limitedReason: string | null;
}

export type PreviewState =
  | { status: "idle" }
  | { status: "loading" }
  | { status: "ready"; url: string; meta: PreviewMetaWire; requestKey: string }
  | { status: "missing"; label: string; code: string }
  | { status: "temporary"; label: string; retry: true; code: string }
  | { status: "stale"; label: string; code: string };

export interface PreviewRequest {
  /** 界面成员键（稳定 memberId）；同一格换版/替换沿用同一键以接收状态更新。 */
  key: string;
  /** 内容身份键：来源身份 + 显式版本 + 期望修订 + 尺寸。决定缓存复用与迟到作废。 */
  requestKey: string;
  /** 传给服务命令的请求体（setId/memberId/refId/variantId/expectedRevisionToken/maxEdge）。 */
  payload: Record<string, unknown>;
}

export interface PreviewFrameResult {
  meta: PreviewMetaWire;
  bytes: Uint8Array;
}

export interface PreviewLoaderDeps {
  fetchFrame: (payload: Record<string, unknown>) => Promise<PreviewFrameResult>;
  createObjectUrl: (bytes: Uint8Array) => string;
  revokeObjectUrl: (url: string) => void;
  onState: (key: string, state: PreviewState) => void;
  maxConcurrent?: number;
  maxCache?: number;
}

export interface PreviewLoaderStats {
  requests: number;
  completed: number;
  failedTemporary: number;
  failedMissing: number;
  failedStale: number;
  superseded: number;
  releases: number;
  cacheSize: number;
  inflight: number;
  prefetchPaused: boolean;
}

export interface PhotoSetPreviewLoader {
  setNeeds(visible: PreviewRequest[], prefetch?: PreviewRequest[]): void;
  retry(key: string): void;
  retryAll(): void;
  invalidateAll(): void;
  releaseAll(): void;
  stateOf(key: string): PreviewState | undefined;
  stats(): PreviewLoaderStats;
}

/** 解析 `[4B JSON 长度 LE][JSON][PNG]` 回包。 */
export function decodePreviewReply(reply: ArrayBuffer | Uint8Array): PreviewFrameResult {
  const bytes = reply instanceof Uint8Array ? reply : new Uint8Array(reply);
  if (bytes.length < 4) throw new Error("service.photo_set.preview_reply");
  const len = new DataView(bytes.buffer, bytes.byteOffset, 4).getUint32(0, true);
  if (bytes.length < 4 + len) throw new Error("service.photo_set.preview_reply");
  const json = new TextDecoder().decode(bytes.subarray(4, 4 + len));
  const meta = JSON.parse(json) as PreviewMetaWire;
  const png = bytes.subarray(4 + len);
  return { meta, bytes: png };
}

export function previewErrorCode(error: unknown): string {
  if (typeof error === "string") return error;
  if (error && typeof error === "object" && "message" in error) {
    return String((error as { message?: unknown }).message ?? error);
  }
  return String(error);
}

export function classifyPreviewError(error: unknown): PreviewState {
  const code = previewErrorCode(error);
  if (/photo_set\.variant_updated/i.test(code)) {
    return { status: "stale", label: "版本已更新 · 刷新后重看", code };
  }
  if (/service\.budget|service\.busy|service\.cancelled|io\.read|timeout|unavailable|retryable|worker/i.test(code)) {
    return { status: "temporary", label: "预览暂时不可用 · 点击重试", retry: true, code };
  }
  if (/photo_set\.member_unverified|photo_set\.variant_missing|photo_set\.variant_unavailable|photo_set\.source_missing/i.test(code)) {
    return { status: "missing", label: missingLabel(code), code };
  }
  if (/source\.mismatch|photo_set\.source_mismatch/i.test(code)) {
    return { status: "stale", label: "原片内容已变化 · 请重新定位", code };
  }
  return { status: "missing", label: "预览不可用", code };
}

function missingLabel(code: string): string {
  if (/member_unverified/i.test(code)) return "旧成员未核验 · 可替换";
  if (/variant_missing|variant_unavailable/i.test(code)) return "所选版本不可用";
  if (/source_missing/i.test(code)) return "原片缺失 · 可重新定位";
  return "预览不可用";
}

interface CacheEntry {
  url: string;
  meta: PreviewMetaWire;
  actualKey: string;
  lastUsed: number;
}

interface InflightJob {
  token: number;
  keys: Set<string>;
  requestKey: string;
}

export function createPhotoSetPreviewLoader(deps: PreviewLoaderDeps): PhotoSetPreviewLoader {
  const maxConcurrent = Math.max(1, deps.maxConcurrent ?? 2);
  const maxCache = Math.max(1, deps.maxCache ?? 48);
  const states = new Map<string, PreviewState>();
  const descriptors = new Map<string, PreviewRequest>();
  const cache = new Map<string, CacheEntry>();
  const inflight = new Map<string, InflightJob>();
  const queued = new Set<string>();
  let primaryKeys = new Set<string>();
  let prefetchKeys = new Set<string>();
  // 实际在途的传输槽：失效/关闭清空可见状态，但真实请求继续占并发上限直到结束。
  let activeRequests = 0;
  let epoch = 0;
  let requestSeq = 0;
  let tick = 0;
  let prefetchPaused = false;
  const stats = {
    requests: 0,
    completed: 0,
    failedTemporary: 0,
    failedMissing: 0,
    failedStale: 0,
    superseded: 0,
    releases: 0,
  };

  function emit(key: string, state: PreviewState): void {
    const prev = states.get(key);
    if (prev?.status === "ready" && state.status === "ready"
      && prev.url === state.url && prev.requestKey === state.requestKey) return;
    states.set(key, state);
    deps.onState(key, state);
  }

  function dropCache(requestKey: string): void {
    const entry = cache.get(requestKey);
    if (!entry) return;
    cache.delete(requestKey);
    deps.revokeObjectUrl(entry.url);
    stats.releases += 1;
    for (const [key, state] of states) {
      if (state.status === "ready" && state.url === entry.url) emit(key, { status: "idle" });
    }
  }

  function keepKeys(): Set<string> {
    const keep = new Set<string>();
    for (const key of primaryKeys) {
      const desc = descriptors.get(key);
      if (desc) keep.add(desc.requestKey);
    }
    return keep;
  }

  function evictIfNeeded(): void {
    if (cache.size <= maxCache) return;
    const keep = keepKeys();
    const candidates = [...cache.entries()]
      .filter(([requestKey]) => !keep.has(requestKey))
      .sort((a, b) => a[1].lastUsed - b[1].lastUsed);
    for (const [requestKey] of candidates) {
      if (cache.size <= maxCache) break;
      dropCache(requestKey);
    }
  }

  function inflightFor(requestKey: string): InflightJob | null {
    for (const job of inflight.values()) {
      if (job.requestKey === requestKey) return job;
    }
    return null;
  }

  function pump(): void {
    while (activeRequests < maxConcurrent) {
      let nextKey: string | null = null;
      for (const key of [...primaryKeys, ...prefetchKeys]) {
        const desc = descriptors.get(key);
        if (!desc) {
          queued.delete(key);
          continue;
        }
        const isPrimary = primaryKeys.has(key);
        if (!isPrimary && prefetchPaused) continue;
        if (cache.has(desc.requestKey)) {
          queued.delete(key);
          continue;
        }
        const shared = inflightFor(desc.requestKey);
        if (shared) {
          queued.delete(key);
          if (!shared.keys.has(key)) {
            shared.keys.add(key);
            if (states.get(key)?.status !== "loading") emit(key, { status: "loading" });
          }
          continue;
        }
        if (!queued.has(key)) {
          const state = states.get(key);
          if (state?.status === "loading" || state?.status === "missing"
            || state?.status === "temporary" || state?.status === "stale") continue;
          queued.add(key);
        }
        nextKey = key;
        break;
      }
      if (nextKey === null) return;
      queued.delete(nextKey);
      const desc = descriptors.get(nextKey);
      if (!desc) continue;
      startRequest(nextKey, desc);
    }
  }

  function startRequest(key: string, desc: PreviewRequest): void {
    const requestEpoch = epoch;
    const token = ++requestSeq;
    const jobKeys = new Set<string>([key]);
    activeRequests += 1;
    inflight.set(`${token}`, { token, keys: jobKeys, requestKey: desc.requestKey });
    let slotSettled = false;
    const releaseSlot = () => {
      if (slotSettled) return;
      slotSettled = true;
      activeRequests -= 1;
      inflight.delete(`${token}`);
    };
    stats.requests += 1;
    emit(key, { status: "loading" });
    let pending: Promise<PreviewFrameResult>;
    try {
      pending = Promise.resolve(deps.fetchFrame(desc.payload));
    } catch (error) {
      pending = Promise.reject(error);
    }
    pending.then((result) => {
      releaseSlot();
      if (requestEpoch !== epoch) {
        // 关闭/换组/换版后迟到的旧帧：不创建对象 URL、不写缓存，直接作废。
        stats.superseded += 1;
        pump();
        return;
      }
      const stillWanted = [...jobKeys].some((jobKey) => {
        const current = descriptors.get(jobKey);
        return current?.requestKey === desc.requestKey;
      });
      if (!stillWanted) {
        stats.superseded += 1;
        pump();
        return;
      }
      const meta = result.meta;
      const actualKey = `${desc.requestKey}|r:${meta.revisionToken}|s:${meta.source}|e:${meta.rawEmbedded ? 1 : 0}`;
      const existing = cache.get(desc.requestKey);
      let entry: CacheEntry;
      if (existing && existing.actualKey === actualKey) {
        tick += 1;
        existing.lastUsed = tick;
        entry = existing;
      } else {
        if (existing) dropCache(desc.requestKey);
        const url = deps.createObjectUrl(result.bytes);
        tick += 1;
        entry = { url, meta, actualKey, lastUsed: tick };
        cache.set(desc.requestKey, entry);
      }
      evictIfNeeded();
      stats.completed += 1;
      prefetchPaused = false;
      for (const jobKey of jobKeys) {
        const current = descriptors.get(jobKey);
        if (current?.requestKey !== desc.requestKey) continue;
        emit(jobKey, { status: "ready", url: entry.url, meta, requestKey: desc.requestKey });
      }
      pump();
    }).catch((error) => {
      releaseSlot();
      if (requestEpoch !== epoch) {
        stats.superseded += 1;
        pump();
        return;
      }
      const state = classifyPreviewError(error);
      if (state.status === "temporary") {
        stats.failedTemporary += 1;
        prefetchPaused = true;
      } else if (state.status === "stale") {
        stats.failedStale += 1;
      } else {
        stats.failedMissing += 1;
      }
      for (const jobKey of jobKeys) {
        const current = descriptors.get(jobKey);
        if (current?.requestKey !== desc.requestKey) continue;
        emit(jobKey, state);
      }
      pump();
    });
  }

  function setNeeds(visible: PreviewRequest[], prefetch: PreviewRequest[] = []): void {
    const nextPrimary = new Set<string>();
    const nextPrefetch = new Set<string>();
    for (const req of [...prefetch, ...visible]) {
      const prev = descriptors.get(req.key);
      if (prev && prev.requestKey !== req.requestKey) {
        // 同一格换版/替换/重连：旧状态不再代表当前来源。
        const state = states.get(req.key);
        if (state && state.status !== "idle") emit(req.key, { status: "idle" });
      }
      descriptors.set(req.key, req);
    }
    for (const req of visible) nextPrimary.add(req.key);
    for (const req of prefetch) if (!nextPrimary.has(req.key)) nextPrefetch.add(req.key);
    for (const key of [...queued]) {
      if (!nextPrimary.has(key) && !nextPrefetch.has(key)) queued.delete(key);
    }
    primaryKeys = nextPrimary;
    prefetchKeys = nextPrefetch;
    evictIfNeeded();
    for (const req of visible) {
      const entry = cache.get(req.requestKey);
      if (entry) {
        tick += 1;
        entry.lastUsed = tick;
        emit(req.key, { status: "ready", url: entry.url, meta: entry.meta, requestKey: req.requestKey });
      }
    }
    pump();
  }

  function retry(key: string): void {
    const desc = descriptors.get(key);
    if (!desc) return;
    const state = states.get(key);
    if (state?.status === "temporary" || state?.status === "stale" || state?.status === "missing") {
      emit(key, { status: "idle" });
    }
    prefetchPaused = false;
    pump();
  }

  function retryAll(): void {
    for (const key of descriptors.keys()) {
      const state = states.get(key);
      if (state?.status === "temporary" || state?.status === "stale" || state?.status === "missing") {
        emit(key, { status: "idle" });
      }
    }
    prefetchPaused = false;
    pump();
  }

  function invalidateAll(): void {
    epoch += 1;
    queued.clear();
    inflight.clear();
    for (const requestKey of [...cache.keys()]) dropCache(requestKey);
    for (const key of states.keys()) {
      if (states.get(key)?.status !== "idle") emit(key, { status: "idle" });
    }
    prefetchPaused = false;
  }

  function releaseAll(): void {
    invalidateAll();
    for (const key of [...states.keys()]) {
      if (states.get(key)?.status !== "idle") emit(key, { status: "idle" });
    }
    states.clear();
    descriptors.clear();
    primaryKeys.clear();
    prefetchKeys.clear();
    for (const key of [...cache.keys()]) dropCache(key);
  }

  return {
    setNeeds,
    retry,
    retryAll,
    invalidateAll,
    releaseAll,
    stateOf: (key) => states.get(key),
    stats: () => ({
      ...stats,
      cacheSize: cache.size,
      inflight: activeRequests,
      prefetchPaused,
    }),
  };
}
