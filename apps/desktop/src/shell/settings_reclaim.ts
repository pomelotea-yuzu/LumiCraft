// V4-21/任务11 · 永久回收确认对话框：逐类引用核对 → 确认复核 → 登记退休并清理。
// 外部文件与字体只提供隐藏；引用未核清或仍有依赖时不开放确认按钮。

import type { ResourceCatalogEntry } from "./settings_resources.js";

export interface ReclaimSourceView {
  source: string;
  checked: boolean;
  reason: string;
  hits: string[];
}

export interface ReclaimReferenceView {
  entryId: string;
  scanComplete: boolean;
  catalogKeys: string[];
  sources: ReclaimSourceView[];
}

export interface ReclaimOutcomeView {
  opId: string;
  reclaimed: Array<[string, number]>;
  skipped: Array<[string, string]>;
  freedBytes: number;
  status: string;
}

export interface ResourceReclaimDialogDeps {
  document: Document;
  invoke?: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
  openTopLayer: (el: HTMLElement, initial?: HTMLElement | null, dismiss?: () => void) => void;
  closeTopLayer: (el: HTMLElement) => void;
}

export interface ResourceReclaimDialog {
  open: (entry: ResourceCatalogEntry) => void;
  dispose: () => void;
}

const SOURCE_LABELS: Record<string, string> = {
  current: "当前作品",
  preset: "个人预设",
  history: "历史步骤",
  save_point: "保存点",
  frozen_ticket: "冻结票",
  active_backup: "日常副本",
  legacy_backup: "旧档备份",
  active_protection: "活动占用",
};

export const RECLAIMABLE_CATEGORIES = new Set([
  "preset",
  "lut",
  "template",
  "watermark",
  "material",
  "badge",
]);

export function formatFreed(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
}

export function reclaimAllowed(view: ReclaimReferenceView | null): boolean {
  if (!view || !view.scanComplete || view.sources.length === 0) return false;
  return view.sources.every((source) => source.checked && source.hits.length === 0);
}

export function createResourceReclaimDialog({
  document: doc,
  invoke,
  openTopLayer,
  closeTopLayer,
}: ResourceReclaimDialogDeps): ResourceReclaimDialog {
  const get = (id: string) => doc.getElementById(id);
  const dialog = get("resource-reclaim-dialog");
  const title = get("resource-reclaim-title");
  const sourcesList = get("resource-reclaim-sources");
  const note = get("resource-reclaim-note");
  const cancelButton = get("resource-reclaim-cancel") as HTMLButtonElement | null;
  const confirmButton = get("resource-reclaim-confirm") as HTMLButtonElement | null;

  let current: ResourceCatalogEntry | null = null;
  let view: ReclaimReferenceView | null = null;
  let pending = false;
  const controller = new AbortController();
  const { signal } = controller;
  const on = (el: HTMLElement | null, event: string, fn: () => void) => {
    el?.addEventListener(event, fn as EventListener, { signal });
  };

  function setStatus(text: string) {
    if (note) note.textContent = text;
  }

  function close() {
    if (!dialog || dialog.hidden) return;
    dialog.hidden = true;
    closeTopLayer(dialog);
  }

  function renderSources() {
    if (!sourcesList) return;
    sourcesList.replaceChildren();
    if (!view) return;
    for (const source of view.sources) {
      const row = doc.createElement("div");
      row.className = "settings-resource-row";
      const label = doc.createElement("span");
      label.textContent = SOURCE_LABELS[source.source] ?? source.source;
      const status = doc.createElement("span");
      status.className = "settings-help";
      if (!source.checked) {
        status.textContent = `未核清（${source.reason || "离线或损坏"}）`;
      } else if (source.hits.length > 0) {
        status.textContent = `仍被引用：${source.hits.slice(0, 2).join("；")}`;
      } else if (source.reason === "resource.backup_self_contained") {
        status.textContent = "备份已自带载荷";
      } else {
        status.textContent = "无引用";
      }
      row.append(label, status);
      sourcesList.append(row);
    }
    if (confirmButton) confirmButton.disabled = !reclaimAllowed(view);
  }

  async function loadReferences() {
    if (!current || !invoke) return;
    const at = current.id;
    setStatus("正在核对引用…");
    try {
      const result = await invoke("prod_resource_references", { entryId: at }) as ReclaimReferenceView | null;
      if (!current || current.id !== at) return;
      view = result;
      renderSources();
      setStatus(reclaimAllowed(view) ? "已核清无引用，可永久回收。" : "存在引用或未核清范围，实体继续可用；可先从目录隐藏。");
    } catch {
      if (!current || current.id !== at) return;
      view = null;
      renderSources();
      setStatus("引用核对失败，保留实体。");
    }
  }

  async function confirmReclaim() {
    if (pending || !current || !invoke || !reclaimAllowed(view)) return;
    pending = true;
    const target = current;
    setStatus("正在登记退休并清理…");
    try {
      const result = await invoke("prod_resource_reclaim", {
        req: {
          opId: `reclaim-${Date.now()}-${Math.floor(Math.random() * 1e6)}`,
          entryIds: [target.id],
        },
      }) as ReclaimOutcomeView | null;
      const freed = formatFreed(Number(result?.freedBytes ?? 0));
      setStatus(result?.status === "reclaimed" ? `已回收，释放 ${freed}。` : "确认时引用变化，实体已保留，请重新核对。");
      close();
    } catch {
      setStatus("回收未完成，退休记录已保留；可复核后重试。");
    } finally {
      pending = false;
    }
  }

  on(cancelButton, "click", close);
  on(confirmButton, "click", () => void confirmReclaim());

  return {
    open(entry) {
      current = entry;
      view = null;
      pending = false;
      if (title) title.textContent = `永久回收「${entry.displayName}」`;
      if (sourcesList) sourcesList.replaceChildren();
      setStatus("正在核对引用…");
      if (confirmButton) confirmButton.disabled = true;
      if (!dialog) return;
      dialog.hidden = false;
      openTopLayer(dialog, cancelButton, close);
      void loadReferences();
    },
    dispose() {
      controller.abort();
      sourcesList?.replaceChildren();
    },
  };
}
