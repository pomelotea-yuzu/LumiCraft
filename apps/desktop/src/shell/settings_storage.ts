// V4-21/任务9 · 设置 → 存储：分类占用、缓存限额、换位置与清理。
// 装载挂请求代次；限额与位置写穿落盘，结果回读实际状态；操作串行守卫沿用。

import { createSettingsLoader, type SettingsLoader } from "./settings_async.js";

export interface StorageCategoryUsage {
  key: string;
  bytes: number;
  entries: number;
  available: boolean;
}

export interface CacheUsageView {
  dir: string;
  softLimitBytes: number;
  entries: number;
  bytes: number;
  available: boolean;
}

export interface StorageInventoryView {
  dataRoot: string;
  generatedAt: number;
  categories: StorageCategoryUsage[];
  cache: CacheUsageView;
}

export const STORAGE_CATEGORY_LABELS: Record<string, string> = {
  archive: "档库与作品",
  materials: "个人素材",
  models: "本机模型",
  auto_backups: "日常副本",
  thumb_cache: "可重建缓存",
};

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "—";
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KiB", "MiB", "GiB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(value >= 100 ? 0 : 1)} ${units[unit]}`;
}

export interface SettingsStorageDeps {
  document: Document;
  invoke?: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
  /** 换缓存位置：原生目录选择（装配层接）。 */
  pickDirectory?: () => Promise<string | null>;
}

export interface SettingsStorage {
  refresh: () => void;
  dispose: () => void;
}

export function createSettingsStorage({
  document: doc,
  invoke,
  pickDirectory,
}: SettingsStorageDeps): SettingsStorage {
  const get = (id: string) => doc.getElementById(id);
  const categoriesBox = get("settings-storage-categories");
  const status = get("settings-storage-status");
  const cacheView = get("settings-storage-cache-view");
  const cacheDesc = get("settings-storage-cache-desc");
  const limitInput = get("settings-storage-limit") as HTMLInputElement | null;
  const dataDir = get("settings-storage-data-dir");

  const loader: SettingsLoader = createSettingsLoader();
  const controller = new AbortController();
  const { signal } = controller;
  const on = (el: HTMLElement | null, event: string, fn: () => void) => {
    el?.addEventListener(event, fn as EventListener, { signal });
  };
  let busy = false;
  let disposed = false;

  function setStatus(text: string) {
    if (status) status.textContent = text;
  }

  function render(inventory: StorageInventoryView) {
    if (disposed) return;
    if (dataDir) dataDir.textContent = inventory.dataRoot;
    if (categoriesBox) {
      categoriesBox.replaceChildren();
      for (const category of inventory.categories) {
        const row = doc.createElement("div");
        row.className = "settings-key-row";
        row.setAttribute("role", "listitem");
        const name = doc.createElement("span");
        const label = STORAGE_CATEGORY_LABELS[category.key] ?? category.key;
        name.textContent = category.available
          ? `${label} · ${formatBytes(category.bytes)}（${category.entries} 项）`
          : `${label} · 不可核实（目录离线或部分不可读）`;
        const dir = doc.createElement("span");
        dir.className = "settings-key-combo";
        row.append(name, dir);
        categoriesBox.append(row);
      }
    }
    if (cacheView) {
      const cache = inventory.cache;
      cacheView.textContent = cache.available
        ? `${cache.dir} · ${formatBytes(cache.bytes)} / ${formatBytes(cache.softLimitBytes)}（${cache.entries} 项）`
        : `${cache.dir} · 不可核实（目录离线）`;
    }
    if (limitInput && Number(limitInput.value || "0") <= 0) {
      limitInput.value = String(Math.round(inventory.cache.softLimitBytes / (1024 * 1024)));
    }
  }

  function refresh() {
    loader.begin();
    const job = invoke?.("prod_storage_inventory");
    if (!job) return;
    void Promise.resolve(job)
      .then((result) => {
        if (!loader.generationValid() || !result) return;
        render(result as StorageInventoryView);
      })
      .catch(() => {
        if (loader.generationValid()) setStatus("存储清单读取失败");
      });
  }

  /** 写操作串行执行；结束后按实际状态重渲染。 */
  async function runOp(job: () => Promise<unknown> | undefined, failure: string) {
    if (busy || disposed || !invoke) return;
    busy = true;
    try {
      await job();
    } catch {
      setStatus(failure);
    }
    busy = false;
    if (!disposed) refresh();
  }

  function applyLimit() {
    const mib = Number(limitInput?.value ?? "0");
    if (!Number.isFinite(mib) || mib <= 0) {
      setStatus("请输入有效的限额（MiB）");
      return;
    }
    void runOp(
      () => invoke?.("prod_storage_cache_set_limit", { softLimitBytes: Math.round(mib * 1024 * 1024) }),
      "限额设置未完成，请重试",
    );
  }

  async function switchLocation() {
    const chosen = await pickDirectory?.();
    if (!chosen) return;
    await runOp(
      () => invoke?.("prod_storage_cache_switch_location", { path: chosen }),
      "位置切换未完成（新位置不可写或未接入档库）",
    );
  }

  function clean() {
    void runOp(async () => {
      const result = (await invoke?.("prod_storage_cache_clean")) as
        | { freedBytes: number }
        | null;
      if (result) setStatus(`已清理，实际释放 ${formatBytes(result.freedBytes)}`);
    }, "清理未完成，请重试");
  }

  on(get("settings-storage-limit-apply"), "click", applyLimit);
  on(get("settings-storage-location"), "click", () => void switchLocation());
  on(get("settings-storage-clean"), "click", clean);

  function dispose() {
    disposed = true;
    controller.abort();
    loader.invalidate();
    categoriesBox?.replaceChildren();
  }

  refresh();
  return { refresh, dispose };
}
