// V4-04/1.3 · 确认共享标记弹窗的 DOM 层（薄控制器）。选项与校验在 pair_confirm.ts。
import { MARK_LABEL } from "./mark_controller.js";

export function createPairConfirmDialog({ document: doc, openTopLayer, closeTopLayer }) {
  const el = {
    dialog: doc.getElementById("pair-confirm-dialog"),
    summary: doc.getElementById("pair-confirm-summary"),
    sides: doc.getElementById("pair-confirm-sides"),
    note: doc.getElementById("pair-confirm-note"),
    actions: doc.getElementById("pair-confirm-actions"),
  };
  let onCancel = null;

  function close() {
    if (!el.dialog || el.dialog.hidden) return;
    el.dialog.hidden = true;
    closeTopLayer?.(el.dialog);
    onCancel = null;
  }

  function open(target, { onChoose, onCancel: cancel } = {}) {
    if (!el.dialog) return;
    onCancel = cancel ?? null;
    if (el.summary) {
      el.summary.textContent = "核对这两份文件是否同拍。确认后共享选片标记；原片、编辑版本与续修仍各自独立。";
    }
    if (el.sides) {
      const rows = [
        ["RAW", target.rawName, target.rawFlag],
        ["JPEG", target.jpegName, target.jpegFlag],
      ].map(([kind, name, flag]) => {
        const row = doc.createElement("div");
        row.className = "pair-confirm-side";
        const title = doc.createElement("strong");
        title.textContent = `${kind}：${name}`;
        const current = doc.createElement("span");
        current.textContent = `当前标记：${MARK_LABEL[flag] ?? "未标记"}`;
        row.append(title, current);
        return row;
      });
      el.sides.replaceChildren(...rows);
    }
    if (el.note) {
      el.note.textContent = "确认关系单独提交，不覆盖普通改标的撤回记录；撤回只恢复标记，不解除确认关系。";
    }
    let first = null;
    if (el.actions) {
      el.actions.replaceChildren();
      for (const option of target.options) {
        const button = doc.createElement("button");
        button.type = "button";
        button.dataset.pairConfirmChoice = option.key;
        button.dataset.pairConfirmFlag = String(option.flag);
        button.textContent = option.label;
        button.addEventListener("click", () => onChoose?.(option.flag));
        first ??= button;
        el.actions.append(button);
      }
      const cancelButton = doc.createElement("button");
      cancelButton.type = "button";
      cancelButton.id = "pair-confirm-cancel";
      cancelButton.textContent = "取消";
      cancelButton.addEventListener("click", () => {
        const dismissed = onCancel;
        close();
        dismissed?.();
      });
      el.actions.append(cancelButton);
    }
    el.dialog.hidden = false;
    openTopLayer?.(el.dialog, first ?? el.actions?.querySelector("button"), () => {
      const dismissed = onCancel;
      close();
      dismissed?.();
    });
  }

  return { el, open, close };
}
