// FIX04 D1 · 风格浏览与预设试用控制器。
// 只持有风格／试用专属状态；当前照片、共享修订、选项弹窗和预览调度仍由页面保留。
// 模块导入没有 DOM/IPC 副作用，装配与事件绑定全部由页面显式调用。
import {
  ALL_CATEGORY,
  ackMatches,
  applyMessage,
  createThumbScheduler,
  filterPresets,
  needsBrowse,
  presetCategories,
  selectionForTrial,
  trialRequestOwned,
} from "./style_browser.js";
import { ownsSharedTrial } from "../shared/style_intent.js";

export function createStyleController({
  document: doc,
  invoke,
  readContext,
  openItemDialog,
  c10Candidates,
  publishViewport,
  requestPreview,
  status,
  clearError,
  fail,
  applyRevision,
  refreshStatus,
  refreshPanel,
  onModeChange,
  sharedIntent,
}) {
  const el = {
    presetList: doc.getElementById("preset-list"),
    styleEmpty: doc.getElementById("style-empty"),
    styleBrowseBtn: doc.getElementById("style-browse-open"),
    presetTrialBar: doc.getElementById("preset-trial-bar"),
    presetTrialName: doc.getElementById("preset-trial-name"),
    styleTrialName: doc.getElementById("style-hint"),
    styleAdjustBtn: doc.getElementById("panel-mode-adjust"),
    styleModeBtn: doc.getElementById("panel-mode-style"),
    layersBtn: doc.getElementById("panel-mode-layers"),
    stylePane: doc.getElementById("panel-style"),
    adjustPane: doc.getElementById("panel-adjust"),
    layersPane: doc.getElementById("panel-layers"),
    styleBrowser: doc.getElementById("style-browser"),
    styleSearch: doc.getElementById("style-search"),
    styleCategories: doc.getElementById("style-categories"),
    styleGrid: doc.getElementById("style-grid"),
    panel: doc.getElementById("panel"),
    importPreset: doc.getElementById("style-import-preset"),
    importResult: doc.getElementById("style-import-result"),
  };

  let panelMode = "adjust";
  let presetEntries = [];
  let styleBrowse = {
    open: false,
    generation: 0,
    query: "",
    category: ALL_CATEGORY,
    selectedId: null,
    restore: null,
  };
  let styleObserver = null;
  let trialIntent = 0;
  let trialToken = 0;
  let trialPresetId = null;
  let trialKeys = [];
  let trialAllKeys = [];
  let trialPresetName = "";
  let trialReqId = 0;
  let trialPending = false;
  let trialBound = false;
  let panelBound = false;
  let invalidationBound = false;

  const styleThumbs = createThumbScheduler({
    invoke,
    release: (token) => invoke("prod_preset_thumb_release", { req: { token } }).catch(() => {}),
    onImage: ({ id, src }) => {
      const card = el.styleGrid.querySelector(`.style-card[data-id="${CSS.escape(id)}"]`);
      const slot = card?.querySelector(".style-thumb");
      if (!slot) return;
      const image = doc.createElement("img");
      image.src = src;
      image.alt = "预设补丁的参考示意，非当前照片";
      slot.replaceChildren(image);
    },
    isCurrent: (requestGeneration, currentGeneration) => requestGeneration === currentGeneration,
  });

  // V3-09：与 LUT 面板共用意图序列；缺省时保留局部序列兼容旧装配。
  const intentSeq = sharedIntent || {
    next: () => (trialIntent += 1),
    get current() { return trialIntent; },
    isCurrent: (value) => value === trialIntent,
  };

  function trialTicket() {
    const context = readContext();
    return {
      intent: intentSeq.next(),
      requestId: ++trialReqId,
      activationId: context.activationId,
      editContext: context.editContext,
      baseRevision: context.revision,
    };
  }

  function trialContext() {
    const context = readContext();
    return {
      activationId: context.activationId,
      editContext: context.editContext,
      baseRevision: context.revision,
    };
  }

  function ownsTrial(ticket) {
    const context = readContext();
    return trialRequestOwned({
      trialReqId,
      trialIntent,
      activationId: context.activationId,
      editContext: context.editContext,
      revision: context.revision,
    }, ticket) && ownsSharedTrial(intentSeq, {
      intent: ticket.intent,
      activation: ticket.activationId,
      editContext: ticket.editContext,
      baseRevision: ticket.baseRevision,
    }, readContext);
  }

  function syncTrialControls() {
    for (const id of ["preset-trial-switch", "preset-trial-cancel", "preset-apply", "style-trial-switch", "style-trial-cancel", "style-apply"]) {
      doc.getElementById(id).disabled = !trialToken;
    }
    doc.getElementById("style-trial-all").disabled = !readContext().sourceId;
    const entry = presetEntries.find((item) => item.id === styleBrowse.selectedId);
    doc.getElementById("style-trial-all").disabled =
      !readContext().sourceId || !entry?.usable || !entry.keys?.length;
  }

  function clearTrialUi(keepIntent = false) {
    trialToken = 0;
    trialPresetId = null;
    trialKeys = [];
    trialAllKeys = [];
    trialPresetName = "";
    trialReqId += 1;
    trialPending = false;
    if (!keepIntent) trialIntent = 0;
    el.presetTrialBar.hidden = true;
    syncTrialControls();
  }

  /** 离开试用：即使尚无 token，也按原激活／上下文登记更高的取消意图。 */
  async function notifyTrialInvalidated(force = false) {
    if (!force && !trialToken && !trialPending) return;
    const ticket = trialTicket();
    // 本地水位与发给服务的取消意图同步推进，下一次试用的意图必须更高。
    trialIntent = ticket.intent;
    clearTrialUi(true);
    try {
      await invoke("prod_preset_trial_cancel", {
        req: {
          intent: ticket.intent,
          activation: ticket.activationId,
          editContext: ticket.editContext,
        },
      });
    } catch {
      // 无会话或迟到取消被拒：本地令牌已失效，服务水位不会接纳旧开始。
    }
  }

  async function refreshPresets() {
    const out = await invoke("prod_preset_list");
    presetEntries = out.items || [];
    renderQuickPresets();
    if (styleBrowse.open) renderStyleBrowser();
    syncTrialControls();
  }

  function renderQuickPresets() {
    const entries = presetEntries.slice(0, 6);
    el.styleEmpty.hidden = presetEntries.length > 0;
    el.styleBrowseBtn.hidden = !needsBrowse(presetEntries);
    el.presetList.replaceChildren(...entries.map((entry) => {
      const row = doc.createElement("div");
      row.className = "preset-row";
      row.dataset.usable = entry.usable ? "1" : "0";
      const name = doc.createElement("span");
      name.textContent = entry.reason ? `${entry.name} · ${entry.reason}` : entry.name;
      const button = doc.createElement("button");
      button.textContent = "试全部";
      button.disabled = !entry.usable || !readContext().sourceId || !entry.keys?.length;
      button.addEventListener("click", () => {
        startTrial(entry.id, entry.keys || [], {
          name: entry.name,
          mode: "all",
        }).catch((error) => fail(error?.message || String(error)));
      });
      row.append(name, button);
      return row;
    }));
  }

  function setPanelMode(mode) {
    if (panelMode === mode) return;
    // 离开风格/调整前作废未确认试用，防止旧试用回执落到别处。
    if (panelMode === "adjust" || panelMode === "style") void notifyTrialInvalidated();
    if (mode === "adjust") void notifyTrialInvalidated();
    panelMode = mode;
    el.styleAdjustBtn.dataset.active = mode === "adjust" ? "1" : "0";
    el.styleModeBtn.dataset.active = mode === "style" ? "1" : "0";
    if (el.layersBtn) el.layersBtn.dataset.active = mode === "layers" ? "1" : "0";
    el.adjustPane.hidden = mode !== "adjust";
    el.stylePane.hidden = mode !== "style";
    if (el.layersPane) el.layersPane.hidden = mode !== "layers";
    if (mode === "style") refreshPresets().catch((error) => fail(error?.message || String(error)));
    if (typeof onModeChange === "function") onModeChange(mode);
  }

  /** 开始／换项：发请求前预留单调意图，迟到回执按身份丢弃，不覆盖新试用。 */
  async function startTrial(presetId, keys, { name, mode = "selected" } = {}) {
    const selected = selectionForTrial(keys, keys, mode);
    if (!selected.length) {
      status("未勾选调整项；空选不会隐式试全部");
      return;
    }
    const ticket = trialTicket();
    const requestContext = trialContext();
    // 发请求前就推进本地水位并记在途：关闭时尚未收到回执也能发出更高取消。
    trialIntent = ticket.intent;
    trialToken = 0;
    trialPending = true;
    syncTrialControls();
    let ack;
    try {
      ack = await invoke("prod_preset_trial", {
        req: {
          presetId,
          intent: ticket.intent,
          keys: selected,
          // V3-09：显式区分「试全部」与「仅勾选」（审阅意见 1）。
          all: mode === "all",
          activation: ticket.activationId,
          editContext: ticket.editContext,
          baseRevision: ticket.baseRevision,
        },
      });
    } finally {
      // 只收自己的在途；更晚的请求不能被旧 finally 清掉 pending。
      if (ownsTrial(ticket)) trialPending = false;
    }
    if (!ownsTrial(ticket) || !ackMatches(ack, ticket, requestContext) || !ack.token) return;

    trialToken = ack.token;
    trialPresetId = presetId;
    trialKeys = ack.keys;
    trialAllKeys = keys.slice();
    trialPresetName = name || presetId;
    const label = `试用：${trialPresetName}`;
    el.presetTrialName.textContent = label;
    el.presetTrialBar.hidden = false;
    el.styleTrialName.textContent = `${label} · 小图仅示意；实际效果是当前照片的预览，未确认也未保存。`;
    syncTrialControls();
    status("试用中：只改变当前照片的预览，未确认也未保存");
    clearError();
    await requestPreview();
  }

  /** 换项在同一预设已保存的键集合里选，去掉的项可以重新勾回。 */
  async function showTrialSwitch() {
    if (!trialPresetId) return;
    const { items } = await c10Candidates();
    const allowed = items.filter((item) => trialAllKeys.includes(item.key));
    openItemDialog({
      title: "换项试用",
      note: "按预设实际保存的项目勾选；空选不会试全部，只影响当前照片。",
      items: allowed,
      keys: trialKeys,
      onConfirm: (picked) => {
        const keys = selectionForTrial(trialAllKeys, picked);
        if (!keys.length) {
          status("未勾选任何项目，保持当前试用");
          return;
        }
        startTrial(trialPresetId, keys, {
          name: trialPresetName,
          mode: "selected",
        }).catch((error) => fail(error?.message || String(error)));
      },
    });
  }

  async function cancelTrialFromUi() {
    await notifyTrialInvalidated(true);
    status("已取消试用：回到确认态");
    await requestPreview();
  }

  async function applyTrialFromUi() {
    if (!trialToken) {
      status("当前没有可应用的试用");
      return;
    }
    const context = readContext();
    const req = {
      intent: trialIntent,
      token: trialToken,
      activation: context.activationId,
      editContext: context.editContext,
      baseRevision: context.revision,
    };
    const out = await invoke("prod_preset_apply", { req });
    clearTrialUi(true);
    // 修订与代次的写入仍归页面，顺序保持：清理 → 写入 → 反馈 → 刷新状态/面板/预览。
    applyRevision(out);
    status(applyMessage(out));
    await refreshStatus();
    await refreshPanel();
    await requestPreview();
  }

  function nextStyleGeneration() {
    styleBrowse.generation += 1;
    styleThumbs.open(styleBrowse.generation);
  }

  function renderStyleBrowser() {
    if (!styleBrowse.open) return;
    nextStyleGeneration();
    const categories = presetCategories(presetEntries.filter((entry) => entry.usable));
    el.styleCategories.replaceChildren(...categories.map((category) => {
      const button = doc.createElement("button");
      button.type = "button";
      button.dataset.category = category;
      button.textContent = category;
      button.dataset.active = category === styleBrowse.category ? "1" : "0";
      return button;
    }));
    const visible = filterPresets(presetEntries, styleBrowse.query, styleBrowse.category);
    const visibleIds = new Set(visible.map((entry) => entry.id));
    for (const id of styleThumbs.stats().ids) {
      if (!visibleIds.has(id)) styleThumbs.discard(id);
    }
    styleObserver?.disconnect();
    const cards = visible.map((entry) => {
      const card = doc.createElement("button");
      card.type = "button";
      card.className = "style-card";
      card.dataset.id = entry.id;
      card.dataset.usable = entry.usable ? "1" : "0";
      if (entry.id === styleBrowse.selectedId) card.dataset.active = "1";
      card.disabled = !entry.usable;
      const thumb = doc.createElement("div");
      thumb.className = "style-thumb";
      const fallback = doc.createElement("div");
      fallback.className = "style-fallback";
      fallback.textContent = entry.usable ? "示意加载中" : entry.reason || "不可用";
      thumb.append(fallback);
      const name = doc.createElement("span");
      name.textContent = entry.reason ? `${entry.name} · ${entry.reason}` : entry.name;
      name.title = entry.name;
      card.append(thumb, name);
      card.addEventListener("click", () => {
        styleBrowse.selectedId = entry.id;
        for (const other of el.styleGrid.querySelectorAll(".style-card")) other.dataset.active = "0";
        card.dataset.active = "1";
        status(`已选中「${entry.name}」；试全部才会改变预览`);
        syncTrialControls();
      });
      return { card, entry };
    });
    el.styleGrid.replaceChildren(...cards.map((item) => item.card));
    if (!cards.length) {
      const empty = doc.createElement("p");
      empty.className = "style-empty";
      empty.textContent = "没有匹配的预设；这不是目录损坏。";
      el.styleGrid.append(empty);
    }
    if (!("IntersectionObserver" in doc.defaultView)) {
      for (const { entry } of cards) styleThumbs.enqueue(entry);
      return;
    }
    styleObserver = new doc.defaultView.IntersectionObserver((records) => {
      for (const record of records) {
        if (!record.isIntersecting) continue;
        const hit = cards.find((item) => item.card === record.target);
        if (hit) styleThumbs.enqueue(hit.entry);
        styleObserver.unobserve(record.target);
      }
    }, { root: el.styleGrid, rootMargin: "80px" });
    for (const { card } of cards) styleObserver.observe(card);
  }

  /** V3-09：导入显影预设（.lrtemplate/.xmp），逐文件摘要成功/重复/拒绝。 */
  async function importPresetFiles() {
    const paths = await invoke("plugin:dialog|open", {
      options: {
        multiple: true,
        filters: [{ name: "显影预设", extensions: ["lrtemplate", "xmp"] }],
      },
    });
    const list = Array.isArray(paths) ? paths : paths ? [paths] : [];
    if (!list.length) return;
    const rows = [];
    for (const path of list) {
      try {
        const out = await invoke("prod_style_import_preset", { req: { path } });
        if (out.status === "imported") {
          rows.push(`已导入：${out.displayName}${out.usable ? "" : "（无可套用项，可查看诊断）"}`);
        } else if (out.status === "duplicate") {
          rows.push(`重复：${out.displayName}（定位到已有条目）`);
        } else {
          rows.push(`已拒绝：${out.reason || "无法识别"}`);
        }
      } catch (error) {
        rows.push(`导入失败：${error?.message || String(error)}`);
      }
    }
    el.importResult.hidden = false;
    el.importResult.textContent = rows.join("；");
    await refreshPresets();
  }

  async function openStyleBrowser() {
    if (styleBrowse.open) return;
    if (!readContext().sourceId) {
      status("请先打开一张照片再浏览风格");
      return;
    }
    styleBrowse.open = true;
    styleBrowse.restore = {
      activation: readContext().activationId,
      panelMode,
      panelScroll: el.panel.scrollTop,
      focus: doc.activeElement,
    };
    nextStyleGeneration();
    doc.body.dataset.styleBrowse = "1";
    el.styleBrowser.hidden = false;
    await refreshPresets();
    await publishViewport();
    await requestPreview();
    el.styleSearch.focus();
  }

  async function closeStyleBrowser({ silent = false } = {}) {
    if (!styleBrowse.open) return;
    await notifyTrialInvalidated(true);
    styleBrowse.open = false;
    styleObserver?.disconnect();
    styleObserver = null;
    nextStyleGeneration();
    el.styleBrowser.hidden = true;
    doc.body.dataset.styleBrowse = "0";
    const restore = styleBrowse.restore;
    styleBrowse.restore = null;
    if (restore && restore.activation === readContext().activationId) {
      setPanelMode(restore.panelMode);
      el.panel.scrollTop = restore.panelScroll;
      const trigger = doc.getElementById("style-browse-open");
      const fallback = doc.getElementById("panel-mode-style");
      const target = !trigger.hidden ? trigger : fallback;
      target.focus();
    } else {
      clearTrialUi(true);
    }
    if (!silent) {
      await publishViewport();
      await requestPreview();
    }
  }

  /** 页面在原交接位置调用，保持同目标监听的相对顺序。 */
  function bindTrialButtons() {
    if (trialBound) return;
    trialBound = true;
    for (const id of ["preset-trial-switch", "style-trial-switch"]) {
      doc.getElementById(id).addEventListener("click", () => {
        showTrialSwitch().catch((error) => fail(error?.message || String(error)));
      });
    }
    for (const id of ["preset-trial-cancel", "style-trial-cancel"]) {
      doc.getElementById(id).addEventListener("click", () => {
        cancelTrialFromUi().catch((error) => fail(error?.message || String(error)));
      });
    }
    for (const id of ["preset-apply", "style-apply"]) {
      doc.getElementById(id).addEventListener("click", () => {
        applyTrialFromUi().catch((error) => fail(error?.message || String(error)));
      });
    }
  }

  function bindPanelButtons() {
    if (panelBound) return;
    panelBound = true;
    el.styleAdjustBtn.addEventListener("click", () => setPanelMode("adjust"));
    el.styleModeBtn.addEventListener("click", () => setPanelMode("style"));
    if (el.layersBtn) el.layersBtn.addEventListener("click", () => setPanelMode("layers"));
    el.styleBrowseBtn.addEventListener("click", () => {
      openStyleBrowser().catch((error) => fail(error?.message || String(error)));
    });
    if (el.importPreset) {
      el.importPreset.addEventListener("click", () => {
        importPresetFiles().catch((error) => fail(error?.message || String(error)));
      });
    }
    doc.getElementById("style-back").addEventListener("click", () => {
      closeStyleBrowser().catch((error) => fail(error?.message || String(error)));
    });
    doc.getElementById("style-trial-all").addEventListener("click", () => {
      const entry = presetEntries.find((item) => item.id === styleBrowse.selectedId);
      if (!entry?.usable || !entry.keys?.length) return;
      startTrial(entry.id, entry.keys, { name: entry.name, mode: "all" })
        .catch((error) => fail(error?.message || String(error)));
    });
    el.styleSearch.addEventListener("input", () => {
      styleBrowse.query = el.styleSearch.value;
      renderStyleBrowser();
    });
    el.styleCategories.addEventListener("click", (event) => {
      const button = event.target.closest("button[data-category]");
      if (!button) return;
      styleBrowse.category = button.dataset.category;
      renderStyleBrowser();
    });
  }

  function bindInvalidation() {
    if (invalidationBound) return;
    invalidationBound = true;
    for (const btn of doc.querySelectorAll("[data-tool-tab]")) {
      btn.addEventListener("click", () => notifyTrialInvalidated().catch(() => {}));
    }
    doc.getElementById("tool-back").addEventListener("click", () => notifyTrialInvalidated().catch(() => {}));
    doc.getElementById("compare").addEventListener("click", () => notifyTrialInvalidated().catch(() => {}));
    doc.getElementById("leave").addEventListener("click", () => notifyTrialInvalidated().catch(() => {}));
  }

  return {
    bindTrialButtons,
    bindPanelButtons,
    bindInvalidation,
    refreshPresets,
    setPanelMode,
    openStyleBrowser,
    closeStyleBrowser,
    importPresetFiles,
    startTrial,
    notifyTrialInvalidated,
    clearTrialUi,
    syncTrialControls,
    get isOpen() { return styleBrowse.open; },
    get mode() { return panelMode; },
    get trialToken() { return trialToken; },
    get trialPending() { return trialPending; },
    get entries() { return presetEntries; },
  };
}
