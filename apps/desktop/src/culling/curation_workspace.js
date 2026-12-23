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
  MARK,
  MARK_LABEL,
  adoptBatch,
  adoptUndo,
  collectBatchTargets,
  createMarkState,
  flagOf,
  freezeBatch,
  nextFlag,
  rejectBatch,
  sourceSignature,
} from "./mark_controller.js";
import {
  applyFraming,
  closeCompare,
  createCompareState,
  setActiveSlot,
  setLinked,
  stepCandidate,
  toggleReference,
} from "./curation_compare.js";
import {
  createSetState,
  focusMember,
  moveMember,
  removeMember,
  setLayout,
  setMemberVariant,
  stepPage,
  wireMembers,
} from "./curation_set.js";
import { createCurationPanel } from "./curation_panel.js";
import { createPhotoSetDialog } from "./photo_set_dialog.js";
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
  markStarted,
  markStopped,
} from "./culling_controller.js";
import { createCullingView } from "./culling_view.js";
import { buildReviewCandidates, faceBoxOverlay } from "./culling_review.js";
import { stepPhotoId } from "./workspace_ui.js";

export function createCurationWorkspace({
  document, window, invoke, openTopLayer, closeTopLayer, readWorkspace,
  readPairs, readGridOpen, readBrowseMode, readActivation, view, tasks,
  setGridOpen, openModels, adoptOpened, adoptVariantReceipt, openNamedSetSync, openNamedSetExport, mayLeave, status, fail,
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
    // V3-06：选片查询 / 标记 / 多图比较 / 组图
    curationQuery: createCurationQuery(),
    curationResult: { visible: [], resultRevision: "" },
    curationMarks: createMarkState(),
    curationMeta: { devices: {}, times: {}, edited: {}, pending: 0 },
    multiCompare: createCompareState([]),
    photoSet: createSetState(null),
    returnToSet: null,
  };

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

  /**
   * V3-13/3.5：从相似提示进入复核。候选来自该照片的直接命中，按浏览顺序，
   * 跳过被筛选隐藏的对端；无候选时走单张只读大图；不借用也不改写网格勾选。
   */
  async function reviewFromSuggestion(photoId, item) {
    const plan = buildReviewCandidates(photoId, item, cullingResultIds());
    state.cullingReviewAnchor = photoId;
    clearCompareFrames();
    const candidates = [photoId, ...plan.candidates];
    state.multiCompare = { ...createCompareState(candidates, Math.min(4, candidates.length)),
      reference: 0, reviewRun: state.culling.runId };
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
        injectMarkButtons();
        reprojecting = false;
      });
    }).observe(cullingView.el.gridSlot, { childList: true });
  }

  /** V3-06/1.3：给每张卡片注入四态标记按钮（薄 DOM 层，不改组图视图的状态）。 */
  function injectMarkButtons() {
    if (!readGridOpen()) return;
    const slot = document.getElementById("grid-slot");
    if (!slot) return;
    for (const card of slot.querySelectorAll("[data-photo-card]")) {
      const id = card.dataset.photoCard;
      const flag = flagOf(state.curationMarks, id);
      let mark = card.querySelector(".photo-mark");
      if (!mark) {
        mark = document.createElement("button");
        mark.type = "button";
        mark.className = "photo-mark";
        mark.dataset.markPhoto = id;
        mark.addEventListener("click", (event) => {
          event.stopPropagation();
          void markOnePhoto(id);
        });
        (card.querySelector(".photo-card-actions") ?? card).append(mark);
      }
      mark.dataset.flag = String(flag);
      mark.textContent = flag ? MARK_LABEL[flag] : "标记";
      mark.setAttribute("aria-label", `标记：当前 ${MARK_LABEL[flag] ?? "未标记"}，点击切换`);
      card.dataset.flag = String(flag);
    }
  }

  /** 单张四态标记：photo_id 交给服务解析绑定，保证与批量/撤回同事务同语义。 */
  async function markOnePhoto(photoId, flag, seen = null) {
    const ws = readWorkspace();
    if (!ws?.workspaceId) return;
    const current = flagOf(state.curationMarks, photoId);
    const next = flag ?? nextFlag(current);
    const entry = curationEntriesProjection().find((e) => e.photoId === photoId || e.members.some((m) => m.photoId === photoId));
    const confirmed = confirmedPairFor(photoId);
    const item = confirmed
      ? { kind: "pair", pairId: confirmed.pairId, expectedRevision: confirmed.revision ?? 0, flag: next }
      : entry?.pairId
        ? { kind: "confirmPair", rawId: entry.pairRawId ?? photoId, jpegId: entry.pairJpegId ?? photoId, flag: next }
        : { kind: "file", photoId, expectedRevision: entry?.revision ?? 0, flag: next };
    const sig = sourceSignature({ sourceId: ws.workspaceId, queryKey: state.curationResult.resultRevision, focusId: ws.currentId });
    const frozen = freezeBatch(state.curationMarks, {
      scope: ws.workspaceId,
      targets: [item],
      signature: sig,
      advanceTo: stepPhotoId(ws, 1),
    });
    state.curationMarks = frozen.state;
    const intent = frozen.intent;
    try {
      await invoke("prod_curation_apply_marks", { req: { ...frozen.request, seen } });
      const flags = { [photoId]: next };
      if (entry?.pairJpegId) flags[entry.pairJpegId] = next;
      if (entry?.pairRawId) flags[entry.pairRawId] = next;
      const adopted = adoptBatch(state.curationMarks, intent, { applied: 1 }, {
        signature: sig,
        flags,
        revisions: { [photoId]: (entry?.revision ?? 0) + 1 },
      });
      state.curationMarks = { ...adopted.state, canUndo: true };
      refreshCurationQuery();
      injectMarkButtons();
      if (state.multiCompare.open) renderMultiCompare();
      void loadCurationMarks();
    } catch (error) {
      state.curationMarks = rejectBatch(state.curationMarks, intent);
      fail(`${error?.message || error}：标记未保存`);
    }
  }

  /** 已确认配对：服务返回 pairs（按 rawId），两侧 photoId 都能查到。 */
  function confirmedPairFor(photoId) {
    const pairs = state.curationMarks.confirmedPairs ?? [];
    return pairs.find((p) => p.rawId === photoId || p.jpegId === photoId) ?? null;
  }

  // ---- V3-06 · 筛选、标记、多图比较、组图 ----

  /** 把工作区条目投影成查询模块需要的轻量字段（含 V3-05 配对合并与已存标记）。 */
  function curationEntriesProjection() {
    const ws = readWorkspace();
    if (!ws?.workspaceId) return [];
    const pairView = readPairs();
    const stars = new Set(ws.stars ?? []);
    const byId = new Map(ws.entries.map((entry) => [entry.photoId, entry]));
    const flagBySha = state.curationMarks.flags ?? {};
    const meta = state.curationMeta ?? {};
    const deviceOf = (id) => meta.devices?.[id] ?? null;
    const timeOf = (id) => meta.times?.[id] ?? null;
    const editedOf = (id) => meta.edited?.[id] ?? null;
    const entries = [];
    for (const e of ws.entries) {
      const anchor = pairView?.anchorOf?.get(e.photoId);
      const explicitSide = state.expandedPairs.has(anchor);
      if (!explicitSide && anchor && anchor !== e.photoId) continue;
      const pair = pairView?.byAnchor?.get(anchor) ?? confirmedPairFor(e.photoId);
      const memberIds = !explicitSide && pair ? [pair.rawId, pair.jpegId] : [e.photoId];
      const members = memberIds.filter((id) => byId.has(id)).map((id) => ({
        photoId: id, name: byId.get(id).name, format: formatOfName(byId.get(id).name),
        device: deviceOf(id), edited: editedOf(id), time: timeOf(id), starred: stars.has(id),
        primary: !pair || id === pair.rawId,
      }));
      entries.push({
        photoId: e.photoId,
        name: e.name,
        explicitSide,
        flag: flagBySha[e.photoId] ?? MARK.none,
        members,
        format: formatOfName(e.name),
        device: deviceOf(e.photoId),
        edited: editedOf(e.photoId),
        time: timeOf(e.photoId),
        pairId: pair ? `${pair.rawId}|${pair.jpegId}` : null,
        pairRawId: pair?.rawId ?? null,
        pairJpegId: pair?.jpegId ?? null,
        revision: state.curationMarks.revisions?.[e.photoId] ?? 0,
        failed: e.failed,
      });
    }
    return entries;
  }

  function formatOfName(name = "") {
    const ext = String(name).split(".").pop()?.toLowerCase();
    if (["nef", "cr3", "cr2", "arw", "raf", "dng", "orf", "rw2"].includes(ext)) return "raw";
    return ext === "jpg" ? "jpeg" : ext ?? "";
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
          ?? document.getElementById("grid-back");
        next.focus({ preventScroll: Boolean(card) });
      }
      void view().refreshThumbs();
    }
    if (previous !== state.curationResult.resultRevision && cullingView.shown) void cullingFetchVisible();
    curationPanel.renderConditions(
      activeConditions(state.curationQuery),
      (cond) => {
        state.curationQuery = removeCondition(state.curationQuery, cond);
        refreshCurationQuery();
      },
    );
    updateMarkBar();
  }

  function selectedPhotoIds() {
    return new Set([...(readWorkspace()?.selected ?? []), ...state.selectedPairCards]);
  }

  function updateMarkBar() {
    const checked = [...selectedPhotoIds()];
    const { targets, hidden } = collectBatchTargets(
      checked,
      curationEntriesProjection(),
      state.curationResult.visible.map((e) => e.photoId),
    );
    curationPanel.renderMarkBar({
      selectedCount: checked.length,
      resultCount: state.curationResult.visible.length,
      hiddenCount: hidden.length,
      canUndo: state.curationMarks.pending === null && state.curationMarks.canUndo === true,
    });
    // V3-13/2.1：筛选/勾选变化后同步辅助选片范围说明（仅面板可见时）。
    if (cullingView.shown) refreshCullingScopeNote();
    return { targets, hidden };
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
        curationPanel.el.sort.textContent = `排序：${state.curationQuery.sort === "name" ? "名称" : "拍摄时间"}`;
      } else if (change.reverse !== undefined) {
        state.curationQuery = { ...state.curationQuery, reverse: change.reverse };
      } else if (change.search !== undefined) {
        state.curationQuery = { ...state.curationQuery, search: change.search };
      }
      refreshCurationQuery();
    },
    onMarkBatch: (flag) => { void batchMark(flag); },
    onUndoMarks: () => { void undoMarks(); },
    onEnterCompare: () => { void enterMultiCompare(); },
    onExitCompare: () => { void exitMultiCompare(); },
    onCompareFraming: (op) => { void applyCompareFraming(op); },
    onNotice: (text) => status(text),
  });

  const photoSetDialog = createPhotoSetDialog({
    document,
    openTopLayer,
    closeTopLayer,
    onList: () => { void refreshPhotoSetList(); },
    onCreate: (name) => { void createPhotoSet(name); },
    onOpen: (arg) => { void handlePhotoSetOpen(arg); },
    onSave: (op) => { void handlePhotoSetSave(op); },
    onDelete: () => { void deleteCurrentPhotoSet(); },
    onSync: () => {
      const { setId, revision } = state.photoSet;
      if (!setId) return;
      photoSetDialog.closeEdit();
      photoSetDialog.closeList();
      void openNamedSetSync({ setId, revision }, () => {
        photoSetDialog.openEdit();
      });
    },
    onExport: () => {
      const { setId, revision, displayName, members } = state.photoSet;
      if (!setId) return;
      photoSetDialog.closeEdit();
      photoSetDialog.closeList();
      openNamedSetExport({ setId, revision, displayName, members }, () => photoSetDialog.openEdit());
    },
    onNotice: (text) => status(text),
  });

  /** 冻结并提交一批四态标记；来源签名未变才接纳回执与自动前进。 */
  async function batchMark(flag) {
    const ws = readWorkspace();
    if (!ws?.workspaceId) return;
    const wsId = ws.workspaceId;
    const { targets } = updateMarkBar();
    if (!targets.length) {
      status("请先在结果中勾选照片");
      return;
    }
    const entries = curationEntriesProjection();
    const items = [];
    const flags = {};
    const revisions = {};
    for (const t of targets) {
      const entry = entries.find((e) => e.photoId === t.photoId);
      const newFlag = flag ?? nextFlag(flagOf(state.curationMarks, t.photoId));
      const confirmed = confirmedPairFor(t.photoId);
      if (confirmed) {
        items.push({ kind: "pair", pairId: confirmed.pairId, expectedRevision: confirmed.revision ?? 0, flag: newFlag });
      } else if (entry?.pairId) {
        items.push({ kind: "confirmPair", rawId: entry.pairRawId, jpegId: entry.pairJpegId, flag: newFlag });
      } else {
        items.push({ kind: "file", photoId: t.photoId, expectedRevision: t.expectedRevision, flag: newFlag });
      }
      flags[t.photoId] = newFlag;
      if (entry?.pairJpegId) flags[entry.pairJpegId] = newFlag;
      if (entry?.pairRawId) flags[entry.pairRawId] = newFlag;
      revisions[t.photoId] = (t.expectedRevision ?? 0) + 1;
    }
    const sig = sourceSignature({ sourceId: wsId, queryKey: state.curationResult.resultRevision, focusId: ws.currentId });
    const frozen = freezeBatch(state.curationMarks, {
      scope: wsId,
      targets: items,
      signature: sig,
      advanceTo: null,
    });
    state.curationMarks = frozen.state;
    const intent = frozen.intent;
    try {
      await invoke("prod_curation_apply_marks", { req: frozen.request });
      const adopted = adoptBatch(state.curationMarks, intent, { applied: items.length }, {
        signature: sig,
        flags,
        revisions,
      });
      state.curationMarks = { ...adopted.state, canUndo: true };
      refreshCurationQuery();
      status(`已标记 ${items.length} 张`);
    } catch (error) {
      state.curationMarks = rejectBatch(state.curationMarks, intent);
      fail(`${error?.message || error}：标记未保存`);
    }
  }

  async function undoMarks() {
    const ws = readWorkspace();
    if (!ws?.workspaceId) return;
    try {
      const out = await invoke("prod_curation_undo_marks", { scope: ws.workspaceId });
      // 撤回后端按 undo 记录恢复；前端重新拉取权威标记投影。
      const marks = await invoke("prod_curation_marks", { workspaceId: ws.workspaceId });
      if (readWorkspace()?.workspaceId !== ws.workspaceId) return;
      state.curationMarks = { ...adoptUndo(state.curationMarks, out?.undone === true, marks?.flags ?? {}), canUndo: false };
      state.curationMarks.revisions = marks?.revisions ?? {};
      state.curationMarks.confirmedPairs = marks?.pairs ?? [];
      refreshCurationQuery();
      if (state.multiCompare.open) renderMultiCompare();
      status(out?.undone ? "已撤回上次改标" : "没有可撤回的改标");
    } catch (error) {
      fail(`${error?.message || error}：撤回失败`);
    }
  }

  /** 从勾选照片进入多图比较（纯浏览，不建编辑会话）。 */
  async function enterMultiCompare() {
    const selected = selectedPhotoIds();
    if (selected.size < 2) {
      status("请勾选至少两张照片再进入比较");
      return;
    }
    const ordered = curationEntriesProjection()
      .filter((e) => selected.has(e.photoId))
      .map((e) => e.photoId);
    clearCompareFrames();
    state.cullingReviewAnchor = null;
    state.multiCompare = createCompareState(ordered, Math.min(4, Math.max(2, ordered.length)));
    curationPanel.setCompareVisible(true);
    renderMultiCompare();
    document.getElementById("multi-compare-close").focus({ preventScroll: true });
    status(`已比较 ${ordered.length} 张 · 固定参考后可换候选`);
  }

  const compareFrames = new Map();
  const comparePending = new Map();
  let compareEpoch = 0;

  function clearCompareFrames() {
    compareEpoch += 1;
    for (const frame of compareFrames.values()) if (frame.url) URL.revokeObjectURL(frame.url);
    compareFrames.clear();
    comparePending.clear();
  }

  function renderMultiCompare() {
    const names = (id) => readWorkspace()?.entries?.find((e) => e.photoId === id)?.name ?? id;
    const sourceOf = (id) => formatOfName(names(id)) === "raw" ? "初始 RAW 显影" : "未编辑原片";
    curationPanel.renderCompare(state.multiCompare, {
      nameOf: names,
      sourceOf,
      frameOf: (id) => compareFrames.get(id) ?? null,
      flagOf: (id) => MARK_LABEL[flagOf(state.curationMarks, id)] ?? "未标记",
      boxOf: (id) => state.multiCompare.framings[id]?.mode === "zoom" ? null
        : faceBoxOverlay(state.culling?.suggestions?.[id]),
      onToggleReference: (i) => { state.multiCompare = toggleReference(state.multiCompare, i); renderMultiCompare(); },
      onRotate: (i, dir) => {
        state.multiCompare = stepCandidate(setActiveSlot(state.multiCompare, i), dir);
        renderMultiCompare();
      },
      onActivate: (i) => { state.multiCompare = setActiveSlot(state.multiCompare, i); renderMultiCompare(); },
      onMark: (id) => markComparedPhoto(id),
      onRetry: (id) => { compareFrames.delete(id); renderMultiCompare(); },
      onPan: (i, cx, cy) => {
        state.multiCompare = applyFraming(setActiveSlot(state.multiCompare, i), { cx, cy });
        renderMultiCompare();
      },
    });
    loadCompareFrames();
  }

  function markComparedPhoto(id, flag) {
    const frame = compareFrames.get(id);
    if (!frame?.sha) return;
    void markOnePhoto(id, flag, [id, frame.sha]);
  }

  async function loadCompareFrames() {
    const ws = readWorkspace();
    if (!ws?.workspaceId || !state.multiCompare.open) return;
    const epoch = compareEpoch;
    const stateNow = state.multiCompare;
    const slots = new Set(stateNow.slots.filter(Boolean));
    for (const [id, frame] of compareFrames) {
      if (slots.has(id)) continue;
      if (frame.url) URL.revokeObjectURL(frame.url);
      compareFrames.delete(id);
    }
    // 同一时刻只准备一格，前台可继续选择或关闭。换格后的旧图不会回填。
    if (comparePending.size > 0) return;
    const active = stateNow.slots[stateNow.active];
    const ordered = [...new Set([active, ...slots].filter(Boolean))];
    for (const id of ordered) {
      const framing = stateNow.framings[id];
      const dpr = window.devicePixelRatio || 1;
      const slotIndex = stateNow.slots.indexOf(id);
      const box = document.querySelector(`[data-compare-slot="${slotIndex}"] .compare-slot-image`);
      const region = framing?.mode === "zoom" ? [framing.cx, framing.cy,
        Math.max(1, (box?.clientWidth || 560) * dpr), Math.max(1, (box?.clientHeight || 320) * dpr)] : null;
      const key = JSON.stringify(region);
      if (compareFrames.get(id)?.key === key) continue;
      comparePending.set(id, epoch);
      const current = () => epoch === compareEpoch && state.multiCompare.open
        && readWorkspace()?.workspaceId === ws.workspaceId
        && readWorkspace()?.bindingGeneration === ws.bindingGeneration
        && state.multiCompare.slots.includes(id) && state.multiCompare.framings[id] === framing;
      try {
        const bytes = await invoke("prod_culling_review", { req: {
          workspaceId: ws.workspaceId, bindingGeneration: ws.bindingGeneration,
          runId: stateNow.reviewRun ?? null, photoId: id, region,
        } });
        if (!current()) return;
        const data = new Uint8Array(bytes);
        const sha = new TextDecoder().decode(data.subarray(0, 64));
        const old = compareFrames.get(id)?.url;
        if (old) URL.revokeObjectURL(old);
        compareFrames.set(id, { key, sha, original: region !== null,
          url: URL.createObjectURL(new Blob([data.subarray(64)], { type: "image/png" })) });
      } catch (error) {
        if (current()) {
          const old = compareFrames.get(id)?.url;
          if (old) URL.revokeObjectURL(old);
          compareFrames.set(id, { key, error: error?.message ?? String(error) });
          void cullingFetchVisible();
        }
      } finally {
        if (comparePending.get(id) === epoch) comparePending.delete(id);
        if (epoch === compareEpoch && state.multiCompare.open) renderMultiCompare();
      }
      return;
    }
  }

  function exitMultiCompare() {
    const anchor = state.cullingReviewAnchor;
    clearCompareFrames();
    state.multiCompare = closeCompare(state.multiCompare);
    state.cullingReviewAnchor = null;
    curationPanel.setCompareVisible(false);
    if (anchor) {
      const pair = readPairs()?.anchorOf?.get(anchor);
      const id = state.expandedPairs.has(pair) ? anchor : pair ?? anchor;
      const target = document.querySelector(`#grid-slot [data-open-photo="${CSS.escape(id)}"]`);
      (target ?? cullingView.el.open)?.focus({ preventScroll: true });
    }
  }

  async function applyCompareFraming(op) {
    if (op.linked !== undefined) {
      state.multiCompare = setLinked(state.multiCompare, op.linked);
    } else if (op.mode === "fit") {
      state.multiCompare = applyFraming(state.multiCompare, { cx: 0.5, cy: 0.5, scale: 1 });
    } else if (op.mode === "original") {
      const face = state.culling.suggestions[state.multiCompare.slots[state.multiCompare.active]]?.suggestions
        ?.find((suggestion) => suggestion.faceBox)?.faceBox;
      const center = face ? { cx: face[0] + face[2] / 2, cy: 1 - face[1] - face[3] / 2 } : {};
      state.multiCompare = applyFraming(state.multiCompare, { ...center, scale: 2 });
    }
    renderMultiCompare();
  }

  document.getElementById("grid-view")?.addEventListener("keydown", (event) => {
    if (state.multiCompare.open && event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      exitMultiCompare();
      return;
    }
    if (!state.multiCompare.open || event.isComposing || event.metaKey || event.ctrlKey || event.altKey
        || event.target?.matches("input, textarea, select, [contenteditable]")) return;
    const flags = { "0": MARK.none, "1": MARK.picked, "2": MARK.selected, x: MARK.rejected };
    const flag = flags[event.key.toLowerCase()];
    if (flag === undefined) return;
    event.preventDefault();
    event.stopPropagation();
    markComparedPhoto(state.multiCompare.slots[state.multiCompare.active], flag);
  });

  // ---- 命名组图弹窗 ----

  async function refreshPhotoSetList() {
    try {
      const payload = await invoke("prod_photo_set_list");
      renderPhotoSetSidebar(payload?.sets ?? []);
      photoSetDialog.renderList(payload?.sets ?? []);
      photoSetDialog.openList();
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
    const workspace = readWorkspace();
    const selected = selectedPhotoIds();
    if (!workspace || !selected.size) {
      photoSetDialog.setListNote("请先勾选照片再新建组图");
      return;
    }
    const photoIds = workspace.entries.filter((entry) => selected.has(entry.photoId)).map((entry) => entry.photoId);
    try {
      await invoke("prod_photo_set_create", {
        req: { workspaceId: workspace.workspaceId, displayName: name,
          layout: { perPage: 9, aspectMode: "original", targetRatio: "1:1" }, photoIds },
      });
      photoSetDialog.setListNote(`已新建组图 ${name}`);
      await refreshPhotoSetList();
    } catch (error) {
      photoSetDialog.setListNote(`${error?.message || error}`);
    }
  }

  async function handlePhotoSetOpen(arg) {
    if (arg.step !== undefined) {
      state.photoSet = stepPage(state.photoSet, arg.step);
      renderPhotoSetEdit();
      return;
    }
    if (!arg.setId) return;
    try {
      const detail = await invoke("prod_photo_set_detail", { setId: arg.setId });
      state.photoSet = createSetState(detail);
      photoSetDialog.openEdit();
      renderPhotoSetEdit();
    } catch (error) {
      photoSetDialog.setListNote(`${error?.message || error}：组图未打开`);
    }
  }

  function renderPhotoSetEdit() {
    photoSetDialog.renderEdit(state.photoSet, {
      onSetVariant: (memberId) => {
        // 版本选择当前固定为原片（空 variantId）；切版本走精修入口另建后再选。
        state.photoSet = setMemberVariant(state.photoSet, memberId, "");
        renderPhotoSetEdit();
      },
      onMove: (index, delta) => {
        const target = index + delta;
        if (target < 0 || target >= state.photoSet.members.length) return;
        state.photoSet = moveMember(state.photoSet, index, target);
        renderPhotoSetEdit();
      },
      onRemove: (memberId) => {
        state.photoSet = removeMember(state.photoSet, memberId);
        renderPhotoSetEdit();
      },
      onAdd: () => {},
      onEditMember: (memberId) => { void beginSetMemberEdit(memberId); },
    });
  }

  async function beginSetMemberEdit(memberId) {
    const setId = state.photoSet.setId;
    const open = () => editSetMember(setId, memberId);
    try {
      if (await mayLeave(open)) await open();
    } catch (error) {
      photoSetDialog.setEditNote(String(error));
    }
  }

  /** 从组图成员进入精修：先核对绑定，打开成功后才离开组图。 */
  async function editSetMember(setId, memberId) {
    try {
      if (state.photoSet.setId !== setId) return;
      const info = await invoke("prod_photo_set_member_edit", {
        req: { setId, memberId },
      });
      const opened = await invoke("prod_open", { path: info.path });
      state.photoSet = focusMember(state.photoSet, memberId);
      photoSetDialog.closeEdit();
      photoSetDialog.closeList();
      await adoptOpened(opened, info.path);
      if (info.variantId) {
        await invoke("prod_variant_switch", {
          req: {
            workspaceId: opened.workspaceId || readWorkspace()?.workspaceId || "",
            photoId: opened?.currentPhotoId ?? "",
            activationId: readActivation(),
            variantId: opened.variant?.variantId ?? null,
            targetVariantId: info.variantId,
          },
        }).then(adoptVariantReceipt).catch(() => { status("引用的版本暂不可用，已按原片起点打开"); });
      }
      state.returnToSet = { setId, memberId };
      document.getElementById("photo-set-return").hidden = false;
      status(`已进入组图成员精修${info.verified ? "" : "（原片未核验，按路径打开）"}`);
    } catch (error) {
      photoSetDialog.setEditNote(`${error?.message || error}：无法进入该成员，当前位置未变`);
    }
  }

  async function handlePhotoSetSave(op) {
    if (op.name) state.photoSet = { ...state.photoSet, displayName: op.name };
    if (op.perPage !== undefined) state.photoSet = setLayout(state.photoSet, { perPage: op.perPage });
    if (op.cycleAspect) {
      const nextMode = state.photoSet.aspectMode === "original" ? "target" : "original";
      state.photoSet = setLayout(state.photoSet, { aspectMode: nextMode });
    }
    renderPhotoSetEdit();
    try {
      await invoke("prod_photo_set_rewrite", {
        req: {
          setId: state.photoSet.setId,
          expectedRevision: state.photoSet.revision,
          displayName: state.photoSet.displayName,
          layout: {
            perPage: state.photoSet.perPage,
            aspectMode: state.photoSet.aspectMode,
            targetRatio: state.photoSet.targetRatio,
          },
          lastMemberId: state.photoSet.lastMemberId,
          members: wireMembers(state.photoSet),
        },
      });
      state.photoSet = { ...state.photoSet, revision: state.photoSet.revision + 1 };
      photoSetDialog.setEditNote("已保存");
    } catch (error) {
      photoSetDialog.setEditNote(`${error?.message || error}：保存失败，保留上次结构`);
    }
  }

  async function deleteCurrentPhotoSet() {
    if (!state.photoSet.setId) return;
    try {
      await invoke("prod_photo_set_delete", {
        req: { setId: state.photoSet.setId, expectedRevision: state.photoSet.revision },
      });
      photoSetDialog.closeEdit();
      await refreshPhotoSetList();
    } catch (error) {
      photoSetDialog.setEditNote(`${error?.message || error}：删除失败`);
    }
  }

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

  /** 从存档加载当前工作区已存标记（纯投影，不读像素）。 */
  async function loadCurationMarks() {
    const ws = readWorkspace();
    if (!ws?.workspaceId || !readBrowseMode()) return;
    try {
      const payload = await invoke("prod_curation_marks", { workspaceId: ws.workspaceId });
      if (readWorkspace()?.workspaceId !== ws.workspaceId) return;
      state.curationMarks = {
        ...state.curationMarks,
        flags: payload?.flags ?? {},
        revisions: payload?.revisions ?? {},
        confirmedPairs: payload?.pairs ?? [],
      };
      refreshCurationQuery();
    } catch {
      // 标记读取失败只留空投影，不挡浏览。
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
    state.returnToSet = null;
    document.getElementById("photo-set-return").hidden = true;
    state.selectedPairCards.clear();
    state.expandedPairs.clear();
    state.curationQuery = createCurationQuery();
    state.curationResult = { visible: [], resultRevision: "" };
    state.curationMarks = createMarkState();
    state.curationMeta = { devices: {}, times: {}, edited: {}, pending: 0 };
    const search = document.getElementById("curation-search");
    search.value = "";
    for (const filter of document.querySelectorAll(".curation-facet, #curation-reverse")) {
      filter.setAttribute("aria-pressed", "false");
    }
    document.getElementById("curation-sort").textContent = "排序：名称";
    cullingReset();
  }

  document.getElementById("photo-set-open").addEventListener("click", () => void refreshPhotoSetList());
  document.getElementById("photo-set-return").addEventListener("click", () => {
    const anchor = state.returnToSet;
    if (!anchor || state.photoSet.setId !== anchor.setId) return;
    renderPhotoSetEdit();
    photoSetDialog.openEdit();
    const members = Array.from(photoSetDialog.el.members.children);
    members.find((row) => row.dataset.memberId === anchor.memberId)?.querySelector("button")?.focus();
  });

  return {
    reset,
    refresh: refreshCurationQuery,
    loadMarks: loadCurationMarks,
    refreshSets: refreshGridSets,
    setVisible: setCurationBarsVisible,
    exitCompare: exitMultiCompare,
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
