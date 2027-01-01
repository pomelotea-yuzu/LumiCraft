// V4-21/任务6-7 · 分享包导入对话框：真实索引预检 → 逐行选择（另名/跳过）→ 确认导入。
// 预检身份由服务保留；目标变化与载荷被更换时整笔退回重新预检；重复确认幂等。

export interface ImportRowView {
  entryId: string;
  category: string;
  shareName: string;
  decision: string;
  reason: string;
  matchedId: string;
  suggestedName: string;
}

export interface ImportPrecheckView {
  key: string;
  packagePath: string;
  rows: ImportRowView[];
  pendingDependencies: string[];
  targetFingerprint: string;
}

export interface ImportOutcomeView {
  opId: string;
  imported: Array<{ entryId: string; category: string; resourceId: string; name: string }>;
  reused: Array<[string, string]>;
  skipped: string[];
  pendingDependencies: string[];
}

export interface ResourceImportDialogDeps {
  document: Document;
  invoke?: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
  openTopLayer: (el: HTMLElement, initial?: HTMLElement | null, dismiss?: () => void) => void;
  closeTopLayer: (el: HTMLElement) => void;
  /** 选择分享包目录（原生对话框）。 */
  pickDirectory?: () => Promise<string | null>;
}

export interface ResourceImportDialog {
  open: () => void;
  dispose: () => void;
}

const DECISION_LABELS: Record<string, string> = {
  add: "新增",
  reuse: "复用本机资源",
  name_conflict: "同名异内容（可另名）",
  package_duplicate: "包内重名（须另名或跳过）",
  blocked: "受阻",
};

export function createResourceImportDialog({
  document: doc,
  invoke,
  openTopLayer,
  closeTopLayer,
  pickDirectory,
}: ResourceImportDialogDeps): ResourceImportDialog {
  const get = (id: string) => doc.getElementById(id);
  const dialog = get("resource-import-dialog");
  const rowsList = get("resource-import-rows");
  const pending = get("resource-import-pending");
  const note = get("resource-import-note");
  const confirmButton = get("resource-import-confirm") as HTMLButtonElement | null;

  let precheck: ImportPrecheckView | null = null;
  let busy = false;
  let opSeq = 0;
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

  function open() {
    if (!dialog) return;
    precheck = null;
    busy = false;
    setStatus("");
    if (rowsList) rowsList.replaceChildren();
    if (pending) pending.textContent = "";
    if (confirmButton) confirmButton.disabled = true;
    dialog.hidden = false;
    openTopLayer(dialog, get("resource-import-cancel"), close);
    void runPrecheck();
  }

  async function runPrecheck() {
    if (!invoke || busy) return;
    const chosen = await pickDirectory?.();
    if (!chosen) {
      close();
      return;
    }
    busy = true;
    setStatus("正在预检分享包…");
    try {
      const result = (await invoke("prod_share_import_precheck", { path: chosen })) as
        | ImportPrecheckView
        | null;
      if (!result) return;
      precheck = result;
      renderRows(result);
      if (confirmButton) confirmButton.disabled = false;
      setStatus("");
    } catch (error) {
      const code = String(error);
      setStatus(
        code.includes("share.format_unsupported")
          ? "不是受支持的分享包（缺少可验证的模板文档与载荷）"
          : code.includes("share.payload")
            ? "分享包载荷缺失或已损坏，无法导入"
            : `预检失败，请重试（${code}）`,
      );
    } finally {
      busy = false;
    }
  }

  function renderRows(result: ImportPrecheckView) {
    if (!rowsList) return;
    rowsList.replaceChildren();
    for (const row of result.rows) {
      const item = doc.createElement("div");
      item.className = "settings-resource-row";
      item.setAttribute("role", "listitem");
      const info = doc.createElement("div");
      info.className = "settings-resource-info";
      const title = doc.createElement("span");
      title.className = "settings-resource-name";
      title.textContent = `${row.shareName}（${DECISION_LABELS[row.decision] ?? row.decision}）`;
      const meta = doc.createElement("span");
      meta.className = "settings-resource-meta";
      meta.textContent = row.reason || `内容身份 ${row.matchedId || row.entryId}`;
      info.append(title, meta);
      item.append(info);
      // 同名冲突与包内重名给另名输入；其余行默认导入。
      if (row.decision === "name_conflict" || row.decision === "package_duplicate") {
        const renameRow = doc.createElement("div");
        renameRow.className = "settings-row";
        const input = doc.createElement("input");
        input.type = "text";
        input.value = row.suggestedName;
        input.dataset.importName = row.entryId;
        input.setAttribute("aria-label", `${row.shareName} 的导入名称`);
        renameRow.append(input);
        item.append(renameRow);
      }
      const actions = doc.createElement("div");
      actions.className = "settings-resource-actions";
      const skip = doc.createElement("label");
      skip.className = "settings-check";
      const skipInput = doc.createElement("input");
      skipInput.type = "checkbox";
      skipInput.dataset.importSkip = row.entryId;
      const skipText = doc.createElement("span");
      skipText.textContent = "跳过";
      skip.append(skipInput, skipText);
      actions.append(skip);
      item.append(actions);
      rowsList.append(item);
    }
    if (pending) {
      pending.textContent = result.pendingDependencies.length
        ? `待补项：${result.pendingDependencies.join("、")}（模板可先导入，使用处按缺字提示处理）`
        : "";
    }
  }

  async function confirm() {
    if (!precheck || !invoke || busy) return;
    const selections: Array<{ entryId: string; action: string; name: string }> = [];
    const nameInputs = new Map<string, string>();
    for (const input of Array.from(
      doc.querySelectorAll<HTMLInputElement>("input[data-import-name]"),
    )) {
      if (input.dataset.importName) nameInputs.set(input.dataset.importName, input.value.trim());
    }
    for (const row of precheck.rows) {
      const skip = doc.querySelector<HTMLInputElement>(
        `input[data-import-skip="${row.entryId}"]`,
      );
      const action = skip?.checked ? "skip" : "import";
      const name =
        nameInputs.get(row.entryId) || (row.decision === "add" ? row.shareName : row.suggestedName);
      selections.push({ entryId: row.entryId, action, name });
    }
    busy = true;
    if (confirmButton) confirmButton.disabled = true;
    setStatus("正在导入…");
    const opId = `imp-${Date.now()}-${++opSeq}`;
    try {
      const outcome = (await invoke("prod_share_import_confirm", {
        req: { packagePath: precheck.packagePath, precheckKey: precheck.key, selections, opId },
      })) as ImportOutcomeView | null;
      if (!outcome) return;
      setStatus(
        `已导入 ${outcome.imported.length} 项，复用 ${outcome.reused.length} 项，跳过 ${outcome.skipped.length} 项。可重新打开目录查看。`,
      );
      close();
    } catch (error) {
      const code = String(error);
      if (code.includes("share.target_changed")) {
        setStatus("目标资源已变化，请重新预检");
      } else if (code.includes("share.name_taken") || code.includes("preset.duplicate")) {
        setStatus("名称已被占用，请另名后重试");
      } else {
        setStatus("导入未完成，请重试");
      }
      if (confirmButton) confirmButton.disabled = false;
    } finally {
      busy = false;
    }
  }

  on(get("resource-import-cancel"), "click", close);
  on(get("resource-import-recheck"), "click", () => void runPrecheck());
  on(get("resource-import-confirm"), "click", () => void confirm());

  function dispose() {
    controller.abort();
    close();
  }

  return { open, dispose };
}
