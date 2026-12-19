// V3-15 · 人像精修控制器：按稳定条目 ID 管理逐人肤质/肤色/光影与快速精修草稿。
// 只持有候选段与草稿；共享修订与预览由页面负责。导入无 DOM/IPC 副作用。

import {
  acceptsSuggestion,
  candidateLabel,
  syncCandidateRepairs,
} from "./blemish_candidates.js";
import { makeSegment, segmentPatch } from "./sampled_repair_tools.js";

export function cloneSegment(segment) {
  return segment ? JSON.parse(JSON.stringify(segment)) : null;
}

export function findEntry(segment, entryId) {
  return segment?.entries?.find((entry) => entry.entry_id === entryId) ?? null;
}

export function emptyEntry(entryId, personObjectId) {
  return {
    entry_id: entryId,
    person_object_id: personObjectId,
    enabled: true,
    texture_enabled: true,
    tone_enabled: true,
    light_enabled: true,
    texture: { smooth: 0 },
    tone: { even: 0, reduce_red: 0, cool_warm: 0, neck: 0 },
    light: { under_eye: 0, shine: 0, fine_light: 0 },
    restore_strokes: [],
  };
}

// 快速精修：只为尚未调整的适用项给轻量值；已有手调、保护与其他人不覆盖。
export function quickRefineValue(entry, group, key, value) {
  const current = entry?.[group]?.[key];
  if (typeof current === "number" && current !== 0) return current; // 已有手调保留
  return value;
}

export function draftQuickRefine(entry) {
  const draft = JSON.parse(JSON.stringify(entry));
  draft.texture.smooth = quickRefineValue(entry, "texture", "smooth", 0.25);
  draft.tone.reduce_red = quickRefineValue(entry, "tone", "reduce_red", 0.15);
  draft.light.under_eye = quickRefineValue(entry, "light", "under_eye", 0.2);
  draft.light.shine = quickRefineValue(entry, "light", "shine", 0.15);
  return draft;
}

/// 对照组切换：点同一组再点即取消；返回下一组（空串=不旁路）。
export function nextCompareGroup(current, group) {
  return current === group ? "" : group;
}

