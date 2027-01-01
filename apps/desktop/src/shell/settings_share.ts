// V4-21/任务4-5 · 资源分享对话框：服务端派生预检 → 逐项授权确认 → 按预检身份发布。
// 授权逐项绑定资源身份与修订；预检身份（previewKey）由服务保留，发布只上送身份
// 与目标位置；同名错件、旧预检过期与丢回执都给出明确下一步。

import type { ResourceCatalogEntry } from "./settings_resources.js";

export interface ShareTemplateItems {
  entryId: string;
  revision: number;
  textNodes: Array<{ nodeId: number; name: string; preview: string }>;
  badgeNodes: Array<{ nodeId: number; name: string; assetPrefix: string }>;
  manualOverrides: Array<{ nodeId: number; fieldIndex: number; kind: string; value: string }>;
}

export interface ShareRowView {
  entryId: string;
  category: string;
  shareName: string;
  decision: string;
  reason: string;
  contentId: string;
  derivedContentId: string;
  revision: number;
}

export interface ShareDeriveView {
  previewKey: string;
  rows: ShareRowView[];
  templates: Array<{
    entryId: string;
    shareName: string;
    cleanup: {
      emptiedFrames: number;
      removedNodes: number;
      clearedAutoFields: number;
      clearedPending: number;
      clearedForegrounds: number;
      clearedExtendSource: boolean;
    };
  }>;
  dependencies: string[];
  thumbnails: Record<string, string>;
}

export interface ResourceShareDialogDeps {
  document: Document;
  invoke?: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
  openTopLayer: (el: HTMLElement, initial?: HTMLElement | null, dismiss?: () => void) => void;
  closeTopLayer: (el: HTMLElement) => void;
  /** 选择发布目标父目录（原生对话框）。 */
  pickDirectory?: () => Promise<string | null>;
}

export interface ResourceShareDialog {
  open: (entry: ResourceCatalogEntry) => void;
  dispose: () => void;
}

const DECISION_LABELS: Record<string, string> = {
  carry: "携带",
  missing: "缺失",
};

