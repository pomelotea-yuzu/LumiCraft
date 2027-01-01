// V4-21/任务2 · 设置 → 个人资源：真实目录投影、搜索、分类、收藏、改名与找回隐藏项。
// 数据来自服务端投影（prod_resource_catalog），本地做搜索与分类过滤；
// 装载挂请求代次：重开设置或离页后迟到的结果不再应用；
// 写操作串行（在途时忽略后续点击），完成或失败后重新装载实际状态。

import { createSettingsLoader, type SettingsLoader } from "./settings_async.js";

export interface ResourceCatalogEntry {
  id: string;
  category: string;
  contentId: string;
  displayName: string;
  favorite: boolean;
  hidden: boolean;
  availability: string;
  sourceNote: string;
  summary: string;
  revision: number;
}

export interface ResourceCatalogPage {
  entries: ResourceCatalogEntry[];
  hidden: ResourceCatalogEntry[];
  total: number;
}

export const RESOURCE_CATEGORIES: Array<{ key: string; label: string }> = [
  { key: "preset", label: "预设" },
  { key: "lut", label: "LUT" },
  { key: "template", label: "模板" },
  { key: "badge", label: "标识" },
  { key: "watermark", label: "水印" },
  { key: "material", label: "素材" },
  { key: "font", label: "字体" },
];

export const AVAILABILITY_LABELS: Record<string, string> = {
  ready: "可用",
  missing: "缺失",
  unverifiable: "无法核验",
  unsupported: "不受支持",
  needs_dependency: "有未满足依赖",
  trial_only: "试用",
};

export interface SettingsResourcesDeps {
  document: Document;
  invoke?: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
  /** 重连选文件：由装配层接原生对话框；测试注入受控实现。 */
  pickFile?: () => Promise<string | null>;
  /** 分享入口（预设/LUT/模板可分享；打开分享对话框）。 */
  onShareEntry?: (entry: ResourceCatalogEntry) => void;
  /** 「导入分享包…」入口。 */
  onImportPackage?: () => void;
  /** 「永久回收…」入口（仅受管类别）。 */
  onReclaimEntry?: (entry: ResourceCatalogEntry) => void;
}

export interface SettingsResources {
  refresh: () => void;
  dispose: () => void;
}

/** 可永久回收的受管类别（外部文件与字体仅隐藏）。 */
export const RECLAIMABLE_CATEGORIES = new Set([
  "preset",
  "lut",
  "template",
  "watermark",
  "material",
  "badge",
]);

/** 可重连类别：对象可能离开本机位置的资源。 */
export const RECONNECTABLE_CATEGORIES = new Set(["lut", "material", "badge", "font"]);

/** 可分享类别（字体是本机引用，不分享）。 */
export const SHAREABLE_CATEGORIES = new Set(["preset", "lut", "template"]);

