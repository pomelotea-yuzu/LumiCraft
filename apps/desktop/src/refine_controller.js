// V3-17 · 液化与脸形身形控制器：两组总开关、笔刷/冻结/恢复、选人条目与部位对照。
// 只持有控件状态与草稿段；共享修订与预览由页面负责。导入无 DOM/IPC 副作用。

import {
  adoptReliable,
  applyFreeze,
  applyLiquifyRestore,
  buildFreezeStroke,
  buildPushStroke,
  buildRadialStroke,
  cloneSegment,
  draftStroke,
  emptySegment,
  nextCompare,
  nextId,
  removeStroke,
  resetPart,
  setPartAmount,
  setPartEnabled,
} from "./refine_tools.js";

export function createRefineController({
  document: doc,
  invoke,
  status,
  fail,
  applyRevision,
  requestPreview,
  readActivation,
  readRevision,
  readSegment,
  selectedCandidate,
}) {
  const el = {
    controls: doc.getElementById("refine-controls"),
    tabLiquify: doc.getElementById("refine-tab-liquify"),
    tabShaping: doc.getElementById("refine-tab-shaping"),
    liquify: doc.getElementById("refine-liquify"),
    shaping: doc.getElementById("refine-shaping"),
    liquifyEnabled: doc.getElementById("refine-liquify-enabled"),
    shapingEnabled: doc.getElementById("refine-shaping-enabled"),
    size: doc.getElementById("refine-size"),
    strength: doc.getElementById("refine-strength"),
    softness: doc.getElementById("refine-softness"),
    strokes: doc.getElementById("refine-strokes"),
    entries: doc.getElementById("refine-entries"),
    suggest: doc.getElementById("refine-suggest"),
    addEntry: doc.getElementById("refine-add-entry"),
    candidates: doc.getElementById("refine-candidates"),
    parts: doc.getElementById("refine-parts"),
    freezeClear: doc.getElementById("refine-freeze-clear"),
    liquifyClear: doc.getElementById("refine-liquify-clear"),
  };

  const state = {
    tab: "liquify",
    brush: "push",
    compare: "",
    selectedEntry: "",
    draft: null,
    strokeIndex: 0,
    visible: false,
  };

  function segment() {
    const current = state.draft ?? readSegment?.() ?? null;
    return cloneSegment(current) ?? emptySegment();
  }

  function setVisible(on) {
    state.visible = !!on;
    if (el.controls) el.controls.hidden = !state.visible;
    if (state.visible) syncControls();
  }

  function setTab(tab) {
    state.tab = tab === "shaping" ? "shaping" : "liquify";
    if (el.liquify) el.liquify.hidden = state.tab !== "liquify";
    if (el.shaping) el.shaping.hidden = state.tab !== "shaping";
    if (el.tabLiquify) el.tabLiquify.setAttribute("aria-pressed", String(state.tab === "liquify"));
    if (el.tabShaping) el.tabShaping.setAttribute("aria-pressed", String(state.tab === "shaping"));
  }

  function setBrush(brush) {
    const allowed = ["push", "inflate", "deflate", "freeze", "restore"];
    state.brush = allowed.includes(brush) ? brush : "push";
    doc.querySelectorAll?.("[data-refine-brush]").forEach((button) => {
      button.setAttribute("aria-pressed", String(button.dataset.refineBrush === state.brush));
    });
  }

  function syncControls() {
    const seg = segment();
    if (el.liquifyEnabled) el.liquifyEnabled.checked = seg.liquify.enabled !== false;
    if (el.shapingEnabled) el.shapingEnabled.checked = seg.shaping.enabled !== false;
    renderStrokes(seg);
    renderEntries(seg);
    renderParts(seg);
    void refreshDiagnostics();
  }

  /** 依赖缺失的整项标受阻；迟到诊断按当前段校验后只标注，不改编辑。 */
  async function refreshDiagnostics() {
    if (!state.visible) return;
    try {
      const rows = await invoke("prod_refine_diagnostics");
      const byPart = new Map((rows ?? []).map((r) => [`${r.entryId}/${r.partId}`, r]));
      doc.querySelectorAll?.("[data-refine-part]").forEach((button) => {
        const entry = state.selectedEntry;
        const row = byPart.get(`${entry}/${button.dataset.refinePart}`);
        if (row?.status === "missing") {
          button.dataset.broken = "1";
          button.title = `依赖缺失：${row.objectId}`;
        } else {
          delete button.dataset.broken;
          button.title = row?.status === "pending" ? "待标定" : "";
        }
      });
    } catch (_) { /* 诊断失败只影响标注，不改编辑 */ }
  }

  function renderStrokes(seg) {
    if (!el.strokes) return;
    const list = [...(seg.liquify.strokes ?? []), ...(seg.liquify.restores ?? [])];
    el.strokes.replaceChildren?.();
    for (const stroke of list) {
      const button = doc.createElement?.("button");
      if (!button) continue;
      button.type = "button";
      button.textContent = stroke.id;
      button.dataset.refineStroke = stroke.id;
      button.addEventListener?.("click", () => remove(stroke.id));
      el.strokes.append?.(button);
    }
  }

  function renderEntries(seg) {
    if (!el.entries) return;
    el.entries.replaceChildren?.();
    for (const entry of seg.shaping.entries ?? []) {
      const button = doc.createElement?.("button");
      if (!button) continue;
      button.type = "button";
      button.textContent = entry.entry_id;
      button.dataset.refineEntry = entry.entry_id;
      button.setAttribute("aria-pressed", String(entry.entry_id === state.selectedEntry));
      button.addEventListener?.("click", () => {
        state.selectedEntry = entry.entry_id;
        renderEntries(segment());
        renderParts(segment());
      });
      el.entries.append?.(button);
    }
  }

  function renderParts(seg) {
    if (!el.parts) return;
    el.parts.replaceChildren?.();
    const entry = (seg.shaping.entries ?? []).find((e) => e.entry_id === state.selectedEntry);
    for (const part of entry?.parts ?? []) {
      const row = doc.createElement?.("button");
      if (!row) continue;
      row.type = "button";
      row.textContent = `${part.part_id}${part.enabled ? "" : " (停用)"}`;
      row.dataset.refinePart = part.part_id;
      row.addEventListener?.("click", () => togglePart(part.part_id));
      el.parts.append?.(row);

      // 位移量滑杆：input 只更新读数与草稿，change 时一次提交整段，走同一撤销账本。
      const slider = doc.createElement?.("input");
      if (slider) {
        slider.type = "range";
        slider.min = "-1";
        slider.max = "1";
        slider.step = "0.01";
        slider.value = String(part.params?.amount ?? 0);
        slider.dataset.refineAmount = part.part_id;
        slider.disabled = !part.enabled || part.geometry == null;
        slider.addEventListener?.("input", () => {
          const amount = Number(slider.value);
          state.draft = setPartAmount(segment(), state.selectedEntry, part.part_id, amount);
        });
        slider.addEventListener?.("change", () => {
          const amount = Number(slider.value);
          void commit(setPartAmount(segment(), state.selectedEntry, part.part_id, amount));
        });
        el.parts.append?.(slider);
      }

      const reset = doc.createElement?.("button");
      if (reset) {
        reset.type = "button";
        reset.textContent = "复位";
        reset.dataset.refineReset = part.part_id;
        reset.addEventListener?.("click", () => resetOne(part.part_id));
        el.parts.append?.(reset);
      }
    }
  }

  async function commit(seg) {
    state.draft = null;
    const out = await invoke("prod_refine_apply", {
      req: { segment: seg, activation: readActivation?.() },
    });
    if (applyRevision?.(out, readActivation?.())) {
      requestPreview?.();
      status?.("形变已更新");
      return true;
    }
    return false;
  }

  function beginStroke() {
    state.strokeIndex = (segment().liquify.strokes ?? []).length;
  }

  function previewStroke(points) {
    const seg = segment();
    const opts = {
      size: Number(el.size?.value ?? 40),
      strength: Number(el.strength?.value ?? 0.5),
      softness: Number(el.softness?.value ?? 0.5),
    };
    const stroke = state.brush === "push"
      ? buildPushStroke({ id: nextId("s", seg), points, ...opts })
      : buildRadialStroke({ id: nextId("s", seg), point: points?.[0], kind: state.brush, ...opts });
    state.draft = draftStroke(seg, state.strokeIndex, stroke);
    renderStrokes(state.draft);
    return state.draft;
  }

  function commitStroke(points) {
    const draft = previewStroke(points);
    return commit(draft);
  }

  function cancelStroke() {
    state.draft = null;
    syncControls();
  }

  function drawFreeze(points) {
    const seg = segment();
    const stroke = buildFreezeStroke({
      id: nextId("f", seg, "freeze"),
      points,
      size: Number(el.size?.value ?? 40),
    });
    if (!stroke) return false;
    return commit(applyFreeze(seg, stroke));
  }

  function restoreAt(targets, center) {
    const seg = segment();
    return commit(applyLiquifyRestore(seg, {
      id: nextId("r", seg, "restores"),
      targets,
      center,
      size: Number(el.size?.value ?? 40),
    }));
  }

  async function remove(strokeId) {
    const seg = removeStroke(segment(), strokeId);
    await commit(seg);
  }

  async function togglePart(partId) {
    const seg = segment();
    const entry = (seg.shaping.entries ?? []).find((e) => e.entry_id === state.selectedEntry);
    const part = entry?.parts?.find((p) => p.part_id === partId);
    if (!part) return;
    await commit(setPartEnabled(seg, state.selectedEntry, partId, !part.enabled));
  }

  async function resetOne(partId) {
    await commit(resetPart(segment(), state.selectedEntry, partId));
  }

  /** 从候选选人：用稳定 entry_id 与本人范围对象建条目；重复选回不新建。 */
  async function addEntry(entryId, personObjectId) {
    const seg = segment();
    if (seg.shaping.entries.some((e) => e.entry_id === entryId)) {
      state.selectedEntry = entryId;
      renderEntries(seg);
      renderParts(seg);
      return;
    }
    seg.shaping.entries.push({
      entry_id: entryId,
      person_object_id: personObjectId,
      enabled: true,
      parts: [],
    });
    state.selectedEntry = entryId;
    await commit(seg);
  }

  /** 识别部位候选：只提示可靠项，按条目/修订/激活核对后采用，迟到响应丢弃。 */
  async function suggest() {
    const entryId = state.selectedEntry;
    if (!entryId) { status?.("请先选人"); return; }
    const revision = readRevision?.();
    const activation = readActivation?.();
    try {
      const wire = await invoke("prod_refine_suggest", { entryId });
      if (wire.entry_id !== entryId || wire.revision !== revision || wire.activation !== activation) return;
      renderCandidates(wire.candidates ?? []);
      const seg = adoptReliable(segment(), entryId, wire);
      await commit(seg);
    } catch (error) {
      fail?.(String(error));
    }
  }

  function renderCandidates(candidates) {
    if (!el.candidates) return;
    el.candidates.hidden = false;
    el.candidates.replaceChildren?.();
    for (const c of candidates) {
      const row = doc.createElement?.("button");
      if (!row) continue;
      row.type = "button";
      row.textContent = `${c.label} · ${c.reliability > 0 ? "可核对" : c.reason}`;
      row.dataset.refineCandidate = c.label;
      el.candidates.append?.(row);
    }
  }

  async function addEntryFromSelection() {
    // 通用入口：候选与人物蒙版先由页面选中，这里用选中项建条目；无选中时提示手绘。
    const picked = selectedCandidate?.();
    if (!picked) { status?.("请先在人物候选或蒙版中选中一人"); return; }
    await addEntry(picked.entryId, picked.personObjectId);
  }

  async function toggleEnabled(which, enabled) {
    const cmd = which === "liquify" ? "prod_refine_set_liquify" : "prod_refine_set_shaping";
    try {
      const out = await invoke(cmd, { req: { enabled, activation: readActivation?.() } });
      applyRevision?.(out, readActivation?.());
      requestPreview?.();
    } catch (error) {
      fail?.(String(error));
    }
  }

  async function setCompare(group) {
    state.compare = nextCompare(state.compare, group);
    doc.querySelectorAll?.("[data-refine-compare]").forEach((button) => {
      button.setAttribute("aria-pressed", String(button.dataset.refineCompare === state.compare));
    });
    requestPreview?.();
  }

  function wire() {
    el.tabLiquify?.addEventListener?.("click", () => setTab("liquify"));
    el.tabShaping?.addEventListener?.("click", () => setTab("shaping"));
    doc.querySelectorAll?.("[data-refine-brush]").forEach((button) => {
      button.addEventListener?.("click", () => setBrush(button.dataset.refineBrush));
    });
    doc.querySelectorAll?.("[data-refine-compare]").forEach((button) => {
      button.addEventListener?.("click", () => setCompare(button.dataset.refineCompare));
    });
    el.suggest?.addEventListener?.("click", () => void suggest());
    el.addEntry?.addEventListener?.("click", () => void addEntryFromSelection());
    el.liquifyEnabled?.addEventListener?.("change", () => toggleEnabled("liquify", el.liquifyEnabled.checked));
    el.shapingEnabled?.addEventListener?.("change", () => toggleEnabled("shaping", el.shapingEnabled.checked));
    el.freezeClear?.addEventListener?.("click", async () => {
      await commit(applyFreeze(segment(), null));
    });
    el.liquifyClear?.addEventListener?.("click", async () => {
      const seg = segment();
      seg.liquify.strokes = [];
      seg.liquify.restores = [];
      await commit(seg);
    });
    for (const [input, out, digits] of [
      [el.size, doc.getElementById("refine-size-out"), 0],
      [el.strength, doc.getElementById("refine-strength-out"), 2],
      [el.softness, doc.getElementById("refine-softness-out"), 2],
    ]) {
      input?.addEventListener?.("input", () => {
        if (out) out.textContent = Number(input.value).toFixed(digits);
      });
    }
  }
  wire();
  setTab("liquify");
  setBrush("push");

  return {
    setVisible,
    setTab,
    setBrush,
    syncControls,
    beginStroke,
    previewStroke,
    commitStroke,
    cancelStroke,
    drawFreeze,
    restoreAt,
    suggest,
    addEntry,
    compare: () => state.compare,
    brush: () => state.brush,
    tab: () => state.tab,
    selectedEntry: () => state.selectedEntry,
    setSelectedEntry: (id) => { state.selectedEntry = id; renderParts(segment()); },
    setSegment: (seg) => { state.draft = null; syncControls(); },
  };
}
