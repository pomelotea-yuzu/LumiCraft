// V4-18/3 · 图层行小图加载器：按可见行 key 请求、隔离旧结果、失败占位与释放。
// 后端 prod_layer_thumbnails 与主画布／出片共用确认快照与求值装配；
// 本模块只管理请求身份、缓存与 DOM 回填，不自行拼装或合成像素。
// FIX10：按代次与 key 身份去重并限制实际并发；取消/失效立即结算排队等待者，
// 执行中的请求持续占用并发槽直到真实结束。

export interface LayerThumbRequestNode {
  id: number;
  key: string;
}

export interface LayerThumbWire {
  id: number;
  contentPngBase64?: string | null;
  maskPngBase64?: string | null;
  error?: string | null;
}

export interface LayerThumbEntry {
  key: string;
  contentUrl?: string;
  maskUrl?: string;
  error?: string;
  loading: boolean;
}

export interface LayerThumbLoaderHost {
  invoke: (cmd: string, args?: Record<string, unknown>) => Promise<any>;
  readContext: () => { activationId: number; revision: number };
  onUpdate: (id: number, entry: LayerThumbEntry) => void;
  maxConcurrent?: number;
}

export function thumbKeyOf(
  node: { id: number; [key: string]: unknown },
  revision: number,
): string {
  const mask = node.mask as Record<string, unknown> | null | undefined;
  const children = (node.children as Array<Record<string, unknown>> | undefined) ?? [];
  const childrenSig = children
    .map((c) => `${c.id}:${c.visible ? 1 : 0}:${c.opacity ?? 100}:${JSON.stringify(c.mask ?? null)}`)
    .join("|");
  const source = JSON.stringify(node.content ?? node.kind ?? null);
  const maskSig = JSON.stringify([
    mask?.object_id ?? "", mask?.content_id ?? "", mask?.enabled ?? true,
    mask?.inset ?? 0, mask?.smooth ?? 0, mask?.feather ?? 0, mask?.defringe ?? false,
  ]);
  return `${revision}|${node.id}|${source}|${node.opacity ?? 100}|${node.visible !== false}|${maskSig}|${childrenSig}`;
}

interface LayerThumbBatch {
  generation: number;
  activation: number;
  revision: number;
  nodes: LayerThumbRequestNode[];
  canceled: boolean;
}

export function createLayerThumbLoader(
  host: LayerThumbLoaderHost,
  options?: { maxConcurrent?: number },
) {
  const maxConcurrent = Math.max(1, options?.maxConcurrent ?? host.maxConcurrent ?? 2);
  const cache = new Map<string, LayerThumbEntry>();
  const pending = new Set<string>();
  const activeKey = new Map<number, string>();
  const queue: LayerThumbBatch[] = [];
  const running = new Set<LayerThumbBatch>();
  let active = 0;
  let generation = 0;

  function entryFor(id: number, key: string): LayerThumbEntry {
    const hit = cache.get(key);
    if (hit) return hit;
    const entry: LayerThumbEntry = { key, loading: false };
    cache.set(key, entry);
    return entry;
  }

  function settleNode(node: LayerThumbRequestNode) {
    pending.delete(node.key);
    const entry = cache.get(node.key);
    if (entry?.loading) {
      entry.loading = false;
      host.onUpdate(node.id, entry);
    }
  }

  function settleBatch(batch: LayerThumbBatch) {
    if (batch.canceled) return;
    batch.canceled = true;
    for (const node of batch.nodes) settleNode(node);
  }

  function invalidate() {
    generation += 1;
    while (queue.length) {
      const batch = queue.shift();
      if (batch) settleBatch(batch);
    }
    for (const batch of [...running]) settleBatch(batch);
    cache.clear();
    pending.clear();
    activeKey.clear();
  }

  function dispose() {
    invalidate();
  }

  function pump() {
    while (active < maxConcurrent && queue.length) {
      const batch = queue.shift();
      if (!batch) break;
      if (batch.canceled || batch.generation !== generation) {
        settleBatch(batch);
        continue;
      }
      const nodes = batch.nodes.filter((n) => activeKey.get(n.id) === n.key && pending.has(n.key));
      for (const node of batch.nodes) {
        if (!nodes.includes(node)) settleNode(node);
      }
      if (!nodes.length) continue;
      active += 1;
      running.add(batch);
      void host.invoke("prod_layer_thumbnails", {
        req: {
          activation: batch.activation,
          revision: batch.revision,
          nodes: nodes.map((n) => ({ id: n.id, key: n.key })),
          size: 36,
        },
      }).then((out: any) => {
        active -= 1;
        running.delete(batch);
        if (batch.canceled || batch.generation !== generation) {
          settleBatch(batch);
          pump();
          return;
        }
        const byId = new Map<number, LayerThumbWire>(
          (Array.isArray(out?.thumbs) ? out.thumbs : []).map((t: LayerThumbWire) => [t.id, t]),
        );
        for (const n of nodes) {
          if (activeKey.get(n.id) !== n.key) {
            settleNode(n);
            continue;
          }
          const entry = cache.get(n.key);
          if (!entry) continue;
          const wire = byId.get(n.id);
          entry.loading = false;
          entry.contentUrl = wire?.contentPngBase64 ? `data:image/png;base64,${wire.contentPngBase64}` : undefined;
          entry.maskUrl = wire?.maskPngBase64 ? `data:image/png;base64,${wire.maskPngBase64}` : undefined;
          entry.error = wire?.error ?? undefined;
          pending.delete(n.key);
          host.onUpdate(n.id, entry);
        }
        pump();
      }).catch((err: unknown) => {
        active -= 1;
        running.delete(batch);
        if (batch.canceled || batch.generation !== generation) {
          settleBatch(batch);
          pump();
          return;
        }
        const reason = typeof err === "string" ? err : "layer_thumb.failed";
        for (const n of nodes) {
          if (activeKey.get(n.id) !== n.key) {
            settleNode(n);
            continue;
          }
          const entry = cache.get(n.key);
          if (!entry) continue;
          entry.loading = false;
          entry.error = reason;
          pending.delete(n.key);
          host.onUpdate(n.id, entry);
        }
        pump();
      });
    }
  }

  function request(nodes: LayerThumbRequestNode[]) {
    const ctx = host.readContext();
    const fresh = nodes.filter((n) => {
      const hit = cache.get(n.key);
      return !hit || (!hit.loading && !hit.contentUrl && !hit.maskUrl && !hit.error);
    });
    if (!fresh.length) return;
    const untracked = fresh.filter((n) => !pending.has(n.key));
    if (!untracked.length) return;
    // 同一节点换了新身份：旧的待定请求作废并结算旧等待者，不占新身份。
    for (const n of untracked) {
      const previous = activeKey.get(n.id);
      if (previous && previous !== n.key) {
        const old = cache.get(previous);
        if (old?.loading) {
          old.loading = false;
          host.onUpdate(n.id, old);
        }
        pending.delete(previous);
      }
    }
    const batch: LayerThumbBatch = {
      generation,
      activation: ctx.activationId,
      revision: ctx.revision,
      nodes: untracked,
      canceled: false,
    };
    for (const n of untracked) {
      pending.add(n.key);
      activeKey.set(n.id, n.key);
      const entry = entryFor(n.id, n.key);
      entry.loading = true;
      host.onUpdate(n.id, entry);
    }
    queue.push(batch);
    pump();
  }

  function get(id: number, key: string): LayerThumbEntry {
    return entryFor(id, key);
  }

  return {
    request,
    get,
    invalidate,
    dispose,
    stats: () => ({ inflight: active, pending: queue.length, generation }),
  };
}
