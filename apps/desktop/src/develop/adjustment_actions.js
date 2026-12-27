import {
  buildFormalSyncRequest,
  captureSyncSource,
  presentTargets,
  syncFileType,
  syncUnavailableReason,
} from "../shared/sync_confirm.js";
import {
  allProjectItems,
  defaultCollapsedGroups,
  defaultProjectKeys,
  hasRequestableProject,
  hiddenSelectionNote,
  projectItemNote,
  projectRequestParts,
  syncProjectView,
  toggleProjectGroup,
} from "../shared/sync_projects.js";
import {
  buildCullingSyncScope,
  buildSelectedSyncTargets,
} from "../shared/sync_entry.js";
import {
  applyProjectCombo,
  comboApplyText,
  comboDeleteText,
  comboScopeText,
  comboSelectionScope,
  comboSaveText,
  deleteProjectCombo,
  loadProjectCombos,
  saveProjectCombos,
  upsertProjectCombo,
} from "../shared/sync_project_combos.js";
import { SyncRowLoader } from "../shared/sync_row_loader.js";
import { syncResultSummary } from "../shared/sync_results.js";
import {
  buildSyncCompareRows,
  createSyncCompareState,
  findSyncCompareRowIndex,
  resolveSyncCompareKey,
  selectSyncCompareRow,
  setSyncComparePane,
  setSyncCompareSide,
  shouldAcceptSyncPreview,
  stepSyncCompareRow,
  syncComparePosition,
  syncImpactRows,
  syncMaskActionLabel,
  syncPortraitActionLabel,
  syncPortraitStrengthLabel,
  syncReasonLabel,
} from "../shared/sync_compare.js";
import {
  createItemSelection,
  orderedTargets,
} from "../shell/c10_ui.js";
import { selectedPhotoIds } from "../culling/workspace_ui.js";

