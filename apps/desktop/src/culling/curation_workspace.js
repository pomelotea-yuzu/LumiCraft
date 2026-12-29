import {
  activeConditions,
  clearConditions,
  createCurationQuery,
  matchedMembers,
  removeCondition,
  runCurationQuery,
  toggleFacet,
} from "./curation_query.js";
import {
  MARK_LABEL,
  flagOf,
  sourceSignature,
} from "./mark_controller.js";
import { createMarkCoordinator } from "./mark_coordinator.js";
import {
  buildAdvanceContext,
  loadAutoAdvance,
  queryKeyOf,
  resolveAdvance,
  resolveUndoFocus,
  saveAutoAdvance,
} from "./auto_advance.js";
import {
  applyFraming,
  closeCompare,
  createCompareState,
  activeSlotId,
  requestTargets,
  rotateCandidate,
  setActiveSlot,
  setLinked,
  stepCandidate,
  toggleReference,
} from "./curation_compare.js";
import {
  classifyCullingKey,
  gridFocusStep,
  setMarkKeys,
  singleReviewStep,
} from "./culling_keys.js";
import { loadMarkKeys } from "./mark_keys.js";
import {
  applySaveReceipt,
  contentSignature,
  createSetState,
  discardDraft,
  focusMember,
  isDirty,
  moveMember,
  moveMemberBy,
  moveToAdjacentPage,
  moveToEdge,
  pageCount,
  pageForMember,
  pageSize,
  currentPageMembers,
  removeMember,
  replaceMember,
  addMemberFromCandidate,
  setLayout,
  setMemberVariant,
  setPreviewMode,
  setPreviewCenter,
  stepPage,
  wireLayout,
  wireMembers,
} from "./photo_set_state.js";
import { chooseCreateSide, buildCreatePlan, defaultCreateScope, sideLabelOf } from "./photo_set_create.js";
import { createPhotoSetPreviewLoader, decodePreviewReply } from "./photo_set_preview_loader.js";
import { createPhotoSetView } from "./photo_set_view.js";
import { createCurationPanel } from "./curation_panel.js";
import {
  adoptAuthorized,
  adoptPage,
  adoptStart,
  adoptStatus,
  anyCheck,
  checksFromFlags,
  toggleIgnored,
  createCullingState,
  defaultCullingScope,
  hideSuggestions,
  isIgnored,
  markStarted,
  markStopped,
  reasonFor,
  REASON_TEXT,
  STATE_TEXT,
} from "./culling_controller.js";
import { createCullingView } from "./culling_view.js";
import { buildReviewCandidates, faceBoxOverlay } from "./culling_review.js";
import { formatOfName, projectCurationEntries } from "./curation_projection.js";
import { resolvePairConfirm } from "./pair_confirm.js";
import { createPairConfirmDialog } from "./pair_confirm_dialog.js";
import { compareShortageText, resolveCompareCandidates } from "./compare_candidates.js";

