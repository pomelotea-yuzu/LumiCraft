// V3-06 · 选片/比较/组图面板的 DOM 层（薄控制器）。
// 纯逻辑在 curation_query / mark_controller / curation_compare / curation_set；
// V4-07：共用格视图标明实际文件、画面来源、版本、倍率、当前格与参考格，
// 并提供换候选、原尺寸、重试、查看原片与「用这张续修」。

import { MARK_LABEL } from "./mark_controller.js";

/** 后端 frame.meta.source 的中文标签；不把内嵌预览误标为已修版本。 */
export function compareSourceLabel(meta) {
  switch (meta?.source) {
    case "saved_version":
      return meta.versionName ? `已保存版本 · ${meta.versionName}` : "已保存版本";
    case "baseline":
      return "原始画面（无已保存版本）";
    case "original_fallback":
      return "临时查看原片";
    case "embedded_preview":
      return "内嵌预览";
    default:
      return "载入中…";
  }
}

export function compareFramingLabel(mode, scale, dpr = 1) {
  if (mode === "original") return "100%";
  if (mode !== "zoom" || !(scale > 1.001)) return "适窗";
  return `${Math.round(scale * 100 / dpr)}%`;
}

export function createCurationPanel({
  document: doc,
  invoke,
  readWorkspace,
  readGridOpen,
  onQueryChange,
  onMarkBatch,
  onUndoMarks,
  onRetryMarks,
  onAutoAdvanceChange,
  onEnterCompare,
  onExitCompare,
  onCompareFraming,
  onCompareAction,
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
    retry: doc.getElementById("mark-retry"),
    autoAdvance: doc.getElementById("auto-advance"),
    multiBtn: doc.getElementById("grid-compare"),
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

  /** 渲染活动条件 chips（逐项可移除），并同步筛选开关上的活跃标记。 */
  function renderConditions(conditions, onRemove) {
    if (!el.conditions) return;
    if (el.clear) el.clear.disabled = conditions.length === 0;
    const toggle = doc.getElementById("curation-toggle");
    if (toggle) {
      toggle.dataset.active = conditions.length ? "1" : "0";
      toggle.title = conditions.length
        ? `显示或隐藏来源与筛选栏（当前 ${conditions.length} 项筛选）`
        : "显示或隐藏来源与筛选栏";
    }
    el.conditions.replaceChildren();
    for (const cond of conditions) {
      const chip = doc.createElement("button");
      chip.className = "condition-chip";
      chip.dataset.conditionKind = cond.kind;
      chip.dataset.conditionValue = String(cond.value);
      chip.textContent = `${condLabel(cond)} ×`;
      chip.setAttribute("aria-label", `移除条件 ${condLabel(cond)}`);
      chip.addEventListener("click", () => {
        // 条件 chips 与输入框/侧栏筛选按钮共用同一查询，移除时同步清除对应控件。
        if (cond.kind === "search" && el.search) el.search.value = "";
        for (const button of el.facets) {
          const dimension = button.dataset.facet;
          const matches = (cond.kind === "flag" && dimension === "flags"
            && String(button.dataset.value) === String(cond.value))
            || (cond.kind === "edited" && dimension === "edited"
              && button.dataset.value === String(cond.value))
            || (cond.kind === "format" && dimension === "formats"
              && button.dataset.value === String(cond.value));
          if (matches) button.setAttribute("aria-pressed", "false");
        }
        onRemove?.(cond);
      });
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
  el.retry?.addEventListener("click", () => onRetryMarks?.());
  el.autoAdvance?.addEventListener("change", () => onAutoAdvanceChange?.(Boolean(el.autoAdvance.checked)));

  /** 同步「打标后自动前进」本机开关的显示。 */
  function setAutoAdvance(on) {
    if (el.autoAdvance) el.autoAdvance.checked = Boolean(on);
  }

  /** 标记条可见性与计数说明（读取/在途状态、提交前目标数、隐藏勾选与随配对共享）。 */
  function renderMarkBar({
    selectedCount,
    resultCount,
    targetCount = selectedCount,
    hiddenCount = 0,
    hiddenSharedCount = 0,
    canUndo,
    busy = null,
    readState = "ready",
    notice = null,
  }) {
    if (!el.markBar) return;
    el.markBar.hidden = !readGridOpen?.() && !resultCount;
    const retryable = readState === "failed" || readState === "stale";
    if (el.retry) el.retry.hidden = !retryable;
    let text;
    if (busy) {
      const label = busy === "saving" ? "正在保存标记" : "正在撤回";
      text = notice ? `${notice} · ${label}` : label;
    } else if (readState === "loading" || readState === "idle") {
      text = "正在读取标记…";
    } else if (readState === "failed") {
      text = "标记暂不可读取，可重试读取；浏览不受影响";
    } else if (readState === "stale") {
      text = "已提交；标记刷新失败，等待刷新";
    } else if (selectedCount === 0) {
      text = "勾选照片后批量标记";
    } else if (targetCount === 0) {
      const hiddenTotal = hiddenCount + hiddenSharedCount;
      text = hiddenTotal > 0
        ? `当前结果内没有可改目标；勾选的 ${hiddenTotal} 张已被筛选隐藏，保持不变`
        : "当前结果内没有可改目标";
    } else {
      const parts = [`勾选 ${selectedCount} 张，当前结果 ${resultCount} 张`, `本批目标 ${targetCount} 张`];
      if (hiddenCount) parts.push(`${hiddenCount} 张隐藏勾选不变`);
      if (hiddenSharedCount) parts.push(`${hiddenSharedCount} 张随配对共享标记`);
      text = parts.join(" · ");
    }
    setNotice(text);
    const writable = selectedCount > 0 && !busy && readState === "ready";
    for (const b of el.markBatch) {
      b.disabled = !writable;
      b.hidden = selectedCount === 0;
    }
    const undoable = Boolean(canUndo) && !busy && readState === "ready";
    if (el.undo) {
      el.undo.disabled = !undoable;
      el.undo.hidden = !canUndo;
    }
    if (el.multiUndo) el.multiUndo.disabled = !undoable;
  }

  /** 立即更新标记条提示（提交前说明与无目标原因）。 */
  function setNotice(text) {
    if (el.markNotice) el.markNotice.textContent = text;
  }

  // ---- 共用比较 / 复核格视图 ----
  el.multiBtn?.addEventListener("click", () => onEnterCompare?.());
  el.multiClose?.addEventListener("click", () => onExitCompare?.());
  el.multiLink?.addEventListener("click", () => {
    const active = el.multiLink.getAttribute("aria-pressed") === "true";
    el.multiLink.setAttribute("aria-pressed", active ? "false" : "true");
    onCompareFraming?.({ linked: !active });
  });
  el.multiFit?.addEventListener("click", () => onCompareFraming?.({ mode: "fit" }));
  el.multiOriginal?.addEventListener("click", () => onCompareFraming?.({ mode: "original" }));
  el.multiUndo?.addEventListener("click", () => onCompareAction?.({ kind: "undo" }));

  function setCompareVisible(on) {
    if (el.multiBtn) el.multiBtn.setAttribute("aria-pressed", on ? "true" : "false");
    if (el.multiView) el.multiView.hidden = !on;
    el.multiView?.closest("#grid-view")?.toggleAttribute("data-review", on);
    if (el.multiLink) el.multiLink.setAttribute("aria-pressed", "false");
  }

  /** 渲染比较格：每格可设为参考、换候选、原尺寸、改标、重试与「用这张续修」。 */
  function renderCompare(state, {
    nameOf, sourceOf, formatOf, onToggleReference, onRotate, onActivate,
    frameOf, boxOf, flagOf, onMark, onRetry, onPan, onOriginal,
    onForceOriginal, onSelectCandidate, onCancelSelect, onContinueEdit,
    candidatesOf, selectionOpen, readNotice,
  }) {
    if (!el.multiSlots) return;
    el.multiSlots.dataset.slots = String(state.slotCount);
    el.multiSlots.dataset.linked = state.linked ? "1" : "0";
    const focus = doc.activeElement;
    const oldSlot = focus?.closest?.("[data-compare-slot]")?.dataset.compareSlot;
    const oldControl = focus?.className;
    el.multiSlots.replaceChildren();
    const dpr = window.devicePixelRatio || 1;
    state.slots.forEach((id, index) => {
      const slot = doc.createElement("div");
      slot.className = "compare-slot";
      slot.dataset.compareSlot = String(index);
      slot.setAttribute("role", "listitem");
      if (state.active === index) slot.dataset.active = "1";
      if (state.reference === index) slot.dataset.reference = "1";
      const framing = state.framings?.[id];
      const box = doc.createElement("div");
      box.className = "compare-slot-image";
      const frame = frameOf?.(id);
      const meta = frame?.meta ?? null;
      if (frame?.url) {
        const photo = doc.createElement("span");
        photo.className = "compare-photo";
        const img = doc.createElement("img");
        img.src = frame.url;
        img.alt = "";
        img.addEventListener("load", () => {
          const fitW = Math.min(box.clientWidth / img.naturalWidth, box.clientHeight / img.naturalHeight);
          if (frame.original) {
            // 100%：一物理像素对应一有效画面像素，按设备像素比换算 CSS 尺寸。
            photo.style.width = `${img.naturalWidth / dpr}px`;
            photo.style.height = `${img.naturalHeight / dpr}px`;
          } else if (fitW > 0) {
            const scale = framing?.scale ?? 1;
            const w = img.naturalWidth * fitW * scale;
            const h = img.naturalHeight * fitW * scale;
            photo.style.width = `${w}px`;
            photo.style.height = `${h}px`;
          }
        });
        if (frame.original) {
          img.classList.add("compare-original");
        } else {
          img.addEventListener("click", (event) => {
            const rect = img.getBoundingClientRect();
            onPan?.(index, (event.clientX - rect.left) / rect.width, (event.clientY - rect.top) / rect.height);
          });
          const boxStyle = frame.showFaceBox ? boxOf?.(id) : null;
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
        ph.textContent = frame?.error ? "此格暂不可用" : id ? "载入中…" : "空位";
        if (frame?.error) {
          ph.title = frame.error;
          const retry = doc.createElement("button");
          retry.type = "button";
          retry.className = "compare-retry";
          retry.textContent = "重试读取";
          retry.addEventListener("click", () => onRetry?.(id));
          ph.append(retry);
          if (frame.archiveBlocked) {
            const original = doc.createElement("button");
            original.type = "button";
            original.className = "compare-force-original";
            original.textContent = "临时查看原片";
            original.addEventListener("click", () => onForceOriginal?.(id));
            ph.append(original);
          }
        }
        box.append(ph);
      }
      slot.append(box);
      const label = doc.createElement("button");
      label.type = "button";
      label.className = "compare-slot-label";
      const fmt = formatOf?.(id) === "raw" ? "RAW" : "JPEG";
      label.textContent = id ? `${nameOf?.(id) ?? id} · ${fmt}` : "空位";
      label.setAttribute("aria-label", `第 ${index + 1} 格 ${id ? nameOf(id) : "空位"}`);
      label.setAttribute("aria-pressed", state.active === index ? "true" : "false");
      label.addEventListener("click", () => onActivate?.(index));
      const footer = doc.createElement("div");
      footer.className = "compare-photo-controls";
      footer.append(label);
      if (id) {
        const src = doc.createElement("span");
        src.className = "compare-slot-source";
        const parts = [state.reference === index ? "参考格" : (state.active === index ? "当前格" : "")];
        parts.push(frame?.error
          ? "读取失败，可重试"
          : (compareSourceLabel(meta) || sourceOf?.(id) || "原始画面"));
        if (meta?.versionName) parts.push(`修订 ${meta.revisionToken ? "已核对" : "—"}`);
        if (meta?.limitedReason) parts.push(meta.limitedReason);
        parts.push(compareFramingLabel(framing?.mode, framing?.scale, dpr));
        if (state.linked) parts.push("联动");
        src.textContent = parts.filter(Boolean).join(" · ");
        src.title = meta?.limitedReason ?? src.textContent;
        footer.append(src);

        const mark = doc.createElement("button");
        mark.type = "button";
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

        const fit = doc.createElement("button");
        fit.type = "button";
        fit.className = "compare-slot-fit";
        fit.textContent = "适窗";
        fit.addEventListener("click", (event) => {
          event.stopPropagation();
          onActivate?.(index);
          onCompareFraming?.({ mode: "fit" });
        });
        footer.append(fit);

        const original = doc.createElement("button");
        original.type = "button";
        original.className = "compare-slot-original";
        original.textContent = "100%";
        original.setAttribute("aria-pressed", framing?.mode === "original" ? "true" : "false");
        original.disabled = !frame?.meta?.originalAvailable;
        original.title = frame?.meta?.originalAvailable ? "按有效画面一像素对一物理像素" : "当前画面来源不支持原尺寸";
        original.addEventListener("click", (event) => {
          event.stopPropagation();
          onOriginal?.(index);
        });
        footer.append(original);

        if (state.reference !== index && !state.candidatesHidden) {
          const choose = doc.createElement("button");
          choose.type = "button";
          choose.className = "compare-slot-prev";
          choose.textContent = "换候选";
          choose.addEventListener("click", (event) => {
            event.stopPropagation();
            onSelectCandidate?.(index);
          });
          footer.append(choose);
        }

        const edit = doc.createElement("button");
        edit.type = "button";
        edit.className = "compare-slot-continue";
        edit.textContent = "用这张续修";
        edit.addEventListener("click", (event) => {
          event.stopPropagation();
          onContinueEdit?.(index);
        });
        footer.append(edit);
        if (framing) slot.dataset.frame = `${framing.mode}:${framing.scale.toFixed(2)}`;
      }
      if (selectionOpen === index) {
        const picker = doc.createElement("div");
        picker.className = "compare-candidate-picker";
        const note = doc.createElement("span");
        note.textContent = "从当前筛选结果选入本格（不改原勾选）";
        picker.append(note);
        const cancel = doc.createElement("button");
        cancel.type = "button";
        cancel.className = "compare-candidate-cancel";
        cancel.textContent = "取消换图";
        cancel.addEventListener("click", (event) => {
          event.stopPropagation();
          onCancelSelect?.();
        });
        picker.append(cancel);
        const options = candidatesOf?.(index) ?? [];
        for (const option of options) {
          const button = doc.createElement("button");
          button.type = "button";
          button.className = "compare-candidate-option";
          button.dataset.candidatePhoto = option.photoId;
          button.textContent = option.name;
          button.addEventListener("click", (event) => {
            event.stopPropagation();
            onRotate?.(index, option.photoId);
          });
          picker.append(button);
        }
        slot.append(picker);
      }
      slot.append(footer);
      el.multiSlots.append(slot);
    });
    if (oldSlot != null && typeof oldControl === "string" && /^compare-[a-z-]+$/.test(oldControl)) {
      el.multiSlots.querySelector(`[data-compare-slot="${oldSlot}"] .${oldControl}`)?.focus({ preventScroll: true });
    }
    if (el.multiStatus) {
      const filled = state.slots.filter(Boolean).length;
      const notice = readNotice?.();
      const base = state.slotCount === 1
        ? (state.reviewReason ? `单张复核 · ${state.reviewReason}` : "单张复核")
        : `比较 ${filled}/${state.slotCount} 格 · ${state.linked ? "联动" : "独立"}`;
      el.multiStatus.textContent = notice ? `${base} · ${notice}` : base;
    }
  }

  /** 排序按钮状态（网格工具栏）：图标切换名称/拍摄时间，名称与切换提示放在 title/aria。 */
  function setSortLabel(sort) {
    if (!el.sort) return;
    const mode = sort === "time" ? "time" : "name";
    const label = mode === "time" ? "拍摄时间" : "名称";
    el.sort.dataset.sort = mode;
    el.sort.title = `排序：${label}（点击切换）`;
    el.sort.setAttribute("aria-label", `排序：${label}，点击切换排序`);
  }

  return {
    el,
    renderConditions,
    setSortLabel,
    renderMarkBar,
    setNotice,
    setAutoAdvance,
    setCompareVisible,
    renderCompare,
    condLabel,
  };
}