export function createResourceShareDialog({
  document: doc,
  invoke,
  openTopLayer,
  closeTopLayer,
  pickDirectory,
}: ResourceShareDialogDeps): ResourceShareDialog {
  const get = (id: string) => doc.getElementById(id);
  const dialog = get("resource-share-dialog");
  const authorize = get("resource-share-authorize");
  const confirm = get("resource-share-confirm");
  const nameInput = get("resource-share-name") as HTMLInputElement | null;
  const itemsList = get("resource-share-items");
  const rowsList = get("resource-share-rows");
  const thumbBox = get("resource-share-thumb");
  const summary = get("resource-share-summary");
  const deps = get("resource-share-deps");
  const note = get("resource-share-note");

  let currentEntry: ResourceCatalogEntry | null = null;
  let items: ShareTemplateItems | null = null;
  let previewKey = "";
  let deriving = false;
  let publishing = false;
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

  function openEntry(entry: ResourceCatalogEntry) {
    if (!dialog) return;
    currentEntry = entry;
    previewKey = "";
    items = null;
    deriving = false;
    publishing = false;
    setStatus("");
    if (authorize) authorize.hidden = false;
    if (confirm) confirm.hidden = true;
    if (thumbBox) thumbBox.replaceChildren();
    if (rowsList) rowsList.replaceChildren();
    if (summary) summary.textContent = "";
    if (deps) deps.textContent = "";
    if (nameInput) nameInput.value = entry.displayName;
    if (itemsList) itemsList.replaceChildren();
    dialog.hidden = false;
    openTopLayer(dialog, get("resource-share-cancel"), close);
    if (entry.category === "template") {
      void loadItems(entry.id);
    } else {
      // 预设与 LUT 无逐项授权：直接派生预检。
      void derive();
    }
  }

  async function loadItems(entryId: string) {
    if (!invoke) return;
    try {
      const loaded = (await invoke("prod_share_items", { entryId })) as ShareTemplateItems | null;
      if (!loaded || currentEntry?.id !== entryId) return;
      items = loaded;
      renderItems(loaded);
    } catch {
      setStatus("授权项读取失败");
    }
  }

  function renderItems(loaded: ShareTemplateItems) {
    if (!itemsList) return;
    itemsList.replaceChildren();
    const section = (title: string, nodes: HTMLElement[]) => {
      if (!nodes.length) return;
      const head = doc.createElement("p");
      head.className = "settings-help";
      head.textContent = title;
      itemsList.append(head, ...nodes);
    };
    const checkbox = (label: string, key: string) => {
      const wrap = doc.createElement("label");
      wrap.className = "settings-check";
      const input = doc.createElement("input");
      input.type = "checkbox";
      input.dataset.shareItem = key;
      const text = doc.createElement("span");
      text.textContent = label;
      wrap.append(input, text);
      return wrap;
    };
    section(
      "普通文字（默认去除）",
      loaded.textNodes.map((node) =>
        checkbox(`${node.name}：「${node.preview}」`, `text:${node.nodeId}`),
      ),
    );
    section(
      "节点名称（默认换成通用名）",
      loaded.badgeNodes
        .concat(loaded.textNodes.map((node) => ({ nodeId: node.nodeId, name: node.name, assetPrefix: "" })))
        .map((node) => checkbox(`「${node.name}」的名称`, `name:${node.nodeId}`)),
    );
    section(
      "本机标识与素材（默认去除；勾选节点并确认素材）",
      loaded.badgeNodes.map((node) =>
        checkbox(`${node.name}（含素材 ${node.assetPrefix.slice(0, 6)}）`, `badge:${node.nodeId}:${node.assetPrefix}`),
      ),
    );
    section(
      "题签手动覆盖（默认去除）",
      loaded.manualOverrides.map((field) =>
        checkbox(`${field.kind}：「${field.value}」`, `override:${field.nodeId}:${field.fieldIndex}`),
      ),
    );
  }

  function collectAuthorization(entryId: string, revision: number) {
    const authorization: Record<string, unknown> = {
      entryId,
      expectedRevision: revision,
      keepTextNodes: [],
      keepNodeNames: [],
      keepBadgeNodes: [],
      keepManualOverrides: [],
      keepAssetIds: [],
    };
    const assetPrefixes = new Set<string>();
    const checked = Array.from(
      doc.querySelectorAll<HTMLInputElement>("#resource-share-items input[data-share-item]:checked"),
    );
    for (const input of checked) {
      const [kind, first, second] = (input.dataset.shareItem ?? "").split(":");
      const id = Number(first);
      if (kind === "text") {
        (authorization.keepTextNodes as number[]).push(id);
      } else if (kind === "name") {
        (authorization.keepNodeNames as number[]).push(id);
      } else if (kind === "badge") {
        (authorization.keepBadgeNodes as number[]).push(id);
        if (second) assetPrefixes.add(second);
      } else if (kind === "override") {
        (authorization.keepManualOverrides as Array<[number, number]>).push([id, Number(second)]);
      }
    }
    authorization.keepAssetIds = Array.from(assetPrefixes);
    return authorization;
  }

  async function derive() {
    if (!currentEntry || !invoke || deriving) return;
    deriving = true;
    setStatus("正在生成预检…");
    try {
      const entries = [currentEntry.id];
      const authorizations = currentEntry.category === "template" && items
        ? [collectAuthorization(currentEntry.id, items.revision)]
        : [];
      const result = (await invoke("prod_share_derive_v2", {
        req: {
          entries,
          authorizations,
          shareNames: { [currentEntry.id]: (nameInput?.value ?? "").trim() || currentEntry.displayName },
        },
      })) as ShareDeriveView | null;
      if (!result) return;
      previewKey = result.previewKey;
      renderConfirm(result);
    } catch (error) {
      setStatus(
        String(error).includes("share.authorization_stale")
          ? "资源已更新，请重新打开分享并确认"
          : `预检生成失败，请重试（${String(error)}）`,
      );
    } finally {
      deriving = false;
    }
  }

  function renderConfirm(result: ShareDeriveView) {
    if (authorize) authorize.hidden = true;
    if (confirm) confirm.hidden = false;
    if (rowsList) {
      rowsList.replaceChildren();
      for (const row of result.rows) {
        const item = doc.createElement("div");
        item.className = "settings-resource-row";
        item.setAttribute("role", "listitem");
        const info = doc.createElement("div");
        info.className = "settings-resource-info";
        const title = doc.createElement("span");
        title.className = "settings-resource-name";
        title.textContent = `${row.shareName}（${row.decision === "carry" ? "携带" : "缺失"}）`;
        const meta = doc.createElement("span");
        meta.className = "settings-resource-meta";
        meta.textContent = row.decision === "carry"
          ? `内容身份 ${row.derivedContentId.slice(0, 12)}`
          : row.reason;
        info.append(title, meta);
        item.append(info);
        rowsList.append(item);
      }
    }
    const template = result.templates[0];
    if (summary && template) {
      const parts: string[] = [];
      if (template.cleanup.emptiedFrames) parts.push(`照片占位 ${template.cleanup.emptiedFrames} 框`);
      if (template.cleanup.removedNodes) parts.push(`移除未授权内容 ${template.cleanup.removedNodes} 项`);
      if (template.cleanup.clearedAutoFields) parts.push(`清理题签值 ${template.cleanup.clearedAutoFields} 项`);
      if (template.cleanup.clearedPending) parts.push(`待放照片 ${template.cleanup.clearedPending} 张`);
      if (template.cleanup.clearedExtendSource) parts.push("延展背景来源槽清除");
      summary.textContent = parts.length ? `清理摘要：${parts.join("；")}。` : "无个人内容需要清理。";
    }
    if (deps) {
      deps.textContent = result.dependencies.length
        ? `仅引用（不入包）：字体 ${result.dependencies.join("、")}——缺少时导入后可继续查看版式。`
        : "";
    }
    if (thumbBox) {
      thumbBox.replaceChildren();
      const png = Object.values(result.thumbnails)[0];
      if (png) {
        const img = doc.createElement("img");
        img.className = "settings-resource-preview-image";
        img.alt = "分享预览";
        img.src = `data:image/png;base64,${png}`;
        thumbBox.append(img);
      }
    }
  }

  async function publish() {
    if (!previewKey || !invoke || publishing || !pickDirectory) return;
    const chosen = await pickDirectory();
    if (!chosen) return;
    // 目标目录必须不存在：在所选父目录下按分享名生成新目录名。
    const name = (nameInput?.value ?? "分享").trim() || "分享";
    const safe = name.replace(/[^\p{L}\p{N}_-]+/gu, "-").slice(0, 48) || "share";
    const dest = `${chosen}/${safe}`;
    publishing = true;
    setStatus("正在发布…");
    try {
      const outcome = (await invoke("prod_share_publish_v2", { previewKey, path: dest })) as
        | { path: string; itemCount: number }
        | null;
      if (outcome) {
        setStatus(`已发布：${outcome.path}（${outcome.itemCount} 项）`);
        close();
      }
    } catch (error) {
      const code = String(error);
      if (code.includes("share.target_exists")) {
        setStatus("目标目录已存在，请换一个名称或位置");
      } else if (code.includes("share.prepared_missing")) {
        setStatus("预检已过期，请重新生成");
      } else {
        setStatus(`发布失败，请重试（${String(error)}）`);
      }
    } finally {
      publishing = false;
    }
  }

  on(get("resource-share-cancel"), "click", close);
  on(get("resource-share-derive"), "click", () => void derive());
  on(get("resource-share-back"), "click", () => {
    if (authorize) authorize.hidden = false;
    if (confirm) confirm.hidden = true;
  });
  on(get("resource-share-publish"), "click", () => void publish());

  function dispose() {
    controller.abort();
    close();
  }

  return { open: openEntry, dispose };
}
