import {
  buildFormalSyncRequest,
  captureSyncSource,
  presentTargets,
  syncFileType,
  syncMaskCandidates,
  syncUnavailableReason,
} from "../shared/sync_confirm.js";
import {
  buildCullingSyncScope,
  buildSelectedSyncTargets,
} from "../shared/sync_entry.js";
import {
  createItemSelection,
  orderedTargets,
  outcomeSummary,
} from "../shell/c10_ui.js";
import { selectedPhotoIds } from "../culling/workspace_ui.js";

export function createAdjustmentActions({
  document, invoke, openTopLayer, closeTopLayer, taskController, readEditorContext, refreshVariantIdentity,
  refreshPresets, fail, status, clearError,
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
    syncJobId: null,
    syncPoll: null,
    syncPrecheck: null,
    syncPresented: null,
    syncMasks: [],
    reviewSync: null,
    syncThumbs: new Map(),
    syncThumbEpoch: 0,
  };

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

  function openItemDialog({ title, note, items, keys, onConfirm }) {
    resetSyncReview();
    state.c10Confirm = onConfirm;
    const picked = createItemSelection(items);
    if (keys?.length) picked.set(keys);
    state.c10Selection = picked;
    c10TitleEl.textContent = title;
    c10NoteEl.textContent = note;
    renderItemChecks(items);
    const syncPanel = document.getElementById("sync-targets");
    if (syncPanel) syncPanel.hidden = true;
    const maskPanel = document.getElementById("sync-masks");
    if (maskPanel) maskPanel.hidden = true;
    confirmBtn.disabled = false;
    confirmBtn.textContent = "确认";
    c10DialogEl.hidden = false;
    // UI03 D3：确认窗初始焦点在始终可用的「取消」，加载完成不抢焦点。
    const cancel = document.getElementById("c10-cancel");
    openTopLayer(c10DialogEl, cancel, () => cancel.click());
    clearError();
  }

  function discardSyncPreview(preview) {
    if (preview) void invoke("prod_sync_discard_preview", { token: preview.token }).catch(() => {});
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
    discardSyncPreview(state.reviewSync?.preview);
    releaseSyncThumbs();
    state.reviewSync = null;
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
      previewEl.replaceChildren();
      previewEl.hidden = true;
    }
    review.generation += 1;
    review.loading = false;
    discardSyncPreview(review.preview);
    review.preview = null;
    previewMessage.textContent = "请预览当前选择。";
    refreshSyncConfirm();
  }

  const reasons = {
    "sync.mask_skipped": "未应用蒙版",
    "sync.mask_excluded": "已排除",
    "sync.mask_conflict": "目标已有同类蒙版，默认跳过",
    "sync.mask_needs_target_selection": "需要在目标照片上选定范围",
    "sync.mask_needs_refine": "参考蒙版有人工修正，需在目标重新确认",
    "sync.mask_mixed_components": "含不可同步的组成区",
    "sync.mask_capacity": "目标蒙版已达上限",
    "sync.target_stale": "目标版本已变化，请重新打开同步",
    "sync.target_changed": "原片已变化，请重新打开同步",
    "sync.target_active_version": "此版本正在编辑。关闭编辑后可重新同步。",
    "sync.mask_no_result": "没有识别到可靠范围",
    "sync.mask_pick_background": "该点没有命中范围，请换一个位置",
    "sync.mask_pick_ambiguous": "该点落在多个人重叠处，请选一处独立可见的位置",
    "depth_range.bad_rule": "两点深度太接近，请换一组远近点",
    "sync.copy_mask_unavailable": "新版本所需范围未能生成，此目标暂不写入",
  };
  const labels = { add: "新增", skipped: "跳过", replace: "替换指定蒙版", newVersion: "另建版本", failed: "识别失败" };
  const reasonLabel = (reason) => reasons[reason] ?? reasons[reason?.replace(/^service\.(?:fault|stale)\./, "")] ?? reason;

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

  function renderSyncPreview(preview, review) {
    previewEl.replaceChildren();
    previewEl.hidden = false;
    for (const row of preview.rows) {
      const target = state.syncPresented?.rows.find((entry) => entry.photoId === row.photoId);
      const card = document.createElement("section");
      card.className = "sync-preview-row";
      const heading = document.createElement("h3");
      const version = target?.variants.find((entry) => entry.variantId === row.variantId);
      heading.textContent = target
        ? [target.name, version?.name].filter(Boolean).join(" · ")
        : taskController.nameOf(row.photoId, row.variantId);
      card.append(heading);
      const result = document.createElement("p");
      result.textContent = row.reason ? reasonLabel(row.reason) : row.newVersion ? "保存到同步副本"
        : row.changed ? "应用到所选版本" : "没有可写入的变化";
      card.append(result);
      if (row.beforePng && row.afterPng) {
        const comparison = document.createElement("div");
        comparison.className = "sync-preview-pair";
        for (const [caption, data] of [["修改前", row.beforePng], ["应用后", row.afterPng]]) {
          const figure = document.createElement("figure");
          const image = document.createElement("img");
          image.src = `data:image/png;base64,${data}`;
          image.alt = `${heading.textContent} ${caption}`;
          const text = document.createElement("figcaption");
          text.textContent = caption;
          figure.append(image, text);
          comparison.append(figure);
        }
        card.append(comparison);
      }
      for (const mask of row.masks) {
        const choice = maskChoice(review, row, mask);
        const line = document.createElement("div");
        const label = document.createElement("span");
        label.textContent = `${mask.name} · ${labels[mask.action] ?? mask.action}${mask.reason ? `（${reasonLabel(mask.reason)}）` : ""}`;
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
        if (mask.needs?.length && row.selectionPng) line.append(targetSelection(row, mask, choice));
        if (mask.coveragePng) {
          const image = document.createElement("img");
          image.className = "sync-pick-result";
          image.alt = `${mask.name} 应用后的最终覆盖`;
          image.src = `data:image/png;base64,${mask.coveragePng}`;
          line.append(image);
        }
        card.append(line);
      }
      previewEl.append(card);
    }
  }

  function discardImages() {
    for (const pair of previewEl.querySelectorAll(".sync-preview-pair, .sync-pick-result")) pair.remove();
  }

  async function reviewOrStartSync(keys) {
    const review = state.reviewSync;
    if (!review || review.loading) return;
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
        if (state.reviewSync !== review || generation !== review.generation) {
          discardSyncPreview(preview);
          return;
        }
        review.preview = preview;
        renderSyncPreview(preview, review);
        previewEl.scrollIntoView({ block: "start" });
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
      const out = await invoke("prod_sync_begin", { token: review.preview.token });
      if (state.reviewSync === review) closeItemDialog();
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
  }

  function pollSync(id) {
    clearTimeout(state.syncPoll);
    const tick = async () => {
      try {
        const batch = await invoke("prod_sync_status", { id });
        if (!batch) return;
        taskController.show({ kind: "sync", batch, generation: taskController.generation() });
        if (!batch.done) {
          state.syncPoll = setTimeout(tick, 250);
          return;
        }
        syncStopBtn.hidden = true;
        state.syncJobId = null;
        const tally = outcomeSummary(batch);
        status(`同步完成：已保存 ${tally.saved}、无变化 ${tally.unchanged}、跳过 ${tally.skipped}、失败 ${tally.failed}、未执行 ${tally.notRun}`);
        const failures = batch.items
          .filter((item) => item.outcome.kind === "failed")
          .map((item) => `${item.photoId}: ${item.outcome.reason}`);
        if (failures.length) fail(failures.join("；"));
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
    review.sourceDocument = chosen.document;
    review.referenceName = chosen.name;
    const { items, filmItems, lightItems } = chosen.candidates ?? { items: [], filmItems: [], lightItems: [] };
    const allItems = [...items, ...(filmItems || []), ...(lightItems || [])];
    const previousKeys = state.c10Selection?.keys() ?? [];
    state.c10Selection = createItemSelection(allItems);
    state.c10Selection.set(previousKeys);
    renderItemChecks(allItems);
    const maskPanel = document.getElementById("sync-masks");
    state.syncMasks = syncMaskCandidates(chosen.document);
    renderSyncMasks(maskPanel, state.syncMasks);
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

  /** V3-14/4.1：渲染默认不勾选的自动蒙版列表，只展示种类/修边/参数摘要。 */
  function renderSyncMasks(panel, candidates) {
    panel.hidden = false;
    panel.replaceChildren();
    if (!candidates.length) {
      const hint = document.createElement("p");
      hint.className = "sync-masks-hint";
      hint.textContent = "来源照片没有可同步的自动蒙版";
      panel.append(hint);
      return;
    }
    const head = document.createElement("p");
    head.className = "sync-masks-head";
    head.textContent = "自动蒙版（默认不勾选，只传 ID 不复制轮廓）";
    panel.append(head);
    for (const mask of candidates) {
      const line = document.createElement("label");
      line.className = "sync-mask-row";
      const box = document.createElement("input");
      box.type = "checkbox";
      box.dataset.syncMask = String(mask.id);
      box.setAttribute("aria-label", `同步蒙版 ${mask.name}`);
      box.checked = false;
      box.addEventListener("change", () => invalidateSyncReview(true));
      const detail = [
        mask.kinds.join("+"),
        mask.refined ? "已修边" : null,
        mask.params ? `${mask.params} 项光色` : null,
      ].filter(Boolean).join(" · ");
      line.append(box, document.createTextNode(`${mask.name}${detail ? `（${detail}）` : ""}`));
      panel.append(line);
    }
  }

  /** 收集勾选的蒙版稳定 ID；未勾选时返回空数组。 */
  function collectSyncMaskIds(panel) {
    const ids = [];
    for (const box of panel.querySelectorAll("[data-sync-mask]")) {
      if (box.checked) ids.push(Number(box.dataset.syncMask));
    }
    return ids.filter((id) => Number.isFinite(id));
  }

  function refreshSyncConfirm() {
    const review = state.reviewSync;
    if (!review) return;
    const selected = (state.c10Selection?.keys() ?? []).length > 0
      || collectSyncMaskIds(document.getElementById("sync-masks")).length > 0;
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
            candidates: saved.candidates, document: saved.document, name: variant.name,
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
          candidates: await c10Candidates(),
          document: confirmed.doc,
          name: confirmed.variant?.name ?? null,
        };
      } else {
        reference = await chooseSavedSyncReference(group);
        if (!reference) return;
      }
      const { source, candidates: { items, filmItems, lightItems }, document: sourceDocument } = reference;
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
      state.syncMasks = syncMaskCandidates(sourceDocument);
      const cullingPlan = entry === "culling" && cullingInput
        ? buildCullingSyncScope({ ...cullingInput, scope: cullingScope, includeHidden: false })
        : null;
      openItemDialog({
        title: namedSetTargets ? "按项同步到组图" : "按项同步到所选",
        note: namedSetTargets ? "按组图保存的顺序核对目标版本和要同步的调整。组图成员和版本引用会保留。"
          : entry === "culling" ? "核对参考和目标文件版本。未勾选的调整保持各版本原值。"
            : "核对参考和目标版本。未勾选的调整保持各版本原值。",
        items: [...items, ...(filmItems || []), ...(lightItems || [])],
        keys: [],
      });
      const review = {
        entry,
        group,
        source,
        sourceFile,
        sourceDocument,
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
          const maskPanel = document.getElementById("sync-masks");
          const src = current?.source ?? source;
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
            keys,
            {},
            collectSyncMaskIds(maskPanel),
          );
        },
      };
      state.reviewSync = review;
      opened = true;
      renderScope();
      previewMessage.hidden = false;
      renderSyncTargets(document.getElementById("sync-targets"), state.syncPresented, source, reference.name, group);
      renderSyncMasks(document.getElementById("sync-masks"), state.syncMasks);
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

  document.getElementById("preset-save").addEventListener("click", () => {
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