export function createCurationWorkspace({
  document, window, invoke, openTopLayer, closeTopLayer, readWorkspace,
  readPairs, readGridOpen, readActivation, view, tasks,
  setGridOpen, openModels, adoptOpened, adoptVariantReceipt, openNamedSetSync, openNamedSetExport,
  openExportResult, mayLeave, status, fail,
  refreshPairs, onQueryChange, onContinueFromCompare, layoutBridge,
}) {
  const state = {
    // C28：辅助选片只读状态（建议、意图、视图版本），与编辑/出片状态分离。
    culling: createCullingState(),
    // V3-13/2.1：辅助选片范围（selected/result），null 表示按勾选情况取默认。
    cullingScope: null,
    cullingRequest: null,
    selectedPairCards: new Set(),
    expandedPairs: new Set(),
    // V3-13/3.5：从提示进入比较前的锚点，退出后按原位置返回。
    cullingReviewAnchor: null,
    // V3-06：选片查询 / 多图比较 / 组图
    curationQuery: createCurationQuery(),
    curationResult: { visible: [], resultRevision: "" },
    curationMeta: { devices: {}, times: {}, edited: {}, pending: 0 },
    multiCompare: createCompareState([]),
    compareReturn: null,
    photoSet: createSetState(null),
    returnToSet: null,
    photoSetOpen: false,
    photoSetSaving: false,
    photoSetPreparing: null,
    photoSetNote: "",
    photoSetCreateScope: null,
    photoSetCreateChoices: {},
    lastExportBatchId: null,
    photoSetCreateNote: "",
    photoSetCreateBusy: false,
    photoSetVersions: null,
    photoSetInspect: null,
    photoSetInspectMeta: null,
    photoSetPreviewStates: {},
    photoSetOriginalChoice: null,
    photoSetLayoutPlan: null,
    photoSetLayoutTarget: null,
    photoSetLayoutAnchor: null,
    photoSetDeleteOpen: false,
    photoSetLeave: null,
    photoSetConflict: false,
    photoSetConflictDetail: null,
  };

  // V4-04/1.5：标记读写统一由严格 TS 协调器持有（单张、批量、撤回、确认共用）。
  const prefStorage = (() => {
    try {
      return window?.localStorage ?? null;
    } catch {
      return null;
    }
  })();
  // V4-04/2.3：打标后自动前进默认开启，本机偏好保存；记录上次自动前进落点供撤回回退焦点。
  let autoAdvance = loadAutoAdvance(prefStorage);
  // FIX11：启动时载入自定义打标键（未设置时使用默认 1/2/X/D）。
  setMarkKeys(loadMarkKeys(prefStorage));
  let lastAdvance = null;

  const markCoordinator = createMarkCoordinator({
    invoke,
    readSource: () => {
      const ws = readWorkspace();
      return ws?.workspaceId
        ? { workspaceId: ws.workspaceId, bindingGeneration: ws.bindingGeneration ?? 0 }
        : null;
    },
    readEntries: () => curationEntriesProjection(),
    readQuery: () => state.curationQuery,
    readVisibleEntryIds: () => state.curationResult.visible.map((entry) => entry.photoId),
    readSelection: () => batchSelection(),
    readSignature: () => {
      const ws = readWorkspace();
      return sourceSignature({
        sourceId: ws?.workspaceId ?? "",
        queryKey: state.curationResult.resultRevision,
        focusId: ws?.currentId ?? null,
      });
    },
    onBusy: () => { updateMarkBar(); },
    onNotice: (text) => {
      if (text !== null) curationPanel.setNotice(text);
      else updateMarkBar();
    },
    onState: () => {
      refreshCurationQuery();
      if (readGridOpen()) {
        view().syncCards?.();
      } else {
        // 修图照片带跟随标记状态重绘（读取中/失败/精选/全部）。
        view().render?.();
        void view().refreshThumbs?.();
      }
      if (state.multiCompare.open) renderMultiCompare();
    },
  });

  // C28 · 辅助选片：纯状态 + 薄 DOM 投影。所有 invoke 都带工作区身份与意图，
  // 建议按原意图、视图与结果版本接纳；不重建网格、不改星标/勾选/筛选。
  const cullingView = createCullingView({
    document,
    readWorkspace: () => ({ ...readWorkspace(), starred: readWorkspace().stars }),
    readResultIds: (id) => {
      const entry = state.curationResult?.visible?.find((entry) => entry.photoId === id);
      return entry ? matchedMembers(entry, state.curationQuery).map((member) => member.photoId) : [];
    },
    readFilter: () => (document.getElementById("grid-filter")?.getAttribute("aria-pressed") === "true" ? "starred" : "all"),
    onOpen: () => {
      refreshCullingScopeNote();
      state.culling = { ...state.culling, visible: true };
      cullingView.sync(state.culling);
      void cullingFetchVisible(true);
    },
    onStart: () => { void cullingRun(false); },
    onStop: () => { void cullingStop(); },
    onRefresh: () => { void cullingRun(true); },
    onRetry: () => { void cullingRun(true, true); },
    onHide: () => {
      state.culling = hideSuggestions(state.culling);
      cullingView.sync(state.culling);
    },

    onScope: (scope) => {
      state.cullingScope = scope;
      refreshCullingScopeNote();
    },
    onReview: (photoId, item) => { void reviewFromSuggestion(photoId, item); },
    onModels: () => openModels(),
    onToggleIgnore: (photoId, suggestion) => {
      state.culling = toggleIgnored(state.culling, photoId, suggestion);
      cullingView.project(state.culling);
    },
  });

  /** V4-07/2.8：把本轮检查理由整理成复核视图可读的简短中文说明。 */
  function reviewReasonText(photoId, item) {
    if (!item) return null;
    const suggestions = (item.suggestions ?? []).filter((s) => !isIgnored(state.culling, photoId, s));
    const group = { ...readWorkspace(), starred: readWorkspace()?.stars };
    const filter = document.getElementById("grid-filter")?.getAttribute("aria-pressed") === "true" ? "starred" : "all";
    const info = reasonFor({ ...item, suggestions }, group, filter);
    const undecidable = (item.states || []).filter(([, s]) =>
      s === "undecidable" || s === "unavailable" || s === "failed");
    const stateText = undecidable.map(([, s]) => STATE_TEXT[s] || s).join("、");
    const parts = [info.text, stateText].filter(Boolean);
    if (parts.length) return parts.join("；");
    const first = suggestions[0]?.kind;
    return first ? REASON_TEXT[suggestions[0]?.reason] || first : null;
  }

  /**
   * V3-13/3.5 · V4-07/2.8：从相似提示进入统一比较或单张复核。
   * 候选来自该照片的直接命中，按浏览顺序，跳过被筛选隐藏的对端；
   * 保留发起提示作为返回焦点，并带上本轮检查理由与检查轮次。
   */
  async function reviewFromSuggestion(photoId, item) {
    const plan = buildReviewCandidates(photoId, item, cullingResultIds());
    const ret = captureCompareReturn();
    state.compareReturn = { ...ret, anchor: photoId, anchorIndex: Math.max(0, ret.anchorIndex) };
    state.cullingReviewAnchor = photoId;
    clearCompareFrames();
    const candidates = [photoId, ...plan.candidates];
    state.multiCompare = { ...createCompareState(candidates, Math.min(4, candidates.length)),
      reference: 0, reviewRun: state.culling.runId,
      reviewReason: reviewReasonText(photoId, item) };
    curationPanel.setCompareVisible(true);
    renderMultiCompare();
    document.getElementById("multi-compare-close").focus({ preventScroll: true });
    const hiddenNote = plan.hiddenCount ? ` · ${plan.hiddenCount} 个候选已被筛选隐藏` : "";
    status(plan.single ? `单张复核${hiddenNote}` : `从相似提示比较 ${plan.candidates.length + 1} 张${hiddenNote}`);
  }

  /** V3-13/2.1：按当前查询与勾选刷新辅助选片范围说明（只读投影）。 */
  function refreshCullingScopeNote() {
    const ws = readWorkspace();
    if (!ws?.workspaceId) return;
    const scope = state.cullingScope ?? defaultCullingScope(ws.selected.length + state.selectedPairCards.size);
    const info = currentCullingScope(scope);
    cullingView.setScope(scope, info);
  }

  function currentCullingScope(scope) {
    const entries = state.curationResult?.visible ?? [];
    const selected = new Set(readWorkspace()?.selected ?? []);
    const pairCards = state.selectedPairCards;
    const all = [];
    const chosen = [];
    const visible = new Set();
    for (const entry of entries) {
      const matches = matchedMembers(entry, state.curationQuery);
      const preferred = matches.find((member) => member.format === "jpeg") ?? matches[0];
      if (!preferred) continue;
      all.push(preferred.photoId);
      const sides = matches.filter((member) => selected.has(member.photoId));
      if (sides.length) chosen.push(...sides.map((member) => member.photoId));
      if (pairCards.has(entry.photoId) && entry.members.length > 1 && sides.length === 0) {
        chosen.push(preferred.photoId);
      }
      for (const member of matches) visible.add(member.photoId);
      if (pairCards.has(entry.photoId) && entry.members.length > 1) visible.add(entry.photoId);
    }
    const memberIds = [...new Set(scope === "selected" ? chosen : all)];
    return { memberIds, count: memberIds.length, selectedCount: chosen.length, resultCount: all.length,
      hiddenSelectedCount: [...selected].filter((id) => !visible.has(id)).length };
  }

  function cullingResultIds() {
    return (state.curationResult?.visible ?? []).flatMap((entry) =>
      matchedMembers(entry, state.curationQuery).map((member) => member.photoId));
  }

  function cullingReset() {
    if (state.culling.runId !== null) tasks().dropAux("culling", state.culling.runId);
    if (state.multiCompare.open) exitMultiCompare();
    state.cullingRequest = null;
    state.culling = createCullingState();
    state.cullingScope = null;
    cullingView.setActive(false);
    cullingView.sync(state.culling);
    cullingView.setScope(null, null);
  }

  // 网格重建（打星/筛选/切图）后把建议重新投影到新卡片；不改焦点、滚动或网格状态。
  if (cullingView.el?.gridSlot && typeof MutationObserver !== "undefined") {
    let reprojecting = false;
    new MutationObserver(() => {
      if (reprojecting) return;
      reprojecting = true;
      queueMicrotask(() => {
        cullingView.project(state.culling);
        reprojecting = false;
      });
    }).observe(cullingView.el.gridSlot, { childList: true });
  }

  /** 单张四态标记：photo_id 交给服务解析绑定，保证与批量/撤回同事务同语义。 */
  async function markOnePhoto(photoId, flag, seen = null, { allowAdvance = true } = {}) {
    const ws = readWorkspace();
    if (!ws?.workspaceId) return null;
    const intent = allowAdvance ? captureAdvanceIntent(photoId) : null;
    const outcome = await markCoordinator.applySingle(photoId, flag, { advanceTo: null, seen });
    reportMarkOutcome(outcome);
    if (intent && outcome?.kind === "applied") {
      const resolved = resolveAdvance({
        enabled: autoAdvance,
        sameSource: currentSourceKey() === intent.sourceKey,
        sameView: currentBrowseView() === intent.view,
        queryUnchanged: queryKeyOf(state.curationQuery) === intent.queryKey,
        focusUnchanged: focusUnchangedFor(intent),
        applied: outcome.applied,
        context: intent,
        entriesAfter: state.curationResult.visible,
        orderAfter: state.curationResult.visible.map((e) => e.photoId),
      });
      if (resolved.moved) applyBrowseFocus(resolved.targetId);
      if (["successor", "stay", "anchor"].includes(resolved.reason)) {
        lastAdvance = {
          fromId: intent.markedId,
          toId: resolved.targetId,
          sourceKey: intent.sourceKey,
          queryKey: intent.queryKey,
        };
        if (resolved.reason === "stay") status("已标记；没有后继照片，停在当前项");
      } else {
        lastAdvance = null;
      }
    }
    return outcome;
  }

  // ---- V4-04/2.3：自动前进的提交前意图与落点判定 ----
  function currentSourceKey() {
    const ws = readWorkspace();
    return ws?.workspaceId ? `${ws.workspaceId}|${ws.bindingGeneration ?? 0}` : "";
  }

  function activeGridFocusId() {
    const active = document.activeElement;
    const card = active?.closest?.("[data-photo-card]");
    return card?.dataset.photoCard ?? null;
  }

  function currentBrowseView() {
    if (isSingleReview()) return "single-review";
    if (state.multiCompare.open) return "compare";
    return "grid";
  }

  function currentBrowseFocusId() {
    const view = currentBrowseView();
    if (view === "grid") return activeGridFocusId();
    return activeSlotId(state.multiCompare);
  }

  function captureAdvanceIntent(photoId) {
    if (!autoAdvance) return null;
    const view = currentBrowseView();
    if (view === "compare") return null;
    const ws = readWorkspace();
    if (!ws?.workspaceId) return null;
    const entries = curationEntriesProjection();
    const entry = entries.find((e) => e.photoId === photoId)
      ?? entries.find((e) => e.members.some((m) => m.photoId === photoId));
    // 同一已确认配对的展开两侧跳过共享标记已处理的那侧。
    const skipIds = entry?.pair
      ? [entry.pair.rawId, entry.pair.jpegId].filter(Boolean)
      : [photoId];
    const focusId = view === "single-review"
      ? activeSlotId(state.multiCompare)
      : (activeGridFocusId() ?? entry?.photoId ?? photoId);
    return buildAdvanceContext({
      sourceKey: currentSourceKey(),
      view,
      query: state.curationQuery,
      focusId,
      order: state.curationResult.visible.map((e) => e.photoId),
      markedId: entry?.photoId ?? photoId,
      skipIds,
    });
  }

  function focusUnchangedFor(context) {
    const view = currentBrowseView();
    if (view !== context.view) return false;
    if (view === "single-review") return activeSlotId(state.multiCompare) === context.focusId;
    const focused = activeGridFocusId();
    return focused === null || focused === context.focusId;
  }

  function applyBrowseFocus(targetId) {
    if (!targetId) return;
    if (isSingleReview()) {
      if (activeSlotId(state.multiCompare) === targetId) return;
      const anchor = state.cullingReviewAnchor;
      const ret = state.compareReturn;
      clearCompareFrames();
      // V4-07/2.8：导航到未检查项时清除旧检查身份、理由和眼部框。
      state.multiCompare = { ...createCompareState([targetId], 1), reviewRun: null, reviewReason: null };
      curationPanel.setCompareVisible(true);
      renderMultiCompare();
      state.cullingReviewAnchor = anchor;
      state.compareReturn = ret;
      return;
    }
    focusGridCard(targetId);
  }

  function reportMarkOutcome(outcome) {
    if (!outcome) return;
    if (outcome.kind === "failed" || outcome.kind === "conflict") fail(outcome.message);
    else status(outcome.message);
    if (outcome.kind === "blocked") curationPanel.setNotice(outcome.message);
    else updateMarkBar();
  }

  // ---- V3-06 · 筛选、标记、多图比较、组图 ----

  /** 把工作区条目投影成查询模块需要的轻量字段（V4-04/1.1 抽到 curation_projection.ts）。 */
  function curationEntriesProjection() {
    const marks = markCoordinator.currentMarks;
    return projectCurationEntries({
      workspace: readWorkspace(),
      flags: marks.flags ?? {},
      revisions: marks.revisions ?? {},
      confirmedPairs: marks.confirmedPairs ?? [],
      meta: state.curationMeta,
      pairView: readPairs(),
      expandedPairs: state.expandedPairs,
    });
  }

  /** 重新执行查询并把结果Revision投影到网格：隐藏不在结果中的卡片。 */
  function refreshCurationQuery({ redraw = true } = {}) {
    const previous = state.curationResult?.resultRevision;
    state.curationResult = runCurationQuery(curationEntriesProjection(), state.curationQuery);
    document.getElementById("culling-empty").hidden = state.curationResult.visible.length !== 0;
    if (readGridOpen() && redraw && previous !== state.curationResult.resultRevision) {
      const focusId = document.activeElement?.closest("[data-photo-card]")?.dataset.photoCard;
      view().render();
      if (focusId) {
        const slot = document.getElementById("grid-slot");
        const card = slot.querySelector(`.photo-card:not([hidden]) [data-open-photo="${CSS.escape(focusId)}"]`);
        const next = card ?? slot.querySelector(".photo-card:not([hidden]) [data-open-photo]")
          ?? document.getElementById("grid-enter-edit")
          ?? document.getElementById("grid-filter");
        next.focus({ preventScroll: Boolean(card) });
      }
      void view().refreshThumbs();
    }
    if (previous !== state.curationResult.resultRevision && cullingView.shown) void cullingFetchVisible();
    curationPanel.setSortLabel(state.curationQuery.sort);
    curationPanel.renderConditions(
      activeConditions(state.curationQuery),
      (cond) => {
        state.curationQuery = removeCondition(state.curationQuery, cond);
        refreshCurationQuery();
      },
    );
    updateMarkBar();
    if (previous !== state.curationResult.resultRevision) onQueryChange?.();
  }

  function selectedPhotoIds() {
    return new Set([...(readWorkspace()?.selected ?? []), ...state.selectedPairCards]);
  }

  function batchSelection() {
    return {
      files: new Set(readWorkspace()?.selected ?? []),
      pairCards: new Set(state.selectedPairCards),
    };
  }

  function updateMarkBar() {
    const plan = markCoordinator.planBatch();
    const snap = markCoordinator.snapshot();
    curationPanel.renderMarkBar({
      selectedCount: selectedPhotoIds().size,
      resultCount: state.curationResult.visible.length,
      targetCount: plan.targetCount,
      hiddenCount: plan.hidden.length,
      hiddenSharedCount: plan.hiddenShared.length,
      canUndo: snap.marks.canUndo === true,
      busy: snap.busy,
      readState: snap.readState,
      notice: snap.notice,
    });
    // V3-13/2.1：筛选/勾选变化后同步辅助选片范围说明（仅面板可见时）。
    if (cullingView.shown) refreshCullingScopeNote();
    return plan;
  }

  const curationPanel = createCurationPanel({
    document,
    invoke,
    readWorkspace: () => readWorkspace(),
    readGridOpen: () => readGridOpen(),
    onQueryChange: (change) => {
      if (change.clear) state.curationQuery = clearConditions(state.curationQuery);
      else if (change.toggle) {
        state.curationQuery = toggleFacet(state.curationQuery, change.toggle.dimension, change.toggle.value);
      } else if (change.toggleSort) {
        state.curationQuery = { ...state.curationQuery, sort: state.curationQuery.sort === "name" ? "time" : "name" };
      } else if (change.reverse !== undefined) {
        state.curationQuery = { ...state.curationQuery, reverse: change.reverse };
      } else if (change.search !== undefined) {
        state.curationQuery = { ...state.curationQuery, search: change.search };
      }
      refreshCurationQuery();
    },
    onMarkBatch: (flag) => { void batchMark(flag); },
    onUndoMarks: () => { void undoMarks(); },
    onRetryMarks: () => { void loadCurationMarks(); },
    onAutoAdvanceChange: (on) => {
      autoAdvance = on;
      saveAutoAdvance(prefStorage, on);
      status(on ? "已开启：单张改标后自动前进" : "已关闭：单张改标后停在当前项");
    },
    onEnterCompare: () => { void enterMultiCompare(); },
    onExitCompare: () => { void exitMultiCompare(); },
    onCompareFraming: (op) => { void applyCompareFraming(op); },
    onCompareAction: (action) => {
      if (action?.kind === "undo") void undoMarks();
    },
    onNotice: (text) => status(text),
  });
  curationPanel.setAutoAdvance?.(autoAdvance);

  let pairConfirm = null;
  const pairConfirmDialog = createPairConfirmDialog({ document, openTopLayer, closeTopLayer });

  /** V4-04/1.3：打开候选配对核对面板；候选已变化或已配对时只提示并刷新。 */
  function openPairConfirm(rawId, jpegId) {
    if (markCoordinator.snapshot().readState !== "ready") {
      const msg = "标记暂未读到，请先重试读取再进行配对确认";
      status(msg);
      curationPanel.setNotice(msg);
      return;
    }
    const entries = curationEntriesProjection();
    const rawEntry = entries.find((e) => e.photoId === rawId);
    const resolved = resolvePairConfirm(entries, rawId, jpegId, rawEntry?.suggestedPair ?? null);
    if (!resolved.ok) {
      status(resolved.reason === "already-paired"
        ? "这对照片已确认配对或关系已变化，已刷新最新标记与候选"
        : resolved.reason === "candidate-changed"
          ? "候选配对已变化，已刷新最新标记与候选"
          : "照片已不在当前清单中");
      void refreshMarksAndPairs();
      return;
    }
    pairConfirm = { rawId, jpegId, target: resolved.target };
    pairConfirmDialog.open(resolved.target, {
      onChoose: (flag) => { void confirmSharedPair(flag); },
      onCancel: () => { pairConfirm = null; },
    });
  }

  /** 显式提交配对确认：单独一项，不进入普通改标撤回记录；失败后刷新最新标记与候选。 */
  async function confirmSharedPair(flag) {
    const pending = pairConfirm;
    if (!pending) return;
    pairConfirm = null;
    pairConfirmDialog.close();
    lastAdvance = null;
    const outcome = await markCoordinator.confirmPair(
      { rawId: pending.rawId, jpegId: pending.jpegId },
      flag,
    );
    reportMarkOutcome(outcome);
    if (outcome.kind === "applied") {
      await refreshPairsSafe();
    } else {
      await refreshMarksAndPairs();
    }
  }

  async function refreshPairsSafe() {
    try {
      await refreshPairs?.();
    } catch {
      // 候选刷新失败不挡已确认结果。
    }
    refreshCurationQuery();
  }

  async function refreshMarksAndPairs() {
    await loadCurationMarks();
    await refreshPairsSafe();
  }

  /** 批量改标：计划、冻结可写范围与回执计数由标记协调器统一处理。 */
  async function batchMark(flag) {
    lastAdvance = null;
    const outcome = await markCoordinator.applyBatch(flag);
    reportMarkOutcome(outcome);
  }

  async function undoMarks() {
    const outcome = await markCoordinator.undo();
    if (outcome.kind === "undone" && lastAdvance) {
      // V4-04/2.3：仍在自动前进落点且原项已回结果时，把浏览焦点交还原项；用户已移走则保留其位置。
      const restore = resolveUndoFocus({
        lastAdvance,
        currentFocusId: currentBrowseFocusId(),
        currentSourceKey: currentSourceKey(),
        currentQueryKey: queryKeyOf(state.curationQuery),
        orderAfter: state.curationResult.visible.map((e) => e.photoId),
      });
      lastAdvance = null;
      if (restore) applyBrowseFocus(restore);
    } else if (outcome.kind === "undone" || outcome.kind === "conflict" || outcome.kind === "none") {
      lastAdvance = null;
    }
    if (outcome.kind === "failed" || outcome.kind === "conflict") fail(outcome.message);
    else status(outcome.message);
    updateMarkBar();
    return outcome;
  }

  // V4-04/2.2：只读单张复核（复用比较画面）保留自己的浏览焦点、前进意图与返回锚点。
  function isSingleReview() {
    return state.multiCompare.open && state.multiCompare.slotCount === 1;
  }

  function singleReviewLabel(photoId) {
    const entry = state.curationResult.visible.find((e) => e.photoId === photoId)
      ?? curationEntriesProjection().find((e) => e.photoId === photoId);
    const name = entry?.name ?? photoId;
    const label = MARK_LABEL[flagOf(markCoordinator.currentMarks, photoId)] ?? "未标记";
    return `${name} · ${label}`;
  }

  /** 从网格「查看大图」或复核入口进入只读单张复核。 */
  function openSingleReview(photoId, { anchor = null } = {}) {
    const exists = state.curationResult.visible.some((e) => e.photoId === photoId)
      || curationEntriesProjection().some((e) => e.photoId === photoId);
    if (!exists) return;
    const ret = captureCompareReturn();
    state.compareReturn = anchor ? { ...ret, anchor } : ret;
    state.cullingReviewAnchor = anchor ?? photoId;
    clearCompareFrames();
    state.multiCompare = { ...createCompareState([photoId], 1), reviewRun: null, reviewReason: null };
    curationPanel.setCompareVisible(true);
    renderMultiCompare();
    document.getElementById("multi-compare-close").focus({ preventScroll: true });
    status(`单张复核：${singleReviewLabel(photoId)}`);
  }

  /** 单张复核左右浏览：按当前结果排序，首尾停在当前项，保留返回锚点与检查身份隔离。 */
  function stepSingleReview(direction) {
    const current = activeSlotId(state.multiCompare);
    const ids = state.curationResult.visible.map((e) => e.photoId);
    const next = singleReviewStep(ids, current, direction);
    if (!next || next === current) return;
    const anchor = state.cullingReviewAnchor;
    const ret = state.compareReturn;
    clearCompareFrames();
    state.multiCompare = { ...createCompareState([next], 1), reviewRun: null, reviewReason: null };
    curationPanel.setCompareVisible(true);
    renderMultiCompare();
    state.cullingReviewAnchor = anchor;
    state.compareReturn = ret;
    status(`单张复核：${singleReviewLabel(next)}`);
  }

  /** V4-07/2.1：按当前查询与实际成员投影计算「比较所选」的范围与隐藏勾选。 */
  function comparePlan() {
    const ws = readWorkspace();
    return resolveCompareCandidates({
      entries: state.curationResult.visible,
      query: state.curationQuery,
      selectedFiles: new Set(ws?.selected ?? []),
      selectedPairCards: state.selectedPairCards,
    });
  }

  /** 进入比较前保存来源、查询顺序、可见锚点、滚动偏移与触发控件。 */
  function captureCompareReturn() {
    const ws = readWorkspace();
    const gridSlot = document.getElementById("grid-slot");
    const trigger = document.activeElement;
    const anchor = trigger?.closest?.("[data-photo-card]")?.dataset.photoCard
      ?? activeGridFocusId()
      ?? state.curationResult.visible[0]?.photoId
      ?? null;
    const anchorIndex = state.curationResult.visible.findIndex((entry) =>
      entry.photoId === anchor || (entry.members ?? []).some((member) => member.photoId === anchor));
    return {
      workspaceId: ws?.workspaceId ?? null,
      bindingGeneration: ws?.bindingGeneration ?? 0,
      scrollTop: gridSlot?.scrollTop ?? 0,
      anchor,
      anchorIndex: Math.max(0, anchorIndex),
      trigger: trigger && trigger !== document.body ? trigger : null,
    };
  }

  /** 从网格「比较所选」进入只读双图或多图比较（纯浏览，不建编辑会话）。 */
  async function enterMultiCompare() {
    const plan = comparePlan();
    if (plan.candidates.length < 2) {
      // 比较不足只在顶部提示条就地说明一次，不重复占用底部状态栏。
      curationPanel.setNotice(compareShortageText(plan));
      return;
    }
    const ret = captureCompareReturn();
    clearCompareFrames();
    state.compareReturn = ret;
    state.cullingReviewAnchor = null;
    const slots = Math.min(4, Math.max(2, plan.candidates.length));
    state.multiCompare = {
      ...createCompareState(plan.candidates, slots),
      reviewRun: null,
      reviewReason: null,
      selectionOpen: null,
    };
    curationPanel.setCompareVisible(true);
    renderMultiCompare();
    document.getElementById("multi-compare-close").focus({ preventScroll: true });
    status(`已比较 ${plan.candidates.length} 张 · 固定参考后可换候选`);
  }

  const compareFrames = new Map();
  const comparePending = new Map();
  let compareEpoch = 0;
  let compareSource = null;

  function clearCompareFrames() {
    compareEpoch += 1;
    compareSource = null;
    for (const frame of compareFrames.values()) if (frame.url) URL.revokeObjectURL(frame.url);
    compareFrames.clear();
    comparePending.clear();
  }

  function compareBounds() {
    const bounds = {};
    for (const [id, frame] of compareFrames) {
      bounds[id] = { originalAvailable: frame?.meta?.originalAvailable === true };
    }
    return bounds;
  }

  function compareCandidatesOf(index) {
    const occupied = new Set(state.multiCompare.slots.filter(Boolean));
    const out = [];
    const seen = new Set();
    for (const entry of state.curationResult.visible) {
      const matches = matchedMembers(entry, state.curationQuery);
      const preferred = matches.find((member) => member.primary) ?? matches[0];
      for (const member of [...(preferred ? [preferred] : []), ...matches]) {
        if (occupied.has(member.photoId) || seen.has(member.photoId)) continue;
        seen.add(member.photoId);
        out.push({ photoId: member.photoId, name: member.name });
      }
    }
    const _ = index;
    return out;
  }

  function renderMultiCompare() {
    const names = (id) => readWorkspace()?.entries?.find((e) => e.photoId === id)?.name ?? id;
    const sourceOf = (id) => formatOfName(names(id)) === "raw" ? "初始 RAW 显影" : "未编辑原片";
    curationPanel.renderCompare(state.multiCompare, {
      nameOf: names,
      sourceOf,
      formatOf: (id) => formatOfName(names(id)),
      frameOf: (id) => compareFrames.get(id) ?? null,
      flagOf: (id) => MARK_LABEL[flagOf(markCoordinator.currentMarks, id)] ?? "未标记",
      boxOf: (id) => state.multiCompare.framings[id]?.mode === "zoom" ? null
        : faceBoxOverlay(state.culling?.suggestions?.[id]),
      onToggleReference: (i) => {
        state.multiCompare = { ...toggleReference(state.multiCompare, i), selectionOpen: null };
        renderMultiCompare();
      },
      onRotate: (i, arg) => {
        const base = setActiveSlot(state.multiCompare, i);
        const next = typeof arg === "string"
          ? rotateCandidate(base, i, arg)
          : stepCandidate(base, arg);
        if (next !== base) {
          state.multiCompare = { ...next, selectionOpen: null };
          renderMultiCompare();
        }
      },
      onActivate: (i) => { state.multiCompare = setActiveSlot(state.multiCompare, i); renderMultiCompare(); },
      onMark: (id) => markComparedPhoto(id),
      onRetry: (id) => {
        const prev = compareFrames.get(id);
        if (prev?.url) URL.revokeObjectURL(prev.url);
        compareFrames.delete(id);
        renderMultiCompare();
      },
      onForceOriginal: (id) => { void loadCompareFrame(id, true); },
      onSelectCandidate: (i) => {
        state.multiCompare = {
          ...setActiveSlot(state.multiCompare, i),
          selectionOpen: state.multiCompare.selectionOpen === i ? null : i,
        };
        renderMultiCompare();
        document.querySelector(".compare-candidate-cancel")?.focus({ preventScroll: true });
      },
      onCancelSelect: () => {
        const slot = state.multiCompare.selectionOpen;
        state.multiCompare = { ...state.multiCompare, selectionOpen: null };
        renderMultiCompare();
        document.querySelector(`[data-compare-slot="${slot ?? 0}"] .compare-slot-prev`)
          ?.focus({ preventScroll: true });
      },
      onContinueEdit: async (i) => {
        const id = state.multiCompare.slots[i];
        if (!id) return;
        const ok = await onContinueFromCompare?.(id, compareFrames.get(id)?.meta ?? null);
        if (ok !== true) return;
        clearCompareFrames();
        state.multiCompare = closeCompare(state.multiCompare);
        state.compareReturn = null;
        state.cullingReviewAnchor = null;
        curationPanel.setCompareVisible(false);
      },
      candidatesOf: compareCandidatesOf,
      selectionOpen: state.multiCompare.selectionOpen,
      readNotice: () => state.multiCompare.notice ?? null,
      onPan: (i, cx, cy) => {
        state.multiCompare = applyFraming(
          setActiveSlot(state.multiCompare, i),
          { cx, cy },
          compareBounds(),
        );
        renderMultiCompare();
      },
      onOriginal: (i) => applyCompareFraming({ mode: "original", index: i }),
    });
    loadCompareFrames();
  }

  function markComparedPhoto(id, flag) {
    const frame = compareFrames.get(id);
    if (!frame?.sha) return;
    // 比较激活格改标不触发自动前进；保留当前侧供核对结果。
    void markOnePhoto(id, flag, [id, frame.sha], { allowAdvance: false });
  }

  /** 解包 `[4B JSON 长度 LE][JSON 元信息][PNG]`。 */
  function parseComparePacket(bytes) {
    const data = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
    const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
    if (data.byteLength < 4) return null;
    const len = view.getUint32(0, true);
    if (data.byteLength < 4 + len) return null;
    const meta = JSON.parse(new TextDecoder().decode(data.subarray(4, 4 + len)));
    return { meta, png: data.subarray(4 + len) };
  }

  async function loadCompareFrame(id, forceOriginal = false) {
    const ws = readWorkspace();
    if (!ws?.workspaceId || !state.multiCompare.open || comparePending.has(id)) return;
    const epoch = compareEpoch;
    const stateNow = state.multiCompare;
    const framing = stateNow.framings[id];
    const dpr = window.devicePixelRatio || 1;
    const slotIndex = stateNow.slots.indexOf(id);
    const box = document.querySelector(`[data-compare-slot="${slotIndex}"] .compare-slot-image`);
    const mode = framing?.mode === "original" ? "full100" : "fit";
    const width = Math.max(1, Math.round((box?.clientWidth || 560) * dpr));
    const height = Math.max(1, Math.round((box?.clientHeight || 320) * dpr));
    const key = JSON.stringify({ mode, cx: framing?.cx, cy: framing?.cy, width, height, forceOriginal,
      runId: stateNow.reviewRun ?? null });
    if (compareFrames.get(id)?.key === key) return;
    comparePending.set(id, key);
    const current = () => epoch === compareEpoch && state.multiCompare.open
      && readWorkspace()?.workspaceId === ws.workspaceId
      && readWorkspace()?.bindingGeneration === ws.bindingGeneration
      && state.multiCompare.slots.includes(id) && state.multiCompare.framings[id] === framing;
    try {
      const entry = readWorkspace()?.entries?.find((e) => e.photoId === id);
      const bytes = await invoke("prod_curation_compare_frame", { req: {
        workspaceId: ws.workspaceId,
        bindingGeneration: ws.bindingGeneration,
        photoId: id,
        expectedSha256: entry?.expectedBinding?.sha256 ?? null,
        expectedRunId: stateNow.reviewRun ?? null,
        variantId: null,
        revisionToken: null,
        mode,
        cx: framing?.cx ?? 0.5,
        cy: framing?.cy ?? 0.5,
        width,
        height,
        forceOriginal,
      } });
      if (!current()) return;
      const packet = parseComparePacket(bytes);
      if (!packet) throw new Error("比较画面回执不完整");
      const old = compareFrames.get(id)?.url;
      if (old) URL.revokeObjectURL(old);
      compareFrames.set(id, {
        key,
        sha: packet.meta.sha256,
        meta: packet.meta,
        original: mode === "full100" && packet.meta.originalAvailable === true,
        showFaceBox: Boolean(stateNow.reviewReason && mode !== "full100"),
        url: URL.createObjectURL(new Blob([packet.png], { type: "image/png" })),
      });
      state.multiCompare = { ...state.multiCompare, notice: null };
    } catch (error) {
      if (current()) {
        const old = compareFrames.get(id)?.url;
        if (old) URL.revokeObjectURL(old);
        const message = error?.message ?? String(error);
        compareFrames.set(id, {
          key,
          error: message,
          archiveBlocked: /compare\.archive|archive\./i.test(message),
        });
        if (!forceOriginal) void cullingFetchVisible();
      }
    } finally {
      if (comparePending.get(id) === key) comparePending.delete(id);
      if (epoch === compareEpoch && state.multiCompare.open) renderMultiCompare();
    }
  }

  function loadCompareFrames() {
    const ws = readWorkspace();
    if (!ws?.workspaceId || !state.multiCompare.open) return;
    const source = `${ws.workspaceId}|${ws.bindingGeneration ?? 0}`;
    if (compareSource !== null && compareSource !== source) {
      // 换来源或换绑：旧建议、旧复核帧与旧检查身份一律作废。
      clearCompareFrames();
      state.multiCompare = { ...state.multiCompare, reviewRun: null, reviewReason: null };
      state.cullingReviewAnchor = null;
    }
    compareSource = source;
    const slots = new Set(state.multiCompare.slots.filter(Boolean));
    for (const [id, frame] of compareFrames) {
      if (slots.has(id)) continue;
      if (frame.url) URL.revokeObjectURL(frame.url);
      compareFrames.delete(id);
    }
    for (const target of requestTargets(state.multiCompare)) {
      void loadCompareFrame(target.photoId);
    }
  }

  function exitMultiCompare() {
    const ret = state.compareReturn ?? (state.cullingReviewAnchor
      ? { anchor: state.cullingReviewAnchor, trigger: document.activeElement, scrollTop: null }
      : null);
    clearCompareFrames();
    state.multiCompare = closeCompare(state.multiCompare);
    state.cullingReviewAnchor = null;
    state.compareReturn = null;
    curationPanel.setCompareVisible(false);
    if (!ret || ret.workspaceId !== readWorkspace()?.workspaceId
      || ret.bindingGeneration !== (readWorkspace()?.bindingGeneration ?? 0)) return;
    const gridSlot = document.getElementById("grid-slot");
    const visible = state.curationResult.visible;
    let anchor = ret.anchor;
    if (anchor && !visible.some((entry) => entry.photoId === anchor
      || (entry.members ?? []).some((member) => member.photoId === anchor))) {
      // 改标使锚点离开结果时按原位置就近落到仍匹配的照片。
      anchor = visible[Math.min(ret.anchorIndex, visible.length - 1)]?.photoId ?? null;
    }
    const pair = anchor ? readPairs()?.anchorOf?.get(anchor) : null;
    const id = anchor && state.expandedPairs.has(pair) ? anchor : pair ?? anchor;
    const target = id ? gridSlot?.querySelector(`[data-open-photo="${CSS.escape(id)}"]`) : null;
    if (gridSlot && ret.scrollTop != null) gridSlot.scrollTop = ret.scrollTop;
    if (target) {
      target.focus({ preventScroll: true });
      target.scrollIntoView?.({ block: "nearest" });
    } else if (ret.trigger?.isConnected && ret.trigger !== document.body) {
      ret.trigger.focus({ preventScroll: true });
    } else if (visible.length) {
      document.getElementById("grid-filter")?.focus({ preventScroll: true });
    }
  }

  async function applyCompareFraming(op) {
    if (op.linked !== undefined) {
      state.multiCompare = setLinked(state.multiCompare, op.linked);
    } else if (op.mode === "fit") {
      state.multiCompare = applyFraming(state.multiCompare, { cx: 0.5, cy: 0.5, scale: 1 }, compareBounds());
    } else if (op.mode === "original") {
      const base = op.index !== undefined
        ? setActiveSlot(state.multiCompare, op.index)
        : state.multiCompare;
      const id = activeSlotId(base);
      const face = state.culling.suggestions[id]?.suggestions
        ?.find((suggestion) => suggestion.faceBox)?.faceBox;
      const center = face ? { cx: face[0] + face[2] / 2, cy: 1 - face[1] - face[3] / 2 } : {};
      state.multiCompare = applyFraming(base, { ...center, scale: 1, mode: "original" }, compareBounds());
    }
    renderMultiCompare();
  }

  document.getElementById("grid-view")?.addEventListener("keydown", (event) => {
    if (!state.multiCompare.open) return;
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      exitMultiCompare();
      return;
    }
    const intent = classifyCullingKey(event);
    if (!intent) return;
    if (isSingleReview()) {
      const reviewedId = activeSlotId(state.multiCompare);
      if (!reviewedId) return;
      if (intent.kind === "focus" && (intent.direction === "left" || intent.direction === "right")) {
        event.preventDefault();
        event.stopPropagation();
        stepSingleReview(intent.direction === "left" ? -1 : 1);
        return;
      }
      if (intent.kind === "mark") {
        event.preventDefault();
        event.stopPropagation();
        const frame = compareFrames.get(reviewedId);
        void markOnePhoto(reviewedId, intent.flag, frame?.sha ? [reviewedId, frame.sha] : null);
        return;
      }
      if (intent.kind === "undo") {
        event.preventDefault();
        event.stopPropagation();
        void undoMarks();
      }
      return;
    }
    // 多图比较：改标只作用于明确激活格；撤回与批量/单张同一入口。
    if (intent.kind === "mark") {
      const active = activeSlotId(state.multiCompare);
      if (!active) return;
      event.preventDefault();
      event.stopPropagation();
      markComparedPhoto(active, intent.flag);
    } else if (intent.kind === "undo") {
      event.preventDefault();
      event.stopPropagation();
      void undoMarks();
    }
  });

  // V4-04/2.2：网格方向键与 1/2/X/D、⌘Z（照片快捷键只作用于网格浏览区，输入控件自行处理）。
  const gridSlotEl = document.getElementById("grid-slot");
  function focusGridCard(photoId) {
    if (view().focusCard?.(photoId)) return;
    const target = gridSlotEl?.querySelector(`[data-photo-card="${CSS.escape(photoId)}"] [data-open-photo]`);
    if (!target) return;
    target.focus({ preventScroll: true });
    target.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  }
  gridSlotEl?.addEventListener("keydown", (event) => {
    if (state.multiCompare.open) return;
    const intent = classifyCullingKey(event);
    if (!intent) return;
    const card = event.target?.closest?.("[data-photo-card]");
    const focusedId = card?.dataset.photoCard ?? null;
    if (intent.kind === "mark") {
      if (!focusedId) return;
      event.preventDefault();
      event.stopPropagation();
      void markOnePhoto(focusedId, intent.flag);
      return;
    }
    if (intent.kind === "undo") {
      event.preventDefault();
      event.stopPropagation();
      void undoMarks();
      return;
    }
    if (intent.kind === "focus") {
      // V4-07/3.2：跨未挂载行导航按完整结果序列计算，再滚到目标行挂载。
      const ids = state.curationResult.visible.map((entry) => entry.photoId);
      if (!ids.length) return;
      const columns = view().gridColumns?.() ?? 1;
      const nextId = gridFocusStep(ids, focusedId, intent.direction, columns);
      if (!nextId) return;
      event.preventDefault();
      event.stopPropagation();
      if (nextId !== focusedId) focusGridCard(nextId);
    }
  });

  // ---- V4-09 命名组图：创建确认、编排与小屏预览 ----

  const PHOTO_DIALOG_EXTENSIONS = [
    "jpg", "jpeg", "png", "tif", "tiff", "heic", "webp", "avif",
    "nef", "cr2", "cr3", "arw", "raf", "dng", "orf", "rw2", "nrw",
  ];

  const photoSetPreviewLoader = createPhotoSetPreviewLoader({
    fetchFrame: async (payload) => decodePreviewReply(await invoke("prod_photo_set_preview_frame", { req: payload })),
    createObjectUrl: (bytes) => URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: "image/png" })),
    revokeObjectUrl: (url) => URL.revokeObjectURL(url),
    onState: (key, previewState) => {
      state.photoSetPreviewStates = { ...state.photoSetPreviewStates, [key]: previewState };
      if (key.startsWith("inspect:")) {
        const memberId = key.slice("inspect:".length);
        if (state.photoSetInspect?.memberId === memberId) {
          const meta = previewState.status === "ready" ? previewState.meta : null;
          state.photoSetInspectMeta = meta;
          const member = state.photoSet.members.find((m) => m.memberId === memberId);
          if (member && photoSetView) {
            photoSetView.updateInspect(buildPhotoSetInspectModel(member), previewState, meta, state.photoSet);
          }
        }
        return;
      }
      photoSetView?.applyPreviewState(key, previewState);
    },
    maxConcurrent: 2,
    maxCache: 48,
  });

  let photoSetView = null;

  function photoSetErrorCode(error) {
    return String(error?.message || error);
  }

  function photoSetVersionsModel(entry) {
    if (!entry) return null;
    return {
      memberId: entry.memberId,
      memberName: entry.memberName,
      variantId: entry.variantId,
      verified: entry.verified,
      reason: entry.reason,
      variants: entry.variants ?? [],
      loading: Boolean(entry.loading),
      note: entry.note ?? "",
    };
  }

  function buildPhotoSetInspectModel(member) {
    const ins = state.photoSetInspect;
    if (!ins || !member || ins.memberId !== member.memberId) return null;
    return {
      memberId: member.memberId,
      memberName: member.displayName,
      variantLabel: member.variantId ? `版本：${member.variantName || "未命名"}` : "原片",
      originalMode: Boolean(ins.originalMode),
      center: member.previewCenter,
      note: ins.note || "",
    };
  }

  function photoSetPreviewDescriptor(member, maxEdge, inspect = false) {
    const variantId = member.variantId ?? "";
    const token = member.variantToken || "";
    const sourceKey = member.candidateRef
      ? `ref:${member.candidateRef}`
      : `set:${state.photoSet.setId}:${member.memberId}:${member.sha256 || member.path}`;
    const payload = {
      ...(member.candidateRef
        ? { refId: member.candidateRef }
        : { setId: state.photoSet.setId, memberId: member.memberId }),
      variantId,
      ...(token ? { expectedRevisionToken: token } : {}),
      maxEdge,
    };
    return {
      key: inspect ? `inspect:${member.memberId}` : member.memberId,
      requestKey: `${inspect ? "inspect:" : ""}${sourceKey}|v:${variantId}|t:${token}|e:${maxEdge}`,
      payload,
    };
  }

  function syncPhotoSetPreviews() {
    if (!state.photoSetOpen || !state.photoSet.setId) return;
    const pageMembers = currentPageMembers(state.photoSet);
    const visible = pageMembers.map((member) => photoSetPreviewDescriptor(member, 384, false));
    const size = pageSize(state.photoSet);
    const nextStart = (state.photoSet.page + 1) * size;
    const prefetchMembers = state.photoSet.members.slice(nextStart, nextStart + 3);
    const prefetch = prefetchMembers.map((member) => photoSetPreviewDescriptor(member, 384, false));
    if (state.photoSetInspect) {
      const member = state.photoSet.members.find((m) => m.memberId === state.photoSetInspect.memberId);
      if (member) {
        const inspectReq = photoSetPreviewDescriptor(member, 768, true);
        photoSetPreviewLoader.setNeeds([inspectReq, ...visible], prefetch);
        return;
      }
    }
    photoSetPreviewLoader.setNeeds(visible, prefetch);
  }

  function focusPhotoSetCard(memberId) {
    const gridEl = document.getElementById("photo-set-grid");
    if (!gridEl) return;
    const escaped = window?.CSS?.escape ? window.CSS.escape(memberId) : memberId.replace(/["\\]/g, "\\$&");
    gridEl.querySelector(`[data-member-id="${escaped}"]`)?.focus({ preventScroll: true });
  }

  function renderPhotoSetEdit({ sync = true } = {}) {
    if (!state.photoSetOpen || !state.photoSet.setId || !photoSetView) return;
    const active = document.activeElement;
    const activeId = active?.id && active.id !== "photo-set-edit-name" ? active.id : null;
    const activeMember = active?.closest?.("[data-member-id]")?.dataset?.memberId ?? null;
    const inspectMember = state.photoSetInspect
      ? state.photoSet.members.find((m) => m.memberId === state.photoSetInspect.memberId)
      : null;
    const inspectKey = inspectMember ? `inspect:${inspectMember.memberId}` : null;
    const inspectState = inspectKey ? (state.photoSetPreviewStates[inspectKey] ?? null) : null;
    const inspectMeta = inspectState?.status === "ready" ? inspectState.meta : state.photoSetInspectMeta;
    const viewExportResult = document.getElementById("photo-set-view-result");
    if (viewExportResult) viewExportResult.hidden = !(state.photoSetOpen && state.lastExportBatchId);
    photoSetView.renderEdit({
      state: state.photoSet,
      previewStates: state.photoSetPreviewStates,
      inspect: inspectMember ? buildPhotoSetInspectModel(inspectMember) : null,
      inspectState,
      inspectMeta,
      versions: photoSetVersionsModel(state.photoSetVersions),
      deleteOpen: state.photoSetDeleteOpen,
      leaveOpen: Boolean(state.photoSetLeave),
      originalChoice: Boolean(state.photoSetOriginalChoice),
      conflict: Boolean(state.photoSetConflict),
      dirty: isDirty(state.photoSet),
      busy: state.photoSetSaving,
      note: state.photoSetNote,
    });
    if (activeId) {
      const node = document.getElementById(activeId);
      if (node && !node.disabled && typeof node.focus === "function") node.focus({ preventScroll: true });
      else if (activeMember || state.photoSet.lastMemberId) {
        focusPhotoSetCard(activeMember ?? state.photoSet.lastMemberId);
      }
    }
    if (sync) syncPhotoSetPreviews();
  }

  function photoSetSnapshotUi() {
    const wrap = document.getElementById("photo-set-grid-wrap");
    return {
      setId: state.photoSet.setId,
      revision: state.photoSet.revision,
      displayName: state.photoSet.displayName,
      memberId: state.photoSet.lastMemberId,
      page: state.photoSet.page,
      previewMode: state.photoSet.previewMode,
      scrollTop: wrap?.scrollTop ?? 0,
    };
  }

  function persistPhotoSetPosition() {
    const setId = state.photoSet.setId;
    if (!setId || !state.photoSetOpen) return;
    const expectedRevision = state.photoSet.revision;
    const lastMemberId = state.photoSet.lastMemberId;
    void invoke("prod_photo_set_update_position", {
      req: { setId, expectedRevision, lastMemberId },
    }).catch(() => {
      // 新草稿成员或并发修订变化时保持本地位置，不打断编排。
    });
  }

  function cancelPendingPhotoSetOpen() {
    if (!state.photoSetPreparing) return;
    state.photoSetPreparing = null;
    void invoke("prod_photo_set_cancel_open").catch(() => {});
  }

  // ---- 创建与列表 ----

  function currentCreatePlan(scope) {
    const ws = readWorkspace();
    const snap = markCoordinator.snapshot();
    return buildCreatePlan({
      workspace: ws,
      entries: curationEntriesProjection(),
      query: state.curationQuery,
      selectedFiles: new Set(ws?.selected ?? []),
      selectedPairCards: new Set(state.selectedPairCards),
      flags: snap.marks.flags ?? {},
      confirmedPairs: snap.marks.confirmedPairs ?? [],
      meta: { times: state.curationMeta.times, edited: state.curationMeta.edited },
      scope,
      sideChoices: state.photoSetCreateChoices,
    });
  }

  function refreshPhotoSetCreate() {
    if (!photoSetView) return;
    const ws = readWorkspace();
    const selectedFiles = new Set(ws?.selected ?? []);
    const pairCards = new Set(state.selectedPairCards);
    if (!state.photoSetCreateScope) {
      state.photoSetCreateScope = defaultCreateScope(selectedFiles, pairCards);
    }
    const scope = state.photoSetCreateScope;
    const selectedPlan = currentCreatePlan("selected");
    const starredPlan = currentCreatePlan("starred");
    const plan = scope === "selected" ? selectedPlan : starredPlan;
    photoSetView.renderCreate({
      scope,
      items: plan.items,
      count: plan.count,
      hiddenCount: plan.hiddenCount,
      hiddenNote: plan.hiddenNote,
      emptyReason: plan.emptyReason,
      selectedCount: selectedPlan.count,
      starredCount: starredPlan.count,
      choices: state.photoSetCreateChoices,
      workspaceId: ws?.workspaceId ?? null,
      note: state.photoSetCreateNote,
      busy: state.photoSetCreateBusy,
    });
  }

  async function refreshPhotoSetList() {
    try {
      const payload = await invoke("prod_photo_set_list");
      renderPhotoSetSidebar(payload?.sets ?? []);
      photoSetView.renderList(payload?.sets ?? []);
      state.photoSetCreateNote = "";
      photoSetView.openList();
      refreshPhotoSetCreate();
    } catch (error) {
      fail(`${error?.message || error}：组图列表未加载`);
    }
  }

  function renderPhotoSetSidebar(rows) {
    document.getElementById("photo-set-sidebar").replaceChildren(...rows.map((row) => {
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = `${row.displayName} · ${row.memberCount} 张`;
      button.title = row.displayName;
      button.addEventListener("click", () => void handlePhotoSetOpen({ setId: row.setId }));
      return button;
    }));
  }

  async function createPhotoSet(name) {
    const ws = readWorkspace();
    if (!ws?.workspaceId) {
      state.photoSetCreateNote = "选片清单尚未就绪";
      refreshPhotoSetCreate();
      return;
    }
    const scope = state.photoSetCreateScope ?? defaultCreateScope(
      new Set(ws.selected ?? []),
      new Set(state.selectedPairCards),
    );
    const plan = currentCreatePlan(scope);
    if (!plan.photoIds.length) {
      state.photoSetCreateNote = plan.emptyReason ?? "创建范围为空，请先勾选或标记精选";
      refreshPhotoSetCreate();
      return;
    }
    state.photoSetCreateBusy = true;
    state.photoSetCreateNote = "正在核对成员并创建…";
    refreshPhotoSetCreate();
    try {
      const receipt = await invoke("prod_photo_set_create", {
        req: {
          workspaceId: ws.workspaceId,
          bindingGeneration: ws.bindingGeneration ?? 0,
          displayName: name,
          layout: { perPage: 9, aspectMode: "original", targetRatio: "1:1", previewMode: "small_square" },
          photoIds: plan.photoIds,
        },
      });
      state.photoSetCreateBusy = false;
      state.photoSetCreateNote = "";
      state.photoSetCreateScope = null;
      state.photoSetCreateChoices = {};
      const setId = receipt?.setId;
      if (!setId) throw new Error("service.fault.photo_set");
      await openNamedSetById(setId);
      status(`已创建组图 ${name}`);
      void refreshGridSets();
    } catch (error) {
      state.photoSetCreateBusy = false;
      state.photoSetCreateNote = `创建失败：${photoSetErrorCode(error)}。选片范围或候选可能已变化，请核对后重新确认。`;
      refreshPhotoSetCreate();
    }
  }

  async function handlePhotoSetOpen(arg) {
    if (arg.step !== undefined) {
      state.photoSet = stepPage(state.photoSet, arg.step);
      renderPhotoSetEdit();
      persistPhotoSetPosition();
      return;
    }
    if (!arg.setId) return;
    try {
      await openPhotoSetByIdFromList(arg.setId);
    } catch (error) {
      photoSetView.setListNote(`${error?.message || error}：组图未打开`);
    }
  }

  async function openPhotoSetByIdFromList(setId) {
    const detail = await openNamedSetById(setId);
    void refreshGridSets();
    return detail;
  }

  /** V4-06/2.3 · V4-09：按 setId 进入现有组图编排视图，冷启动、列表与最近工作共用。 */
  async function openNamedSetById(setId, opts = {}) {
    cancelPendingPhotoSetOpen();
    if (state.photoSetOpen && state.photoSet.setId && state.photoSet.setId !== setId && isDirty(state.photoSet)) {
      state.photoSetNote = "当前组图有未保存修改：请先保存或返回后再切换组图";
      renderPhotoSetEdit({ sync: false });
      throw new Error("service.stale.photo_set.dirty");
    }
    const detail = await invoke("prod_photo_set_detail", { setId });
    cancelPendingPhotoSetOpen();
    state.photoSet = createSetState(detail);
    state.photoSetOpen = true;
    state.photoSetSaving = false;
    state.photoSetNote = "";
    state.photoSetVersions = null;
    state.photoSetInspect = null;
    state.photoSetInspectMeta = null;
    photoSetPreviewLoader.invalidateAll();
    state.photoSetPreviewStates = {};
    state.photoSetOriginalChoice = null;
    state.photoSetLayoutPlan = null;
    state.photoSetLayoutTarget = null;
    state.photoSetDeleteOpen = false;
    state.photoSetLeave = null;
    state.photoSetConflict = false;
    state.photoSetConflictDetail = null;
    const anchor = opts.restore ?? null;
    if (anchor) {
      if (anchor.memberId && state.photoSet.members.some((m) => m.memberId === anchor.memberId)) {
        state.photoSet = focusMember(state.photoSet, anchor.memberId);
      } else if (Number.isFinite(anchor.page)) {
        state.photoSet = { ...state.photoSet, page: Math.min(anchor.page, pageCount(state.photoSet) - 1) };
      }
    }
    photoSetView.closeList();
    photoSetView.openEdit();
    renderPhotoSetEdit();
    if (anchor?.scrollTop) {
      const wrap = document.getElementById("photo-set-grid-wrap");
      if (wrap) wrap.scrollTop = anchor.scrollTop;
    }
    return detail;
  }

  // ---- 编排操作 ----

  function selectPhotoSetMember(memberId) {
    if (state.photoSet.lastMemberId === memberId) return;
    state.photoSet = focusMember(state.photoSet, memberId);
    renderPhotoSetEdit();
    persistPhotoSetPosition();
  }

  function openPhotoSetInspect(memberId) {
    const member = state.photoSet.members.find((m) => m.memberId === memberId);
    if (!member) return;
    if (state.photoSet.lastMemberId !== memberId) {
      state.photoSet = focusMember(state.photoSet, memberId);
      persistPhotoSetPosition();
    }
    state.photoSetInspect = {
      memberId,
      originalMode: false,
      originalCenter: member.previewCenter,
      note: "",
    };
    state.photoSetInspectMeta = null;
    renderPhotoSetEdit();
  }

  function updatePhotoSetInspectCenter(center) {
    const ins = state.photoSetInspect;
    if (!ins) return;
    state.photoSet = setPreviewCenter(state.photoSet, ins.memberId, center);
    const member = state.photoSet.members.find((m) => m.memberId === ins.memberId);
    if (!member) return;
    const key = `inspect:${ins.memberId}`;
    const previewState = state.photoSetPreviewStates[key] ?? null;
    const meta = previewState?.status === "ready" ? previewState.meta : state.photoSetInspectMeta;
    state.photoSetInspect = { ...ins, note: "" };
    photoSetView.updateInspect(buildPhotoSetInspectModel(member), previewState, meta, state.photoSet);
    photoSetView.setDraftState(isDirty(state.photoSet));
    const cardState = state.photoSetPreviewStates[ins.memberId];
    if (cardState) photoSetView.applyPreviewState(ins.memberId, cardState);
  }

  function cancelPhotoSetInspect() {
    const ins = state.photoSetInspect;
    if (!ins) return;
    state.photoSet = setPreviewCenter(state.photoSet, ins.memberId, ins.originalCenter);
    state.photoSetInspect = null;
    state.photoSetInspectMeta = null;
    renderPhotoSetEdit();
  }

  function removePhotoSetMember(memberId) {
    cancelPendingPhotoSetOpen();
    if (state.photoSet.members.length <= 1) {
      state.photoSetNote = "组图至少保留一张：可替换这张成员，或使用「删除整组…」。";
      state.photoSet = focusMember(state.photoSet, memberId);
      renderPhotoSetEdit({ sync: false });
      return;
    }
    state.photoSet = removeMember(state.photoSet, memberId);
    if (state.photoSetInspect?.memberId === memberId) {
      state.photoSetInspect = null;
      state.photoSetInspectMeta = null;
    }
    if (state.photoSetVersions?.memberId === memberId) {
      state.photoSetVersions = null;
      photoSetView.closeVersions();
    }
    state.photoSetNote = "已移出：原片、标记、版本与其他组图保持不变";
    renderPhotoSetEdit();
    persistPhotoSetPosition();
  }

  async function openPhotoSetVersions(memberId) {
    const member = state.photoSet.members.find((m) => m.memberId === memberId);
    if (!member) return;
    state.photoSetVersions = {
      memberId,
      memberName: member.displayName,
      variantId: member.variantId,
      verified: Boolean(member.sha256 || member.candidateRef),
      reason: null,
      variants: [],
      loading: true,
      note: "",
    };
    photoSetView.openVersions(photoSetVersionsModel(state.photoSetVersions));
    try {
      const receipt = member.candidateRef
        ? await invoke("prod_photo_set_ref_versions", { req: { refId: member.candidateRef } })
        : await invoke("prod_photo_set_member_versions", { req: { setId: state.photoSet.setId, memberId } });
      if (state.photoSetVersions?.memberId !== memberId) return;
      let current = state.photoSet.members.find((m) => m.memberId === memberId) ?? member;
      const variants = receipt?.variants ?? [];
      const matched = variants.find((v) => v.variantId === current.variantId);
      if (matched && (current.variantToken !== matched.revisionToken || current.variantName !== matched.name)) {
        // 版头更新（如精修保存了新修订）：刷新当前引用的版本名与 token，并重新取小图。
        state.photoSet = {
          ...state.photoSet,
          members: state.photoSet.members.map((m) => (m.memberId === memberId
            ? { ...m, variantName: matched.name, variantToken: matched.revisionToken }
            : m)),
        };
        current = state.photoSet.members.find((m) => m.memberId === memberId) ?? current;
        delete state.photoSetPreviewStates[memberId];
        delete state.photoSetPreviewStates[`inspect:${memberId}`];
        state.photoSetInspectMeta = null;
      }
      state.photoSetVersions = {
        memberId,
        memberName: member.displayName,
        variantId: current.variantId,
        verified: receipt?.verified !== false,
        reason: receipt?.reason ?? null,
        variants,
        loading: false,
        note: "",
      };
      if (state.photoSetOpen) {
        photoSetView.openVersions(photoSetVersionsModel(state.photoSetVersions));
        renderPhotoSetEdit();
      }
    } catch (error) {
      if (state.photoSetVersions?.memberId !== memberId) return;
      state.photoSetVersions = {
        memberId,
        memberName: member.displayName,
        variantId: member.variantId,
        verified: false,
        reason: null,
        variants: [],
        loading: false,
        note: `版本清单读取失败：${photoSetErrorCode(error)}`,
      };
      photoSetView.openVersions(photoSetVersionsModel(state.photoSetVersions));
    }
  }

  function choosePhotoSetVariant(memberId, variantId, meta) {
    cancelPendingPhotoSetOpen();
    const member = state.photoSet.members.find((m) => m.memberId === memberId);
    if (!member) return;
    state.photoSet = setMemberVariant(state.photoSet, memberId, variantId, {
      name: variantId ? (meta?.name || "版本") : "原片",
      token: variantId ? (meta?.token ?? "") : "",
    });
    state.photoSetVersions = null;
    photoSetView.closeVersions();
    if (state.photoSetInspect?.memberId === memberId) {
      state.photoSetInspect = { ...state.photoSetInspect, originalCenter: null };
      state.photoSetInspectMeta = null;
    }
    delete state.photoSetPreviewStates[memberId];
    delete state.photoSetPreviewStates[`inspect:${memberId}`];
    state.photoSetNote = "已改选版本（草稿）：保存前按新版本备图，保存时核对版本仍可用";
    renderPhotoSetEdit();
  }

  function openPhotoSetCandidate(mode, memberId) {
    const ws = readWorkspace();
    const entries = state.curationResult.visible?.length
      ? state.curationResult.visible
      : curationEntriesProjection();
    const options = [];
    for (const entry of entries) {
      const members = entry.members?.length ? entry.members : [entry];
      for (const member of members) {
        options.push({
          key: `ws:${member.photoId}`,
          source: "workspace",
          photoId: member.photoId,
          name: member.name,
          side: sideLabelOf(member.name),
        });
        if (options.length >= 120) break;
      }
      if (options.length >= 120) break;
    }
    photoSetView.openCandidate(mode, memberId ?? null, options);
    if (!ws?.workspaceId) {
      photoSetView.setCandidateNote("选片清单尚未就绪，可用下方按钮从其他目录选择文件。");
    }
  }

  async function pickPhotoSetExternalCandidates() {
    try {
      const chosen = await invoke("plugin:dialog|open", {
        options: { multiple: true, filters: [{ name: "照片", extensions: PHOTO_DIALOG_EXTENSIONS }] },
      });
      const paths = (Array.isArray(chosen) ? chosen : [chosen]).filter((p) => typeof p === "string" && p);
      if (!paths.length) return;
      const receipt = await invoke("prod_photo_set_prepare_file_candidates", { req: { paths } });
      const candidates = receipt?.candidates ?? [];
      if (!candidates.length) {
        photoSetView.setCandidateNote("所选文件没有可用候选");
        return;
      }
      photoSetView.addCandidateOptions(candidates.map((c) => ({
        key: `ext:${c.refId}`,
        source: "external",
        refId: c.refId,
        path: c.path,
        sha256: c.sha256,
        relPath: c.relPath ?? null,
        name: c.displayName,
        side: sideLabelOf(c.displayName),
      })));
      photoSetView.setCandidateNote(`已从其他目录准备 ${candidates.length} 张候选，勾选后确认`);
    } catch (error) {
      photoSetView.setCandidateNote(`其他目录候选准备失败：${photoSetErrorCode(error)}`);
    }
  }

  async function confirmPhotoSetCandidates(selected, context) {
    cancelPendingPhotoSetOpen();
    try {
      const prepared = [];
      const workspaceOptions = selected.filter((o) => o.source === "workspace");
      const wsReceipt = workspaceOptions.length
        ? await invoke("prod_photo_set_prepare_workspace_candidates", {
          req: {
            workspaceId: readWorkspace()?.workspaceId ?? "",
            bindingGeneration: readWorkspace()?.bindingGeneration ?? 0,
            photoIds: workspaceOptions.map((o) => o.photoId),
          },
        })
        : null;
      const wsCandidates = [...(wsReceipt?.candidates ?? [])];
      for (const option of selected) {
        if (option.source === "external") {
          if (!option.refId) throw new Error("service.fault.photo_set.candidate");
          prepared.push({
            refId: option.refId,
            path: option.path ?? "",
            sha256: option.sha256 ?? "",
            displayName: option.name,
            relPath: option.relPath ?? null,
          });
        } else {
          let pick = wsCandidates.findIndex((c) => c.displayName === option.name);
          if (pick < 0) pick = 0;
          const candidate = wsCandidates.splice(pick, 1)[0];
          if (!candidate) throw new Error("service.stale.photo_set.candidate");
          prepared.push(candidate);
        }
      }
      if (context.mode === "replace") {
        if (!context.memberId || !prepared.length) throw new Error("service.fault.photo_set.candidate");
        const result = replaceMember(state.photoSet, context.memberId, prepared[0]);
        if (!result.replaced) {
          photoSetView.setCandidateNote(result.reason || "未能替换该成员");
          return;
        }
        state.photoSet = result.state;
        if (state.photoSetInspect?.memberId === context.memberId) {
          state.photoSetInspect = null;
          state.photoSetInspectMeta = null;
        }
        delete state.photoSetPreviewStates[context.memberId];
        state.photoSetNote = "已替换成员文件（保留位置与成员 ID，取景与版本重置）";
      } else {
        let note = "";
        let added = 0;
        for (const candidate of prepared) {
          const receipt = await invoke("prod_photo_set_new_member_id");
          const newId = receipt?.memberId;
          const result = addMemberFromCandidate(state.photoSet, candidate, newId);
          if (!result.added) {
            note = result.reason || "有候选未加入";
            continue;
          }
          state.photoSet = result.state;
          added += 1;
        }
        if (!added) {
          photoSetView.setCandidateNote(note || "没有候选被加入");
          return;
        }
        state.photoSetNote = note ? `已追加 ${added} 张（${note}）` : `已追加 ${added} 张到组尾`;
      }
      photoSetView.closeCandidate();
      renderPhotoSetEdit();
    } catch (error) {
      photoSetView.setCandidateNote(`候选确认失败：${photoSetErrorCode(error)}`);
    }
  }

  // ---- 保存、冲突、离场与删除 ----

  async function savePhotoSet() {
    if (state.photoSetSaving || !state.photoSet.setId) return false;
    if (!state.photoSet.members.length) {
      state.photoSetNote = "组图至少需要一张照片";
      renderPhotoSetEdit({ sync: false });
      return false;
    }
    const name = state.photoSet.displayName.trim();
    if (!name) {
      state.photoSetNote = "名称不能为空";
      renderPhotoSetEdit({ sync: false });
      return false;
    }
    const setId = state.photoSet.setId;
    const expectedRevision = state.photoSet.revision;
    if (state.photoSet.displayName !== name) {
      state.photoSet = { ...state.photoSet, displayName: name };
    }
    const intendedSignature = contentSignature(state.photoSet);
    state.photoSetSaving = true;
    state.photoSetConflict = false;
    state.photoSetNote = "正在保存…";
    renderPhotoSetEdit({ sync: false });
    try {
      const receipt = await invoke("prod_photo_set_rewrite", {
        req: {
          setId,
          expectedRevision,
          displayName: name,
          layout: wireLayout(state.photoSet),
          lastMemberId: state.photoSet.lastMemberId,
          members: wireMembers(state.photoSet),
        },
      });
      if (state.photoSet.setId !== setId) return false;
      const revision = receipt?.revision ?? expectedRevision + 1;
      state.photoSet = applySaveReceipt(state.photoSet, revision);
      state.photoSetSaving = false;
      state.photoSetConflict = false;
      state.photoSetConflictDetail = null;
      state.photoSetNote = "已保存";
      photoSetPreviewLoader.invalidateAll();
      state.photoSetPreviewStates = {};
      renderPhotoSetEdit();
      return true;
    } catch (error) {
      if (state.photoSet.setId !== setId) return false;
      const code = photoSetErrorCode(error);
      if (/stale_write|stale\.photo_set\.revision/.test(code)) {
        try {
          const detail = await invoke("prod_photo_set_detail", { setId });
          if (state.photoSet.setId !== setId) return false;
          const reloaded = createSetState(detail);
          if (reloaded.revision === expectedRevision + 1
            && contentSignature(reloaded) === intendedSignature) {
            state.photoSet = applySaveReceipt(state.photoSet, reloaded.revision);
            state.photoSetSaving = false;
            state.photoSetConflict = false;
            state.photoSetConflictDetail = null;
            state.photoSetNote = "已保存（回执丢失后按档库核对一致）";
            photoSetPreviewLoader.invalidateAll();
            state.photoSetPreviewStates = {};
            renderPhotoSetEdit();
            return true;
          }
          state.photoSetSaving = false;
          state.photoSetConflict = true;
          state.photoSetConflictDetail = detail;
          state.photoSetNote = "组图已在别处变化：已读回最新修订。点击「重新载入组图」后重新应用本次修改再保存。";
          renderPhotoSetEdit({ sync: false });
          return false;
        } catch (readError) {
          state.photoSetSaving = false;
          state.photoSetNote = `保存失败且无法读回档库：${photoSetErrorCode(readError)}；保留草稿与上一份完整保存，可重试`;
          renderPhotoSetEdit({ sync: false });
          return false;
        }
      }
      state.photoSetSaving = false;
      state.photoSetNote = `${code}：保存失败，保留草稿与上一份完整保存，可重试`;
      renderPhotoSetEdit({ sync: false });
      return false;
    }
  }

  async function reloadPhotoSetConflict() {
    const setId = state.photoSet.setId;
    if (!setId) return;
    try {
      const detail = state.photoSetConflictDetail ?? await invoke("prod_photo_set_detail", { setId });
      if (state.photoSet.setId !== setId) return;
      const draft = state.photoSet;
      const base = createSetState(detail);
      const members = [];
      for (const dm of draft.members) {
        const bm = base.members.find((m) => m.memberId === dm.memberId);
        if (!bm) {
          members.push({ ...dm });
          continue;
        }
        let merged;
        if (dm.candidateRef) {
          merged = {
            ...bm,
            path: dm.path,
            sha256: dm.sha256,
            displayName: dm.displayName,
            relPath: dm.relPath,
            variantId: dm.variantId,
            variantName: dm.variantName,
            variantToken: dm.variantToken,
            previewCenter: dm.previewCenter,
            candidateRef: dm.candidateRef,
            replaced: dm.replaced,
            origin: dm.origin,
          };
        } else if (dm.variantId !== bm.variantId) {
          merged = {
            ...bm,
            variantId: dm.variantId,
            variantName: dm.variantName,
            variantToken: dm.variantToken,
            previewCenter: dm.previewCenter,
          };
        } else {
          merged = { ...bm, previewCenter: dm.previewCenter };
        }
        merged.originalPath = bm.path;
        merged.originalSha256 = bm.sha256;
        merged.originalDisplayName = bm.displayName;
        merged.originalVariantId = bm.variantId;
        merged.originalPreviewCenter = bm.previewCenter;
        members.push(merged);
      }
      const next = {
        ...base,
        displayName: draft.displayName,
        perPage: draft.perPage,
        aspectMode: draft.aspectMode,
        targetRatio: draft.targetRatio,
        previewMode: draft.previewMode,
        members,
        lastMemberId: draft.lastMemberId,
      };
      next.page = next.lastMemberId && members.some((m) => m.memberId === next.lastMemberId)
        ? pageForMember(next, next.lastMemberId)
        : Math.min(draft.page, pageCount(next) - 1);
      state.photoSet = next;
      state.photoSetConflict = false;
      state.photoSetConflictDetail = null;
      state.photoSetNote = "已重新载入最新组图并重新应用草稿，请核对后保存";
      photoSetPreviewLoader.invalidateAll();
      state.photoSetPreviewStates = {};
      renderPhotoSetEdit();
    } catch (error) {
      state.photoSetNote = `重新载入失败：${photoSetErrorCode(error)}`;
      renderPhotoSetEdit({ sync: false });
    }
  }

  async function guardPhotoSetLeave(action) {
    if (!state.photoSetOpen || !isDirty(state.photoSet)) {
      await action();
      return true;
    }
    state.photoSetLeave = { action };
    photoSetView.openLeave();
    renderPhotoSetEdit({ sync: false });
    return false;
  }

  async function handlePhotoSetLeaveChoice(choice) {
    const pending = state.photoSetLeave;
    if (!pending) return;
    if (choice === "stay") {
      state.photoSetLeave = null;
      photoSetView.closeLeave();
      renderPhotoSetEdit({ sync: false });
      return;
    }
    if (choice === "discard") {
      state.photoSet = discardDraft(state.photoSet);
      state.photoSetLeave = null;
      photoSetView.closeLeave();
      photoSetPreviewLoader.invalidateAll();
      state.photoSetPreviewStates = {};
      renderPhotoSetEdit();
      await pending.action?.();
      return;
    }
    state.photoSetLeave = null;
    photoSetView.closeLeave();
    const ok = await savePhotoSet();
    if (ok) {
      await pending.action?.();
    } else {
      state.photoSetNote = `${state.photoSetNote}（未继续离开）`;
      renderPhotoSetEdit({ sync: false });
    }
  }

  function performClosePhotoSet() {
    cancelPendingPhotoSetOpen();
    photoSetView.closeEdit();
    photoSetPreviewLoader.releaseAll();
    state.photoSetPreviewStates = {};
    state.photoSet = createSetState(null);
    state.photoSetOpen = false;
    state.photoSetSaving = false;
    state.photoSetVersions = null;
    state.photoSetInspect = null;
    state.photoSetInspectMeta = null;
    state.photoSetNote = "";
    state.photoSetDeleteOpen = false;
    state.photoSetLeave = null;
    state.photoSetOriginalChoice = null;
    state.photoSetLayoutPlan = null;
    state.photoSetLayoutTarget = null;
    state.photoSetLayoutAnchor = null;
    state.photoSetConflict = false;
    state.photoSetConflictDetail = null;
    layoutBridge?.clearPending?.();
  }

  function handlePhotoSetClose() {
    if (state.photoSetPreparing) {
      cancelPendingPhotoSetOpen();
      state.photoSetNote = "已取消进入精修，当前位置未变";
    }
    void guardPhotoSetLeave(() => performClosePhotoSet());
  }

  async function deleteCurrentPhotoSet() {
    const setId = state.photoSet.setId;
    if (!setId) return;
    const name = state.photoSet.displayName;
    try {
      await invoke("prod_photo_set_delete", {
        req: { setId, expectedRevision: state.photoSet.revision },
      });
      state.photoSetDeleteOpen = false;
      photoSetView.closeDeleteConfirm();
      performClosePhotoSet();
      await refreshPhotoSetList();
      void refreshGridSets();
      status(`已删除组图 ${name}`);
    } catch (error) {
      state.photoSetDeleteOpen = false;
      photoSetView.closeDeleteConfirm();
      state.photoSetNote = `${photoSetErrorCode(error)}：删除失败，原组保留`;
      renderPhotoSetEdit({ sync: false });
    }
  }

  // ---- 下游交接与返回 ----

  async function resumePhotoSetFromExternal(anchor) {
    try {
      await openNamedSetById(anchor.setId, { restore: anchor });
      const memberGone = anchor?.memberId && !state.photoSet.members.some((m) => m.memberId === anchor.memberId);
      const revisionChanged = anchor?.revision && anchor.revision !== state.photoSet.revision;
      if (memberGone || revisionChanged) {
        state.photoSetNote = "组图已变化，已回到可用位置";
        renderPhotoSetEdit({ sync: false });
      }
    } catch (error) {
      state.photoSetNote = `返回组图时刷新失败：${photoSetErrorCode(error)}`;
      photoSetView.resumeEdit();
      renderPhotoSetEdit({ sync: false });
    }
  }

  async function performSyncFromSet() {
    const setId = state.photoSet.setId;
    if (!setId) return;
    const anchor = photoSetSnapshotUi();
    const revision = state.photoSet.revision;
    photoSetView.suspendEdit();
    photoSetPreviewLoader.releaseAll();
    state.photoSetPreviewStates = {};
    try {
      await openNamedSetSync({ setId, revision }, () => { void resumePhotoSetFromExternal(anchor); });
    } catch (error) {
      fail(photoSetErrorCode(error));
      await resumePhotoSetFromExternal(anchor);
    }
  }

  function performExportFromSet() {
    const setId = state.photoSet.setId;
    if (!setId) return;
    const anchor = photoSetSnapshotUi();
    const revision = state.photoSet.revision;
    const displayName = state.photoSet.displayName;
    photoSetView.suspendEdit();
    photoSetPreviewLoader.releaseAll();
    state.photoSetPreviewStates = {};
    // V4-11/3：按组 ID 与组修订交由导出控制器读取全组清单；成员顺序与版本以档库为准。
    openNamedSetExport({ setId, revision, displayName }, (batch) => {
      if (batch?.batchId != null) state.lastExportBatchId = batch.batchId;
      void resumePhotoSetFromExternal(anchor);
    });
  }

  /** V4-11/11：从组图主动打开导出结果时挂起组图并保留返回锚点，关结果回原组。 */
  function openSetExportResult() {
    const batchId = state.lastExportBatchId;
    if (!batchId || !openExportResult) return;
    const anchor = photoSetSnapshotUi();
    photoSetView.suspendEdit();
    photoSetPreviewLoader.releaseAll();
    state.photoSetPreviewStates = {};
    openExportResult({
      batchId,
      returnTo: () => { void resumePhotoSetFromExternal(anchor); },
    });
  }

  function startPhotoSetLayoutHandoff() {
    const setId = state.photoSet.setId;
    if (!setId) return;
    if (!layoutBridge?.openForSet) {
      state.photoSetNote = "排版入口尚未就绪";
      renderPhotoSetEdit({ sync: false });
      return;
    }
    const anchor = photoSetSnapshotUi();
    // 进入排版选择目标作品时先关闭编排对话框并保留返回锚点；核对时再按档库重开。
    performClosePhotoSet();
    state.photoSetLayoutAnchor = anchor;
    layoutBridge.openForSet({
      setId,
      displayName: anchor.displayName ?? "",
      onReady: (target) => { void beginPhotoSetLayoutPlan(anchor, target); },
      onCancel: () => { void resumePhotoSetFromLayout(anchor); },
    });
    status("在排版中新建或打开作品后，点击「带入组图…」核对全组清单");
  }

  async function beginPhotoSetLayoutPlan(anchor, target) {
    const setId = anchor.setId;
    try {
      const plan = await invoke("prod_photo_set_layout_plan", {
        req: { setId, expectedRevision: anchor.revision, assetId: target?.assetId || null },
      });
      await openNamedSetById(setId, { restore: anchor });
      state.photoSetLayoutAnchor = anchor;
      state.photoSetLayoutTarget = {
        assetId: plan.assetId,
        revision: plan.assetRevision,
        name: target?.name ?? "",
      };
      state.photoSetLayoutPlan = plan;
      state.photoSetNote = "";
      photoSetView.openLayoutPanel(plan);
      renderPhotoSetEdit();
    } catch (error) {
      try {
        await openNamedSetById(setId, { restore: anchor });
      } catch {
        // 组已不可读时保留原错误说明。
      }
      state.photoSetNote = `${photoSetErrorCode(error)}：无法核对组图与排版目标`;
      renderPhotoSetEdit({ sync: false });
    }
  }

  async function confirmPhotoSetLayoutHandoff(rows) {
    const plan = state.photoSetLayoutPlan;
    const target = state.photoSetLayoutTarget;
    if (!plan || !target || !state.photoSet.setId) return;
    const selections = rows.map((row) => ({
      memberId: row.memberId,
      variantId: row.variantId ?? "",
      variantToken: row.variantToken ?? "",
      revision: row.revision ?? 0,
    }));
    try {
      const receipt = await invoke("prod_photo_set_layout_commit", {
        req: {
          setId: state.photoSet.setId,
          expectedRevision: state.photoSet.revision,
          assetId: target.assetId,
          expectedAssetRevision: target.revision,
          selections,
        },
      });
      state.photoSetLayoutPlan = null;
      state.photoSetLayoutTarget = null;
      state.photoSetLayoutAnchor = null;
      photoSetView.closeLayoutPanel();
      layoutBridge?.clearPending?.();
      layoutBridge?.refresh?.(target.assetId);
      state.photoSetNote = `已带入 ${receipt?.imported ?? selections.length} 张到「${target.name || "排版作品"}」待放栏`;
      renderPhotoSetEdit({ sync: false });
      status(state.photoSetNote);
    } catch (error) {
      const code = photoSetErrorCode(error);
      state.photoSetNote = `带入未完成（${code}）：已重新核对，请确认后重试`;
      const setId = state.photoSet.setId;
      try {
        // 组修订或成员版本变化时先读回同组最新快照，再与当前作品重新核对。
        if (/photo_set|member_version_changed/.test(code)) {
          const detail = await invoke("prod_photo_set_detail", { setId });
          if (state.photoSet.setId === setId) {
            const reloaded = createSetState(detail);
            const anchor = state.photoSetLayoutAnchor;
            state.photoSet = anchor?.memberId && reloaded.members.some((m) => m.memberId === anchor.memberId)
              ? focusMember(reloaded, anchor.memberId)
              : reloaded;
          }
        }
        const current = layoutBridge?.currentTarget?.();
        if (current?.assetId) {
          const planAgain = await invoke("prod_photo_set_layout_plan", {
            req: { setId, expectedRevision: state.photoSet.revision, assetId: current.assetId },
          });
          state.photoSetLayoutTarget = {
            assetId: planAgain.assetId,
            revision: planAgain.assetRevision,
            name: current.name ?? target.name,
          };
          state.photoSetLayoutPlan = planAgain;
          photoSetView.openLayoutPanel(planAgain);
        } else {
          photoSetView.openLayoutPanel(plan, true);
        }
      } catch {
        photoSetView.openLayoutPanel(plan, true);
      }
      renderPhotoSetEdit({ sync: false });
    }
  }

  async function resumePhotoSetFromLayout(anchor) {
    state.photoSetLayoutPlan = null;
    state.photoSetLayoutTarget = null;
    state.photoSetLayoutAnchor = null;
    photoSetView.closeLayoutPanel();
    if (!anchor?.setId) return;
    try {
      await openNamedSetById(anchor.setId, { restore: anchor });
      state.photoSetNote = "已返回原组位置";
      renderPhotoSetEdit({ sync: false });
    } catch (error) {
      fail(`${photoSetErrorCode(error)}：返回组图失败`);
    }
  }

  function cancelPhotoSetLayoutHandoff() {
    const anchor = state.photoSetLayoutAnchor;
    state.photoSetLayoutPlan = null;
    state.photoSetLayoutTarget = null;
    state.photoSetLayoutAnchor = null;
    photoSetView.closeLayoutPanel();
    layoutBridge?.clearPending?.();
    void resumePhotoSetFromLayout(anchor);
  }

  // ---- 精修与重连 ----

  async function beginSetMemberEdit(memberId) {
    const setId = state.photoSet.setId;
    if (!setId) return;
    await guardPhotoSetLeave(async () => {
      if (state.photoSet.setId !== setId) return;
      const open = () => enterSetMemberEditFlow(setId, memberId);
      try {
        if (await mayLeave(open)) await open();
      } catch (error) {
        state.photoSetNote = `${photoSetErrorCode(error)}：无法进入该成员，当前位置未变`;
        renderPhotoSetEdit({ sync: false });
      }
    });
  }

  async function enterSetMemberEditFlow(setId, memberId) {
    if (state.photoSetPreparing) return;
    if (state.photoSet.setId !== setId) return;
    state.photoSetPreparing = memberId;
    state.photoSetNote = "正在核对成员绑定与所选版本…";
    renderPhotoSetEdit({ sync: false });
    let info;
    try {
      info = await invoke("prod_photo_set_member_edit", { req: { setId, memberId } });
    } catch (error) {
      if (state.photoSet.setId !== setId) return;
      state.photoSetPreparing = null;
      state.photoSetNote = `${photoSetErrorCode(error)}：无法进入该成员，当前位置未变`;
      renderPhotoSetEdit({ sync: false });
      return;
    }
    if (state.photoSet.setId !== setId) {
      state.photoSetPreparing = null;
      return;
    }
    if (info.needsOriginalChoice) {
      state.photoSetPreparing = null;
      state.photoSetOriginalChoice = memberId;
      state.photoSetNote = "";
      renderPhotoSetEdit({ sync: false });
      return;
    }
    await openPhotoSetMemberInService({
      setId,
      memberId,
      expectedToken: info.variantToken ?? "",
      fromOriginal: false,
    });
  }

  async function openPhotoSetMemberInService(opts) {
    if (state.photoSet.setId !== opts.setId) return;
    state.photoSetPreparing = opts.memberId;
    state.photoSetOriginalChoice = null;
    state.photoSetNote = opts.fromOriginal
      ? "正在从原片另建版本并准备精修…"
      : "正在准备所选版本精修…";
    renderPhotoSetEdit({ sync: false });
    const anchor = photoSetSnapshotUi();
    try {
      const response = await invoke("prod_photo_set_member_open", {
        req: {
          setId: opts.setId,
          memberId: opts.memberId,
          expectedRevision: state.photoSet.revision,
          expectedVariantToken: opts.expectedToken || null,
          fromOriginal: Boolean(opts.fromOriginal),
          newVariantName: opts.fromOriginal ? "从原片另建" : null,
        },
      });
      if (state.photoSet.setId !== opts.setId) return;
      state.photoSetPreparing = null;
      photoSetPreviewLoader.releaseAll();
      state.photoSetPreviewStates = {};
      photoSetView.closeEdit();
      photoSetView.closeList();
      state.photoSetOpen = false;
      state.photoSetVersions = null;
      state.photoSetInspect = null;
      state.photoSetInspectMeta = null;
      state.photoSetLayoutPlan = null;
      state.photoSetDeleteOpen = false;
      state.photoSetLeave = null;
      state.photoSetNote = "";
      await adoptOpened(response, response.path);
      // adoptOpened 切换工作区时会重置选片/组图状态：返回锚点与入口在接纳后恢复。
      state.returnToSet = { ...anchor, setId: opts.setId, memberId: opts.memberId };
      document.getElementById("photo-set-return").hidden = false;
      status(`已进入组图成员精修${response.setVariantName ? `（${response.setVariantName}）` : ""}`);
    } catch (error) {
      if (state.photoSet.setId !== opts.setId) return;
      state.photoSetPreparing = null;
      state.photoSetNote = `${photoSetErrorCode(error)}：无法进入该成员，当前位置未变`;
      renderPhotoSetEdit({ sync: false });
    }
  }

  function handlePhotoSetOriginalChoice(choice) {
    const memberId = state.photoSetOriginalChoice;
    const setId = state.photoSet.setId;
    state.photoSetOriginalChoice = null;
    if (!memberId || !setId) {
      renderPhotoSetEdit({ sync: false });
      return;
    }
    if (choice === "cancel") {
      renderPhotoSetEdit({ sync: false });
      return;
    }
    if (choice === "versions") {
      renderPhotoSetEdit({ sync: false });
      void openPhotoSetVersions(memberId);
      return;
    }
    void openPhotoSetMemberInService({
      setId,
      memberId,
      expectedToken: "",
      fromOriginal: true,
    });
  }

  function relinkErrorText(code) {
    if (/source_mismatch/.test(code)) return "所选文件内容与原片不一致";
    if (/target_occupied/.test(code)) return "目标位置已被其他组图或标记占用";
    if (/photo_set\.revision|relink_conflict/.test(code)) return "组图已在别处变化，请刷新后重试";
    if (/member_unverified/.test(code)) return "该旧成员没有可信内容身份，请替换该成员";
    if (/source_missing/.test(code)) return "所选文件不可读取";
    return code;
  }

  async function relinkPhotoSetMember(memberId) {
    const setId = state.photoSet.setId;
    if (!setId) return;
    const member = state.photoSet.members.find((m) => m.memberId === memberId);
    if (!member) return;
    if (!member.sha256 && !member.candidateRef) {
      state.photoSetNote = "该旧成员未核验，无法核对新位置；请替换该成员。";
      renderPhotoSetEdit({ sync: false });
      return;
    }
    if (isDirty(state.photoSet)) {
      state.photoSetNote = "有未保存的修改：请先保存或放弃后再重新定位原片。";
      renderPhotoSetEdit({ sync: false });
      return;
    }
    try {
      const chosen = await invoke("plugin:dialog|open", {
        options: { multiple: false, filters: [{ name: "照片", extensions: PHOTO_DIALOG_EXTENSIONS }] },
      });
      const candidatePath = Array.isArray(chosen) ? chosen[0] : chosen;
      if (!candidatePath || typeof candidatePath !== "string") return;
      state.photoSetNote = "正在核对新位置与原片内容…";
      renderPhotoSetEdit({ sync: false });
      const req = { setId, memberId, expectedRevision: state.photoSet.revision, candidatePath };
      await invoke("prod_photo_set_relink_plan", { req });
      await invoke("prod_photo_set_relink_commit", { req });
      const anchor = { ...photoSetSnapshotUi(), memberId };
      await openNamedSetById(setId, { restore: anchor });
      state.photoSetNote = "已重新定位；引用同一原片的其他组图与标记已一并接回";
      renderPhotoSetEdit({ sync: false });
    } catch (error) {
      if (state.photoSet.setId !== setId) return;
      state.photoSetNote = `${relinkErrorText(photoSetErrorCode(error))}：未能重新定位，原关联保持不变`;
      renderPhotoSetEdit({ sync: false });
    }
  }

  async function returnToPhotoSet() {
    const anchor = state.returnToSet;
    if (!anchor?.setId) return;
    const openReturn = async () => {
      try {
        await openNamedSetById(anchor.setId, { restore: anchor });
        state.photoSetNote = "已从档库刷新成员与所引用版本";
        renderPhotoSetEdit({ sync: false });
      } catch (error) {
        fail(`${photoSetErrorCode(error)}：无法返回组图`);
      }
    };
    try {
      if (await mayLeave(openReturn)) await openReturn();
    } catch (error) {
      fail(`${photoSetErrorCode(error)}：无法返回组图`);
    }
  }

  // ---- 绑定视图与事件 ----

  photoSetView = createPhotoSetView({
    document,
    window,
    invoke,
    openTopLayer,
    closeTopLayer,
    onCreateScope: (scope) => {
      state.photoSetCreateScope = scope;
      state.photoSetCreateChoices = {};
      state.photoSetCreateNote = "";
      refreshPhotoSetCreate();
    },
    onCreateChooseSide: (key, photoId) => {
      state.photoSetCreateChoices = { ...state.photoSetCreateChoices, [key]: photoId };
      refreshPhotoSetCreate();
    },
    onCreate: (name) => { void createPhotoSet(name); },
    onOpenSet: (setId) => { void handlePhotoSetOpen({ setId }); },
    onCloseList: () => {},
    onNameChange: (name) => {
      state.photoSet = { ...state.photoSet, displayName: name };
      renderPhotoSetEdit({ sync: false });
    },
    onPreviewMode: (mode) => {
      state.photoSet = setPreviewMode(state.photoSet, mode);
      state.photoSetNote = "";
      renderPhotoSetEdit();
      persistPhotoSetPosition();
    },
    onPageStep: (delta) => {
      state.photoSet = stepPage(state.photoSet, delta);
      state.photoSetNote = "";
      renderPhotoSetEdit();
      persistPhotoSetPosition();
    },
    onPageLayout: (op) => {
      state.photoSet = op.cycleAspect
        ? setLayout(state.photoSet, { aspectMode: state.photoSet.aspectMode === "original" ? "target" : "original" })
        : setLayout(state.photoSet, { perPage: op.perPage });
      state.photoSetNote = "";
      renderPhotoSetEdit();
    },
    onSelectMember: (memberId) => { selectPhotoSetMember(memberId); },
    onOpenInspect: (memberId) => { openPhotoSetInspect(memberId); },
    onInspectOriginal: (original) => {
      if (!state.photoSetInspect) return;
      state.photoSetInspect = { ...state.photoSetInspect, originalMode: Boolean(original) };
      renderPhotoSetEdit({ sync: false });
    },
    onInspectCenter: (center) => { updatePhotoSetInspectCenter(center); },
    onInspectReset: () => { updatePhotoSetInspectCenter(null); },
    onInspectCancel: () => { cancelPhotoSetInspect(); },
    onInspectClose: () => { cancelPhotoSetInspect(); },
    onMoveMember: (from, to) => {
      const next = moveMember(state.photoSet, from, to);
      if (next === state.photoSet) return;
      state.photoSet = next;
      state.photoSetNote = "";
      renderPhotoSetEdit();
      persistPhotoSetPosition();
    },
    onMoveBy: (memberId, delta) => {
      const next = moveMemberBy(state.photoSet, memberId, delta);
      if (next === state.photoSet) return;
      state.photoSet = next;
      state.photoSetNote = "";
      renderPhotoSetEdit();
      persistPhotoSetPosition();
    },
    onMovePage: (memberId, direction) => {
      const next = moveToAdjacentPage(state.photoSet, memberId, direction);
      if (next === state.photoSet) return;
      state.photoSet = next;
      state.photoSetNote = "";
      renderPhotoSetEdit();
      persistPhotoSetPosition();
    },
    onMoveEdge: (memberId, edge) => {
      const next = moveToEdge(state.photoSet, memberId, edge);
      if (next === state.photoSet) return;
      state.photoSet = next;
      state.photoSetNote = "";
      renderPhotoSetEdit();
      persistPhotoSetPosition();
    },
    onRemoveMember: (memberId) => { removePhotoSetMember(memberId); },
    onOpenVersions: (memberId) => { void openPhotoSetVersions(memberId); },
    onChooseVariant: (memberId, variantId, meta) => { choosePhotoSetVariant(memberId, variantId, meta); },
    onCloseVersions: () => {
      state.photoSetVersions = null;
      photoSetView.closeVersions();
      renderPhotoSetEdit({ sync: false });
    },
    onOpenCandidate: (mode, memberId) => { openPhotoSetCandidate(mode, memberId); },
    onCandidateCancel: () => {},
    onCandidateConfirm: (selected, context) => { void confirmPhotoSetCandidates(selected, context); },
    onPickExternalFiles: () => { void pickPhotoSetExternalCandidates(); },
    onSave: () => { void savePhotoSet(); },
    onSync: () => { void guardPhotoSetLeave(() => performSyncFromSet()); },
    onExport: () => { void guardPhotoSetLeave(() => performExportFromSet()); },
    onLayout: () => { void guardPhotoSetLeave(() => startPhotoSetLayoutHandoff()); },
    onEditMember: (memberId) => { void beginSetMemberEdit(memberId); },
    onRelinkMember: (memberId) => { void relinkPhotoSetMember(memberId); },
    onDeleteRequest: () => {
      state.photoSetDeleteOpen = true;
      photoSetView.openDeleteConfirm();
      renderPhotoSetEdit({ sync: false });
    },
    onDeleteConfirm: () => { void deleteCurrentPhotoSet(); },
    onDeleteCancel: () => {
      state.photoSetDeleteOpen = false;
      photoSetView.closeDeleteConfirm();
      renderPhotoSetEdit({ sync: false });
    },
    onCloseEdit: () => { handlePhotoSetClose(); },
    onLeaveChoice: (choice) => { void handlePhotoSetLeaveChoice(choice); },
    onRetryPreview: (key) => {
      photoSetPreviewLoader.retry(key);
      if (state.photoSetInspect && key === `inspect:${state.photoSetInspect.memberId}`) {
        const member = state.photoSet.members.find((m) => m.memberId === state.photoSetInspect.memberId);
        if (member) {
          renderPhotoSetEdit({ sync: false });
          syncPhotoSetPreviews();
        }
      }
    },
    onLayoutConfirm: (rows) => { void confirmPhotoSetLayoutHandoff(rows); },
    onLayoutCancel: () => { cancelPhotoSetLayoutHandoff(); },
    onReloadConflict: () => { void reloadPhotoSetConflict(); },
    onOriginalChoice: (choice) => { handlePhotoSetOriginalChoice(choice); },
  });

  // ---- end V3-06 ----

  const cullingTerminal = (phase) => ["settled", "cancelled", "failed"].includes(phase);

  async function cullingPollLoop(runId) {
    while (state.culling.runId === runId) {
      let progress;
      try {
        progress = await invoke("prod_culling_status");
      } catch (error) {
        if (state.culling.runId === runId) fail(`无法刷新辅助选片进度。 ${error?.message ?? String(error)}`);
        return;
      }
      if (state.culling.runId !== runId || progress?.runId !== runId) return;
      const previous = state.culling.resultRevision;
      state.culling = adoptStatus(state.culling, progress);
      cullingView.sync(state.culling);
      const running = !cullingTerminal(progress.phase);
      const label = progress.phase === "settled" ? "检查完成" : progress.phase === "cancelled" ? "已停止"
        : progress.phase === "stopping" ? "正在停止" : progress.phase === "matching" ? "正在匹配相似照片" : "检查中";
      tasks().showAux("culling", runId, {
        label: `${label} · ${progress.checked ?? 0}/${progress.total ?? 0}${progress.failedCount ? ` · ${progress.failedCount} 项待重试` : ""}`,
        stoppable: running && progress.phase !== "stopping",
        retryable: !running && progress.failedCount > 0,
      }, {
        view: () => {
          if (!readGridOpen()) setGridOpen(true);
          cullingView.setActive(true);
          state.culling = { ...state.culling, visible: true };
          refreshCullingScopeNote();
          void cullingFetchVisible(true);
        },
        stop: () => { void cullingStop(); },
        retry: () => { void cullingRun(true, true); },
      });
      if (progress.hasResult && (previous !== progress.resultRevision || !running)) void cullingFetchVisible();
      if (!running) return;
      await new Promise((resolve) => setTimeout(resolve, 300));
    }
  }

  let cullingLoading = false;
  let cullingNeedsRefresh = false;

  async function cullingFetchVisible(revalidate = false) {
    if (!state.culling.visible || !readGridOpen() || !cullingView.shown || state.culling.runId === null) return;
    if (cullingLoading) {
      cullingNeedsRefresh = true;
      return;
    }
    cullingLoading = true;
    const runId = state.culling.runId;
    const queryRevision = state.curationResult?.resultRevision;
    const hiddenAt = state.culling.hiddenAt;
    const current = () => state.culling.runId === runId && state.culling.visible && readGridOpen()
      && cullingView.shown && state.culling.hiddenAt === hiddenAt
      && state.curationResult?.resultRevision === queryRevision;
    try {
      if (revalidate && cullingTerminal(state.culling.status?.phase)) {
        const visibleIds = [...document.querySelectorAll("#grid-slot [data-photo-card]")].filter((card) => {
          const box = card.getBoundingClientRect();
          return box.bottom > 0 && box.top < window.innerHeight;
        }).flatMap((card) => {
          const entry = state.curationResult?.visible?.find((item) => item.photoId === card.dataset.photoCard);
          return entry ? matchedMembers(entry, state.curationQuery).map((member) => member.photoId) : [];
        });
        await invoke("prod_culling_revalidate", { runId, visibleIds });
        if (!current()) return;
      }
      const req = { runId, viewEpoch: 0, resultRevision: 0 };
      const view = await invoke("prod_culling_view", { req });
      if (!current() || !view || view.stale) return;
      const granted = await invoke("prod_culling_authorize", { req: view });
      if (!current() || !granted?.authorized) return;
      state.culling = adoptAuthorized({
        ...state.culling, view, projectionOpen: false, pageToken: null,
        suggestions: {}, resultRevision: view.resultRevision,
      }, granted);
      const visibleIds = cullingResultIds();
      let offset = 0;
      while (current()) {
        const page = await invoke("prod_culling_page_visible", {
          req: { ...view, visibleIds, offset },
        });
        if (!page || page.stale) break;
        if (current()) state.culling = adoptPage(state.culling, page);
        await invoke("prod_culling_page_ack", { req: { pageToken: page.pageToken } });
        if (page.last || !page.items?.length) break;
        offset += page.items.length;
      }
      if (current()) cullingView.project(state.culling);
    } catch (error) {
      if (current()) fail(`建议读取失败。 ${error?.message ?? String(error)}`);
    } finally {
      cullingLoading = false;
      if (cullingNeedsRefresh) {
        cullingNeedsRefresh = false;
        void cullingFetchVisible();
      }
    }
  }

  /** V3-13/3.4：读取面板勾选的检查项（只读 DOM，不改状态）。 */
  function readCullingChecks() {
    const flags = {};
    for (const el of document.querySelectorAll(".culling-check")) {
      flags[el.dataset.check] = el.checked;
    }
    return checksFromFlags(flags);
  }

  async function cullingRun(refresh, retryFailed = false) {
    const ws = readWorkspace();
    if (!ws?.workspaceId || state.culling.starting) return;
    let request = state.cullingRequest;
    if (!retryFailed) {
      const scope = currentCullingScope(state.cullingScope ?? defaultCullingScope(ws.selected.length + state.selectedPairCards.size));
      if (scope.count === 0) {
        fail("没有可检查的照片，请调整筛选或勾选范围");
        return;
      }
      const checks = readCullingChecks();
      if (!anyCheck(checks)) {
        fail("请至少选择一项检查");
        return;
      }
      request = { workspaceId: ws.workspaceId, bindingGeneration: ws.bindingGeneration ?? 0,
        memberIds: scope.memberIds, checks };
    }
    if (!request || request.workspaceId !== ws.workspaceId
        || request.bindingGeneration !== (ws.bindingGeneration ?? 0)) return;
    const oldRun = state.culling.runId;
    const queryRevision = state.curationResult?.resultRevision;
    const attempt = {};
    state.culling = { ...state.culling, starting: attempt };
    cullingView.sync(state.culling);
    try {
      const { intent } = await invoke("prod_culling_alloc_intent");
      if (state.culling.starting !== attempt || ws.workspaceId !== readWorkspace()?.workspaceId) return;
      if (!retryFailed && (queryRevision !== state.curationResult?.resultRevision
        || request.memberIds.join() !== currentCullingScope(state.cullingScope ?? defaultCullingScope(readWorkspace().selected.length + state.selectedPairCards.size)).memberIds.join())) {
        fail("检查范围已变化，请核对后重新开始");
        return;
      }
      state.culling = markStarted(state.culling, intent);
      const { closed_eyes: closedEyes, ...options } = request.checks;
      const receipt = await invoke("prod_culling_start", {
        req: { ...request, checks: { ...options, closedEyes }, intent, refresh, retryFailed },
      });
      const adopted = adoptStart(state.culling, intent, receipt);
      if (adopted === state.culling) return;
      state.culling = { ...adopted, visible: cullingView.shown && state.culling.visible };
      state.cullingRequest = request;
      if (state.multiCompare.open && state.multiCompare.reviewRun !== receipt.runId) {
        clearCompareFrames();
        state.multiCompare = { ...state.multiCompare, reviewRun: null, reviewReason: null };
        renderMultiCompare();
      }
      if (oldRun !== null) tasks().dropAux("culling", oldRun);
      void cullingPollLoop(receipt.runId);
    } catch (error) {
      if (state.culling.starting === attempt) fail(`辅助选片未启动。 ${error?.message ?? String(error)}`);
    } finally {
      if (state.culling.starting === attempt) {
        state.culling = { ...state.culling, starting: null };
        cullingView.sync(state.culling);
      }
    }
  }

  async function cullingStop() {
    const intent = state.culling.activeIntent;
    const running = state.culling.runId !== null;
    state.culling = { ...state.culling, starting: null };
    if (intent === null) {
      cullingView.sync(state.culling);
      return;
    }
    if (!running) state.culling = markStopped(state.culling, intent);
    try {
      await invoke("prod_culling_cancel", { intent });
    } catch (error) {
      fail(`无法停止检查。 ${error?.message ?? String(error)}`);
    }
    cullingView.sync(state.culling);
  }

  async function refreshGridSets() {
    const { sets } = await invoke("prod_photo_set_list").catch(() => ({}));
    renderPhotoSetSidebar(sets ?? []);
  }

  function setCurationBarsVisible(on) {
    for (const id of ["curation-bar", "mark-bar"]) {
      const bar = document.getElementById(id);
      if (bar) bar.hidden = !on;
    }
    if (!on) {
      curationPanel.setCompareVisible(false);
      state.culling = hideSuggestions(state.culling);
    } else if (cullingView.shown) {
      state.culling = { ...state.culling, visible: true };
      void cullingFetchVisible();
    }
  }

  /** 从存档加载当前工作区已存标记（纯投影，不读像素；不依赖窗口是否仍在纯浏览态）。 */
  async function loadCurationMarks() {
    const ws = readWorkspace();
    if (!ws?.workspaceId) return;
    const loaded = await markCoordinator.load();
    if (!loaded.ok && !loaded.stale) {
      status(loaded.message ?? "标记暂不可读取，可重试读取");
    }
    // 轻量元数据按需补：设备/拍摄时间从 EXIF 前部探测，编辑状态查存档。
    try {
      const meta = await invoke("prod_curation_metadata", { workspaceId: ws.workspaceId });
      if (readWorkspace()?.workspaceId !== ws.workspaceId) return;
      state.curationMeta = {
        devices: meta?.devices ?? {},
        times: meta?.times ?? {},
        edited: meta?.edited ?? {},
        pending: meta?.pending ?? 0,
      };
      refreshCurationQuery();
    } catch {
      // 元数据补齐失败保留 null/unknown 投影，不误判为未编辑。
    }
  }



  function reset() {
    cancelPendingPhotoSetOpen();
    photoSetPreviewLoader.releaseAll();
    photoSetView?.closeEdit();
    photoSetView?.closeList();
    photoSetView?.closeVersions();
    photoSetView?.closeCandidate();
    photoSetView?.closeLayoutPanel();
    photoSetView?.closeDeleteConfirm();
    photoSetView?.closeLeave();
    state.photoSet = createSetState(null);
    state.photoSetOpen = false;
    state.photoSetSaving = false;
    state.photoSetVersions = null;
    state.photoSetInspect = null;
    state.photoSetInspectMeta = null;
    state.photoSetPreviewStates = {};
    state.photoSetOriginalChoice = null;
    state.photoSetLayoutPlan = null;
    state.photoSetLayoutTarget = null;
    state.photoSetLayoutAnchor = null;
    state.photoSetDeleteOpen = false;
    state.photoSetLeave = null;
    state.photoSetConflict = false;
    state.photoSetConflictDetail = null;
    state.lastExportBatchId = null;
    state.photoSetCreateScope = null;
    state.photoSetCreateChoices = {};
    state.photoSetCreateNote = "";
    state.photoSetCreateBusy = false;
    layoutBridge?.clearPending?.();
    state.returnToSet = null;
    document.getElementById("photo-set-return").hidden = true;
    pairConfirm = null;
    pairConfirmDialog.close();
    state.selectedPairCards.clear();
    state.expandedPairs.clear();
    lastAdvance = null;
    state.curationQuery = createCurationQuery();
    state.curationResult = { visible: [], resultRevision: "" };
    state.curationMeta = { devices: {}, times: {}, edited: {}, pending: 0 };
    const search = document.getElementById("curation-search");
    search.value = "";
    for (const filter of document.querySelectorAll(".curation-facet, #curation-reverse")) {
      filter.setAttribute("aria-pressed", "false");
    }
    document.getElementById("curation-sort").textContent = "排序：名称";
    cullingReset();
    markCoordinator.reset();
  }

  document.getElementById("photo-set-open").addEventListener("click", () => void refreshPhotoSetList());
  document.getElementById("photo-set-view-result")?.addEventListener("click", () => openSetExportResult());
  document.getElementById("photo-set-return").addEventListener("click", () => { void returnToPhotoSet(); });

  return {
    reset,
    refresh: refreshCurationQuery,
    loadMarks: loadCurationMarks,
    refreshSets: refreshGridSets,
    setVisible: setCurationBarsVisible,
    openNamedSetById,
    exitCompare: exitMultiCompare,
    enterMultiCompare: () => enterMultiCompare(),
    comparePlan,
    openPairConfirm,
    openSingleReview,
    markPhoto: (photoId) => markOnePhoto(photoId),
    markPhotoFlag: (photoId, flag) => markOnePhoto(photoId, flag, null, { allowAdvance: false }),
    undoMarks: () => undoMarks(),
    flagFor: (photoId) => flagOf(markCoordinator.currentMarks, photoId),
    flagLabel: (photoId) => MARK_LABEL[flagOf(markCoordinator.currentMarks, photoId)] ?? "未标记",
    /** 修图照片带读取的标记投影（不依赖窗口是否处于纯浏览态）。 */
    markView: () => {
      const snap = markCoordinator.snapshot();
      return {
        marksState: snap.readState,
        flags: snap.marks.flags ?? {},
        confirmedPairs: snap.marks.confirmedPairs ?? [],
        meta: { times: state.curationMeta.times, edited: state.curationMeta.edited },
      };
    },
    sortView: () => ({ key: state.curationQuery.sort, reverse: state.curationQuery.reverse }),
    /** V4-06/2.2：浏览查询的恢复与写回，供最近文件夹续接使用。 */
    /** V4-06/3.2：设置面板与选片工具栏共享自动前进偏好。 */
    setAutoAdvance: (on) => {
      autoAdvance = Boolean(on);
      saveAutoAdvance(prefStorage, autoAdvance);
      curationPanel.setAutoAdvance?.(autoAdvance);
    },
    queryView: () => ({ ...state.curationQuery }),
    /** V4-10/1：选片同步范围投影；勾选保留隐藏项，当前筛选按查询结果解析实际文件。 */
    syncScopeView: () => {
      const ws = readWorkspace();
      return {
        entries: curationEntriesProjection(),
        query: { ...state.curationQuery },
        selectedFiles: [...(ws?.selected ?? [])],
        selectedPairCards: [...state.selectedPairCards],
      };
    },
    /** V4-11/2：选片导出范围投影；按网格排序与当前筛选给出实际文件与隐藏项，复用组图取用规则。 */
    exportScopeView: () => {
      const ws = readWorkspace();
      const snap = markCoordinator.snapshot();
      return {
        workspace: ws
          ? {
            workspaceId: ws.workspaceId ?? null,
            currentPhotoId: ws.currentId ?? null,
            bindingGeneration: ws.bindingGeneration ?? 0,
            entries: ws.entries ?? [],
            selected: [...(ws.selected ?? [])],
            starIds: [...(ws.stars ?? ws.starIds ?? [])],
            stars: [...(ws.stars ?? ws.starIds ?? [])],
          }
          : null,
        entries: curationEntriesProjection(),
        query: { ...state.curationQuery },
        selectedFiles: [...(ws?.selected ?? [])],
        selectedPairCards: [...state.selectedPairCards],
        flags: { ...(snap.marks.flags ?? {}) },
        confirmedPairs: [...(snap.marks.confirmedPairs ?? [])],
        meta: { times: state.curationMeta.times, edited: state.curationMeta.edited },
      };
    },
    restoreQuery: (saved) => {
      if (!saved || typeof saved !== "object") return;
      state.curationQuery = createCurationQuery({
        ...(typeof saved.search === "string" ? { search: saved.search } : {}),
        ...(Array.isArray(saved.flags) ? { flags: saved.flags } : {}),
        ...(Array.isArray(saved.formats) ? { formats: saved.formats } : {}),
        ...(Array.isArray(saved.devices) ? { devices: saved.devices } : {}),
        ...(Array.isArray(saved.edited) ? { edited: saved.edited } : {}),
        ...(saved.sort === "time" || saved.sort === "name" ? { sort: saved.sort } : {}),
        ...(typeof saved.reverse === "boolean" ? { reverse: saved.reverse } : {}),
        ...(typeof saved.starredOnly === "boolean" ? { starredOnly: saved.starredOnly } : {}),
      });
      refreshCurationQuery();
    },
    ensureMarksLoaded: () => {
      const snap = markCoordinator.snapshot();
      if (snap.readState !== "ready" && snap.readState !== "loading") void loadCurationMarks();
    },
    get comparing() { return state.multiCompare.open; },
    get entries() { return state.curationResult.visible; },
    hasSelection: (id) => state.selectedPairCards.has(id),
    select(id, checked) {
      if (checked) state.selectedPairCards.add(id);
      else state.selectedPairCards.delete(id);
      updateMarkBar();
    },
    expandPair(id, open) {
      if (open) state.expandedPairs.add(id);
      else state.expandedPairs.delete(id);
      refreshCurationQuery();
    },
    clearSelection() { state.selectedPairCards.clear(); },
    filterStarred(starredOnly) {
      state.curationQuery = { ...state.curationQuery, starredOnly };
      refreshCurationQuery();
    },
  };
}