export function createSettingsResources({
  document: doc,
  invoke,
  pickFile,
  onShareEntry,
  onImportPackage,
  onReclaimEntry,
}: SettingsResourcesDeps): SettingsResources {
  const get = (id: string) => doc.getElementById(id);
  const search = get("settings-resources-search") as HTMLInputElement | null;
  const categorySelect = get("settings-resources-category") as HTMLSelectElement | null;
  const hiddenToggle = get("settings-resources-hidden");
  const list = get("settings-resources-list");
  const previewArea = get("settings-resources-preview");
  const note = get("settings-resources-note");

  // 目录装载的请求代次；dispose 作废全部在途结果与监听。
  const loader: SettingsLoader = createSettingsLoader();
  const controller = new AbortController();
  const { signal } = controller;
  const on = (el: HTMLElement | null, event: string, fn: () => void) => {
    el?.addEventListener(event, fn as EventListener, { signal });
  };

  let entries: ResourceCatalogEntry[] = [];
  let hiddenEntries: ResourceCatalogEntry[] = [];
  let showHidden = false;
  let renamedId: string | null = null;
  // 写操作在途守卫：串行执行，防止双击把同一切换做两次。
  let opBusy = false;
  let disposed = false;

  function availabilityLabel(entry: ResourceCatalogEntry): string {
    return AVAILABILITY_LABELS[entry.availability] ?? entry.availability;
  }

  function categoryLabel(key: string): string {
    return RESOURCE_CATEGORIES.find((c) => c.key === key)?.label ?? key;
  }

  function visibleEntries(): ResourceCatalogEntry[] {
    const query = (search?.value ?? "").trim().toLowerCase();
    const category = categorySelect?.value ?? "";
    const source = showHidden ? hiddenEntries : entries;
    return source.filter((entry) => {
      if (category && entry.category !== category) return false;
      if (!query) return true;
      return (
        entry.displayName.toLowerCase().includes(query)
        || entry.sourceNote.toLowerCase().includes(query)
        || entry.summary.toLowerCase().includes(query)
      );
    });
  }

  function setStatus(text: string) {
    if (note) note.textContent = text;
  }

  function renderList() {
    if (!list) return;
    list.replaceChildren();
    const rows = visibleEntries();
    if (!rows.length) {
      const empty = doc.createElement("p");
      empty.className = "settings-help";
      empty.textContent = showHidden ? "没有隐藏的资源。" : "没有匹配的资源。";
      list.append(empty);
    }
    for (const entry of rows) {
      list.append(renderRow(entry));
    }
    if (hiddenToggle) {
      hiddenToggle.textContent = showHidden ? "返回目录" : `已隐藏（${hiddenEntries.length}）`;
      hiddenToggle.setAttribute("aria-pressed", String(showHidden));
    }
  }

  function renderRow(entry: ResourceCatalogEntry): HTMLElement {
    const row = doc.createElement("div");
    row.className = "settings-resource-row";
    row.setAttribute("role", "listitem");

    const info = doc.createElement("div");
    info.className = "settings-resource-info";
    const title = doc.createElement("span");
    title.className = "settings-resource-name";
    title.textContent = entry.displayName;
    const meta = doc.createElement("span");
    meta.className = "settings-resource-meta";
    const parts = [
      categoryLabel(entry.category),
      availabilityLabel(entry),
      entry.summary,
      entry.sourceNote,
    ].filter(Boolean);
    meta.textContent = parts.join(" · ");
    info.append(title, meta);
    row.append(info);

    if (renamedId === entry.id) {
      const renameRow = doc.createElement("div");
      renameRow.className = "settings-row";
      const input = doc.createElement("input");
      input.type = "text";
      input.value = entry.displayName;
      input.setAttribute("aria-label", "新名称");
      const confirm = doc.createElement("button");
      confirm.type = "button";
      confirm.textContent = "确认";
      const cancel = doc.createElement("button");
      cancel.type = "button";
      cancel.textContent = "取消";
      confirm.addEventListener("click", () => void applyRename(entry, input.value), { signal });
      cancel.addEventListener(
        "click",
        () => {
          renamedId = null;
          renderList();
        },
        { signal },
      );
      renameRow.append(input, confirm, cancel);
      row.append(renameRow);
      return row;
    }

    const actions = doc.createElement("div");
    actions.className = "settings-resource-actions";

    const favorite = doc.createElement("button");
    favorite.type = "button";
    favorite.textContent = entry.favorite ? "★ 已收藏" : "☆ 收藏";
    favorite.setAttribute("aria-pressed", String(entry.favorite));
    favorite.addEventListener(
      "click",
      () => void runOp(() =>
        invoke?.("prod_resource_set_favorite", { req: { entryId: entry.id, favorite: !entry.favorite } }),
      ),
      { signal },
    );
    actions.append(favorite);

    // V4-21/任务3：预览与核验；可重连类别在失联/失配时走同身份补回。
    const previewButton = doc.createElement("button");
    previewButton.type = "button";
    previewButton.textContent = "预览";
    previewButton.addEventListener(
      "click",
      () => void runPreview(entry),
      { signal },
    );
    actions.append(previewButton);

    const verifyButton = doc.createElement("button");
    verifyButton.type = "button";
    verifyButton.textContent = "核验";
    verifyButton.addEventListener(
      "click",
      () => void runVerify(entry),
      { signal },
    );
    actions.append(verifyButton);

    if (RECONNECTABLE_CATEGORIES.has(entry.category)) {
      const reconnectButton = doc.createElement("button");
      reconnectButton.type = "button";
      reconnectButton.textContent = "重连";
      reconnectButton.addEventListener(
        "click",
        () => void runReconnect(entry),
        { signal },
      );
      actions.append(reconnectButton);
    }

    if (SHAREABLE_CATEGORIES.has(entry.category)) {
      const shareButton = doc.createElement("button");
      shareButton.type = "button";
      shareButton.textContent = "分享…";
      shareButton.addEventListener(
        "click",
        () => onShareEntry?.(entry),
        { signal },
      );
      actions.append(shareButton);
    }

    if (RECLAIMABLE_CATEGORIES.has(entry.category) && !entry.id.startsWith("builtin:")) {
      const reclaimButton = doc.createElement("button");
      reclaimButton.type = "button";
      reclaimButton.textContent = "回收…";
      reclaimButton.addEventListener(
        "click",
        () => onReclaimEntry?.(entry),
        { signal },
      );
      actions.append(reclaimButton);
    }

    const rename = doc.createElement("button");
    rename.type = "button";
    rename.textContent = "改名";
    rename.addEventListener(
      "click",
      () => {
        renamedId = entry.id;
        renderList();
      },
      { signal },
    );
    actions.append(rename);

    const hideOrRestore = doc.createElement("button");
    hideOrRestore.type = "button";
    hideOrRestore.textContent = entry.hidden ? "找回" : "隐藏";
    hideOrRestore.addEventListener(
      "click",
      () => void runOp(() =>
        invoke?.("prod_resource_set_hidden", { req: { entryId: entry.id, hidden: !entry.hidden } }),
      ),
      { signal },
    );
    actions.append(hideOrRestore);

    row.append(actions);
    return row;
  }

  /** 写操作串行执行：在途时忽略新点击；结束后按服务实际状态重新装载。 */
  async function runOp(job: () => Promise<unknown> | undefined) {
    if (opBusy || disposed || !invoke) return;
    opBusy = true;
    try {
      await job();
    } catch {
      setStatus("操作未完成，请重试");
    }
    opBusy = false;
    if (!disposed) refresh();
  }

  // ---- V4-21/任务3：预览、核验与重连 ------------------------------------------------

  interface PreviewPayload {
    kind: string;
    pngBase64?: string | null;
    info?: string[] | null;
  }

  function clearPreview() {
    if (!previewArea) return;
    previewArea.replaceChildren();
    previewArea.hidden = true;
  }

  function renderPreview(entry: ResourceCatalogEntry, payload: PreviewPayload) {
    if (!previewArea || disposed) return;
    previewArea.replaceChildren();
    previewArea.hidden = false;
    const title = doc.createElement("div");
    title.className = "settings-resource-preview-title";
    title.textContent = `${entry.displayName} 预览`;
    previewArea.append(title);
    if (payload.kind === "image" && payload.pngBase64) {
      const img = doc.createElement("img");
      img.className = "settings-resource-preview-image";
      img.alt = `${entry.displayName} 预览`;
      img.src = `data:image/png;base64,${payload.pngBase64}`;
      previewArea.append(img);
      return;
    }
    for (const line of payload.info ?? []) {
      const row = doc.createElement("div");
      row.className = "settings-resource-preview-line";
      row.textContent = line;
      previewArea.append(row);
    }
  }

  async function runPreview(entry: ResourceCatalogEntry) {
    if (opBusy || disposed || !invoke) return;
    opBusy = true;
    try {
      const payload = (await invoke("prod_resource_preview", { entryId: entry.id })) as PreviewPayload | null;
      if (!disposed && payload) renderPreview(entry, payload);
    } catch {
      setStatus("预览读取失败");
    } finally {
      opBusy = false;
    }
  }

  async function runVerify(entry: ResourceCatalogEntry) {
    if (opBusy || disposed || !invoke) return;
    opBusy = true;
    try {
      const result = (await invoke("prod_resource_verify", { entryId: entry.id })) as
        | { status: string; reason: string }
        | null;
      if (!disposed && result) {
        setStatus(
          result.status === "ok"
            ? "核验通过：内容与身份一致"
            : `核验结果：${result.status}${result.reason ? `（${result.reason}）` : ""}`,
        );
      }
    } catch {
      setStatus("核验未完成，请重试");
    } finally {
      opBusy = false;
    }
  }

  async function runReconnect(entry: ResourceCatalogEntry) {
    if (opBusy || disposed || !invoke) return;
    const path = await pickFile?.();
    if (!path) return;
    opBusy = true;
    try {
      const outcome = (await invoke("prod_resource_reconnect", {
        req: { entryId: entry.id, path },
      })) as { status: string; reason: string; contentId: string } | null;
      if (!disposed && outcome) {
        if (outcome.status === "reconnected") {
          setStatus("已按原身份补回，使用方继续解析原内容");
        } else if (outcome.status === "mismatch") {
          setStatus("候选内容与原身份不符，已保留原引用；可把候选导入为新资源或另名加入");
        } else if (outcome.status === "missing" || outcome.status === "verified") {
          setStatus(
            outcome.status === "verified"
              ? "字体可用：请求的字体族在本机可解析"
              : `字体缺失：${outcome.reason || "本机未找到请求的字体族"}`,
          );
        } else {
          setStatus(`重连未完成：${outcome.reason || outcome.status}`);
        }
      }
    } catch {
      setStatus("重连未完成，请重试");
    } finally {
      opBusy = false;
      if (!disposed) refresh();
    }
  }

  async function applyRename(entry: ResourceCatalogEntry, value: string) {
    const name = value.trim();
    if (!name) {
      setStatus("名称不能为空");
      return;
    }
    await runOp(() =>
      invoke?.("prod_resource_rename", {
        req: {
          entryId: entry.id,
          displayName: name,
          expectedRevision: entry.revision,
        },
      }),
    );
    renamedId = null;
  }

  function refresh() {
    loader.begin();
    const job = invoke?.("prod_resource_catalog", { req: { query: "", includeHidden: true } });
    if (!job) return;
    void Promise.resolve(job)
      .then((page) => {
        if (!loader.generationValid()) return;
        const typed = page as ResourceCatalogPage | null;
        if (!typed) return;
        entries = Array.isArray(typed.entries) ? typed.entries : [];
        hiddenEntries = Array.isArray(typed.hidden) ? typed.hidden : [];
        renderList();
      })
      .catch((error: unknown) => {
        if (loader.generationValid()) setStatus(`资源目录读取失败（${String(error)}）`);
      });
  }

  on(search, "input", () => renderList());
  on(categorySelect, "change", () => renderList());
  on(hiddenToggle, "click", () => {
    showHidden = !showHidden;
    renderList();
  });
  on(get("settings-resources-import"), "click", () => onImportPackage?.());

  function dispose() {
    disposed = true;
    controller.abort();
    loader.invalidate();
    entries = [];
    hiddenEntries = [];
    renamedId = null;
    list?.replaceChildren();
    clearPreview();
  }

  refresh();
  return { refresh, dispose };
}
