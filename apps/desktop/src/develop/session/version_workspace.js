import { createHistoryController, validPointName } from "../history_controller.js";

export function createVersionWorkspace({
  document, invoke, openTopLayer, closeTopLayer, readContext, adoptOpened,
  onViewChange, status, fail, clearError, beforeSwitch = null, onHistoryToggle = null, viewStep = null,
  beginReceipt = null, isReceiptCurrent = null,
}) {
  // ---- C26：方案条、另存、切换与并排比较 ----
  const variantBar = document.getElementById("variant-bar");
  const variantSelect = document.getElementById("variant-select");

  async function refreshVariantBar() {
    const actions = document.getElementById("variant-actions");
    if (!readContext().sourcePath || !readContext().variant) {
      variantBar.hidden = true;
      actions.hidden = true;
      if (versionActions) versionActions.hidden = true;
      return;
    }
    variantBar.hidden = false;
    actions.hidden = false;
    const activation = readContext().activationId;
    const out = await invoke("prod_variant_list").catch(() => null);
    if (activation !== readContext().activationId) return;
    const options = out?.variants?.length ? out.variants : [readContext().variant];
    variantSelect.replaceChildren(...options.map((entry) => {
      const option = document.createElement("option");
      option.value = entry.variantId;
      option.textContent = entry.name || "默认方案";
      return option;
    }));
    if (readContext().variant?.variantId) variantSelect.value = readContext().variant.variantId;
  }

  // ---- V3-02：版本与历史浮层 ----
  const historyPanel = document.getElementById("history-panel");
  const historyOpenBtn = document.getElementById("history-open");
  const historySavePoints = document.getElementById("history-save-points");
  const historySteps = document.getElementById("history-steps");
  const historyPointName = document.getElementById("history-point-name");

  const historyController = createHistoryController({
    view: () => invoke("prod_history_view"),
    createPoint: (name) => invoke("prod_save_point_create", { name }),
    deletePoint: (pointId) => invoke("prod_save_point_delete", { pointId }),
    gotoStep: (stepId) => invoke("prod_history_goto", { stepId }),
    fail: (message) => fail(message),
    matches: (view) => !view || !view.activationId || view.activationId === readContext().activationId,
  });

  function renderHistory(view) {
    if (!view) return;
    historySavePoints.replaceChildren(
      ...view.savePoints.map((point) => {
        const row = document.createElement("div");
        row.className = "history-row";
        const label = document.createElement("span");
        label.className = "history-label";
        label.textContent = point.name;
        label.title = point.name;
        const jump = document.createElement("button");
        jump.textContent = "回到此步";
        jump.addEventListener("click", () => {
          historyController.gotoStep(point.stepId).then((r) => {
            status(r.ok ? `已回到保存点「${point.name}」` : `无法回到该步：${r.reason}`);
            if (r.ok) adoptVariantReceipt().catch((e) => fail(e?.message || String(e)));
          });
        });
        const del = document.createElement("button");
        del.textContent = "删除";
        del.title = "删除保存点（不改历史步骤）";
        del.addEventListener("click", () => {
          historyController.deletePoint(point.pointId).then((r) => {
            status(r.ok ? "已删除保存点" : `删除失败：${r.reason}`);
            if (r.ok) renderHistory(historyController.state());
          });
        });
        row.append(label, jump, del);
        return row;
      }),
    );
    if (!historySavePoints.childElementCount) {
      const empty = document.createElement("span");
      empty.className = "dlg-note";
      if (view.savePointsState === "pending") {
        empty.textContent = view.savePointsReason === "history.save_failed"
          ? "最新修改尚未保存成功，保存点列表待核对。"
          : "最新修改仍在保存，保存点列表稍后更新。";
      } else if (view.savePointsState === "unavailable") {
        empty.textContent = `保存点读取失败：${view.savePointsReason || "暂不可读"}。可稍后重试或查看历史步骤。`;
      } else {
        empty.textContent = "还没有保存点。输入名称可固定当前这一步。";
      }
      historySavePoints.append(empty);
    }
    const steps = [...view.redo].reverse().concat(view.undo.slice().reverse(), view.current ? [view.current] : []);
    historySteps.replaceChildren(
      ...steps.map((step) => {
        const row = document.createElement("div");
        row.className = `history-row${step.current ? " is-current" : ""}`;
        // V4-08/4.1：起点按真实来源显示「打开时的原图／版本起点」；步骤显示工具、对象与先后。
        // 窄栏里一行还要放三个操作按钮，完整描述会被压成一两个字符；行首统一显示修订序号，
        // 完整描述保留在悬浮提示与可访问名称里。
        const fullLabel = step.originLabel
          ? step.originLabel
          : (step.actionLabel
            ? `${step.actionLabel}${step.current ? " · 当前" : ` · r${step.revision}`}`
            : `r${step.revision} · ${step.stepId}`);
        const index = document.createElement("span");
        index.className = "history-index";
        index.textContent = String(step.revision ?? 0);
        index.title = fullLabel;
        row.title = fullLabel;
        row.setAttribute("aria-label", `${fullLabel}（第 ${step.revision ?? 0} 步）`);
        row.append(index);
        // 临时查看：复用分割对照只读展示该步与当前，不移动历史位置、不改取景。
        const view = document.createElement("button");
        view.textContent = "查看";
        view.title = "临时查看这一步（返回后恢复编辑画面与取景）";
        view.disabled = !!step.current;
        view.addEventListener("click", () => {
          viewStep?.(step.stepId);
        });
        const jump = document.createElement("button");
        jump.textContent = "回到此步";
        jump.disabled = !!step.current;
        jump.addEventListener("click", () => {
          historyController.gotoStep(step.stepId).then((r) => {
            status(r.ok ? `已回到步骤 ${step.stepId}` : `无法回到该步：${r.reason}`);
            if (r.ok) adoptVariantReceipt().catch((e) => fail(e?.message || String(e)));
          });
        });
        row.append(view, jump);
        if (!step.current) {
          const branch = document.createElement("button");
          branch.textContent = "另建版本";
          branch.title = "以这一步为起点另存新版本";
          branch.addEventListener("click", () => openVariantSaveAsDialog(null, step.stepId));
          row.append(branch);
        }
        return row;
      }),
    );
  }

  async function refreshHistory() {
    if (historyPanel.hidden) return;
    const view = await historyController.refresh();
    renderHistory(view);
  }

  /** V4-08/1.3：显隐切换统一入口；恢复偏好时可不抢焦点。 */
  function setHistoryOpen(open, { focus = true } = {}) {
    const next = Boolean(open);
    if (historyPanel.hidden === !next) return;
    historyPanel.hidden = !next;
    historyOpenBtn.setAttribute("aria-pressed", next ? "true" : "false");
    if (next) {
      if (focus) document.getElementById("history-close").focus();
      refreshHistory().catch((e) => fail(e?.message || String(e)));
    } else if (focus) {
      historyOpenBtn.focus();
    }
    onViewChange();
  }

  function toggleHistoryPanel() {
    const open = historyPanel.hidden;
    setHistoryOpen(open);
    onHistoryToggle?.(open);
  }

  document.getElementById("history-close").addEventListener("click", toggleHistoryPanel);
  historyOpenBtn.addEventListener("click", toggleHistoryPanel);
  document.getElementById("history-point-add").addEventListener("click", () => {
    const name = historyPointName.value;
    if (!validPointName(name)) {
      status("保存点名称需为 1–64 字且不含换行");
      return;
    }
    historyController.createPoint(name).then((r) => {
      if (r.ok) {
        historyPointName.value = "";
        status("已建立保存点");
        // 控制器已刷新投影，但 DOM 列表由 renderHistory 渲染，必须同步重画。
        renderHistory(historyController.state());
      } else {
        status(`建立保存点失败：${r.reason}`);
      }
    });
  });
  historyPointName.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" || event.isComposing) return;
    event.preventDefault();
    document.getElementById("history-point-add").click();
  });

  async function adoptVariantReceipt() {
    const path = readContext().sourcePath;
    if (!path) return;
    const seq = beginReceipt ? beginReceipt() : null;
    // 不能走 prod_open：那会把组图激活换成单图，丢失照片栏与导出清单。
    const info = await invoke("prod_variant_receipt", { path });
    // FIX10：较新的开图/换版已发起时，旧回执不得把会话、路径与激活改回旧对象。
    if (seq != null && isReceiptCurrent && !isReceiptCurrent(seq)) return;
    await adoptOpened(info, path);
  }

  async function switchVariant() {
    const target = variantSelect.value;
    if (!target || target === readContext().variant?.variantId) return;
    const req = {
      workspaceId: readContext().workspace.workspaceId || readContext().workspaceExportId,
      photoId: readContext().photoId,
      activationId: readContext().activationId,
      variantId: readContext().variant?.variantId ?? null,
      targetVariantId: target,
      abandon: false,
    };
    try {
      // V4-05/2.3：版本切换前先等末值确认结算，不等待清晰帧。
      if (beforeSwitch) await beforeSwitch();
      await invoke("prod_variant_switch", { req });
      await adoptVariantReceipt();
      status(`已切到方案「${variantSelect.selectedOptions[0]?.textContent ?? target}」`);
    } catch (error) {
      fail(error?.message || String(error));
      await refreshVariantBar();
    }
  }

  const variantNameDialog = document.getElementById("variant-name-dialog");
  const variantNameInput = document.getElementById("variant-name-input");

  let sourceHdr = null;
  let pendingStepId = null;
  function openVariantSaveAsDialog(rendition = null, stepId = null) {
    if (!readContext().variant) return;
    sourceHdr = rendition;
    pendingStepId = stepId;
    variantNameInput.value = stepId
      ? `${readContext().variant.name || "默认方案"} 新版本`
      : rendition === null
        ? `${readContext().variant.name || "默认方案"} 副本`
        : (rendition ? "HDR 方案" : "SDR 基底方案");
    variantNameDialog.hidden = false;
    openTopLayer(variantNameDialog, variantNameInput, closeVariantSaveAsDialog);
    variantNameInput.select();
    clearError();
  }

  function closeVariantSaveAsDialog() {
    variantNameDialog.hidden = true;
    closeTopLayer(variantNameDialog);
  }

  let savingVariant = false;
  async function saveVariantAs() {
    if (savingVariant) return;
    const name = variantNameInput.value.trim();
    const stepId = pendingStepId;
    closeVariantSaveAsDialog();
    pendingStepId = null;
    if (!name || !readContext().variant) return;
    savingVariant = true;
    try {
      // 另存会推进服务激活代次；先等末值确认/手势结算，避免与保存收尾并行。
      if (beforeSwitch) await beforeSwitch();
      const req = {
        workspaceId: readContext().workspace.workspaceId || readContext().workspaceExportId,
        photoId: readContext().photoId,
        activationId: readContext().activationId,
        variantId: readContext().variant.variantId,
        name,
        abandon: false,
      };
      if (stepId) {
        await invoke("prod_variant_from_step", { req, stepId });
      } else {
        await invoke("prod_variant_save_as", { req, ...(sourceHdr === null ? {} : { sourceHdr }) });
      }
      await adoptVariantReceipt();
      status(`已另存版本「${name}」`);
      if (stepId) await refreshHistory();
    } catch (error) {
      fail(error?.message || String(error));
    } finally {
      savingVariant = false;
    }
  }

  variantSelect.addEventListener("change", () => { switchVariant().catch((e) => fail(e?.message || String(e))); });
  document.getElementById("variant-save-as").addEventListener("click", () => openVariantSaveAsDialog());
  document.getElementById("variant-hdr-source")?.addEventListener("click", () => openVariantSaveAsDialog(true));
  document.getElementById("variant-sdr-base")?.addEventListener("click", () => openVariantSaveAsDialog(false));
  document.getElementById("variant-name-cancel").addEventListener("click", closeVariantSaveAsDialog);
  document.getElementById("variant-name-confirm").addEventListener("click", () => {
    saveVariantAs().catch((e) => fail(e?.message || String(e)));
  });
  variantNameInput.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" || event.isComposing) return;
    event.preventDefault();
    saveVariantAs().catch((e) => fail(e?.message || String(e)));
  });

  function resetHistory() {
    historyController.invalidate();
    historyPanel.hidden = true;
    historyOpenBtn.setAttribute("aria-pressed", "false");
  }

  return {
    refreshVariantBar,
    adoptVariantReceipt,
    resetHistory,
    setHistoryOpen,
    readHistory: () => historyController.refresh().catch(() => null),
  };
}