export function createAdjustmentActions({
  document, invoke, openTopLayer, closeTopLayer, taskController, readEditorContext, refreshVariantIdentity,
  refreshPresets, fail, status, clearError, refreshSyncResults,
  prepareSyncEntry, readSyncScope, readCullingAnchor, restoreCullingAnchor,
}) {
  const syncOpenBtn = document.getElementById("sync-open");
  const syncStopBtn = document.getElementById("sync-stop");
  const presetNameEl = document.getElementById("c10-name");
  const c10DialogEl = document.getElementById("c10-dialog");
  const c10TitleEl = document.getElementById("c10-title");
  const c10NoteEl = document.getElementById("c10-note");
  const c10ItemsEl = document.getElementById("c10-items");
  const confirmBtn = document.getElementById("c10-confirm");
  const previewEl = document.getElementById("sync-preview");
  const previewMessage = document.getElementById("sync-preview-message");
  const scopeEl = document.getElementById("sync-scope");
  const scopeSelectedBtn = document.getElementById("sync-scope-selected");
  const scopeFilteredBtn = document.getElementById("sync-scope-filtered");
  const scopeSelectedCount = document.getElementById("sync-scope-selected-count");
  const scopeFilteredCount = document.getElementById("sync-scope-filtered-count");
  const scopeHiddenWrap = document.getElementById("sync-scope-hidden-wrap");
  const scopeHiddenCheck = document.getElementById("sync-scope-include-hidden");
  const scopeHiddenCount = document.getElementById("sync-scope-hidden-count");
  const scopeNote = document.getElementById("sync-scope-note");
  const summaryEl = document.getElementById("sync-summary");

  const state = {
    c10Candidates: null,
    c10Selection: null,
    c10Confirm: null,
    syncCandidates: null,
    projectModifiedOnly: false,
    projectCollapsed: new Set(),
    projectCombos: [],
    comboNote: "",
    portraitChoices: new Map(),
    rowConflictChoices: new Map(),
    syncCompare: null,
    syncCompareRows: [],
    syncPreviewRows: [],
    syncJobId: null,
    syncPoll: null,
    syncPrecheck: null,
    syncPresented: null,
    syncResultLabels: new Map(),
    reviewSync: null,
    syncThumbs: new Map(),
    syncThumbEpoch: 0,
  };

  function rememberSyncItemLabels() {
    const labels = new Map(
      allProjectItems(state.syncCandidates).map((item) => [item.key, item.label]),
    );
    state.syncResultLabels = labels;
    taskController.setSyncItemLabels?.([...labels]);
  }

  function syncLabelOf(key) {
    return state.syncResultLabels?.get(key) ?? key;
  }

  // ---- C10：按项同步与「我的预设」----
  // 两个入口共用同一套 C05 项选择器；组件只发选择结果，语义与校验都在服务里。
  async function c10Candidates() {
    if (!state.c10Candidates) state.c10Candidates = await invoke("prod_preset_candidates");
    return state.c10Candidates;
  }

  function renderItemChecks(items) {
    const picked = state.c10Selection;
    const current = picked?.keys() ?? [];
    c10ItemsEl.replaceChildren(...items.map((item) => {
      const label = document.createElement("label");
      const box = document.createElement("input");
      box.type = "checkbox";
      box.dataset.key = item.key;
      box.checked = current.includes(item.key);
      box.addEventListener("change", () => {
        picked?.toggle(item.key);
        if (state.reviewSync) invalidateSyncReview(true);
      });
      label.append(box, document.createTextNode(item.label));
      return label;
    }));
  }

  function openItemDialog({ title, note, items, keys, projects = null, onConfirm }) {
    resetSyncReview();
    c10DialogEl.classList.toggle("sync-mode", Boolean(projects));
    state.c10Confirm = onConfirm;
    c10TitleEl.textContent = title;
    c10NoteEl.textContent = note;
    const syncPanel = document.getElementById("sync-targets");
    if (syncPanel) syncPanel.hidden = true;
    const maskPanel = document.getElementById("sync-masks");
    if (maskPanel) maskPanel.hidden = true;
    if (projects) {
      // V4-10/3：同步确认窗按分组显示候选；默认勾选来自服务对已确认来源的判定。
      state.syncCandidates = projects;
      rememberSyncItemLabels();
      state.syncCompare = createSyncCompareState();
      const picked = createItemSelection(allProjectItems(projects).map((item) => ({ key: item.key })));
      picked.set(defaultProjectKeys(projects));
      state.c10Selection = picked;
      state.projectModifiedOnly = false;
      state.projectCollapsed = new Set(defaultCollapsedGroups(projects, picked.keys(), false));
      // V4-10/4：本机偏好中的常用项目组合；读取异常时按空列表回到默认选择。
      state.projectCombos = loadProjectCombos(comboStorage());
      state.comboNote = "";
      const comboNameEl = document.getElementById("sync-combo-name");
      if (comboNameEl) comboNameEl.value = "";
      if (c10ItemsEl) c10ItemsEl.hidden = true;
      renderSyncProjects();
    } else {
      state.syncCandidates = null;
      const projectsEl = document.getElementById("sync-projects");
      if (projectsEl) {
        projectsEl.hidden = true;
        projectsEl.replaceChildren();
      }
      if (c10ItemsEl) c10ItemsEl.hidden = false;
      const picked = createItemSelection(items);
      if (keys?.length) picked.set(keys);
      state.c10Selection = picked;
      renderItemChecks(items);
    }
    confirmBtn.disabled = false;
    confirmBtn.textContent = "确认";
    c10DialogEl.hidden = false;
    // UI03 D3：确认窗初始焦点在始终可用的「取消」，加载完成不抢焦点。
    const cancel = document.getElementById("c10-cancel");
    openTopLayer(c10DialogEl, cancel, () => cancel.click());
    clearError();
  }

  function comboStorage() {
    return document.defaultView?.localStorage
      ?? (typeof localStorage !== "undefined" ? localStorage : null);
  }

  /** V4-10/4：项目组合区：命名保存、覆盖、删除与保存范围提示。 */
  function renderSyncCombos() {
    const bar = document.getElementById("sync-combos");
    const catalog = state.syncCandidates;
    if (!bar) return;
    if (!catalog) {
      bar.hidden = true;
      return;
    }
    bar.hidden = false;
    const select = document.getElementById("sync-combo-select");
    const apply = document.getElementById("sync-combo-apply");
    const remove = document.getElementById("sync-combo-delete");
    const overwrite = document.getElementById("sync-combo-overwrite");
    if (select) {
      const current = select.value;
      const placeholder = document.createElement("option");
      placeholder.value = "";
      placeholder.textContent = state.projectCombos.length ? "选择已保存组合" : "尚无已保存组合";
      select.replaceChildren(placeholder, ...state.projectCombos.map((combo) => {
        const option = document.createElement("option");
        option.value = combo.name;
        option.textContent = `${combo.name}（${combo.keys.length} 项）`;
        return option;
      }));
      select.value = state.projectCombos.some((combo) => combo.name === current) ? current : "";
      const hasCombo = Boolean(select.value);
      if (apply) apply.disabled = !hasCombo;
      if (remove) remove.disabled = !hasCombo;
      if (overwrite) overwrite.disabled = !hasCombo;
    }
    const scopeEl = document.getElementById("sync-combo-scope");
    if (scopeEl) {
      scopeEl.textContent = comboScopeText(comboSelectionScope(catalog, state.c10Selection?.keys() ?? []));
    }
    const noteEl = document.getElementById("sync-combo-note");
    if (noteEl) {
      noteEl.hidden = !state.comboNote;
      noteEl.textContent = state.comboNote || "";
    }
  }

  function applySelectedProjectCombo() {
    const review = state.reviewSync;
    const select = document.getElementById("sync-combo-select");
    const combo = state.projectCombos.find((entry) => entry.name === select?.value);
    if (!review || !combo || !state.syncCandidates) return;
    const result = applyProjectCombo(state.syncCandidates, combo);
    state.c10Selection.set(result.selectedKeys);
    state.projectCollapsed = new Set(
      defaultCollapsedGroups(state.syncCandidates, result.selectedKeys, state.projectModifiedOnly),
    );
    state.comboNote = comboApplyText(combo.name, result);
    invalidateSyncReview(true);
    renderSyncProjects();
    previewMessage.textContent = state.comboNote;
  }

  function saveProjectComboFromSelection(overwriteSelected) {
    if (!state.syncCandidates) return;
    const nameInput = document.getElementById("sync-combo-name");
    const select = document.getElementById("sync-combo-select");
    const name = overwriteSelected ? (select?.value ?? "") : (nameInput?.value ?? "");
    if (!name.trim()) {
      state.comboNote = overwriteSelected ? "请先在下拉列表选择要覆盖的组合。" : "请填写组合名称（1–64 字）。";
      renderSyncCombos();
      return;
    }
    const scope = comboSelectionScope(state.syncCandidates, state.c10Selection?.keys() ?? []);
    if (!scope.savedKeys.length) {
      state.comboNote = "当前选择没有可保存的通用项目：请先勾选至少一个通用项目。";
      renderSyncCombos();
      return;
    }
    const existed = state.projectCombos.some((entry) => entry.name === name.trim());
    const { combos, combo } = upsertProjectCombo(state.projectCombos, name, scope.savedKeys);
    if (!combo) {
      state.comboNote = "组合名称需为 1–64 字，且至少包含一个项目。";
      renderSyncCombos();
      return;
    }
    state.projectCombos = combos;
    const persisted = saveProjectCombos(comboStorage(), combos);
    state.comboNote = comboSaveText(combo, scope.excludedItems, {
      overwritten: existed || overwriteSelected,
      persisted,
    });
    if (!persisted) fail?.("项目组合写入本机偏好失败，已在当前窗口保留");
    if (!overwriteSelected && nameInput) nameInput.value = "";
    renderSyncCombos();
  }

  function deleteSelectedProjectCombo() {
    const select = document.getElementById("sync-combo-select");
    const name = select?.value ?? "";
    if (!name) return;
    state.projectCombos = deleteProjectCombo(state.projectCombos, name);
    const persisted = saveProjectCombos(comboStorage(), state.projectCombos);
    state.comboNote = comboDeleteText(name, persisted);
    if (!persisted) fail?.("项目组合写入本机偏好失败");
    renderSyncCombos();
  }

  /** V4-10/3：分组项目区：整组勾选、展开细选、已选数量、只看已调与不可用原因。 */
  function renderSyncProjects() {
    const host = document.getElementById("sync-projects");
    const catalog = state.syncCandidates;
    if (!host || !catalog) return;
    host.hidden = false;
    host.replaceChildren();
    const selectedKeys = state.c10Selection?.keys() ?? [];
    const view = syncProjectView(catalog, selectedKeys, state.projectModifiedOnly);

    const toolbar = document.createElement("div");
    toolbar.className = "sync-projects-toolbar";
    const filterLabel = document.createElement("label");
    filterLabel.className = "sync-projects-filter";
    const filterBox = document.createElement("input");
    filterBox.type = "checkbox";
    filterBox.id = "sync-projects-filter";
    filterBox.checked = state.projectModifiedOnly;
    filterBox.addEventListener("change", () => {
      state.projectModifiedOnly = filterBox.checked;
      renderSyncProjects();
    });
    filterLabel.append(filterBox, document.createTextNode("只看已调"));
    const summary = document.createElement("span");
    summary.id = "sync-projects-summary";
    summary.className = "sync-projects-summary";
    summary.setAttribute("role", "status");
    summary.textContent = view.selectedCount
      ? (hiddenSelectionNote(view) ?? `已选 ${view.selectedCount} 项`)
      : "尚未选择项目";
    toolbar.append(filterLabel, summary);
    host.append(toolbar);
    renderSyncCombos();

    if (!view.groups.length) {
      const empty = document.createElement("p");
      empty.className = "dlg-note";
      empty.textContent = "当前来源没有可同步的项目。";
      host.append(empty);
      return;
    }

    for (const group of view.groups) {
      const section = document.createElement("section");
      section.className = "sync-project-group";
      section.dataset.projectGroup = group.id;
      const head = document.createElement("div");
      head.className = "sync-project-head";

      const groupBox = document.createElement("input");
      groupBox.type = "checkbox";
      groupBox.className = "sync-project-group-check";
      groupBox.dataset.projectGroupCheck = group.id;
      groupBox.setAttribute("aria-label", `整组选择 ${group.label}`);
      groupBox.checked = group.allSelected;
      groupBox.indeterminate = group.partiallySelected;
      groupBox.disabled = group.selectableKeys.length === 0;
      groupBox.addEventListener("change", () => {
        const next = toggleProjectGroup(
          state.syncCandidates,
          state.c10Selection?.keys() ?? [],
          group.id,
          state.projectModifiedOnly,
        );
        state.c10Selection?.set(next);
        invalidateSyncReview(true);
        renderSyncProjects();
      });

      const collapsed = state.projectCollapsed.has(group.id);
      const toggle = document.createElement("button");
      toggle.type = "button";
      toggle.className = "sync-project-toggle";
      toggle.dataset.projectToggle = group.id;
      toggle.setAttribute("aria-expanded", String(!collapsed));
      toggle.setAttribute("aria-label", `${collapsed ? "展开" : "收起"} ${group.label}`);
      toggle.textContent = collapsed ? "展开" : "收起";
      toggle.addEventListener("click", () => {
        if (state.projectCollapsed.has(group.id)) state.projectCollapsed.delete(group.id);
        else state.projectCollapsed.add(group.id);
        renderSyncProjects();
      });

      const label = document.createElement("strong");
      label.className = "sync-project-label";
      label.textContent = group.label;
      const count = document.createElement("span");
      count.className = "sync-project-count";
      count.textContent = group.selectableKeys.length
        ? `已选 ${group.visibleSelectedCount}/${group.selectableKeys.length}`
        : `${group.items.length} 项`;
      if (group.hiddenSelectedCount) count.textContent += ` · 隐藏已选 ${group.hiddenSelectedCount}`;
      head.append(groupBox, toggle, label, count);
      section.append(head);

      if (!collapsed) {
        const body = document.createElement("div");
        body.className = "sync-project-items";
        if (!group.items.length) {
          const hiddenNote = document.createElement("p");
          hiddenNote.className = "sync-project-hidden-note";
          hiddenNote.textContent = `已选 ${group.hiddenSelectedCount} 项被「只看已调」隐藏，取消过滤后可调整。`;
          body.append(hiddenNote);
        }
        for (const item of group.items) {
          const row = document.createElement("label");
          row.className = "sync-project-item";
          row.dataset.projectItem = item.key;
          row.dataset.available = String(item.available);
          const itemBox = document.createElement("input");
          itemBox.type = "checkbox";
          itemBox.dataset.projectKey = item.key;
          itemBox.setAttribute("aria-label", `${group.label} · ${item.label}`);
          itemBox.checked = selectedKeys.includes(item.key);
          itemBox.disabled = !item.available;
          itemBox.addEventListener("change", () => {
            state.c10Selection?.toggle(item.key);
            invalidateSyncReview(true);
            renderSyncProjects();
          });
          const text = document.createElement("span");
          text.className = "sync-project-item-label";
          text.textContent = item.label;
          row.append(itemBox, text);
          const note = projectItemNote(item);
          if (note) {
            const hint = document.createElement("span");
            hint.className = item.available ? "sync-project-item-note" : "sync-project-reason";
            hint.textContent = note;
            row.append(hint);
          }
          body.append(row);
        }
        section.append(body);
      }
      host.append(section);
    }
  }

  function discardSyncPreview(preview) {
    if (preview) void invoke("prod_sync_discard_preview", { token: preview.token }).catch(() => {});
  }

  function clearReviewPreview(review) {
    if (!review) return;
    if (review.loader) {
      const loader = review.loader;
      review.loader = null;
      loader.dispose();
      review.preview = null;
      return;
    }
    discardSyncPreview(review.preview);
    review.preview = null;
  }

  function releaseSyncThumbs() {
    state.syncThumbEpoch += 1;
    for (const entry of state.syncThumbs.values()) {
      if (entry?.url) URL.revokeObjectURL(entry.url);
    }
    state.syncThumbs.clear();
  }

  /** V4-10/2：来源与目标小图；同一文件缓存对象 URL，关闭对话框统一释放。 */
  function syncThumb(workspaceId, photoId, name, options = {}) {
    const wrap = document.createElement("span");
    wrap.className = "sync-thumb";
    const placeholder = document.createElement("span");
    placeholder.className = "sync-thumb-placeholder";
    placeholder.textContent = options.unavailable ? "不可用" : (syncFileType(name) || "图");
    wrap.append(placeholder);
    if (options.unavailable || !workspaceId || !photoId) return wrap;
    const key = `${workspaceId}|${photoId}`;
    wrap.dataset.syncThumb = key;
    const apply = (el) => {
      const ph = el.querySelector(".sync-thumb-placeholder");
      if (ph) ph.hidden = true;
      let img = el.querySelector("img");
      if (!img) {
        img = document.createElement("img");
        img.alt = "";
        img.draggable = false;
        el.append(img);
      }
      return img;
    };
    const cached = state.syncThumbs.get(key);
    if (cached?.url) {
      apply(wrap).src = cached.url;
      return wrap;
    }
    if (cached?.state === "failed") {
      placeholder.textContent = "无小图";
      return wrap;
    }
    if (!cached) {
      state.syncThumbs.set(key, { state: "loading" });
      const epoch = state.syncThumbEpoch;
      void Promise.resolve(invoke("prod_sync_thumbnail", { workspaceId, photoId }))
        .then((bytes) => {
          if (state.syncThumbEpoch !== epoch) return;
          const data = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
          const url = URL.createObjectURL(new Blob([data], { type: "image/png" }));
          state.syncThumbs.set(key, { url });
          for (const el of document.querySelectorAll("[data-sync-thumb]")) {
            if (el.dataset.syncThumb === key) apply(el).src = url;
          }
        })
        .catch(() => {
          if (state.syncThumbEpoch !== epoch) return;
          state.syncThumbs.set(key, { state: "failed" });
          for (const el of document.querySelectorAll("[data-sync-thumb]")) {
            if (el.dataset.syncThumb !== key) continue;
            const ph = el.querySelector(".sync-thumb-placeholder");
            if (ph) {
              ph.hidden = false;
              ph.textContent = "无小图";
            }
          }
        });
    }
    return wrap;
  }

  function duplicateNameSet(presented, sourceFile) {
    const counts = new Map();
    const add = (name) => {
      if (!name) return;
      counts.set(name, (counts.get(name) ?? 0) + 1);
    };
    for (const row of presented?.rows ?? []) add(row.name);
    add(sourceFile?.name);
    return new Set([...counts.entries()].filter(([, count]) => count > 1).map(([name]) => name));
  }

  function renderSyncSummary(presented) {
    if (!summaryEl) return;
    if (!presented?.rows) {
      summaryEl.hidden = true;
      summaryEl.textContent = "";
      return;
    }
    let photos = 0;
    let versions = 0;
    for (const row of presented.rows) {
      if (!row.chosenIds.length) continue;
      photos += 1;
      versions += row.chosenIds.length;
    }
    summaryEl.hidden = false;
    summaryEl.textContent = `目标照片 ${photos} 张 · 目标版本 ${versions} 个（范围共 ${presented.rows.length} 张照片）`;
  }

  /** 无可写目标、需要显式选版或全部不可用时，说明如何继续。 */
  function syncTargetGuide(presented, plan) {
    if (!presented?.rows?.length) {
      if (plan?.emptyReason) return plan.emptyReason;
      if (plan?.hiddenCount && !plan.includeHidden) {
        return `当前筛选隐藏了 ${plan.hiddenCount} 张已勾选照片，可勾选「带入隐藏勾选」加入。`;
      }
      return "所选范围没有可写入的目标：请增加目标照片、改选参考版本，或检查原片是否可用。";
    }
    if (presented.needsSelection) return "有成员只引用原片且文件已有版本：请在目标行显式选定一个目标版本。";
    if (!presented.rows.some((row) => row.status !== "unavailable" && row.bindingSha256)) {
      return "所选目标都不可用：请查看原因后调整目标范围、重新定位原片或改选参考版本。";
    }
    if (!presented.rows.some((row) => row.chosenIds.length)) return "请勾选要写入的目标版本，并选择要同步的调整。";
    return null;
  }

  function renderScope() {
    const review = state.reviewSync;
    const show = review?.entry === "culling" && Boolean(review.cullingInput) && Boolean(scopeEl);
    if (scopeEl) scopeEl.hidden = !show;
    if (!show) return;
    const snap = cullingScopeSnapshot(review);
    scopeSelectedCount.textContent = String(snap.selectedCount);
    scopeFilteredCount.textContent = String(snap.filteredCount);
    scopeSelectedBtn.setAttribute("aria-pressed", String(snap.scope === "selected"));
    scopeFilteredBtn.setAttribute("aria-pressed", String(snap.scope === "filtered"));
    scopeHiddenWrap.hidden = snap.hiddenCount === 0;
    scopeHiddenCount.textContent = String(snap.hiddenCount);
    scopeHiddenCheck.checked = Boolean(snap.includeHidden);
    const head = snap.scope === "selected"
      ? `勾选 ${snap.selectedCount} 张`
      : `当前筛选 ${snap.filteredCount} 张`;
    const parts = [head];
    if (snap.hiddenCount) {
      parts.push(snap.includeHidden
        ? `已带入隐藏勾选 ${snap.hiddenCount} 张`
        : `另有 ${snap.hiddenCount} 张已勾选被筛选隐藏`);
    }
    parts.push("按实际文件计数");
    scopeNote.textContent = snap.plan.emptyReason ?? parts.join(" · ");
  }

  function resetSyncReview() {
    clearReviewPreview(state.reviewSync);
    releaseSyncThumbs();
    state.reviewSync = null;
    state.syncCandidates = null;
    state.projectModifiedOnly = false;
    state.projectCollapsed = new Set();
    state.projectCombos = [];
    state.comboNote = "";
    state.portraitChoices = new Map();
    state.rowConflictChoices = new Map();
    state.syncCompare = null;
    state.syncCompareRows = [];
    state.syncPreviewRows = [];
    c10DialogEl.classList.remove("sync-mode");
    const projectsEl = document.getElementById("sync-projects");
    if (projectsEl) {
      projectsEl.replaceChildren();
      projectsEl.hidden = true;
    }
    const combosEl = document.getElementById("sync-combos");
    if (combosEl) combosEl.hidden = true;
    if (c10ItemsEl) c10ItemsEl.hidden = false;
    clearSyncCompare("预览后在这里核对同一照片的同步前后完整画幅。");
    previewEl.replaceChildren();
    previewEl.hidden = true;
    previewMessage.textContent = "";
    previewMessage.hidden = true;
    if (scopeEl) scopeEl.hidden = true;
    if (summaryEl) {
      summaryEl.hidden = true;
      summaryEl.textContent = "";
    }
  }

  function closeItemDialog() {
    const review = state.reviewSync;
    const returnToSet = review?.onClose;
    const anchor = review?.cullingAnchor ?? null;
    resetSyncReview();
    c10DialogEl.hidden = true;
    state.c10Confirm = null;
    closeTopLayer(c10DialogEl);
    if (anchor) restoreCullingAnchor?.(anchor);
    returnToSet?.();
  }

  document.getElementById("c10-cancel").addEventListener("click", closeItemDialog);
  confirmBtn.addEventListener("click", () => {
    const keys = state.c10Selection?.keys() ?? [];
    if (state.reviewSync) {
      void reviewOrStartSync(keys);
      return;
    }
    const confirm = state.c10Confirm;
    closeItemDialog();
    confirm?.(keys);
  });

  function invalidateSyncReview(resetChoices) {
    const review = state.reviewSync;
    if (!review) return;
    if (resetChoices) {
      review.choices.clear();
      state.portraitChoices = new Map();
      state.rowConflictChoices = new Map();
      previewEl.replaceChildren();
      previewEl.hidden = true;
    }
    review.generation += 1;
    review.loading = false;
    clearReviewPreview(review);
    clearSyncCompare("请重新预览当前选择。");
    previewMessage.textContent = "请预览当前选择。";
    refreshSyncConfirm();
  }

  function maskChoice(review, row, mask) {
    const key = `${row.rowId}:${mask.sourceMaskId}`;
    return {
      value: () => review.choices.get(key) ?? {
        rowId: row.rowId, photoId: row.photoId, sourceMaskId: mask.sourceMaskId, action: "default", picks: [],
      },
      set(next) {
        if (next.action === "default" && !next.picks?.length) review.choices.delete(key);
        else review.choices.set(key, next);
        invalidateSyncReview(false);
        discardImages();
      },
    };
  }

  function targetSelection(row, mask, choice) {
    const section = document.createElement("div");
    section.className = "sync-target-picks";
    const names = { person: "人物", face: "面部", hair: "头发", body: "身体", skin: "皮肤", object: "物体", depth: "深度区间" };
    const pickedPerson = new Set(["person", "face", "hair", "body", "skin"]);
    mask.needs.forEach((need) => {
      const label = document.createElement("p");
      const frame = document.createElement("div");
      frame.className = "sync-pick-frame";
      const image = document.createElement("img");
      image.alt = `在目标照片上选择${names[need.selection]}`;
      image.src = `data:image/png;base64,${row.selectionPng}`;
      image.draggable = false;
      const clear = document.createElement("button");
      clear.type = "button";
      clear.textContent = "清除取点";
      const draw = () => {
        const points = choice.value().picks?.find((pick) => pick.component === need.component)?.points ?? [];
        const name = `组成区 ${need.component + 1} · ${names[need.selection]}`;
        label.textContent = points.length === need.points
          ? `${name} · 已取点，可重新预览`
          : need.points === 2 ? `${name} · 请点选${points.length ? "远端" : "近端"}`
            : `${name} · 请点击目标照片中的${pickedPerson.has(need.selection) ? "本人" : "物体"}`;
        frame.replaceChildren(image, ...points.map(([x, y], index) => {
          const marker = document.createElement("span");
          marker.textContent = String(index + 1);
          marker.style.left = `${x * 100}%`;
          marker.style.top = `${y * 100}%`;
          return marker;
        }));
        clear.disabled = !points.length;
      };
      const setPoints = (points) => {
        const previous = choice.value();
        const picks = (previous.picks ?? []).filter((pick) => pick.component !== need.component);
        if (points.length) picks.push({ component: need.component, points });
        choice.set({ ...previous, picks });
        draw();
      };
      image.addEventListener("click", (event) => {
        if (choice.value().action === "skip") return;
        const { width, height, left, top } = image.getBoundingClientRect();
        const point = [(event.clientX - left) / width, (event.clientY - top) / height];
        if (point.some((value) => !(value >= 0 && value < 1))) return;
        const previous = choice.value().picks?.find((pick) => pick.component === need.component)?.points ?? [];
        setPoints(previous.length === need.points ? [point] : [...previous, point]);
      });
      clear.addEventListener("click", () => setPoints([]));
      draw();
      section.append(label, frame, clear);
    });
    return section;
  }

  function syncCompareChrome() {
    const compare = state.syncCompare ?? createSyncCompareState();
    const body = document.getElementById("sync-body");
    if (body) body.dataset.pane = compare.pane;
    const compareEl = document.getElementById("sync-compare");
    if (compareEl) compareEl.dataset.side = compare.side;
    const paneImage = document.getElementById("sync-pane-image");
    const paneSettings = document.getElementById("sync-pane-settings");
    if (paneImage) paneImage.setAttribute("aria-pressed", String(compare.pane === "image"));
    if (paneSettings) paneSettings.setAttribute("aria-pressed", String(compare.pane === "settings"));
    const beforeBtn = document.getElementById("sync-compare-before");
    const afterBtn = document.getElementById("sync-compare-after");
    if (beforeBtn) beforeBtn.setAttribute("aria-pressed", String(compare.side === "before"));
    if (afterBtn) afterBtn.setAttribute("aria-pressed", String(compare.side === "after"));
  }

  function clearSyncCompare(note) {
    state.syncCompareRows = [];
    state.syncPreviewRows = [];
    const frames = document.getElementById("sync-compare-frames");
    if (frames) frames.replaceChildren();
    const position = document.getElementById("sync-compare-position");
    if (position) position.textContent = "暂无对照";
    const empty = document.getElementById("sync-compare-empty");
    if (empty) {
      empty.hidden = false;
      empty.textContent = note || "预览后在这里核对同一照片的同步前后完整画幅。";
    }
    previewEl.replaceChildren();
    previewEl.hidden = true;
    syncCompareHighlightTargets(null);
    syncCompareChrome();
  }

  function syncCompareHighlightTargets(row) {
    for (const el of document.querySelectorAll("#sync-targets .sync-target-row")) {
      const current = Boolean(row) && el.dataset.photo === row.photoId;
      el.classList.toggle("sync-target-current", current);
      if (current) el.setAttribute("aria-current", "true");
      else el.removeAttribute("aria-current");
    }
  }

  function syncRowStatusText(row, snapshot) {
    const rowId = row.rowId;
    if (rowId == null) return "暂无画面";
    if (snapshot.excludedIds.includes(rowId)) return "已排除，不纳入本批";
    const prepare = snapshot.prepareStatus.get(rowId);
    if (prepare === "pending" || prepare === "preparing") return "正在准备当前行候选…";
    if (prepare === "failed") return "准备失败，可重试或排除";
    const frame = snapshot.frameStatus.get(rowId);
    if (frame === "loading") return "正在加载同步前后画面…";
    if (frame === "failed") {
      const reason = snapshot.frameErrors.get(rowId);
      return `备图失败${reason ? `：${syncReasonLabel(reason)}` : ""}`;
    }
    if (row.reason) return syncReasonLabel(row.reason);
    return row.changed ? "暂无画面" : "没有可写入的变化";
  }

  function syncRowActions(review, row, snapshot) {
    const section = document.createElement("div");
    section.className = "sync-row-actions";
    const rowId = row.rowId;
    if (!review?.loader || rowId == null) return section;
    const loader = review.loader;
    const note = document.createElement("span");
    note.className = "sync-row-action-note";
    if (snapshot.excludedIds.includes(rowId)) {
      note.textContent = "已排除，本批不写入此行";
      const restore = document.createElement("button");
      restore.type = "button";
      restore.textContent = "恢复此行";
      restore.addEventListener("click", () => { loader.restoreRow(rowId); });
      section.append(note, restore);
      return section;
    }
    const prepare = snapshot.prepareStatus.get(rowId);
    const frame = snapshot.frameStatus.get(rowId);
    if (prepare === "pending" || prepare === "preparing") {
      note.textContent = "候选准备中，仍可切行或取消";
    } else if (prepare === "failed") {
      note.textContent = row.reason ? `准备失败：${syncReasonLabel(row.reason)}` : "准备失败";
      const retry = document.createElement("button");
      retry.type = "button";
      retry.textContent = "重试准备";
      retry.addEventListener("click", () => { loader.retryRow(rowId); });
      section.append(note, retry);
    } else if (frame === "loading") {
      note.textContent = "正在加载当前行前后画面";
    } else if (frame === "failed") {
      note.textContent = `备图失败：${syncReasonLabel(snapshot.frameErrors.get(rowId) || "")}`;
      const retry = document.createElement("button");
      retry.type = "button";
      retry.textContent = "重试备图";
      retry.addEventListener("click", () => { loader.retryFrames(rowId); });
      section.append(note, retry);
    } else if (row.changed) {
      note.textContent = "已核对候选";
    } else {
      note.textContent = row.reason ? syncReasonLabel(row.reason) : "没有可写入的变化";
    }
    const exclude = document.createElement("button");
    exclude.type = "button";
    exclude.textContent = "排除此行";
    exclude.title = "本批不写入该目标；其余已就绪目标仍可确认或稍后另批核对";
    exclude.addEventListener("click", () => { loader.excludeRow(rowId); });
    section.append(exclude);
    return section;
  }

  /** V4-10/5：对照区当前行的同步前后完整画幅、位置与版本标识。 */
  function renderSyncCompare(review, snapshot = null) {
    syncCompareChrome();
    const rows = state.syncCompareRows;
    const frames = document.getElementById("sync-compare-frames");
    const position = document.getElementById("sync-compare-position");
    const empty = document.getElementById("sync-compare-empty");
    if (!frames) return;
    if (!rows.length) {
      clearSyncCompare("当前没有可预览的目标行。");
      return;
    }
    const current = state.syncCompare ?? createSyncCompareState();
    const clamped = selectSyncCompareRow(current, current.index, rows.length);
    state.syncCompare = clamped;
    review?.loader?.setCurrentIndex(clamped.index);
    const snap = snapshot ?? (review?.loader ? review.loader.getSnapshot() : null);
    const row = rows[clamped.index];
    if (position) {
      position.textContent = `${syncComparePosition(clamped.index, rows.length)} · ${row.title} · ${row.versionLabel}`;
    }
    if (empty) empty.hidden = true;
    frames.replaceChildren();
    for (const [side, caption, png] of [["before", "同步前", row.beforePng], ["after", "同步后", row.afterPng]]) {
      const figure = document.createElement("figure");
      figure.className = `sync-compare-figure sync-compare-${side}`;
      if (png) {
        const image = document.createElement("img");
        image.src = `data:image/png;base64,${png}`;
        image.alt = `${row.title} ${caption}`;
        image.draggable = false;
        figure.append(image);
      } else {
        const missing = document.createElement("div");
        missing.className = "sync-compare-missing";
        missing.textContent = snap ? syncRowStatusText(row, snap) : "暂无画面";
        figure.append(missing);
      }
      const text = document.createElement("figcaption");
      text.textContent = `${caption} · ${row.title} · ${row.versionLabel}`;
      figure.append(text);
      frames.append(figure);
    }
    if (snap) frames.append(syncRowActions(review, row, snap));
    renderSyncImpact(review, row, state.syncPreviewRows[clamped.index] ?? null);
    syncCompareHighlightTargets(row);
  }

  /** V4-10/5：侧栏当前行的影响摘要与蒙版决定。 */
  function portraitChoiceKey(row, sourceEntryId) {
    return `${row.photoId}|${row.variantId ?? ""}|${sourceEntryId}`;
  }

  function setPortraitChoice(row, sourceEntryId, value) {
    const key = portraitChoiceKey(row, sourceEntryId);
    if (!value || value.action === "default") {
      state.portraitChoices.delete(key);
    } else {
      state.portraitChoices.set(key, {
        photoId: row.photoId,
        variantId: row.variantId ?? null,
        sourceEntryId,
        ...value,
      });
    }
    invalidateSyncReview(false);
    discardImages();
  }

  function collectPortraitTargets() {
    return [...state.portraitChoices.values()].map((choice) => {
      const wire = {
        photoId: choice.photoId,
        variantId: choice.variantId ?? null,
        sourceEntryId: choice.sourceEntryId,
        action: choice.action,
      };
      if (choice.targetEntryId != null) wire.targetEntryId = choice.targetEntryId;
      if (choice.action === "new") wire.point = choice.point ?? null;
      return wire;
    });
  }

  function rowConflictChoiceKey(row) {
    return `${row.photoId}|${row.variantId ?? ""}`;
  }

  function setRowConflictChoice(row, action) {
    const key = rowConflictChoiceKey(row);
    if (!action || action === "default") {
      state.rowConflictChoices.delete(key);
    } else {
      state.rowConflictChoices.set(key, {
        photoId: row.photoId,
        variantId: row.variantId ?? null,
        action,
      });
    }
    invalidateSyncReview(false);
    discardImages();
  }

  function collectRowActions() {
    return [...state.rowConflictChoices.values()].map((choice) => ({
      photoId: choice.photoId,
      variantId: choice.variantId ?? null,
      action: choice.action,
    }));
  }

  function portraitPickUi(row, portrait, stored) {
    const section = document.createElement("div");
    section.className = "sync-target-picks";
    const hint = document.createElement("p");
    const frame = document.createElement("div");
    frame.className = "sync-pick-frame";
    const image = document.createElement("img");
    image.alt = `在目标照片上点选${portrait.name}`;
    image.src = `data:image/png;base64,${row.selectionPng}`;
    image.draggable = false;
    const point = stored?.point ?? null;
    const marker = document.createElement("span");
    marker.textContent = "1";
    if (point) {
      marker.style.left = `${point[0] * 100}%`;
      marker.style.top = `${point[1] * 100}%`;
    }
    hint.textContent = point ? "已点选人物，可重新预览核对范围" : "请在目标照片上点选要应用强度的人物";
    frame.replaceChildren(image, ...(point ? [marker] : []));
    image.addEventListener("click", (event) => {
      const { width, height, left, top } = image.getBoundingClientRect();
      const x = (event.clientX - left) / width;
      const y = (event.clientY - top) / height;
      if (!(x >= 0 && x < 1 && y >= 0 && y < 1)) return;
      setPortraitChoice(row, portrait.sourceEntryId, { action: "new", point: [x, y] });
    });
    section.append(hint, frame);
    return section;
  }

  function renderSyncImpact(review, compareRow, rawRow) {
    previewEl.replaceChildren();
    previewEl.hidden = false;
    const card = document.createElement("section");
    card.className = "sync-preview-row";
    const heading = document.createElement("h3");
    heading.textContent = `${compareRow.title} · ${compareRow.versionLabel}`;
    card.append(heading);
    const result = document.createElement("p");
    result.textContent = compareRow.impactText;
    card.append(result);
    const impactLabels = new Map(
      allProjectItems(state.syncCandidates).map((item) => [item.key, item.label]),
    );
    const impactRows = syncImpactRows(
      rawRow?.impact,
      (key) => impactLabels.get(key) ?? key,
    );
    if (impactRows.length) {
      const list = document.createElement("ul");
      list.className = "sync-impact-list";
      for (const entry of impactRows) {
        const item = document.createElement("li");
        item.dataset.impactKey = entry.key;
        item.dataset.impactStatus = entry.status;
        item.textContent = `${entry.label} · ${entry.statusText}${entry.note ? `（${entry.note}）` : ""}`;
        list.append(item);
      }
      card.append(list);
    }
    const conflicts = impactRows.filter((entry) => entry.status === "replace" || entry.status === "reset");
    if (conflicts.length) {
      const line = document.createElement("div");
      line.className = "sync-row-conflict";
      const label = document.createElement("span");
      label.textContent = `普通项目冲突：${conflicts.map((entry) => entry.label).join("、")}`;
      const select = document.createElement("select");
      select.setAttribute("aria-label", `${heading.textContent} · 普通项目冲突处理方式`);
      const stored = state.rowConflictChoices.get(rowConflictChoiceKey(rawRow))?.action ?? "default";
      for (const [value, caption] of [
        ["default", "默认整行跳过"],
        ["replace", "替换选定项"],
        ["newVersion", "另建版本"],
      ]) {
        const option = document.createElement("option");
        option.value = value;
        option.textContent = caption;
        select.append(option);
      }
      select.value = stored;
      select.addEventListener("change", () => setRowConflictChoice(rawRow, select.value));
      line.append(label, select);
      card.append(line);
    }
    for (const mask of rawRow?.masks ?? []) {
      const choice = maskChoice(review, rawRow, mask);
      const line = document.createElement("div");
      const label = document.createElement("span");
      label.textContent = `${mask.name} · ${syncMaskActionLabel(mask.action)}${mask.reason ? `（${syncReasonLabel(mask.reason)}）` : ""}`;
      line.append(label);
      if (mask.replacements.length || mask.canCreateVersion || mask.action === "add" || mask.needs?.length) {
        const select = document.createElement("select");
        select.setAttribute("aria-label", `${heading.textContent} · ${mask.name}的处理方式`);
        const options = [
          ["default", "默认决定"],
          ["skip", "跳过"],
          ...mask.replacements.map((item) => [`replace-${item.id}`, `替换 ${item.name}`]),
        ];
        if (mask.canCreateVersion) options.push(["newVersion", "另建版本"]);
        for (const [value, caption] of options) {
          const option = document.createElement("option");
          option.value = value;
          option.textContent = caption;
          select.append(option);
        }
        const selected = choice.value();
        select.value = selected?.action === "replace" ? `replace-${selected.targetMaskId}`
          : (selected.action !== "default" ? selected.action : null) ?? (mask.targetMaskId != null ? `replace-${mask.targetMaskId}`
            : mask.action === "newVersion" ? "newVersion" : "default");
        select.addEventListener("change", () => {
          const action = select.value;
          choice.set({
            ...choice.value(),
            ...(action.startsWith("replace-")
              ? { action: "replace", targetMaskId: Number(action.slice(8)) }
              : { action }),
          });
        });
        line.append(select);
      }
      if (mask.needs?.length && rawRow.selectionPng) line.append(targetSelection(rawRow, mask, choice));
      if (mask.coveragePng) {
        const image = document.createElement("img");
        image.className = "sync-pick-result";
        image.alt = `${mask.name} 应用后的最终覆盖`;
        image.src = `data:image/png;base64,${mask.coveragePng}`;
        line.append(image);
      }
      card.append(line);
    }
    for (const portrait of rawRow?.portraits ?? []) {
      const key = portraitChoiceKey(rawRow, portrait.sourceEntryId);
      const stored = state.portraitChoices.get(key);
      const line = document.createElement("div");
      line.className = "sync-portrait-row";
      line.dataset.portrait = portrait.sourceEntryId;
      const label = document.createElement("span");
      const strengths = (portrait.strengths ?? []).map(syncPortraitStrengthLabel).join("/");
      label.textContent = `${portrait.name} · ${strengths} · ${syncPortraitActionLabel(portrait.action)}${portrait.reason ? `（${syncReasonLabel(portrait.reason)}）` : ""}`;
      line.append(label);
      const select = document.createElement("select");
      select.setAttribute("aria-label", `${heading.textContent} · ${portrait.name}的去向`);
      const choices = [["default", "默认决定"], ["skip", "跳过"]];
      for (const target of portrait.targetEntries ?? []) {
        choices.push([`existing:${target.entryId}`, `使用 ${target.label}`]);
        choices.push([`replace:${target.entryId}`, `替换 ${target.label} 的所选强度`]);
        choices.push([`newVersion:${target.entryId}`, `另建版本 · ${target.label}`]);
      }
      choices.push(["new", "新建人物条目（点选人物）"]);
      for (const [value, caption] of choices) {
        const option = document.createElement("option");
        option.value = value;
        option.textContent = caption;
        select.append(option);
      }
      let currentValue = "default";
      if (stored) {
        currentValue = ["existing", "replace", "newVersion"].includes(stored.action)
          ? `${stored.action}:${stored.targetEntryId}`
          : stored.action;
      }
      select.value = choices.some(([value]) => value === currentValue) ? currentValue : "default";
      select.addEventListener("change", () => {
        const value = select.value;
        if (value === "default") {
          setPortraitChoice(rawRow, portrait.sourceEntryId, null);
        } else if (value === "skip" || value === "new") {
          setPortraitChoice(rawRow, portrait.sourceEntryId, { action: value, point: null });
        } else {
          const sep = value.indexOf(":");
          setPortraitChoice(rawRow, portrait.sourceEntryId, {
            action: value.slice(0, sep),
            targetEntryId: value.slice(sep + 1),
          });
        }
      });
      line.append(select);
      const needsPick = stored?.action === "new" || (!stored && portrait.needsPerson);
      if (needsPick && rawRow.selectionPng) line.append(portraitPickUi(rawRow, portrait, stored));
      card.append(line);
    }
    previewEl.append(card);
  }

  function renderSyncPreview(preview, review) {
    state.syncPreviewRows = preview.rows ?? [];
    state.syncCompareRows = buildSyncCompareRows(
      state.syncPreviewRows,
      state.syncPresented?.rows ?? [],
      (photoId, variantId) => taskController.nameOf(photoId, variantId),
    );
    const current = state.syncCompare ?? createSyncCompareState();
    state.syncCompare = selectSyncCompareRow(current, current.index, state.syncCompareRows.length);
    renderSyncCompare(review);
  }

  function applyLoaderSnapshot(review, snapshot) {
    if (state.reviewSync !== review || !review.loader) return;
    review.preview = { token: snapshot.token, rows: snapshot.rows };
    state.syncPreviewRows = snapshot.rows;
    state.syncCompareRows = buildSyncCompareRows(
      state.syncPreviewRows,
      state.syncPresented?.rows ?? [],
      (photoId, variantId) => taskController.nameOf(photoId, variantId),
    );
    const current = state.syncCompare ?? createSyncCompareState();
    state.syncCompare = selectSyncCompareRow(current, snapshot.currentIndex, state.syncCompareRows.length);
    renderSyncCompare(review, snapshot);
    renderLoaderMessage(review, snapshot);
    refreshSyncConfirm();
  }

  function renderLoaderMessage(review, snapshot) {
    if (state.reviewSync !== review) return;
    const plan = snapshot.confirm;
    const rowId = snapshot.currentRowId;
    const prepare = rowId != null ? snapshot.prepareStatus.get(rowId) : null;
    const frame = rowId != null ? snapshot.frameStatus.get(rowId) : null;
    if (prepare === "failed") {
      previewMessage.textContent = "当前行准备失败，可重试或排除后先确认其它已就绪目标。";
      return;
    }
    if (frame === "failed") {
      const reason = syncReasonLabel(rowId != null ? snapshot.frameErrors.get(rowId) || "" : "");
      previewMessage.textContent = `当前行备图失败${reason ? `（${reason}）` : ""}，可重试、排除或先确认其它已就绪目标。`;
      return;
    }
    if (plan.confirmable) {
      if (plan.subset) {
        const outside = plan.outsideIds.length;
        previewMessage.textContent = outside > 0
          ? `已就绪 ${plan.changedCount} 项，另有 ${outside} 行未纳入本批；可明确确认已就绪子集，其余稍后另批核对。`
          : `可确认已就绪的 ${plan.changedCount} 项。`;
      } else {
        const retained = snapshot.rows.filter((row) => row.state === "ready" && !row.changed && row.reason).length;
        previewMessage.textContent = retained > 0
          ? `检查修改前后和蒙版决定，再应用同步；另有 ${retained} 行保留原状（原因见对应行）。`
          : "检查修改前后和蒙版决定，再应用同步。";
      }
      return;
    }
    if (plan.reviewBlockedIds.length > 0) {
      previewMessage.textContent = "含目标匹配的行需先加载并核对当前画面；可切到对应行确认后再应用。";
    } else if (plan.preparedCount === plan.totalCount) {
      previewMessage.textContent = "当前选择没有可写入的变化。";
    } else if (prepare === "preparing" || frame === "loading") {
      previewMessage.textContent = "正在准备当前行候选与画面…窗口保持可操作，可切行或取消。";
    } else {
      previewMessage.textContent = "正在按当前行优先准备候选；窗口保持可操作，可切行或取消。";
    }
  }

  function startSyncLoader(review, req, choices, generation) {
    const loader = new SyncRowLoader({
      open: () => invoke("prod_sync_preview_open", { req, choices }),
      prepareRow: (token, rowId) => invoke("prod_sync_preview_row", { token, rowId }),
      loadFrames: (token, rowIds) => invoke("prod_sync_preview_frames", { token, rowIds }),
      discard: (token) => { void invoke("prod_sync_cancel_confirmation", { token }).catch(() => {}); },
      onChange: (snapshot) => {
        if (state.reviewSync !== review || review.loader !== loader) return;
        if (review.generation !== generation) return;
        applyLoaderSnapshot(review, snapshot);
      },
    });
    review.loader = loader;
    return loader;
  }

  function discardImages() {
    for (const pair of previewEl.querySelectorAll(".sync-preview-pair, .sync-pick-result")) pair.remove();
  }

  function showSyncBatch(batch) {
    for (const item of batch?.items ?? []) {
      const saved = item?.saved;
      if (saved?.variantId && saved.variantName) {
        taskController.rememberVersionName(saved.variantId, saved.variantName);
      }
    }
    taskController.show({ kind: "sync", batch, generation: taskController.generation() });
  }

  function reportSyncCompleted(batch) {
    showSyncBatch(batch);
    const summary = syncResultSummary(batch, {
      labelOf: syncLabelOf,
      nameOf: (photoId, variantId) => taskController.nameOf(photoId, variantId),
      reasonLabel: (reason) => syncReasonLabel(reason),
    });
    status(summary.text);
    const failures = (batch?.items ?? [])
      .filter((item) => item.outcome?.kind === "failed")
      .map((item) => `${taskController.nameOf(item.photoId, item.variantId) || item.photoId}: ${syncReasonLabel(item.outcome.reason || "")}`);
    if (failures.length) fail(failures.join("；"));
    const affected = [...new Set((batch?.items ?? [])
      .filter((item) => item.outcome?.kind === "saved")
      .map((item) => item.photoId))];
    if (affected.length) refreshSyncResults?.(affected);
  }

  function pollConfirmIdentity(token, subsetText) {
    const tick = async () => {
      try {
        const receipt = await invoke("prod_sync_confirm_state", { token });
        if (!receipt) return;
        if (receipt.jobId != null) {
          state.syncJobId = receipt.jobId;
          syncStopBtn.hidden = false;
          status(subsetText);
          pollSync(receipt.jobId);
          return;
        }
        if (receipt.state === "accepting") {
          state.syncPoll = setTimeout(tick, 120);
          return;
        }
        if (receipt.state === "notAccepted") {
          fail(syncReasonLabel(receipt.reason) || "同步未接纳");
        }
      } catch (error) {
        fail(error?.message || String(error));
      }
    };
    state.syncPoll = setTimeout(tick, 80);
  }

  async function confirmWithIdentity(review, token, rows, subsetText) {
    const loader = review.loader;
    let receipt = null;
    let failure = null;
    try {
      receipt = await invoke("prod_sync_confirm", { token, rows });
    } catch (error) {
      failure = error;
      try {
        receipt = await invoke("prod_sync_confirm_state", { token });
      } catch {
        receipt = null;
      }
    }
    if (!receipt || receipt.state === "preview") {
      if (state.reviewSync === review) {
        invalidateSyncReview(false);
        previewMessage.textContent = failure?.message || "同步确认失败";
      }
      return;
    }
    if (receipt.state === "notAccepted") {
      if (state.reviewSync === review) {
        invalidateSyncReview(false);
        previewMessage.textContent = syncReasonLabel(receipt.reason) || "同步未接纳";
      }
      return;
    }
    if (state.reviewSync === review) {
      review.loader = null;
      review.preview = null;
    }
    loader?.dispose(false);
    if (state.reviewSync === review) closeItemDialog();
    clearError();
    if (receipt.jobId != null) {
      state.syncJobId = receipt.jobId;
      syncStopBtn.hidden = false;
      status(subsetText);
      if (receipt.state === "completed" && receipt.batch) {
        syncStopBtn.hidden = true;
        state.syncJobId = null;
        reportSyncCompleted(receipt.batch);
        return;
      }
      pollSync(receipt.jobId);
      return;
    }
    if (receipt.state === "accepting") {
      pollConfirmIdentity(receipt.token, subsetText);
    }
  }

  async function reviewOrStartSync(keys) {
    const review = state.reviewSync;
    if (!review || review.loading) return;
    if (review.retryId != null || (review.preview && !review.loader)) {
      if (!review.preview?.rows.some((row) => row.changed)) {
        const req = review.retryId == null ? review.request(keys) : null;
        if (!req && review.retryId == null) return;
        const generation = ++review.generation;
        review.loading = true;
        previewMessage.textContent = "正在准备目标预览…";
        refreshSyncConfirm();
        try {
          const choices = [...review.choices.values()];
          const preview = review.retryId == null
            ? await invoke("prod_sync_preview", { req, choices })
            : await invoke("prod_sync_retry_preview", { id: review.retryId, choices });
          if (!shouldAcceptSyncPreview(state.reviewSync, review, generation, review.generation)) {
            discardSyncPreview(preview);
            return;
          }
          review.preview = preview;
          renderSyncPreview(preview, review);
          document.getElementById("sync-compare")?.scrollIntoView?.({ block: "nearest" });
          const waiting = preview.rows.some((row) => row.masks.some((mask) => mask.needs?.length && !mask.coveragePng));
          previewMessage.textContent = waiting ? "需要重选的范围可在对应目标照片上取点，再预览当前选择。"
            : preview.rows.some((row) => row.changed)
            ? "检查修改前后和蒙版决定，再应用同步。"
            : "当前选择没有可写入的变化。";
        } catch (error) {
          if (state.reviewSync === review && generation === review.generation) {
            previewMessage.textContent = error?.message || String(error);
          }
        } finally {
          if (state.reviewSync === review && generation === review.generation) {
            review.loading = false;
            refreshSyncConfirm();
          }
        }
        return;
      }
      review.loading = true;
      refreshSyncConfirm();
      try {
        const out = await invoke("prod_sync_begin", { token: review.preview.token, rows: null });
        if (state.reviewSync === review) {
          review.preview = null;
          closeItemDialog();
        }
        state.syncJobId = out.id;
        syncStopBtn.hidden = false;
        status("正在同步已确认的结果…");
        clearError();
        pollSync(out.id);
      } catch (error) {
        if (state.reviewSync === review) {
          invalidateSyncReview(false);
          previewMessage.textContent = error?.message || String(error);
        }
      }
      return;
    }
    if (review.loader) {
      const snapshot = review.loader.getSnapshot();
      const plan = snapshot.confirm;
      if (snapshot.token == null || !plan.confirmable) return;
      review.loading = true;
      refreshSyncConfirm();
      const subsetText = plan.subset
        ? `正在同步已确认的 ${plan.changedCount} 项目标；其余行稍后另批核对…`
        : "正在同步已确认的结果…";
      await confirmWithIdentity(review, snapshot.token, plan.rows, subsetText);
      return;
    }
    const req = review.request(keys);
    if (!req) return;
    const choices = [...review.choices.values()];
    const generation = ++review.generation;
    review.loading = true;
    previewMessage.textContent = "正在核对目标并排队准备…";
    refreshSyncConfirm();
    const loader = startSyncLoader(review, req, choices, generation);
    try {
      const snapshot = await loader.start();
      if (!shouldAcceptSyncPreview(state.reviewSync, review, generation, review.generation) || review.loader !== loader) {
        if (review.loader === loader) review.loader = null;
        loader.dispose();
        return;
      }
      review.loading = false;
      if (snapshot.token != null) applyLoaderSnapshot(review, snapshot);
      refreshSyncConfirm();
    } catch (error) {
      if (state.reviewSync === review && review.loader === loader) {
        review.loader = null;
        loader.dispose();
        review.loading = false;
        previewMessage.textContent = error?.message || String(error);
        refreshSyncConfirm();
      }
    }
  }

  function pollSync(id) {
    clearTimeout(state.syncPoll);
    const tick = async () => {
      try {
        const batch = await invoke("prod_sync_status", { id });
        if (!batch) return;
        if (!batch.done) {
          showSyncBatch(batch);
          state.syncPoll = setTimeout(tick, 250);
          return;
        }
        syncStopBtn.hidden = true;
        state.syncJobId = null;
        reportSyncCompleted(batch);
      } catch (error) {
        syncStopBtn.hidden = true;
        fail(error?.message || String(error));
      }
    };
    state.syncPoll = setTimeout(tick, 250);
  }

  function rememberTargetNames(precheck) {
    for (const target of precheck?.rows ?? []) {
      taskController.rememberName(target.photoId, target.name);
      for (const version of target.variants ?? []) taskController.rememberVersionName(version.variantId, version.name);
    }
  }

  function cullingScopeSnapshot(review) {
    const input = review?.cullingInput;
    if (!input) return null;
    const base = { ...input, sideChoices: review.sideChoices ?? {} };
    const selectedProbe = buildCullingSyncScope({ ...base, scope: "selected", includeHidden: false });
    const filteredProbe = buildCullingSyncScope({ ...base, scope: "filtered", includeHidden: false });
    const plan = buildCullingSyncScope({
      ...base,
      scope: review.cullingScope,
      includeHidden: Boolean(review.includeHidden),
    });
    return {
      scope: review.cullingScope,
      includeHidden: Boolean(review.includeHidden),
      selectedCount: selectedProbe.selectedCount,
      filteredCount: filteredProbe.filteredCount,
      hiddenCount: selectedProbe.hiddenCount,
      plan,
    };
  }

  async function applyCullingScopeChange(patch) {
    const review = state.reviewSync;
    if (!review || review.entry !== "culling" || !review.cullingInput || review.scopeBusy) return;
    if (patch.scope !== undefined) review.cullingScope = patch.scope;
    if (patch.includeHidden !== undefined) review.includeHidden = Boolean(patch.includeHidden);
    review.scopeGeneration = (review.scopeGeneration ?? 0) + 1;
    const seq = review.scopeGeneration;
    const snap = cullingScopeSnapshot(review);
    review.plan = snap.plan;
    renderScope();
    invalidateSyncReview(true);
    previewMessage.hidden = false;
    if (!snap.plan.count) {
      state.syncPrecheck = { workspaceId: review.group.workspaceId, rows: [] };
      review.targets = [];
      state.syncPresented = presentTargets(state.syncPrecheck, null, review.source, { namedSet: false });
      renderSyncTargets(document.getElementById("sync-targets"), state.syncPresented, review.source, review.referenceName, review.group);
      previewMessage.textContent = snap.plan.emptyReason ?? "请选择同步目标。";
      refreshSyncConfirm();
      return;
    }
    review.scopeBusy = true;
    review.loading = true;
    refreshSyncConfirm();
    previewMessage.textContent = "正在核对目标版本…";
    try {
      const precheck = await invoke("prod_sync_precheck", {
        req: { workspaceId: review.group.workspaceId, targetIds: snap.plan.photoIds },
      });
      if (state.reviewSync !== review || seq !== review.scopeGeneration) return;
      review.targets = snap.plan.photoIds;
      state.syncPrecheck = precheck;
      rememberTargetNames(precheck);
      state.syncPresented = presentTargets(precheck, null, review.source, { namedSet: false });
      renderSyncTargets(document.getElementById("sync-targets"), state.syncPresented, review.source, review.referenceName, review.group);
      previewMessage.textContent = syncTargetGuide(state.syncPresented, snap.plan)
        ?? "核对目标版本并选择要同步的调整。未勾选的调整保持各版本原值。";
    } catch (error) {
      if (state.reviewSync === review && seq === review.scopeGeneration) {
        previewMessage.textContent = error?.message || String(error);
      }
    } finally {
      if (state.reviewSync === review && seq === review.scopeGeneration) {
        review.scopeBusy = false;
        review.loading = false;
        refreshSyncConfirm();
      }
    }
  }

  async function changeSyncReference() {
    const review = state.reviewSync;
    if (!review || review.entry === "develop" || review.loading || review.scopeBusy) return;
    let chosen = null;
    try {
      chosen = await chooseSavedSyncReference(review.group);
    } catch (error) {
      fail(error?.message || String(error));
      return;
    }
    if (!chosen || state.reviewSync !== review) return;
    review.source = chosen.source;
    review.sourceFile = chosen.file ?? review.sourceFile;
    review.referenceName = chosen.name;
    state.comboNote = "";
    if (chosen.syncCandidates) {
      state.syncCandidates = chosen.syncCandidates;
      rememberSyncItemLabels();
      const picked = createItemSelection(
        allProjectItems(chosen.syncCandidates).map((item) => ({ key: item.key })),
      );
      picked.set(defaultProjectKeys(chosen.syncCandidates));
      state.c10Selection = picked;
      state.projectCollapsed = new Set(
        defaultCollapsedGroups(chosen.syncCandidates, picked.keys(), state.projectModifiedOnly),
      );
      renderSyncProjects();
    }
    const panel = document.getElementById("sync-targets");
    const choices = collectSyncChoices(panel);
    state.syncPresented = presentTargets(state.syncPrecheck, choices, chosen.source, {
      namedSet: review.entry === "curation",
    });
    renderSyncTargets(panel, state.syncPresented, chosen.source, chosen.name, review.group);
    invalidateSyncReview(true);
    previewMessage.textContent = syncTargetGuide(state.syncPresented, review.plan) ?? "请预览当前选择。";
    refreshSyncConfirm();
  }

  /** UI03 D2/T06 · V4-10/2：把预查结果渲染成可核对的逐目标方案行（小图、类型、版本与数量）。 */
  function renderSyncTargets(panel, presented, source, variantName, group) {
    panel.hidden = false;
    panel.replaceChildren();
    const review = state.reviewSync;
    const sourceEntry = (group.entries ?? []).find((e) => e.photoId === source.sourcePhotoId);
    const sourceFile = review?.sourceFile ?? {
      name: sourceEntry?.name ?? source.sourcePhotoId,
      location: "",
      fileKey: "",
    };
    const duplicateNames = duplicateNameSet(presented, sourceFile);
    const head = document.createElement("div");
    head.className = "sync-source";
    head.append(syncThumb(group.workspaceId, source.sourcePhotoId, sourceFile.name));
    const sourceMeta = document.createElement("div");
    sourceMeta.className = "sync-source-meta";
    const sourceTitle = document.createElement("strong");
    sourceTitle.className = "sync-file-name";
    sourceTitle.textContent = `来源 · ${sourceFile.name || source.sourcePhotoId}`;
    const sourceType = document.createElement("span");
    sourceType.className = "sync-file-type";
    sourceType.textContent = syncFileType(sourceFile.name);
    const sourceVersion = document.createElement("span");
    sourceVersion.className = "sync-version-name";
    sourceVersion.textContent = source.noRecord ? "首次保存" : (variantName || "当前版本");
    sourceMeta.append(sourceTitle, sourceType, sourceVersion);
    if (sourceFile.location && duplicateNames.has(sourceFile.name)) {
      const loc = document.createElement("span");
      loc.className = "sync-location";
      loc.textContent = `位置：${sourceFile.location}`;
      sourceMeta.append(loc);
    }
    head.append(sourceMeta);
    if (review && review.entry !== "develop") {
      const change = document.createElement("button");
      change.type = "button";
      change.id = "sync-source-change";
      change.textContent = "改选参考…";
      change.title = "从已保存版本重新选择同步参考";
      change.addEventListener("click", () => { void changeSyncReference(); });
      head.append(change);
    }
    panel.append(head);
    if (review?.entry === "culling" && review.plan) {
      const seenPairs = new Set();
      for (const item of review.plan.items) {
        if (!item.sides || item.sides.length <= 1 || seenPairs.has(item.entryId)) continue;
        seenPairs.add(item.entryId);
        const chosen = review.plan.items
          .filter((entryItem) => entryItem.entryId === item.entryId)
          .map((entryItem) => entryItem.photoId);
        const row = document.createElement("div");
        row.className = "sync-pair-choice";
        const label = document.createElement("span");
        label.textContent = `双格式 ${item.name}：`;
        row.append(label);
        for (const side of item.sides) {
          const itemLabel = document.createElement("label");
          const box = document.createElement("input");
          box.type = "checkbox";
          box.checked = chosen.includes(side.photoId);
          box.setAttribute("aria-label", `${item.name} · ${side.side}`);
          box.addEventListener("change", () => {
            const live = state.reviewSync;
            if (!live || live.scopeBusy || !live.plan) return;
            const ids = new Set(live.plan.items
              .filter((entryItem) => entryItem.entryId === item.entryId)
              .map((entryItem) => entryItem.photoId));
            if (box.checked) ids.add(side.photoId);
            else ids.delete(side.photoId);
            const sideChoices = { ...(live.sideChoices ?? {}) };
            if (ids.size) sideChoices[item.entryId] = [...ids];
            else delete sideChoices[item.entryId];
            live.sideChoices = sideChoices;
            void applyCullingScopeChange({});
          });
          itemLabel.append(box, document.createTextNode(side.side));
          row.append(itemLabel);
        }
        panel.append(row);
      }
    }
    const choose = (panelEl) => presentTargets(
      state.syncPrecheck,
      collectSyncChoices(panelEl),
      state.reviewSync?.source ?? source,
      { namedSet: state.reviewSync?.entry === "curation" },
    );
    const applyChoice = () => {
      state.syncPresented = choose(panel);
      renderSyncSummary(state.syncPresented);
      invalidateSyncReview(true);
      const guide = syncTargetGuide(state.syncPresented, state.reviewSync?.plan);
      if (guide) previewMessage.textContent = guide;
    };
    for (const row of presented.rows) {
      const line = document.createElement("div");
      line.className = "sync-target-row";
      line.dataset.photo = row.photoId;
      const unavailable = row.status === "unavailable" || !row.bindingSha256;
      const file = document.createElement("div");
      file.className = "sync-target-file";
      file.append(syncThumb(group.workspaceId, row.photoId, row.name, { unavailable }));
      const meta = document.createElement("div");
      meta.className = "sync-target-meta";
      const name = document.createElement("strong");
      name.className = "sync-file-name";
      name.textContent = row.name;
      const type = document.createElement("span");
      type.className = "sync-file-type";
      type.textContent = syncFileType(row.name);
      meta.append(name, type);
      if (row.location && duplicateNames.has(row.name)) {
        const loc = document.createElement("span");
        loc.className = "sync-location";
        loc.textContent = `位置：${row.location}`;
        meta.append(loc);
      }
      file.append(meta);
      line.append(file);
      if (unavailable) {
        const reason = document.createElement("em");
        reason.className = "sync-unavailable";
        reason.textContent = `不可用（${syncUnavailableReason(row.reason)}）· 不写入`;
        line.append(reason);
      } else if (!row.variants.length) {
        const item = document.createElement("label");
        const box = document.createElement("input");
        box.type = "checkbox";
        box.value = "";
        box.setAttribute("aria-label", `${row.name} · 首次保存`);
        box.dataset.syncVariant = row.photoId;
        box.checked = row.chosenIds.includes(null);
        box.addEventListener("change", applyChoice);
        item.append(box, document.createTextNode("首次保存"));
        line.append(item);
      } else {
        const versions = document.createElement("div");
        versions.className = "sync-target-versions";
        let hint = null;
        if (row.needsChoice) {
          hint = document.createElement("span");
          hint.className = "sync-target-note";
          hint.textContent = "需显式选定一个目标版本";
          hint.hidden = row.chosenIds.length > 0;
        }
        for (const v of row.variants) {
          const item = document.createElement("label");
          const box = document.createElement("input");
          box.type = "checkbox";
          box.setAttribute("aria-label", `${row.name} · ${v.name || "默认方案"}`);
          box.dataset.syncVariant = row.photoId;
          box.value = v.variantId;
          box.checked = row.chosenIds.includes(v.variantId);
          box.addEventListener("change", () => {
            applyChoice();
            if (hint) {
              const next = state.syncPresented.rows.find((entry) => entry.photoId === row.photoId);
              hint.hidden = Boolean(next?.chosenIds.length);
            }
          });
          item.append(box, document.createTextNode(`${v.name || "默认方案"} · 第 ${v.revision} 版${v.current ? "（当前）" : ""}`));
          versions.append(item);
        }
        if (hint) versions.append(hint);
        line.append(versions);
      }
      line.addEventListener("click", (event) => {
        if (event.target.closest?.("input, select, button, label")) return;
        const live = state.reviewSync;
        if (!live?.preview || !state.syncCompareRows.length) return;
        const index = findSyncCompareRowIndex(
          state.syncCompareRows,
          row.photoId,
          row.chosenIds?.[0] ?? null,
        );
        if (index < 0) return;
        state.syncCompare = selectSyncCompareRow(
          state.syncCompare ?? createSyncCompareState(),
          index,
          state.syncCompareRows.length,
        );
        renderSyncCompare(live);
      });
      panel.append(line);
    }
    renderSyncSummary(presented);
  }

  function collectSyncChoices(panel) {
    const choices = Object.create(null);
    for (const box of panel.querySelectorAll("[data-sync-variant]")) {
      const selected = choices[box.dataset.syncVariant] ??= [];
      if (box.checked) selected.push(box.value || null);
    }
    return choices;
  }

  function refreshSyncConfirm() {
    const review = state.reviewSync;
    if (!review) return;
    if (review.loader) {
      const plan = review.loader.getSnapshot().confirm;
      confirmBtn.disabled = review.loading || !plan.confirmable;
      confirmBtn.textContent = plan.confirmable && plan.subset
        ? `仅确认已就绪 ${plan.changedCount} 项`
        : "应用同步";
      return;
    }
    const selected = review.retryId != null
      || hasRequestableProject(projectRequestParts(state.syncCandidates, state.c10Selection?.keys() ?? []));
    const canReview = review.retryId != null || (state.syncPresented?.confirmable && selected);
    confirmBtn.disabled = review.loading || !canReview
      || Boolean(review.preview && !review.preview.rows.some((row) => row.changed));
    confirmBtn.textContent = review.preview?.rows.some((row) => row.changed) ? "应用同步" : "预览同步";
  }

  function chooseSavedSyncReference(group) {
    const dialog = document.getElementById("sync-reference-dialog");
    const photo = document.getElementById("sync-reference-photo");
    const version = document.getElementById("sync-reference-version");
    const note = document.getElementById("sync-reference-note");
    const cancel = document.getElementById("sync-reference-close");
    const next = document.getElementById("sync-reference-next");
    const option = (value, text) => {
      const el = document.createElement("option");
      el.value = value;
      el.textContent = text;
      return el;
    };
    photo.replaceChildren(option("", "请选择"), ...group.entries.map((entry) =>
      option(entry.photoId, `${entry.name} · ${syncFileType(entry.name)}`)));
    version.replaceChildren();
    version.disabled = next.disabled = true;
    note.textContent = "可选择已保存的任一版本。浏览和确认都保持当前选片页面。";
    return new Promise((resolve) => {
      let generation = 0;
      let row = null;
      const finish = (choice) => {
        generation++;
        photo.onchange = version.onchange = cancel.onclick = next.onclick = null;
        dialog.hidden = true;
        closeTopLayer(dialog);
        resolve(choice);
      };
      cancel.onclick = () => finish(null);
      photo.onchange = async () => {
        const seq = ++generation;
        row = null;
        version.replaceChildren();
        version.disabled = next.disabled = true;
        if (!photo.value) {
          note.textContent = "请选择参考照片。";
          return;
        }
        note.textContent = "正在读取已保存版本…";
        try {
          const precheck = await invoke("prod_sync_precheck", {
            req: { workspaceId: group.workspaceId, targetIds: [photo.value] },
          });
          if (seq !== generation) return;
          row = precheck.rows[0];
          if (!row?.variants.length || !row.bindingSha256) {
            note.textContent = "这张照片没有可用的已保存版本。";
            return;
          }
          version.replaceChildren(...row.variants.map((entry) =>
            option(entry.variantId, `${entry.name || "默认方案"} · 第 ${entry.revision} 版`)));
          const preferred = row.variants.find((entry) => entry.variantId === row.preferredVariantId);
          version.value = preferred?.variantId ?? row.currentVariantId ?? row.variants[0].variantId;
          version.disabled = next.disabled = false;
          note.textContent = "请选择用作同步参考的版本。";
        } catch (error) {
          if (seq === generation) note.textContent = error?.message ?? String(error);
        }
      };
      next.onclick = async () => {
        const variant = row?.variants.find((entry) => entry.variantId === version.value);
        if (!variant) return;
        const seq = ++generation;
        next.disabled = version.disabled = photo.disabled = true;
        const source = {
          sourcePhotoId: row.photoId, bindingSha256: row.bindingSha256, savedReference: true,
          noRecord: false, variantId: variant.variantId, revision: variant.revision,
          revisionToken: variant.revisionToken, activationId: 0, editContext: 0,
        };
        note.textContent = "正在读取参考方案…";
        try {
          const saved = await invoke("prod_sync_saved_source", { workspaceId: group.workspaceId, reference: source });
          if (seq !== generation) return;
          finish({
            source: { ...source, activationId: saved.activationId },
            syncCandidates: saved.syncCandidates, name: variant.name,
            file: { name: row.name, location: row.location ?? "", fileKey: row.fileKey ?? "" },
          });
        } catch (error) {
          if (seq === generation) {
            note.textContent = error?.message ?? String(error);
            next.disabled = version.disabled = photo.disabled = false;
          }
        }
      };
      photo.disabled = false;
      dialog.hidden = false;
      openTopLayer(dialog, photo, () => finish(null));
    });
  }

  let syncDialogOpening = false;
  async function openSyncDialog(options = null, legacyReturnToSet) {
    let entry = "develop";
    let namedSet = null;
    let returnToSet = legacyReturnToSet;
    if (options && typeof options === "object" && ("entry" in options || "namedSet" in options || "returnToSet" in options)) {
      entry = options.entry ?? (options.namedSet ? "curation" : "develop");
      namedSet = options.namedSet ?? null;
      returnToSet = options.returnToSet ?? legacyReturnToSet;
    } else if (options) {
      namedSet = options;
      entry = "curation";
    }
    if (syncDialogOpening || state.reviewSync) {
      returnToSet?.();
      return;
    }
    syncDialogOpening = true;
    let opened = false;
    try {
      const context = readEditorContext();
      const usesEditorSource = entry === "develop"
        || (entry === "culling" && Boolean(context.sourceId && context.workspaceState?.currentId));
      const group = namedSet
        ? await invoke("prod_sync_photo_set", { setId: namedSet.setId, revision: namedSet.revision })
        : context.workspaceState;
      if (!group?.workspaceId) throw new Error("同步范围尚未就绪");
      let targets = [];
      let cullingInput = null;
      let cullingScope = "selected";
      let cullingAnchor = null;
      if (entry === "curation") {
        targets = (group.entries ?? []).map((item) => item.photoId);
      } else if (entry === "culling") {
        cullingInput = readSyncScope?.() ?? null;
        cullingAnchor = readCullingAnchor?.() ?? null;
        if (cullingInput) {
          const probe = buildCullingSyncScope({ ...cullingInput, scope: "selected", includeHidden: false });
          if (!probe.selectedCount && !probe.hiddenCount) cullingScope = "filtered";
          const plan = buildCullingSyncScope({ ...cullingInput, scope: cullingScope, includeHidden: false });
          targets = plan.photoIds;
          if (!targets.length && !plan.hiddenCount && !plan.filteredCount) {
            throw new Error("请先勾选目标照片，或选择当前筛选结果");
          }
        } else {
          targets = orderedTargets(group, null, selectedPhotoIds(group));
          if (!targets.length) throw new Error("请先勾选目标照片");
        }
      } else {
        const scopeInput = readSyncScope?.() ?? null;
        if (scopeInput) {
          targets = buildSelectedSyncTargets({
            entries: scopeInput.entries,
            selectedFiles: scopeInput.selectedFiles,
            selectedPairCards: scopeInput.selectedPairCards,
            entryOrder: (group.entries ?? []).map((item) => item.photoId),
          }).photoIds;
        } else {
          targets = orderedTargets(group, null, selectedPhotoIds(group));
        }
        if (!targets.length) throw new Error("请先勾选目标照片");
      }
      if (usesEditorSource && prepareSyncEntry) {
        const verdict = await prepareSyncEntry(entry);
        if (!verdict?.proceed) {
          if (verdict?.message) fail(verdict.message);
          return;
        }
      }
      let reference;
      if (usesEditorSource) {
        await refreshVariantIdentity();
        const confirmed = readEditorContext();
        if ((confirmed.workspaceState?.workspaceId ?? null) !== group.workspaceId
            || (entry === "develop" && !confirmed.sourceId)) return;
        reference = {
          source: captureSyncSource(confirmed),
          syncCandidates: await invoke("prod_sync_candidates"),
          name: confirmed.variant?.name ?? null,
        };
      } else {
        reference = await chooseSavedSyncReference(group);
        if (!reference) return;
      }
      const { source, syncCandidates } = reference;
      let precheck = { workspaceId: group.workspaceId, rows: [] };
      if (targets.length) {
        precheck = await invoke("prod_sync_precheck", {
          req: { workspaceId: group.workspaceId, targetIds: targets },
        });
        if (!namedSet && (readEditorContext().workspaceState?.workspaceId ?? null) !== group.workspaceId) return;
      }
      state.syncPrecheck = precheck;
      rememberTargetNames(precheck);
      const sourceRow = precheck.rows.find((row) => row.photoId === source.sourcePhotoId);
      const sourceEntry = (group.entries ?? []).find((item) => item.photoId === source.sourcePhotoId);
      const sourceFile = {
        name: reference.file?.name || sourceRow?.name || sourceEntry?.name || source.sourcePhotoId,
        location: reference.file?.location || sourceRow?.location || "",
        fileKey: reference.file?.fileKey || sourceRow?.fileKey || "",
      };
      const namedSetTargets = entry === "curation";
      state.syncPresented = presentTargets(precheck, null, source, { namedSet: namedSetTargets });
      const cullingPlan = entry === "culling" && cullingInput
        ? buildCullingSyncScope({ ...cullingInput, scope: cullingScope, includeHidden: false })
        : null;
      openItemDialog({
        title: namedSetTargets ? "按项同步到组图" : "按项同步到所选",
        note: namedSetTargets ? "按组图保存的顺序核对目标版本和要同步的调整。组图成员和版本引用会保留。"
          : entry === "culling" ? "核对参考和目标文件版本。未勾选的调整保持各版本原值。"
            : "核对参考和目标版本。未勾选的调整保持各版本原值。",
        items: [],
        keys: [],
        projects: syncCandidates,
      });
      const review = {
        entry,
        group,
        source,
        sourceFile,
        referenceName: reference.name,
        targets,
        cullingInput,
        cullingScope,
        includeHidden: false,
        sideChoices: {},
        cullingAnchor,
        plan: cullingPlan,
        scopeGeneration: 0,
        scopeBusy: false,
        generation: 0,
        loading: false,
        preview: null,
        choices: new Map(),
        request: (keys) => {
          const current = state.reviewSync;
          const targetPanel = document.getElementById("sync-targets");
          const src = current?.source ?? source;
          const parts = projectRequestParts(state.syncCandidates, keys);
          return buildFormalSyncRequest(
            {
              workspaceId: group.workspaceId,
              sourcePhotoId: src.sourcePhotoId,
              activationId: src.activationId,
              editContext: src.editContext,
              baseRevision: src.revision,
              sourceVariantId: src.variantId,
              targetIds: current?.targets ?? targets,
            },
            src,
            state.syncPresented.rows,
            collectSyncChoices(targetPanel),
            parts.keys,
            parts.segments,
            parts.autoMaskIds,
            {
              lutFromSource: parts.lutFromSource,
              creativeKeys: parts.creativeKeys,
              portraitKeys: parts.portraitKeys,
              portraitTargets: collectPortraitTargets(),
              rowActions: collectRowActions(),
            },
          );
        },
      };
      state.reviewSync = review;
      opened = true;
      renderScope();
      previewMessage.hidden = false;
      renderSyncTargets(document.getElementById("sync-targets"), state.syncPresented, source, reference.name, group);
      previewMessage.textContent = syncTargetGuide(state.syncPresented, cullingPlan)
        ?? "选择要同步的调整和蒙版。";
      refreshSyncConfirm();
      review.onClose = returnToSet;
      returnToSet = null;
    } catch (error) {
      fail(error?.message || String(error));
    } finally {
      syncDialogOpening = false;
      if (!opened) returnToSet?.();
    }
  }

  function openNamedSetSync(namedSet, returnToSet) {
    return openSyncDialog({ entry: "curation", namedSet, returnToSet });
  }

  syncOpenBtn.addEventListener("click", () => { void openSyncDialog({ entry: "develop" }); });
  document.getElementById("grid-sync-open")?.addEventListener("click", () => {
    void openSyncDialog({ entry: "culling" });
  });
  scopeSelectedBtn?.addEventListener("click", () => {
    if (state.reviewSync?.cullingScope === "selected") return;
    void applyCullingScopeChange({ scope: "selected" });
  });
  scopeFilteredBtn?.addEventListener("click", () => {
    if (state.reviewSync?.cullingScope === "filtered") return;
    void applyCullingScopeChange({ scope: "filtered" });
  });
  scopeHiddenCheck?.addEventListener("change", () => {
    void applyCullingScopeChange({ includeHidden: Boolean(scopeHiddenCheck.checked) });
  });
  document.getElementById("sync-combo-select")?.addEventListener("change", () => renderSyncCombos());
  document.getElementById("sync-combo-apply")?.addEventListener("click", () => applySelectedProjectCombo());
  document.getElementById("sync-combo-delete")?.addEventListener("click", () => deleteSelectedProjectCombo());
  document.getElementById("sync-combo-save")?.addEventListener("click", () => saveProjectComboFromSelection(false));
  document.getElementById("sync-combo-overwrite")?.addEventListener("click", () => saveProjectComboFromSelection(true));
  document.getElementById("sync-combo-name")?.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      saveProjectComboFromSelection(false);
    }
  });
  document.getElementById("sync-pane-image")?.addEventListener("click", () => {
    state.syncCompare = setSyncComparePane(state.syncCompare ?? createSyncCompareState(), "image");
    syncCompareChrome();
  });
  document.getElementById("sync-pane-settings")?.addEventListener("click", () => {
    state.syncCompare = setSyncComparePane(state.syncCompare ?? createSyncCompareState(), "settings");
    syncCompareChrome();
  });
  document.getElementById("sync-compare-before")?.addEventListener("click", () => {
    state.syncCompare = setSyncCompareSide(state.syncCompare ?? createSyncCompareState(), "before");
    syncCompareChrome();
  });
  document.getElementById("sync-compare-after")?.addEventListener("click", () => {
    state.syncCompare = setSyncCompareSide(state.syncCompare ?? createSyncCompareState(), "after");
    syncCompareChrome();
  });
  c10DialogEl.addEventListener("keydown", (event) => {
    const review = state.reviewSync;
    if (!review?.preview || !state.syncCompareRows.length) return;
    const active = document.activeElement ?? event.target;
    const compareEl = document.getElementById("sync-compare");
    const targetsEl = document.getElementById("sync-targets");
    const inPreview = Boolean(compareEl?.contains(active));
    const inTargets = Boolean(targetsEl?.contains(active));
    const editable = Boolean(active?.closest?.("input, select, textarea, .sync-target-picks"));
    const narrow = Boolean(document.defaultView?.matchMedia?.("(max-width: 980px)").matches);
    const action = resolveSyncCompareKey(event.key, { editable, inPreview, inTargets, narrow });
    if (!action) return;
    event.preventDefault();
    const count = state.syncCompareRows.length;
    let compare = state.syncCompare ?? createSyncCompareState();
    if (action === "prev") compare = stepSyncCompareRow(compare, -1, count);
    else if (action === "next") compare = stepSyncCompareRow(compare, 1, count);
    else if (action === "before") compare = setSyncCompareSide(compare, "before");
    else if (action === "after") compare = setSyncCompareSide(compare, "after");
    state.syncCompare = compare;
    renderSyncCompare(review);
  });

  taskController.setSyncRetry((id) => {
    state.syncPresented = null;
    openItemDialog({
      title: "重试同步未完成项",
      note: "沿用原批次的参考调整。按当前目标确认预览后，只应用未完成的项目。",
      items: [],
      keys: [],
    });
    state.reviewSync = { retryId: id, generation: 0, loading: false, preview: null, choices: new Map() };
    previewMessage.hidden = false;
    void reviewOrStartSync([]);
  });

  syncStopBtn.addEventListener("click", () => {
    if (state.syncJobId == null) return;
    invoke("prod_sync_stop", { id: state.syncJobId })
      .then(() => status("已请求停止剩余目标；已保存项保留"))
      .catch((error) => fail(error?.message || String(error)));
  });

  document.getElementById("preset-save")?.addEventListener("click", () => {
    const name = presetNameEl.value.trim();
    if (!name) {
      fail("请填写预设名称（1–64 字）");
      return;
    }
    const context = readEditorContext();
    c10Candidates().then(({ items, filmItems }) => {
      // C20-R11：胶片三项与基础项共用同一选择表；选中的胶片键由服务投影为类型化补丁。
      const allItems = [...items, ...(filmItems || [])];
      openItemDialog({
        title: "按项命名保存",
        note: `预设「${name}」只保存当前照片已确认的所选项目，不写照片修订。`,
        items: allItems,
        keys: [],
        onConfirm: (keys) => {
          const filmKeys = keys.filter((key) => String(key).startsWith("style.film_"));
          const scalarKeys = keys.filter((key) => !String(key).startsWith("style.film_"));
          invoke("prod_preset_save", {
            req: {
              name,
              keys: scalarKeys,
              film: { keys: filmKeys },
              activation: context.activationId,
              editContext: context.editContext,
            },
          }).then((out) => {
            presetNameEl.value = "";
            status(`已保存预设「${out.name}」`);
            return refreshPresets();
          }).catch((error) => fail(error?.message || String(error)));
        },
      });
    }).catch((error) => fail(error?.message || String(error)));
  });

  return { c10Candidates, openItemDialog, openNamedSetSync };
}