export function createPortraitController({
  document: doc,
  invoke,
  readContext,
  status,
  clearError,
  fail,
  applyRevision,
  requestPreview,
  refreshStatus,
  drawOverlay,
  applyPatches,
  readSampledItems,
  setPortraitCompare,
  setFull100,
  readPortraitCompare,
}) {
  const el = {
    controls: doc.getElementById("portrait-controls"),
    entries: doc.getElementById("portrait-entries"),
    smooth: doc.getElementById("portrait-smooth"),
    smoothOut: doc.getElementById("portrait-smooth-out"),
    warm: doc.getElementById("portrait-warm"),
    warmOut: doc.getElementById("portrait-warm-out"),
    red: doc.getElementById("portrait-red"),
    redOut: doc.getElementById("portrait-red-out"),
    even: doc.getElementById("portrait-even"),
    evenOut: doc.getElementById("portrait-even-out"),
    neck: doc.getElementById("portrait-neck"),
    neckOut: doc.getElementById("portrait-neck-out"),
    underEye: doc.getElementById("portrait-under-eye"),
    underEyeOut: doc.getElementById("portrait-under-eye-out"),
    shine: doc.getElementById("portrait-shine"),
    shineOut: doc.getElementById("portrait-shine-out"),
    detail: doc.getElementById("portrait-detail"),
    detailOut: doc.getElementById("portrait-detail-out"),
    toggle: doc.getElementById("portrait-toggle"),
    quick: doc.getElementById("portrait-quick"),
    quickApply: doc.getElementById("portrait-quick-apply"),
    quickCancel: doc.getElementById("portrait-quick-cancel"),
    resetTexture: doc.getElementById("portrait-reset-texture"),
    resetTone: doc.getElementById("portrait-reset-tone"),
    resetLight: doc.getElementById("portrait-reset-light"),
    status: doc.getElementById("portrait-status"),
    blemishDetect: doc.getElementById("portrait-blemish-detect"),
    blemishStatus: doc.getElementById("portrait-blemish-status"),
    blemishList: doc.getElementById("portrait-blemish-list"),
    view100: doc.getElementById("portrait-view-100"),
    compareTexture: doc.getElementById("portrait-compare-texture"),
    compareTone: doc.getElementById("portrait-compare-tone"),
    compareLight: doc.getElementById("portrait-compare-light"),
    compareAll: doc.getElementById("portrait-compare-all"),
  };

  let segment = null;
  let selectedId = null;
  let quickDraft = null;
  let busy = false;
  // 2.7：一次连续拖动的手势；草稿按令牌隔离，迟到回执/切人不写旧目标。
  let gesture = null;
  let pendingDraft = Promise.resolve();
  // 瑕疵候选：绑定条目/源/修订/激活；切人切图后旧候选整批失效。
  let blemishSuggest = null;
  let blemishSelected = new Set();

  function context() {
    return readContext();
  }

  function currentEntry() {
    return findEntry(segment, selectedId);
  }

  function shownEntry() {
    return quickDraft && quickDraft.entry_id === selectedId ? quickDraft : currentEntry();
  }

  const sliderMap = [
    ["smooth", "texture", "smooth", "smoothOut", 2],
    ["warm", "tone", "cool_warm", "warmOut", 2],
    ["red", "tone", "reduce_red", "redOut", 2],
    ["even", "tone", "even", "evenOut", 2],
    ["neck", "tone", "neck", "neckOut", 2],
    ["underEye", "light", "under_eye", "underEyeOut", 2],
    ["shine", "light", "shine", "shineOut", 2],
    ["detail", "light", "fine_light", "detailOut", 2],
  ];

  function readSliders() {
    const values = {};
    for (const [elKey, group, key] of sliderMap) {
      values[group] = values[group] ?? {};
      values[group][key] = Number(el[elKey].value);
    }
    return values;
  }

  function syncSliders() {
    const entry = shownEntry();
    for (const [elKey, group, key, outKey, digits] of sliderMap) {
      const value = entry?.[group]?.[key] ?? 0;
      if (doc.activeElement !== el[elKey]) el[elKey].value = String(value);
      if (el[outKey]) el[outKey].textContent = Number(value).toFixed(digits);
    }
    if (el.toggle) el.toggle.textContent = entry?.enabled === false ? "启用" : "停用";
    if (el.quickApply) el.quickApply.disabled = !quickDraft;
    if (el.quickCancel) el.quickCancel.disabled = !quickDraft;
  }

  function syncEntryList() {
    if (!el.entries) return;
    const entries = segment?.entries ?? [];
    el.entries.replaceChildren(
      ...entries.map((entry, index) => {
        const button = doc.createElement("button");
        button.type = "button";
        button.textContent = `人物 ${index + 1}${entry.enabled === false ? "（停用）" : ""}`;
        button.dataset.active = entry.entry_id === selectedId ? "1" : "0";
        button.addEventListener("click", () => {
          if (quickDraft) cancelQuick();
          void cancelDragGesture();
          clearBlemishes();
          selectedId = entry.entry_id;
          syncEntryList();
          syncSliders();
          drawOverlay?.();
        });
        return button;
      }),
    );
  }

  function syncFromDocument() {
    const docSegment = context().portraitSegment ?? null;
    const next = cloneSegment(docSegment);
    if (next && findEntry(next, selectedId)) {
      segment = next;
    } else if (next && next.entries.length) {
      segment = next;
      selectedId = next.entries[0].entry_id;
    } else {
      segment = null;
      selectedId = null;
    }
    quickDraft = null;
    clearBlemishes();
    syncEntryList();
    syncSliders();
  }

  function clearBlemishes() {
    blemishSuggest = null;
    blemishSelected = new Set();
    if (el.blemishList) el.blemishList.replaceChildren();
    if (el.blemishStatus) el.blemishStatus.textContent = "";
  }

  function blemishBinding() {
    const ctx = context();
    return {
      entryId: selectedId,
      sourceHex: ctx.sourceHex ?? "",
      revision: ctx.revision ?? ctx.baselineRevision ?? 0,
      activation: ctx.activationId,
    };
  }

  function renderBlemishes() {
    if (!el.blemishList) return;
    if (!blemishSuggest) {
      el.blemishList.replaceChildren();
      return;
    }
    const rows = blemishSuggest.candidates.map((candidate, index) => {
      const row = doc.createElement("label");
      const check = doc.createElement("input");
      check.type = "checkbox";
      check.checked = blemishSelected.has(candidate.id);
      check.addEventListener("change", () => {
        if (check.checked) blemishSelected.add(candidate.id);
        else blemishSelected.delete(candidate.id);
        renderBlemishes();
        void commitBlemishSelection();
      });
      row.appendChild(check);
      const text = doc.createElement("span");
      text.textContent = candidateLabel(candidate, index, blemishSelected.has(candidate.id));
      row.appendChild(text);
      return row;
    });
    el.blemishList.replaceChildren(...rows);
    if (el.blemishStatus) {
      el.blemishStatus.textContent = blemishSuggest.candidates.length
        ? `检出 ${blemishSuggest.candidates.length} 处，默认未勾选`
        : "未检出候选，可手动点修";
    }
  }

  async function detectBlemishes() {
    if (!selectedId || busy) return;
    const activation = context().activationId;
    try {
      const wire = await invoke("prod_portrait_blemish_suggest", {
        req: { entryId: selectedId, activation },
      });
      if (activation !== context().activationId || selectedId !== wire?.entry_id) return;
      // 迟到判定：源、修订、激活、条目任一不符即丢弃。
      if (
        !acceptsSuggestion(wire, {
          entryId: selectedId,
          sourceHex: context().sourceHex ?? wire.source_hex,
          revision: context().revision ?? context().baselineRevision ?? wire.revision,
          activation,
        })
      ) {
        return;
      }
      blemishSuggest = wire;
      blemishSelected = new Set();
      renderBlemishes();
      status("瑕疵候选已就绪，逐处勾选后才会取样修复");
    } catch (error) {
      if (activation === context().activationId) fail(error?.message || String(error));
    }
  }

  async function commitBlemishSelection() {
    if (!blemishSuggest || !applyPatches || !readSampledItems) return;
    const items = syncCandidateRepairs(readSampledItems(), blemishSuggest, blemishSelected);
    await applyPatches([segmentPatch(makeSegment(items))], { commit: true });
    requestPreview?.();
  }

  async function commit(next, note) {
    if (busy) return;
    const activation = context().activationId;
    busy = true;
    try {
      const out = await invoke("prod_portrait_apply", { req: { segment: next, activation } });
      if (applyRevision?.(out, activation) === false) return;
      status(note || "人像精修已更新");
      clearError();
      refreshStatus?.();
      requestPreview?.();
      syncFromDocument();
    } catch (error) {
      if (activation === context().activationId) fail(error?.message || String(error));
    } finally {
      busy = false;
      drawOverlay?.();
    }
  }

  function withCurrent(mutate, note) {
    if (!segment || !selectedId || busy) return;
    const next = cloneSegment(segment);
    const entry = findEntry(next, selectedId);
    if (!entry) return;
    mutate(entry);
    void commit(next, note);
  }

  // 2.7：拖动滑杆时开手势并把整段末值写进草稿，照片在拖动中连续反馈；
  // 松手（change）才提交一步。切人/切图时取消未完成手势。
  async function beginDragGesture() {
    if (gesture) return gesture;
    const token = await invoke("prod_portrait_gesture_begin");
    gesture = { session: token.session, gesture: token.gesture };
    return gesture;
  }

  function gestureTokenReq() {
    return gesture ? { token: { session: gesture.session, gesture: gesture.gesture } } : null;
  }

  function draftFromSliders() {
    if (!segment || !selectedId) return null;
    const next = cloneSegment(segment);
    const entry = findEntry(next, selectedId);
    if (!entry) return null;
    const values = readSliders();
    Object.assign(entry.texture, values.texture);
    Object.assign(entry.tone, values.tone);
    Object.assign(entry.light, values.light);
    return next;
  }

  function onSliderInput() {
    const next = draftFromSliders();
    if (!next) return;
    pendingDraft = pendingDraft.then(async () => {
      try {
        await beginDragGesture();
        await invoke("prod_portrait_gesture_draft", {
          req: { ...gestureTokenReq(), segment: next, activation: context().activationId },
        });
        requestPreview?.();
      } catch (error) {
        if (context().activationId === undefined) return;
        fail(error?.message || String(error));
      }
    });
  }

  async function onSliderChange() {
    if (!gesture) return;
    try {
      await pendingDraft; // 先等最后一次草稿落地，避免旧草稿被提交。
      const out = await invoke("prod_portrait_gesture_commit", { req: gestureTokenReq() });
      gesture = null;
      if (applyRevision?.(out, context().activationId) === false) return;
      status("人像参数已更新");
      clearError();
      refreshStatus?.();
      requestPreview?.();
      syncFromDocument();
    } catch (error) {
      gesture = null;
      fail(error?.message || String(error));
    }
  }

  async function cancelDragGesture() {
    if (!gesture) return;
    const req = gestureTokenReq();
    gesture = null;
    await pendingDraft;
    try { await invoke("prod_portrait_gesture_cancel", { req }); } catch { /* 切图后令牌可能已失效 */ }
  }

  function quickRefine() {
    const entry = currentEntry();
    if (!entry || busy) return;
    quickDraft = draftQuickRefine(entry);
    const values = quickDraft;
    for (const [elKey, group, key, outKey] of sliderMap) {
      el[elKey].value = String(values[group][key]);
      el[outKey].textContent = Number(values[group][key]).toFixed(2);
    }
    if (el.quickApply) el.quickApply.disabled = false;
    if (el.quickCancel) el.quickCancel.disabled = false;
    status("快速精修草稿：确认后记一步，可继续逐项微调。");
  }

  function cancelQuick() {
    quickDraft = null;
    syncSliders();
    status("已取消快速精修草稿。");
  }

  function confirmQuick() {
    if (!quickDraft || !segment) return;
    const next = cloneSegment(segment);
    const target = findEntry(next, selectedId);
    if (!target) return;
    Object.assign(target.texture, quickDraft.texture);
    Object.assign(target.tone, quickDraft.tone);
    Object.assign(target.light, quickDraft.light);
    quickDraft = null;
    void commit(next, "已采用快速精修");
  }

  function resetGroup(group) {
    const key = { texture: "texture", tone: "tone", light: "light" }[group];
    withCurrent((entry) => {
      entry[key] = emptyEntry(entry.entry_id, entry.person_object_id)[key];
    }, `已复位${group === "texture" ? "肤质" : group === "tone" ? "肤色" : "光影"}`);
  }

  // 2.7：input 期间草稿+连续出帧，change 松手提交末值一步。
  for (const [elKey, , , outKey] of sliderMap) {
    el[elKey]?.addEventListener("input", () => {
      if (el[outKey]) el[outKey].textContent = Number(el[elKey].value).toFixed(2);
      onSliderInput();
    });
    el[elKey]?.addEventListener("change", () => { void onSliderChange(); });
  }
  el.toggle?.addEventListener("click", () => {
    withCurrent((entry) => { entry.enabled = entry.enabled === false; }, "人像条目已切换");
  });
  el.quick?.addEventListener("click", quickRefine);
  el.quickApply?.addEventListener("click", confirmQuick);
  el.quickCancel?.addEventListener("click", cancelQuick);
  el.resetTexture?.addEventListener("click", () => resetGroup("texture"));
  el.resetTone?.addEventListener("click", () => resetGroup("tone"));
  el.resetLight?.addEventListener("click", () => resetGroup("light"));
  el.blemishDetect?.addEventListener("click", () => { void detectBlemishes(); });

  // 单项/整人前后对照：临时旁路对应组，不改档库、不进历史；原尺寸检查复用 100% 视图。
  function toggleCompare(group) {
    const next = nextCompareGroup(readPortraitCompare?.() ?? "", group);
    setPortraitCompare?.(next);
    syncCompareButtons();
  }
  function syncCompareButtons() {
    const active = readPortraitCompare?.() ?? "";
    const pairs = [
      [el.compareTexture, "texture"],
      [el.compareTone, "tone"],
      [el.compareLight, "light"],
      [el.compareAll, "all"],
    ];
    for (const [button, group] of pairs) {
      if (!button) continue;
      const on = active === group;
      button.dataset.active = on ? "1" : "0";
      button.setAttribute?.("aria-pressed", String(on));
    }
  }
  el.view100?.addEventListener("click", () => setFull100?.());
  el.compareTexture?.addEventListener("click", () => toggleCompare("texture"));
  el.compareTone?.addEventListener("click", () => toggleCompare("tone"));
  el.compareLight?.addEventListener("click", () => toggleCompare("light"));
  el.compareAll?.addEventListener("click", () => toggleCompare("all"));

  function setVisible(visible) {
    if (!el.controls) return;
    el.controls.hidden = !visible;
    if (visible) {
      syncFromDocument();
      syncCompareButtons();
    } else {
      quickDraft = null;
      clearBlemishes();
      if (readPortraitCompare?.()) setPortraitCompare?.("");
      void cancelDragGesture();
    }
  }

  // 构造期不读 context：页面的 current() 在控制器装配之后才声明（TDZ）。
  // 面板首次 setVisible(true) 时再 syncFromDocument。
  syncSliders();
  return {
    setVisible,
    syncFromDocument,
    hasEntry: () => Boolean(currentEntry()),
    selectedId: () => selectedId,
    quickDraft: () => quickDraft,
  };
}
