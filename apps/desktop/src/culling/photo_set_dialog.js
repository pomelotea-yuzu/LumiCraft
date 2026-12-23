// V3-06/3.2 · 命名组图弹窗的 DOM 层（薄控制器）。
// 组图编辑语义在 curation_set（纯逻辑）；这里只挂元素、渲染列表、转回调。

import { pageCount } from "./curation_set.js";

export function createPhotoSetDialog({
  document: doc,
  openTopLayer,
  closeTopLayer,
  onList,
  onCreate,
  onOpen,
  onSave,
  onDelete,
  onSync,
  onExport,
  onEditMember,
  onAddFromSelection,
  onNotice,
}) {
  const el = {
    dialog: doc.getElementById("photo-set-dialog"),
    list: doc.getElementById("photo-set-list"),
    name: doc.getElementById("photo-set-name"),
    create: doc.getElementById("photo-set-create"),
    note: doc.getElementById("photo-set-note"),
    close: doc.getElementById("photo-set-close"),
    edit: doc.getElementById("photo-set-edit-dialog"),
    editName: doc.getElementById("photo-set-edit-name"),
    members: doc.getElementById("photo-set-members"),
    perPage: Array.from(doc.querySelectorAll(".set-per-page")),
    aspect: doc.getElementById("set-aspect"),
    page: doc.getElementById("photo-set-page"),
    editNote: doc.getElementById("photo-set-edit-note"),
    prev: doc.getElementById("photo-set-edit-prev"),
    next: doc.getElementById("photo-set-edit-next"),
    save: doc.getElementById("photo-set-save"),
    del: doc.getElementById("photo-set-delete"),
    editClose: doc.getElementById("photo-set-edit-close"),
  };

  function openDialog(dialog, initial) {
    dialog.hidden = false;
    openTopLayer(dialog, initial ?? dialog.querySelector("button, input"), () => closeDialog(dialog));
  }
  function closeDialog(dialog) {
    dialog.hidden = true;
    closeTopLayer(dialog);
  }

  el.close?.addEventListener("click", () => closeDialog(el.dialog));
  el.editClose?.addEventListener("click", () => closeDialog(el.edit));
  el.create?.addEventListener("click", () => {
    const name = el.name?.value.trim() ?? "";
    if (!name) {
      if (el.note) el.note.textContent = "名称不能为空";
      return;
    }
    onCreate?.(name);
  });
  el.save?.addEventListener("click", () => onSave?.({ name: el.editName?.value.trim() ?? "" }));
  el.del?.addEventListener("click", () => onDelete?.());
  doc.getElementById("photo-set-export")?.addEventListener("click", () => onExport?.());
  doc.getElementById("photo-set-sync")?.addEventListener("click", () => onSync?.());
  el.prev?.addEventListener("click", () => onOpen?.({ step: -1 }));
  el.next?.addEventListener("click", () => onOpen?.({ step: 1 }));
  for (const b of el.perPage) {
    b.addEventListener("click", () => onSave?.({ perPage: Number(b.dataset.count) }));
  }
  el.aspect?.addEventListener("click", () => onSave?.({ cycleAspect: true }));

  /** 渲染组图列表。 */
  function renderList(rows) {
    if (!el.list) return;
    el.list.replaceChildren();
    if (!rows.length) {
      const empty = doc.createElement("p");
      empty.className = "dlg-note";
      empty.textContent = "还没有命名组图。勾选照片后新建。";
      el.list.append(empty);
      return;
    }
    for (const row of rows) {
      const card = doc.createElement("div");
      card.className = "photo-set-card";
      card.setAttribute("role", "listitem");
      const label = doc.createElement("span");
      label.textContent = `${row.displayName} · ${row.memberCount} 张`;
      card.append(label);
      const open = doc.createElement("button");
      open.textContent = "打开";
      open.setAttribute("aria-label", `打开组图 ${row.displayName}`);
      open.addEventListener("click", () => onOpen?.({ setId: row.setId }));
      card.append(open);
      el.list.append(card);
    }
  }

  /** 渲染组图编辑详情。 */
  function renderEdit(state, { onSetVariant, onMove, onRemove, onAdd, onEditMember }) {
    if (!el.editName || !el.members) return;
    el.editName.value = state.displayName ?? "";
    el.members.replaceChildren();
    state.members.forEach((m, index) => {
      const row = doc.createElement("div");
      row.className = "photo-set-member";
      row.dataset.memberId = m.memberId;
      row.setAttribute("role", "listitem");
      const name = doc.createElement("span");
      name.textContent = `${index + 1}. ${m.displayName || m.path}${m.variantId ? ` · ${m.variantId}` : " · 原片"}`;
      row.append(name);
      const edit = doc.createElement("button");
      edit.textContent = "修图";
      edit.setAttribute("aria-label", `进入 ${m.displayName} 精修`);
      edit.addEventListener("click", (event) => {
        event.stopPropagation();
        onEditMember?.(m.memberId);
      });
      row.append(edit);
      const variant = doc.createElement("button");
      variant.textContent = "版本…";
      variant.setAttribute("aria-label", `为 ${m.displayName} 选版本`);
      variant.addEventListener("click", (event) => {
        event.stopPropagation();
        onSetVariant?.(m.memberId);
      });
      row.append(variant);
      const up = doc.createElement("button");
      up.textContent = "↑";
      up.setAttribute("aria-label", `上移 ${m.displayName}`);
      up.addEventListener("click", (event) => {
        event.stopPropagation();
        onMove?.(index, -1);
      });
      row.append(up);
      const down = doc.createElement("button");
      down.textContent = "↓";
      down.setAttribute("aria-label", `下移 ${m.displayName}`);
      down.addEventListener("click", (event) => {
        event.stopPropagation();
        onMove?.(index, 1);
      });
      row.append(down);
      const remove = doc.createElement("button");
      remove.textContent = "移出";
      remove.setAttribute("aria-label", `移出 ${m.displayName}`);
      remove.addEventListener("click", (event) => {
        event.stopPropagation();
        onRemove?.(m.memberId);
      });
      row.append(remove);
      el.members.append(row);
    });
    if (el.page) {
      const pages = pageCount(state);
      el.page.textContent = `第 ${state.page + 1}/${pages} 页 · 每页 ${state.perPage} 张 · ${state.aspectMode === "target" ? `目标 ${state.targetRatio}` : "原比例"}`;
    }
    if (el.aspect) {
      el.aspect.textContent = `比例：${state.aspectMode === "target" ? `目标 ${state.targetRatio}` : "原比例"}`;
    }
    for (const b of el.perPage) {
      b.setAttribute("aria-pressed", Number(b.dataset.count) === state.perPage ? "true" : "false");
    }
  }

  function setListNote(text) {
    if (el.note) el.note.textContent = text;
  }
  function setEditNote(text) {
    if (el.editNote) el.editNote.textContent = text;
  }

  return {
    el,
    openList: () => openDialog(el.dialog, el.name),
    openEdit: () => openDialog(el.edit, el.editName),
    closeList: () => closeDialog(el.dialog),
    closeEdit: () => closeDialog(el.edit),
    renderList,
    renderEdit,
    setListNote,
    setEditNote,
  };
}
