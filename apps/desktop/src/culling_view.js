// C28 · 辅助选片网格投影（薄 DOM 层，不改网格重建/焦点/滚动）。
// 只在既有卡片上挂建议摘要；星标、勾选、打开与比较按钮保持原样可达。
// 长理由用 <details> 折叠但可用键盘读取；相似理由显示稳定组内序号。

import { REASON_TEXT, STATE_TEXT, reasonFor } from "./culling_controller.js";

export function createCullingView({
  document: doc,
  readWorkspace,
  readFilter,
  onStart,
  onStop,
  onRefresh,
  onHide,
  onVisible,
}) {
  const el = {
    open: doc.getElementById("culling-open"),
    bar: doc.getElementById("culling-bar"),
    progress: doc.getElementById("culling-progress"),
    refresh: doc.getElementById("culling-refresh"),
    stop: doc.getElementById("culling-stop"),
    hide: doc.getElementById("culling-hide"),
    gridSlot: doc.getElementById("grid-slot"),
  };
  let shown = false;

  function badgeFor(photoId, item) {
    if (!item) return null;
    const group = readWorkspace();
    const filter = readFilter?.() || "all";
    const info = reasonFor(item, group, filter);
    const kinds = (item.suggestions || []).map((s) => REASON_TEXT[s.reason] || s.kind);
    const undecidable = (item.states || []).filter(([, s]) =>
      s === "undecidable" || s === "unavailable" || s === "failed");
    const stateText = undecidable.map(([, s]) => STATE_TEXT[s] || s).join("、");
    const reasonText = [info.text, stateText].filter(Boolean).join("；");

    // R03：用一个真正的 <button> 承载理由，可用键盘聚焦/展开，辅助技术与 AX 都能读到。
    // 理由写进 title/aria-label，折叠时不占卡片空间，展开后面板显示全文。
    const wrap = doc.createElement("span");
    wrap.className = "culling-badge";
    wrap.dataset.cullingFor = photoId;
    const toggle = doc.createElement("button");
    toggle.type = "button";
    toggle.className = "culling-badge-toggle";
    const label = kinds.length ? `选片建议 ${kinds.length}` : "已检查";
    toggle.textContent = label;
    toggle.setAttribute("aria-label", reasonText ? `${label}：${reasonText}` : label);
    toggle.setAttribute("aria-expanded", "false");
    const panel = doc.createElement("span");
    panel.className = "culling-reason";
    panel.hidden = true;
    if (reasonText) panel.textContent = reasonText;
    toggle.addEventListener("click", (event) => {
      event.stopPropagation(); // 点徽标不冒泡成「打开这张」
      panel.hidden = !panel.hidden;
      toggle.setAttribute("aria-expanded", panel.hidden ? "false" : "true");
    });
    wrap.append(toggle, panel);
    return wrap;
  }

  /** 在现有卡片上覆盖建议，不重建网格、不动焦点与滚动。 */
  function project(state) {
    if (!el.gridSlot) return;
    // 先清旧徽标（只清自己的节点）。
    for (const old of el.gridSlot.querySelectorAll(".culling-badge")) old.remove();
    if (!state.visible) return;
    for (const card of el.gridSlot.querySelectorAll("[data-photo-card]")) {
      const id = card.dataset.photoCard;
      const badge = badgeFor(id, state.suggestions?.[id]);
      if (badge) {
        const box = card.querySelector(".thumb-box") || card;
        box.append(badge);
      }
    }
  }

  function setProgress(state) {
    if (!el.bar) return;
    const s = state.status || {};
    const phase = s.phase || "idle";
    if (phase === "idle") {
      el.progress.textContent = "准备检查…";
    } else if (phase === "settled") {
      el.progress.textContent = `检查完成 · ${s.checked ?? 0}/${s.total ?? 0}`;
    } else if (phase === "cancelled") {
      el.progress.textContent = "已停止";
    } else {
      el.progress.textContent = `检查中 · ${s.checked ?? 0}/${s.total ?? 0}`;
    }
    el.refresh.hidden = !(phase === "settled" || phase === "cancelled");
    el.stop.hidden = !(phase !== "settled" && phase !== "cancelled" && phase !== "idle");
    el.hide.hidden = !state.visible;
    if (Array.isArray(s.groupUnavailable) && s.groupUnavailable.length) {
      el.progress.textContent += " · 部分能力不可用";
    }
  }

  function setActive(on) {
    if (el.open) el.open.setAttribute("aria-pressed", on ? "true" : "false");
    if (el.bar) el.bar.hidden = !on;
    shown = on;
  }

  if (el.open) {
    el.open.addEventListener("click", () => {
      if (!shown) {
        setActive(true);
        onStart?.();
      } else {
        setActive(false);
        project({ visible: false });
        onHide?.();
      }
    });
  }
  if (el.stop) el.stop.addEventListener("click", () => onStop?.());
  if (el.refresh) el.refresh.addEventListener("click", () => onRefresh?.());
  if (el.hide) {
    el.hide.addEventListener("click", () => {
      project({ visible: false });
      onHide?.();
    });
  }
  // 每次网格重绘后由 production.js 调 sync；只在可见时重新挂徽标。
  function sync(state) {
    setProgress(state);
    if (state.visible) {
      onVisible?.(state);
    }
    project(state);
  }

  return { sync, setActive, project, get shown() { return shown; }, el };
}
