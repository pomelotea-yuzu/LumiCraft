// C28 · 辅助选片网格投影（薄 DOM 层，不改网格重建/焦点/滚动）。
// 只在既有卡片上挂建议摘要；星标、勾选、打开与比较按钮保持原样可达。
// 长理由用 <details> 折叠但可用键盘读取；相似理由显示稳定组内序号。

import { REASON_TEXT, STATE_TEXT, isIgnored, reasonFor } from "./culling_controller.js";

export function createCullingView({
  document: doc,
  readWorkspace,
  readFilter,
  readResultIds,
  onOpen,
  onStart,
  onRetry,
  onStop,
  onRefresh,
  onHide,
  onScope,
  onReview,
  onModels,
  onToggleIgnore,
}) {
  const el = {
    open: doc.getElementById("culling-open"),
    bar: doc.getElementById("culling-bar"),
    progress: doc.getElementById("culling-progress"),
    start: doc.getElementById("culling-start"),
    retry: doc.getElementById("culling-retry"),
    refresh: doc.getElementById("culling-refresh"),
    stop: doc.getElementById("culling-stop"),
    hide: doc.getElementById("culling-hide"),
    gridSlot: doc.getElementById("grid-slot"),
    scopeSelected: doc.getElementById("culling-scope-selected"),
    scopeResult: doc.getElementById("culling-scope-result"),
    scopeNote: doc.getElementById("culling-scope-note"),
    models: doc.getElementById("culling-models"),
  };
  let shown = false;
  const expandedReasons = new Set();
  const countChecks = () => Array.from(el.bar?.querySelectorAll(".culling-check") ?? []).some((input) => input.checked);
  let scopeCount = 0;

  function updateStartAvailability() {
    const canStart = scopeCount > 0 && countChecks();
    for (const button of [el.start, el.refresh]) {
      if (button) button.disabled = !canStart;
    }
  }

  el.bar?.addEventListener("change", updateStartAvailability);

  function badgeFor(photoId, item, state) {
    if (!item) return null;
    const group = readWorkspace();
    const filter = readFilter?.() || "all";
    const suggestions = (item.suggestions ?? []).filter((suggestion) => !isIgnored(state, photoId, suggestion));
    const info = reasonFor({ ...item, suggestions }, group, filter);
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
    const first = suggestions[0]?.kind;
    const title = { similar: "相似照片", maybe_eyes_closed: "可能闭眼", maybe_blurry: "细节偏弱", maybe_overexposed: "可能过曝" };
    const label = first ? `${title[first] ?? "选片建议"}${suggestions.length > 1 ? ` +${suggestions.length - 1}` : ""}`
      : stateText ? "检查受限" : item.states.some(([, value]) => value === "pending") ? "等待匹配" : "已检查";
    toggle.textContent = label;
    toggle.setAttribute("aria-label", reasonText ? `${label}：${reasonText}` : label);
    toggle.setAttribute("aria-expanded", "false");
    const panel = doc.createElement("span");
    panel.className = "culling-reason";
    // V4-07/2.8：展开状态跟随照片 ID 而不是 DOM 节点，滚出视口再返回仍保持。
    panel.hidden = !expandedReasons.has(photoId);
    toggle.setAttribute("aria-expanded", panel.hidden ? "false" : "true");
    // V3-13/3.4：逐条提示可忽略/恢复，仅当前会话有效，不占改标撤回记录。
    if (stateText) panel.append(doc.createTextNode(stateText));
    for (const s of item.suggestions || []) {
      const ignored = isIgnored(state, photoId, s);
      const row = doc.createElement("span");
      row.className = "culling-suggestion-row";
      const text = doc.createElement("span");
      text.textContent = ignored
        ? `${REASON_TEXT[s.reason] || s.kind}（已忽略）`
        : REASON_TEXT[s.reason] || s.kind;
      row.append(text);
      if (onToggleIgnore) {
        const btn = doc.createElement("button");
        btn.type = "button";
        btn.className = "culling-ignore";
        btn.textContent = ignored ? "恢复" : "忽略";
        btn.setAttribute("aria-label", `${ignored ? "恢复" : "忽略"}提示：${REASON_TEXT[s.reason] || s.kind}`);
        btn.addEventListener("click", (event) => {
          event.stopPropagation();
          onToggleIgnore(photoId, s);
          const next = el.gridSlot.querySelector(`[data-culling-for="${CSS.escape(photoId)}"] .culling-badge-toggle`);
          next?.click();
          next?.focus();
        });
        row.append(btn);
      }
      panel.append(row);
    }
    toggle.addEventListener("click", (event) => {
      event.stopPropagation(); // 点徽标不冒泡成「打开这张」
      if (panel.hidden) expandedReasons.add(photoId);
      else expandedReasons.delete(photoId);
      panel.hidden = !panel.hidden;
      toggle.setAttribute("aria-expanded", panel.hidden ? "false" : "true");
    });
    wrap.append(toggle, panel);
    // V3-13/3.5：相似建议可从提示直接进入比较（固定本格为参考，候选为对端清单）。
    if (onReview && suggestions.length) {
      const review = doc.createElement("button");
      review.type = "button";
      review.className = "culling-badge-review";
      review.textContent = suggestions.some((s) => s.kind === "similar") ? "比较" : "复核";
      review.setAttribute("aria-label", `复核 ${group?.entries?.find((e) => e.photoId === photoId)?.name ?? photoId}`);
      review.addEventListener("click", (event) => {
        event.stopPropagation();
        onReview(photoId, { ...item, suggestions });
      });
      wrap.append(review);
    }
    return wrap;
  }

  /** 在现有卡片上覆盖建议，不重建网格、不动焦点与滚动。 */
  function project(state) {
    if (!el.gridSlot) return;
    const focusedReason = doc.activeElement?.classList?.contains("culling-badge-toggle")
      ? doc.activeElement.closest("[data-culling-for]")?.dataset.cullingFor
      : null;
    // 先清旧徽标（只清自己的节点）。
    for (const old of el.gridSlot.querySelectorAll(".culling-badge")) old.remove();
    if (!state.visible) return;
    for (const card of el.gridSlot.querySelectorAll("[data-photo-card]")) {
      const ids = readResultIds?.(card.dataset.photoCard) ?? [card.dataset.photoCard];
      for (const id of ids) {
        const badge = badgeFor(id, state.suggestions?.[id], state);
        if (badge) (card.querySelector(".photo-card-actions") ?? card).prepend(badge);
      }
    }
    if (focusedReason) {
      el.gridSlot.querySelector(`[data-culling-for="${CSS.escape(focusedReason)}"] .culling-badge-toggle`)
        ?.focus({ preventScroll: true });
    }
  }

  function setProgress(state) {
    if (!el.bar) return;
    const s = state.status || {};
    const phase = s.phase || "idle";
    if (state.starting) {
      el.progress.textContent = "正在提交检查";
    } else if (phase === "matching") {
      el.progress.textContent = "正在匹配相似照片";
    } else if (phase === "stopping") {
      el.progress.textContent = "正在停止";
    } else if (phase === "idle") {
      el.progress.textContent = "准备检查…";
    } else if (phase === "settled") {
      el.progress.textContent = `检查完成 · ${s.checked ?? 0}/${s.total ?? 0}`;
    } else if (phase === "cancelled") {
      el.progress.textContent = "已停止";
    } else {
      el.progress.textContent = `检查中 · ${s.checked ?? 0}/${s.total ?? 0}`;
    }
    const done = ["settled", "cancelled", "failed"].includes(phase);
    el.start.hidden = phase !== "idle" || Boolean(state.starting);
    el.refresh.hidden = !done || Boolean(state.starting);
    el.stop.hidden = !state.starting && (done || phase === "idle" || phase === "stopping");
    el.retry.hidden = !done || !s.failedCount || Boolean(state.starting);
    el.hide.hidden = !state.visible || !s.hasResult;
    if (s.failedCount) el.progress.textContent += ` · ${s.failedCount} 项待重试`;
  }

  function setActive(on) {
    if (el.open) el.open.setAttribute("aria-pressed", on ? "true" : "false");
    if (el.bar) el.bar.hidden = !on;
    shown = on;
  }

  /** V3-13/2.1：投影范围按钮与说明（勾选/结果/隐藏数量，只读不改筛选）。 */
  function setScope(scope, info) {
    if (el.scopeSelected) {
      el.scopeSelected.setAttribute("aria-pressed", scope === "selected" ? "true" : "false");
    }
    if (el.scopeResult) {
      el.scopeResult.setAttribute("aria-pressed", scope === "result" ? "true" : "false");
    }
    if (!el.scopeNote || !info) return;
    scopeCount = info.count;
    updateStartAvailability();
    const parts = [info.count ? `本次检查 ${info.count} 张` : "没有可检查的照片"];
    if (info.hiddenSelectedCount) parts.push(`${info.hiddenSelectedCount} 张勾选已被筛掉，不纳入`);
    el.scopeNote.textContent = parts.join("；");
  }

  if (el.open) {
    el.open.addEventListener("click", () => {
      if (!shown) {
        setActive(true);
        onOpen?.();
      } else {
        setActive(false);
        project({ visible: false });
        onHide?.();
      }
    });
  }
  el.start?.addEventListener("click", () => onStart?.());
  el.retry?.addEventListener("click", () => onRetry?.());
  if (el.stop) el.stop.addEventListener("click", () => onStop?.());
  if (el.refresh) el.refresh.addEventListener("click", () => onRefresh?.());
  if (el.models) el.models.addEventListener("click", () => onModels?.());
  if (el.scopeSelected) {
    el.scopeSelected.addEventListener("click", () => {
      el.scopeSelected.setAttribute("aria-pressed", "true");
      el.scopeResult?.setAttribute("aria-pressed", "false");
      onScope?.("selected");
    });
  }
  if (el.scopeResult) {
    el.scopeResult.addEventListener("click", () => {
      el.scopeResult.setAttribute("aria-pressed", "true");
      el.scopeSelected?.setAttribute("aria-pressed", "false");
      onScope?.("result");
    });
  }
  if (el.hide) {
    el.hide.addEventListener("click", () => {
      project({ visible: false });
      onHide?.();
    });
  }
  // 每次网格重绘后由 production.js 调 sync；只在可见时重新挂徽标。
  function sync(state) {
    setProgress(state);
    if (!state.visible) project(state);
  }

  return { sync, setActive, project, setScope, get shown() { return shown; }, el };
}
