import {
  buildFormalSyncRequest,
  captureSyncSource,
  presentTargets,
  syncMaskCandidates,
} from "./sync_confirm.js";
import {
  createItemSelection,
  orderedTargets,
  outcomeSummary,
} from "./c10_ui.js";
import { selectedPhotoIds } from "./workspace_ui.js";

export function createAdjustmentActions({
  document, invoke, openTopLayer, closeTopLayer, taskController, readEditorContext,
  refreshPresets, fail, status, clearError,
}) {
  const syncOpenBtn = document.getElementById("sync-open");
  const syncStopBtn = document.getElementById("sync-stop");
  const presetNameEl = document.getElementById("c10-name");
  const c10DialogEl = document.getElementById("c10-dialog");
  const c10TitleEl = document.getElementById("c10-title");
  const c10NoteEl = document.getElementById("c10-note");
  const c10ItemsEl = document.getElementById("c10-items");

  const state = {
    c10Candidates: null,
    c10Selection: null,
    c10Confirm: null,
    syncJobId: null,
    syncPoll: null,
    syncPrecheck: null,
    syncPresented: null,
    syncMasks: [],
  };

  // ---- C10：按项同步与「我的预设」----
  // 两个入口共用同一套 C05 项选择器；组件只发选择结果，语义与校验都在服务里。
  async function c10Candidates() {
    if (!state.c10Candidates) state.c10Candidates = await invoke("prod_preset_candidates");
    return state.c10Candidates;
  }

  function openItemDialog({ title, note, items, keys, onConfirm }) {
    state.c10Confirm = onConfirm;
    const picked = createItemSelection(items);
    if (keys?.length) picked.set(keys);
    state.c10Selection = picked;
    c10TitleEl.textContent = title;
    c10NoteEl.textContent = note;
    const current = picked.keys();
    c10ItemsEl.replaceChildren(...items.map((item) => {
      const label = document.createElement("label");
      const box = document.createElement("input");
      box.type = "checkbox";
      box.dataset.key = item.key;
      box.checked = current.includes(item.key);
      box.addEventListener("change", () => picked.toggle(item.key));
      label.append(box, document.createTextNode(item.label));
      return label;
    }));
    const syncPanel = document.getElementById("sync-targets");
    if (syncPanel) syncPanel.hidden = true;
    const maskPanel = document.getElementById("sync-masks");
    if (maskPanel) maskPanel.hidden = true;
    document.getElementById("c10-confirm").disabled = false;
    c10DialogEl.hidden = false;
    // UI03 D3：确认窗初始焦点在始终可用的「取消」，加载完成不抢焦点。
    const cancel = document.getElementById("c10-cancel");
    openTopLayer(c10DialogEl, cancel, () => cancel.click());
    clearError();
  }

  document.getElementById("c10-cancel").addEventListener("click", () => {
    c10DialogEl.hidden = true;
    state.c10Confirm = null;
    closeTopLayer(c10DialogEl);
  });
  document.getElementById("c10-confirm").addEventListener("click", () => {
    const confirm = state.c10Confirm;
    const keys = state.c10Selection?.keys() ?? [];
    c10DialogEl.hidden = true;
    state.c10Confirm = null;
    closeTopLayer(c10DialogEl);
    confirm?.(keys);
  });

  async function runSync(req) {
    const hasSegments = req?.segments?.rawDevelop === true || req?.segments?.geometry === true;
    const maskCount = (req?.autoMaskIds ?? []).length;
    const hasKeys = (req?.keys ?? []).length > 0
      || (req?.film?.keys ?? []).length > 0
      || (req?.lightColorKeys ?? []).length > 0
      || hasSegments;
    // V3-14/4.1：仅勾选自动蒙版也是有效同步意图，空调整项不能把它挡在外面。
    if (!req || (!hasKeys && maskCount === 0)) {
      status("未勾选调整项或自动蒙版，未启动同步");
      return;
    }
    const out = await invoke("prod_sync_begin", { req });
    const targetIds = req.targetIds ?? [];
    state.syncJobId = out.id;
    syncStopBtn.hidden = false;
    status(`同步已接纳 ${targetIds.length} 张 / ${(req.keys ?? []).length} 项 / ${maskCount} 个蒙版，正在运行…`);
    clearError();
    // V3-14/4.2：拿一次只读蒙版决策预览（不改档、不影响同步主流程）；失败仅记状态。
    if (maskCount > 0) {
      invoke("prod_sync_mask_preview", { id: out.id })
        .then((decisions) => {
          if (Array.isArray(decisions) && decisions.length) {
            status(`蒙版同步预览：${decisions.length} 项已按目标核对`);
          }
        })
        .catch(() => { /* 预览失败不阻断同步 */ });
    }
    pollSync(out.id);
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

  /** UI03 D2/T06：把预查结果渲染成可核对的逐目标方案行。 */
  function renderSyncTargets(panel, presented) {
    panel.hidden = false;
    panel.replaceChildren();
    const source = captureSyncSource(readEditorContext());
    const head = document.createElement("p");
    head.className = "sync-source";
    head.textContent = `来源：${readEditorContext().workspaceState.entries.find((e) => e.photoId === source.sourcePhotoId)?.name ?? source.sourcePhotoId}（${source.noRecord ? "默认方案（未首存）" : source.variantId}）`;
    panel.append(head);
    for (const row of presented.rows) {
      const line = document.createElement("div");
      line.className = "sync-target-row";
      line.dataset.photo = row.photoId;
      const label = document.createElement("span");
      label.textContent = `${row.name}：`;
      line.append(label);
      if (row.status === "unavailable" || !row.bindingSha256) {
        const reason = document.createElement("em");
        reason.className = "sync-unavailable";
        reason.textContent = `不可用（${row.reason ?? "archive.unavailable"}）`;
        line.append(reason);
      } else if (!row.variants.length) {
        const badge = document.createElement("span");
        badge.textContent = "默认方案（无存档）";
        line.append(badge);
      } else {
        const select = document.createElement("select");
        select.dataset.syncVariant = row.photoId;
        select.setAttribute("aria-label", `${row.name} 的目标方案`);
        for (const v of row.variants) {
          const option = document.createElement("option");
          option.value = v.variantId;
          option.textContent = `${v.name || "默认方案"} · 第 ${v.revision} 版${v.current ? "（当前）" : ""}`;
          select.append(option);
        }
        select.value = row.chosen ?? row.variants[0].variantId;
        select.addEventListener("change", () => {
          if (!state.syncPrecheck) return;
          const choices = collectSyncChoices(panel);
          state.syncPresented = presentTargets(state.syncPrecheck, choices);
          refreshSyncConfirm();
        });
        line.append(select);
      }
      panel.append(line);
    }
  }

  function collectSyncChoices(panel) {
    const choices = {};
    for (const select of panel.querySelectorAll("[data-sync-variant]")) {
      choices[select.dataset.syncVariant] = select.value;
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
      box.checked = false;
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
    const ok = Boolean(state.syncPresented?.confirmable);
    document.getElementById("c10-confirm").disabled = !ok;
  }

  syncOpenBtn.addEventListener("click", () => {
    try {
      const group = readEditorContext().workspaceState;
      const targets = orderedTargets(group, group.currentId, selectedPhotoIds(group));
      if (!targets.length) throw new Error("请先勾选其它照片（同步不含当前照片）");
      const context = readEditorContext();
      Promise.all([
        c10Candidates(),
        invoke("prod_sync_precheck", {
          req: { workspaceId: group.workspaceId, targetIds: targets },
        }),
      ]).then(([{ items, filmItems }, precheck]) => {
        state.syncPrecheck = precheck;
        state.syncPresented = presentTargets(precheck, null);
        // V3-14/4.1：来源文档里的自动蒙版作为可同步候选，默认不勾选。
        state.syncMasks = syncMaskCandidates(state.syncPrecheck?.sourceDocument ?? context.document);
        openItemDialog({
          title: "按项同步到所选",
          note: `来源：当前照片；目标：${targets.length} 张已勾选照片。未勾选的项目保持各自原值。`,
          items: [...items, ...(filmItems || [])],
          keys: [],
          onConfirm: (keys) => {
            const targetPanel = document.getElementById("sync-targets");
            const maskPanel = document.getElementById("sync-masks");
            const choices = collectSyncChoices(targetPanel);
            const maskIds = state.syncMasks.length ? collectSyncMaskIds(maskPanel) : [];
            const req = buildFormalSyncRequest(
              {
                workspaceId: group.workspaceId,
                sourcePhotoId: group.currentId,
                activationId: context.activationId,
                editContext: context.editContext,
                baseRevision: context.revision,
                sourceVariantId: context.variant?.variantId ?? null,
                targetIds: targets,
              },
              captureSyncSource(context),
              state.syncPresented.rows,
              choices,
              keys,
              {},
              maskIds,
            );
            runSync(req).catch((error) => fail(error?.message || String(error)));
          },
        });
        renderSyncTargets(document.getElementById("sync-targets"), state.syncPresented);
        renderSyncMasks(document.getElementById("sync-masks"), state.syncMasks);
        refreshSyncConfirm();
      }).catch((error) => fail(error?.message || String(error)));
    } catch (error) {
      fail(error?.message || String(error));
    }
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

  return { c10Candidates, openItemDialog };
}
