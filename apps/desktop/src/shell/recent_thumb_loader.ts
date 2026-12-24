// V4-06/1.4 · 最近工作小图加载：按可见范围后台取图、合并重复请求、有限并发与 LRU 释放。
// 小图由正式只读命令生成，不接纳修图工作区；读失败或格式不支持时卡片保留类型占位。

export interface ThumbLoaderInvoke {
  (cmd: string, args?: Record<string, unknown>): Promise<unknown>;
}

export interface RecentThumbLoader {
  load: (key: string, path: string, sha: string, generation: number) => Promise<string | null>;
  cached: (key: string) => string | null;
  release: (key?: string) => void;
  isCurrent: (generation: number) => boolean;
  setGeneration: (generation: number) => void;
  stats: () => { inflight: number; cached: number; generation: number };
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
  const cache = new Map<string, string>();
  const inflight = new Map<string, Promise<string | null>>();
  const queue: Array<{
    key: string;
    path: string;
    sha: string;
    generation: number;
    resolve: (url: string | null) => void;
  }> = [];
  let active = 0;
  let generation = initialGeneration;

  function isCurrent(gen: number): boolean {
    return gen === generation;
  }

  function revoke(url: string) {
    try {
      URL.revokeObjectURL(url);
    } catch {
      // 无 URL 环境（单测）忽略。
    }
  }

  function release(key?: string) {
    if (key) {
      const url = cache.get(key);
      if (url) revoke(url);
      cache.delete(key);
      return;
    }
    for (const url of cache.values()) revoke(url);
    cache.clear();
    queue.length = 0;
  }

  function touch(key: string, url: string) {
    cache.delete(key);
    cache.set(key, url);
    while (cache.size > maxCached) {
      const oldest = cache.keys().next().value;
      if (oldest === undefined) break;
      const old = cache.get(oldest);
      if (old) revoke(old);
      cache.delete(oldest);
    }
  }

  function pump() {
    while (active < maxConcurrent && queue.length) {
      const job = queue.shift();
      if (!job) break;
      if (!isCurrent(job.generation)) {
        job.resolve(null);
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
          if (isCurrent(job.generation) && !(bytes instanceof Error)) {
            const blob = new Blob([bytes as BlobPart], { type: "image/png" });
            url = URL.createObjectURL(blob);
          }
        } catch {
          // 失联、读图失败或格式不支持：卡片保留带类型名称的占位。
        }
        active -= 1;
        if (url && isCurrent(job.generation)) {
          touch(job.key, url);
        } else if (url) {
          revoke(url);
          url = null;
        }
        job.resolve(url);
        pump();
      })();
    }
  }

  function load(key: string, path: string, sha: string, gen: number): Promise<string | null> {
    const cached = cache.get(key);
    if (cached && isCurrent(gen)) {
      touch(key, cached);
      return Promise.resolve(cached);
    }
    const existing = inflight.get(key);
    if (existing) return existing;
    const promise = new Promise<string | null>((resolve) => {
      queue.push({ key, path, sha, generation: gen, resolve });
      pump();
    }).finally(() => {
      inflight.delete(key);
    });
    inflight.set(key, promise);
    return promise;
  }

  return {
    load,
    cached: (key) => cache.get(key) ?? null,
    release,
    isCurrent,
    setGeneration: (gen) => {
      generation = gen;
      release();
    },
    stats: () => ({ inflight: active + queue.length, cached: cache.size, generation }),
  };
}
