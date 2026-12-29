// V4-06/1.4 · 最近工作小图加载：按可见范围后台取图、合并重复请求、有限并发与 LRU 释放。
// 小图由正式只读命令生成，不接纳修图工作区；读失败或格式不支持时卡片保留类型占位。
// FIX10：按代次与路径/摘要身份去重；取消的排队等待者立即结算，真实在途持续占并发上限。

export interface ThumbLoaderInvoke {
  (cmd: string, args?: Record<string, unknown>): Promise<unknown>;
}

export interface RecentThumbLoader {
  load: (key: string, path: string, sha: string, generation: number) => Promise<string | null>;
  cached: (key: string, path?: string, sha?: string) => string | null;
  release: (key?: string) => void;
  isCurrent: (generation: number) => boolean;
  setGeneration: (generation: number) => void;
  stats: () => { inflight: number; cached: number; generation: number };
}

interface RecentThumbJob {
  key: string;
  path: string;
  sha: string;
  generation: number;
  identity: string;
  slot: string;
  promise: Promise<string | null>;
  resolve: (url: string | null) => void;
  settled: boolean;
  canceled: boolean;
}

interface RecentCacheEntry {
  url: string;
  identity: string;
}

export function createRecentThumbLoader({
  invoke,
  maxConcurrent = 3,
  maxCached = 24,
  initialGeneration = 0,
}: {
  invoke: ThumbLoaderInvoke;
  maxConcurrent?: number;
  maxCached?: number;
  initialGeneration?: number;
}): RecentThumbLoader {
  const cache = new Map<string, RecentCacheEntry>();
  const inflight = new Map<string, RecentThumbJob>();
  const latestByKey = new Map<string, string>();
  const queue: RecentThumbJob[] = [];
  // 实际执行中的请求槽：换代/释放清空可见缓存，但真实在途仍计入并发上限直到结束。
  let active = 0;
  let generation = initialGeneration;

  function isCurrent(gen: number): boolean {
    return gen === generation;
  }

  function identityOf(path: string, sha: string): string {
    return `${path}\u0000${sha ?? ""}`;
  }

  function revoke(url: string) {
    try {
      URL.revokeObjectURL(url);
    } catch {
      // 无 URL 环境（单测）忽略。
    }
  }

  function settle(job: RecentThumbJob, url: string | null) {
    if (job.settled) return;
    job.settled = true;
    if (inflight.get(job.slot) === job) inflight.delete(job.slot);
    if (latestByKey.get(job.key) === job.slot) latestByKey.delete(job.key);
    job.resolve(url);
  }

  function cancel(job: RecentThumbJob) {
    job.canceled = true;
    settle(job, null);
  }

  function release(key?: string) {
    if (key !== undefined) {
      const entry = cache.get(key);
      if (entry) {
        revoke(entry.url);
        cache.delete(key);
      }
      for (let i = queue.length - 1; i >= 0; i -= 1) {
        if (queue[i].key === key) {
          const [job] = queue.splice(i, 1);
          cancel(job);
        }
      }
      for (const job of [...inflight.values()]) {
        if (job.key === key) cancel(job);
      }
      return;
    }
    for (const entry of cache.values()) revoke(entry.url);
    cache.clear();
    while (queue.length) {
      const job = queue.shift();
      if (job) cancel(job);
    }
    for (const job of [...inflight.values()]) cancel(job);
    latestByKey.clear();
  }

  function touch(key: string, url: string, identity: string) {
    cache.delete(key);
    cache.set(key, { url, identity });
    while (cache.size > maxCached) {
      const oldest = cache.keys().next().value;
      if (oldest === undefined) break;
      const old = cache.get(oldest);
      if (old) revoke(old.url);
      cache.delete(oldest);
    }
  }

  function pump() {
    while (active < maxConcurrent && queue.length) {
      const job = queue.shift();
      if (!job) break;
      if (job.settled || job.canceled) continue;
      if (!isCurrent(job.generation)) {
        cancel(job);
        continue;
      }
      active += 1;
      void (async () => {
        let url: string | null = null;
        try {
          const bytes = await invoke("prod_recent_thumbnail", {
            path: job.path,
            expectedSha256: job.sha || null,
          });
          if (!job.canceled && !job.settled && isCurrent(job.generation)
            && latestByKey.get(job.key) === job.slot && !(bytes instanceof Error)) {
            const blob = new Blob([bytes as BlobPart], { type: "image/jpeg" });
            url = URL.createObjectURL(blob);
          }
        } catch {
          // 失联、读图失败或格式不支持：卡片保留带类型名称的占位。
        }
        active -= 1;
        if (url && !job.canceled && !job.settled && isCurrent(job.generation)
          && latestByKey.get(job.key) === job.slot) {
          const existing = cache.get(job.key);
          if (existing && existing.identity !== job.identity) {
            revoke(existing.url);
            cache.delete(job.key);
          }
          touch(job.key, url, job.identity);
          settle(job, url);
        } else {
          if (url) revoke(url);
          settle(job, null);
        }
        pump();
      })();
    }
  }

  function load(key: string, path: string, sha: string, gen: number): Promise<string | null> {
    if (!isCurrent(gen)) return Promise.resolve(null);
    const identity = identityOf(path, sha);
    const cached = cache.get(key);
    if (cached) {
      if (cached.identity === identity) {
        touch(key, cached.url, identity);
        return Promise.resolve(cached.url);
      }
      // 文件移动/内容变化：旧身份的小图不再代表当前来源。
      revoke(cached.url);
      cache.delete(key);
    }
    const slot = `${gen}\u0000${key}\u0000${identity}`;
    const existing = inflight.get(slot);
    if (existing && !existing.settled && !existing.canceled) return existing.promise;
    let resolve!: (url: string | null) => void;
    const promise = new Promise<string | null>((res) => {
      resolve = res;
    });
    const job: RecentThumbJob = {
      key, path, sha, generation: gen, identity, slot, promise, resolve,
      settled: false, canceled: false,
    };
    inflight.set(slot, job);
    latestByKey.set(key, slot);
    queue.push(job);
    pump();
    return promise;
  }

  return {
    load,
    cached: (key, path?, sha?) => {
      const entry = cache.get(key);
      if (!entry) return null;
      if (path !== undefined && entry.identity !== identityOf(path, sha ?? "")) return null;
      return entry.url;
    },
    release,
    isCurrent,
    setGeneration: (gen) => {
      generation = gen;
      release();
    },
    stats: () => ({ inflight: active, cached: cache.size, generation }),
  };
}
