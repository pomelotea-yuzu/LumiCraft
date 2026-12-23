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
    multiView: doc.getElementById("multi-compare-view"),
    multiUndo: doc.getElementById("multi-compare-undo"),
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
    el.search?.focus();
  });

  /** 渲染活动条件 chips（逐项可移除）。 */
  function renderConditions(conditions, onRemove) {
    if (!el.conditions) return;
    if (el.clear) el.clear.disabled = conditions.length === 0;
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
  el.multiUndo?.addEventListener("click", () => onUndoMarks?.());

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
    if (el.multiUndo) el.multiUndo.disabled = !canUndo;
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
    if (el.multiView) el.multiView.hidden = !on;
    el.multiView?.closest("#grid-view")?.toggleAttribute("data-review", on);
  }

  /** 渲染比较格：每格可设为参考、换候选、显示来源/版本。 */
  function renderCompare(state, { nameOf, sourceOf, onToggleReference, onRotate, onActivate, frameOf, boxOf, flagOf, onMark, onRetry, onPan }) {
    if (!el.multiSlots) return;
    el.multiSlots.dataset.slots = String(state.slotCount);
    const focus = doc.activeElement;
    const oldSlot = focus?.closest?.("[data-compare-slot]")?.dataset.compareSlot;
    const oldControl = focus?.className;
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
      const frame = frameOf?.(id);
      if (frame?.url) {
        const photo = doc.createElement("span");
        photo.className = "compare-photo";
        const img = doc.createElement("img");
        img.src = frame.url;
        img.alt = "";
        img.addEventListener("load", () => {
          if (frame.original) return;
          const zoom = Math.min(box.clientWidth / img.naturalWidth, box.clientHeight / img.naturalHeight);
          const w = img.naturalWidth * zoom;
          const h = img.naturalHeight * zoom;
          if (w > 0 && h > 0) {
            photo.style.width = `${w}px`;
            photo.style.height = `${h}px`;
          }
        });
        if (frame.original) {
          img.classList.add("compare-original");
          img.addEventListener("load", () => {
            img.style.width = `${img.naturalWidth / (window.devicePixelRatio || 1)}px`;
            img.style.height = `${img.naturalHeight / (window.devicePixelRatio || 1)}px`;
          });
        } else {
          img.addEventListener("click", (event) => {
            const rect = img.getBoundingClientRect();
            onPan?.(index, (event.clientX - rect.left) / rect.width, (event.clientY - rect.top) / rect.height);
          });
          const boxStyle = boxOf?.(id);
          if (boxStyle) {
            const marker = doc.createElement("span");
            marker.className = "compare-face-box";
            marker.setAttribute("aria-label", "可能闭眼的脸部位置");
            Object.assign(marker.style, boxStyle);
            photo.append(marker);
          }
        }
        photo.prepend(img);
        box.append(photo);
      } else {
        const ph = doc.createElement("span");
        ph.className = "thumb-placeholder";
        ph.textContent = frame?.error ? "原片暂不可用" : id ? "载入中…" : "空位";
        if (frame?.error) {
          ph.title = frame.error;
          const retry = doc.createElement("button");
          retry.textContent = "重试读取";
          retry.addEventListener("click", () => onRetry?.(id));
          ph.append(retry);
        }
        box.append(ph);
      }
      slot.append(box);
      const label = doc.createElement("button");
      label.type = "button";
      label.className = "compare-slot-label";
      label.textContent = id ? (nameOf?.(id) ?? id) : "空位";
      label.setAttribute("aria-label", `第 ${index + 1} 格 ${id ? nameOf(id) : "空位"}`);
      label.setAttribute("aria-pressed", state.active === index ? "true" : "false");
      label.addEventListener("click", () => onActivate?.(index));
      const footer = doc.createElement("div");
      footer.className = "compare-photo-controls";
      footer.append(label);
      if (id) {
        const src = doc.createElement("span");
        src.className = "compare-slot-source";
        src.textContent = sourceOf?.(id) ?? "";
        footer.append(src);
        const mark = doc.createElement("button");
        mark.className = "compare-mark";
        mark.textContent = flagOf?.(id) ?? "标记";
        mark.setAttribute("aria-label", `标记 ${nameOf(id)}（当前 ${mark.textContent}）`);
        mark.disabled = !frame?.sha;
        mark.addEventListener("click", () => onMark?.(id));
        footer.append(mark);
        const ref = doc.createElement("button");
        ref.type = "button";
        ref.className = "compare-slot-ref";
        ref.textContent = state.reference === index ? "固定参考中" : "设为参考";
        ref.setAttribute("aria-pressed", state.reference === index ? "true" : "false");
        ref.addEventListener("click", (event) => {
          event.stopPropagation();
          onToggleReference?.(index);
        });
        footer.append(ref);
        const prev = doc.createElement("button");
        prev.type = "button";
        prev.className = "compare-slot-prev";
        prev.textContent = "‹ 换候选";
        prev.addEventListener("click", (event) => {
          event.stopPropagation();
          onRotate?.(index, 1);
        });
        if (state.reference !== index && state.candidates.length > state.slots.filter(Boolean).length) {
          footer.append(prev);
        }
        const framing = state.framings?.[id];
        if (framing) slot.dataset.frame = `${framing.mode}:${framing.scale.toFixed(2)}`;
      }
      slot.append(footer);
      el.multiSlots.append(slot);
    });
    if (oldSlot != null && typeof oldControl === "string" && /^compare-[a-z-]+$/.test(oldControl)) {
      el.multiSlots.querySelector(`[data-compare-slot="${oldSlot}"] .${oldControl}`)?.focus({ preventScroll: true });
    }
    if (el.multiStatus) {
      const filled = state.slots.filter(Boolean).length;
      el.multiStatus.textContent = state.slotCount === 1 ? "单张复核" : `比较 ${filled}/${state.slotCount} 格 · ${state.linked ? "联动" : "独立"}`;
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
