// V3-06 · 选片/比较/组图面板的 DOM 层（薄控制器）。
// 纯逻辑在 curation_query / mark_controller / curation_compare / curation_set；
// 这里只负责挂元素、渲染、把事件转成回调，不自己算筛选/标记/换序语义。

import { MARK_LABEL } from "./mark_controller.js";
import { ASPECT_MODES } from "./curation_set.js";

export function createCurationPanel({
  document: doc,
  invoke,
  readWorkspace,
  readGridOpen,
  onQueryChange,
  onMarkBatch,
  onUndoMarks,
  onEnterCompare,
  onExitCompare,
  onCompareFraming,
  onNotice,
}) {
  const el = {
    search: doc.getElementById("curation-search"),
    sort: doc.getElementById("curation-sort"),
    reverse: doc.getElementById("curation-reverse"),
    conditions: doc.getElementById("curation-conditions"),
    clear: doc.getElementById("curation-clear"),
    facets: Array.from(doc.querySelectorAll(".curation-facet")),
    markBar: doc.getElementById("mark-bar"),
    markNotice: doc.getElementById("mark-notice"),
    markBatch: Array.from(doc.querySelectorAll(".mark-batch")),
    undo: doc.getElementById("mark-undo"),
    multiBtn: doc.getElementById("multi-compare"),
    multiBar: doc.getElementById("multi-compare-bar"),
    multiStatus: doc.getElementById("multi-compare-status"),
    multiSlots: doc.getElementById("multi-compare-slots"),
    multiLink: doc.getElementById("multi-compare-link"),
    multiFit: doc.getElementById("multi-compare-fit"),
    multiOriginal: doc.getElementById("multi-compare-original"),
    multiClose: doc.getElementById("multi-compare-close"),
  };

  // ---- 查询条 ----
  if (el.search) {
    el.search.addEventListener("input", () => {
      onQueryChange?.({ search: el.search.value });
    });
  }
  for (const button of el.facets) {
    button.addEventListener("click", () => {
      const dimension = button.dataset.facet;
      const raw = button.dataset.value;
      const value = dimension === "flags" ? Number(raw) : raw;
      const active = button.getAttribute("aria-pressed") === "true";
      button.setAttribute("aria-pressed", active ? "false" : "true");
      onQueryChange?.({ toggle: { dimension, value, active } });
    });
  }
  el.sort?.addEventListener("click", () => onQueryChange?.({ toggleSort: true }));
  el.reverse?.addEventListener("click", () => {
    const active = el.reverse.getAttribute("aria-pressed") === "true";
    el.reverse.setAttribute("aria-pressed", active ? "false" : "true");
    onQueryChange?.({ reverse: !active });
  });
  el.clear?.addEventListener("click", () => {
    for (const b of el.facets) b.setAttribute("aria-pressed", "false");
    if (el.search) el.search.value = "";
    onQueryChange?.({ clear: true });
  });

  /** 渲染活动条件 chips（逐项可移除）。 */
  function renderConditions(conditions, onRemove) {
    if (!el.conditions) return;
    el.conditions.replaceChildren();
    for (const cond of conditions) {
      const chip = doc.createElement("button");
      chip.className = "condition-chip";
      chip.dataset.conditionKind = cond.kind;
      chip.dataset.conditionValue = String(cond.value);
      chip.textContent = `${condLabel(cond)} ×`;
      chip.setAttribute("aria-label", `移除条件 ${condLabel(cond)}`);
      chip.addEventListener("click", () => onRemove?.(cond));
      el.conditions.append(chip);
    }
  }
  function condLabel(cond) {
    if (cond.kind === "flag") return MARK_LABEL[cond.value] ?? "标记";
    if (cond.kind === "edited") return cond.value === "edited" ? "已修" : "未修";
    if (cond.kind === "device") return `设备:${cond.value}`;
    if (cond.kind === "format") return `格式:${cond.value}`;
    return String(cond.value);
  }

  // ---- 批量标记 ----
  for (const button of el.markBatch) {
    button.addEventListener("click", () => {
      onMarkBatch?.(Number(button.dataset.flag));
    });
  }
  el.undo?.addEventListener("click", () => onUndoMarks?.());

  /** 标记条可见性与计数说明。 */
  function renderMarkBar({ selectedCount, resultCount, hiddenCount, canUndo }) {
    if (!el.markBar) return;
    el.markBar.hidden = !readGridOpen?.() && !resultCount;
    const parts = [`勾选 ${selectedCount} 张，当前结果 ${resultCount} 张`];
    if (hiddenCount) parts.push(`${hiddenCount} 张隐藏勾选不变`);
    if (el.markNotice) el.markNotice.textContent = parts.join(" · ");
    const any = selectedCount > 0;
    for (const b of el.markBatch) b.disabled = !any;
    if (el.undo) el.undo.disabled = !canUndo;
  }

  // ---- 多图比较 ----
  el.multiBtn?.addEventListener("click", () => onEnterCompare?.());
  el.multiClose?.addEventListener("click", () => onExitCompare?.());
  el.multiLink?.addEventListener("click", () => {
    const active = el.multiLink.getAttribute("aria-pressed") === "true";
    el.multiLink.setAttribute("aria-pressed", active ? "false" : "true");
    onCompareFraming?.({ linked: !active });
  });
  el.multiFit?.addEventListener("click", () => onCompareFraming?.({ mode: "fit" }));
  el.multiOriginal?.addEventListener("click", () => onCompareFraming?.({ mode: "original" }));

  function setCompareVisible(on) {
    if (el.multiBtn) el.multiBtn.setAttribute("aria-pressed", on ? "true" : "false");
    if (el.multiBar) el.multiBar.hidden = !on;
    if (el.multiSlots) el.multiSlots.hidden = !on;
  }

  /** 渲染比较格：每格可设为参考、换候选、显示来源/版本。 */
  function renderCompare(state, { nameOf, sourceOf, onToggleReference, onRotate, onActivate, thumbOf, boxOf }) {
    if (!el.multiSlots) return;
    el.multiSlots.replaceChildren();
    state.slots.forEach((id, index) => {
      const slot = doc.createElement("div");
      slot.className = "compare-slot";
      slot.dataset.compareSlot = String(index);
      slot.setAttribute("role", "listitem");
      if (state.active === index) slot.dataset.active = "1";
      if (state.reference === index) slot.dataset.reference = "1";
      const box = doc.createElement("div");
      box.className = "compare-slot-image";
      const url = id ? thumbOf?.(id) : null;
      if (url) {
        const img = doc.createElement("img");
        img.src = url;
        img.alt = "";
        box.append(img);
      } else {
        const ph = doc.createElement("span");
        ph.className = "thumb-placeholder";
        ph.textContent = id ? "载入中…" : "空位";
        box.append(ph);
      }
      // V3-13/2.5：闭眼命中脸框叠加到该格画面，按比例定位到对应脸。
      if (typeof boxOf === "function") {
        const boxStyle = boxOf(id);
        if (boxStyle) {
          const marker = doc.createElement("span");
          marker.className = "compare-face-box";
          marker.setAttribute("aria-label", "可能闭眼的脸部位置");
          marker.style.left = boxStyle.left;
          marker.style.top = boxStyle.top;
          marker.style.width = boxStyle.width;
          marker.style.height = boxStyle.height;
          box.append(marker);
        }
      }
      slot.append(box);
      const label = doc.createElement("button");
      label.type = "button";
      label.className = "compare-slot-label";
      label.textContent = id ? (nameOf?.(id) ?? id) : "空位";
      label.setAttribute("aria-label", `第 ${index + 1} 格 ${id ?? "空位"}`);
      label.addEventListener("click", () => onActivate?.(index));
      slot.append(label);
      if (id) {
        const src = doc.createElement("span");
        src.className = "compare-slot-source";
        src.textContent = sourceOf?.(id) ?? "";
        slot.append(src);
        const ref = doc.createElement("button");
        ref.type = "button";
        ref.className = "compare-slot-ref";
        ref.textContent = state.reference === index ? "固定参考中" : "设为参考";
        ref.setAttribute("aria-pressed", state.reference === index ? "true" : "false");
        ref.addEventListener("click", (event) => {
          event.stopPropagation();
          onToggleReference?.(index);
        });
        slot.append(ref);
        const prev = doc.createElement("button");
        prev.type = "button";
        prev.className = "compare-slot-prev";
        prev.textContent = "‹ 换候选";
        prev.addEventListener("click", (event) => {
          event.stopPropagation();
          onRotate?.(index, 1);
        });
        slot.append(prev);
        const frame = state.framings?.[id];
        if (frame) slot.dataset.frame = `${frame.mode}:${frame.scale.toFixed(2)}`;
      }
      el.multiSlots.append(slot);
    });
    if (el.multiStatus) {
      const filled = state.slots.filter(Boolean).length;
      el.multiStatus.textContent = `比较 ${filled}/${state.slotCount} 格 · ${state.linked ? "联动" : "独立"}`;
    }
  }

  return {
    el,
    renderConditions,
    renderMarkBar,
    setCompareVisible,
    renderCompare,
    condLabel,
  };
}
