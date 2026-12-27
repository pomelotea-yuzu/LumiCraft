// V4-18/3 · 图层行小图加载器：按可见行 key 请求、隔离旧结果、失败占位与释放。
// 后端 prod_layer_thumbnails 与主画布／出片共用确认快照与求值装配；
// 本模块只管理请求身份、缓存与 DOM 回填，不自行拼装或合成像素。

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

export function createLayerThumbLoader(host: LayerThumbLoaderHost) {
  const cache = new Map<string, LayerThumbEntry>();
  const pending = new Set<string>();
  const activeKey = new Map<number, string>();
  let generation = 0;

  function entryFor(id: number, key: string): LayerThumbEntry {
    const hit = cache.get(key);
    if (hit) return hit;
    const entry: LayerThumbEntry = { key, loading: false };
    cache.set(key, entry);
    return entry;
  }

  function invalidate() {
    generation += 1;
    cache.clear();
    pending.clear();
    activeKey.clear();
  }

  function dispose() {
    invalidate();
  }

  function request(nodes: LayerThumbRequestNode[]) {
    const ctx = host.readContext();
    const fresh = nodes.filter((n) => {
      const hit = cache.get(n.key);
      return !hit || (!hit.loading && !hit.contentUrl && !hit.maskUrl && !hit.error);
    });
    if (!fresh.length) return;
    // 同一批只发一次请求；失败后保留错误占位，不无限重试。
    const untracked = fresh.filter((n) => !pending.has(n.key));
    if (!untracked.length) return;
    const gen = generation;
    for (const n of untracked) {
      pending.add(n.key);
      activeKey.set(n.id, n.key);
      const entry = entryFor(n.id, n.key);
      entry.loading = true;
      host.onUpdate(n.id, entry);
    }
    void host.invoke("prod_layer_thumbnails", {
      req: {
        activation: ctx.activationId,
        revision: ctx.revision,
        nodes: untracked.map((n) => ({ id: n.id, key: n.key })),
        size: 36,
      },
    }).then((out: any) => {
      if (gen !== generation) return;
      const byId = new Map<number, LayerThumbWire>(
        (Array.isArray(out?.thumbs) ? out.thumbs : []).map((t: LayerThumbWire) => [t.id, t]),
      );
      for (const n of untracked) {
        if (activeKey.get(n.id) !== n.key) { pending.delete(n.key); continue; }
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
    }).catch((err: unknown) => {
      if (gen !== generation) return;
      const reason = typeof err === "string" ? err : "layer_thumb.failed";
      for (const n of untracked) {
        if (activeKey.get(n.id) !== n.key) { pending.delete(n.key); continue; }
        const entry = cache.get(n.key);
        if (!entry) continue;
        entry.loading = false;
        entry.error = reason;
        pending.delete(n.key);
        host.onUpdate(n.id, entry);
      }
    });
  }

  function get(id: number, key: string): LayerThumbEntry {
    return entryFor(id, key);
  }

  return { request, get, invalidate, dispose };
}
