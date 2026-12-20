// V3-17 · 液化与脸形身形控制器：两组总开关、笔刷/冻结/恢复、选人条目与部位对照。
// 只持有控件状态与草稿段；共享修订与预览由页面负责。导入无 DOM/IPC 副作用。

import {
  adoptCandidate,
  fitPushStrength,
  makePart,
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

const partLabels = {
  face_left: "左脸轮廓", face_right: "右脸轮廓", jaw: "下颌",
  eye_left: "左眼", eye_right: "右眼", brow_left: "左眉", brow_right: "右眉",
  nose: "鼻宽", mouth: "嘴宽", shoulder_left: "左肩", shoulder_right: "右肩",
  neck: "颈宽", waist: "腰身", arm_left: "左臂", arm_right: "右臂",
  leg_left: "左腿", leg_right: "右腿",
};
const partLabel = (id) => partLabels[id] ?? id;

export function createRefineController({
  document: doc,
  invoke,
  status,
  fail,
  applyRevision,
  applyDraft,
  finishDraft,
  cancelDraft,
  onCompare,
  requestPreview,
  requestOverlay,
  requestMarking,
  readActivation,
  readRevision,
  readSegment,
  selectedCandidate,
}) {
  const el = {
    controls: doc.getElementById("refine-controls"),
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
    selectedPart: "",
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
    else if (state.compare) {
      state.compare = "";
      onCompare?.("");
      for (const button of doc.querySelectorAll("[data-refine-compare]")) button.setAttribute("aria-pressed", "false");
    }
  }

  function setTab(tab) {
    state.tab = tab === "shaping" ? "shaping" : "liquify";
    if (el.liquify) el.liquify.hidden = state.tab !== "liquify";
    if (el.shaping) el.shaping.hidden = state.tab !== "shaping";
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
    if (!seg.shaping.entries.some((entry) => entry.entry_id === state.selectedEntry)) {
      state.selectedEntry = seg.shaping.entries[0]?.entry_id ?? "";
    }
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
      const activation = readActivation();
      const revision = readRevision();
      const rows = await invoke("prod_refine_diagnostics");
      if (activation !== readActivation() || revision !== readRevision()) return;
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
    for (const [index, entry] of (seg.shaping.entries ?? []).entries()) {
      const button = doc.createElement?.("button");
      if (!button) continue;
      button.type = "button";
      button.textContent = `人物 ${index + 1}`;
      button.dataset.refineEntry = entry.entry_id;
      button.setAttribute("aria-pressed", String(entry.entry_id === state.selectedEntry));
      button.addEventListener?.("click", () => {
        state.selectedEntry = entry.entry_id;
        state.selectedPart = "";
        if (el.candidates) el.candidates.hidden = true;
        renderEntries(segment());
        renderParts(segment());
        requestOverlay?.();
      });
      el.entries.append?.(button);
    }
  }

  function renderParts(seg) {
    if (!el.parts) return;
    if (state.draggingPart) return;
    el.parts.replaceChildren?.();
    const entry = (seg.shaping.entries ?? []).find((e) => e.entry_id === state.selectedEntry);
    for (const part of entry?.parts ?? []) {
      const row = doc.createElement?.("button");
      if (!row) continue;
      row.type = "button";
      row.textContent = `${partLabel(part.part_id)}${part.enabled ? "" : "（停用）"}`;
      row.dataset.refinePart = part.part_id;
      row.setAttribute("aria-pressed", String(part.part_id === state.selectedPart));
      row.addEventListener("click", () => {
        state.selectedPart = part.part_id;
        renderParts(segment());
        requestOverlay?.();
      });
      el.parts.append?.(row);
      const toggle = doc.createElement("button");
      toggle.type = "button";
      toggle.textContent = part.enabled ? "停用" : "启用";
      toggle.setAttribute("aria-label", `${toggle.textContent}${partLabel(part.part_id)}`);
      toggle.addEventListener("click", () => void togglePart(part.part_id));
      el.parts.append(toggle);

      // 位移量滑杆：input 只更新读数与草稿，change 时一次提交整段，走同一撤销账本。
      const slider = doc.createElement?.("input");
      if (slider) {
        slider.type = "range";
        slider.min = "-1";
        slider.max = "1";
        slider.step = "0.01";
        slider.value = String(part.params?.amount ?? 0);
        slider.dataset.refineAmount = part.part_id;
        slider.setAttribute("aria-label", `${partLabel(part.part_id)}位移`);
        slider.disabled = !part.enabled || part.geometry == null || !part.range_object_id;
        const entryId = entry.entry_id;
        slider.addEventListener("input", () => {
          state.draggingPart = slider;
          state.selectedPart = part.part_id;
          const draft = setPartAmount(segment(), entryId, part.part_id, Number(slider.value));
          state.draft = draft;
          void applyDraft(draft).catch(reportError);
        });
        slider.addEventListener("change", async () => {
          try {
            await finishDraft();
          } catch (error) {
            reportError(error);
          } finally {
            state.draggingPart = null;
            state.draft = null;
            syncControls();
          }
        });
        slider.addEventListener("pointercancel", async () => {
          await cancelDraft();
          cancelStroke();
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

  function reportError(error) {
    fail?.(error?.message || String(error));
  }

  async function commit(seg) {
    const activation = readActivation();
    try {
      const out = await invoke("prod_refine_apply", { req: { segment: seg, activation } });
      if (applyRevision?.(out, activation)) {
        requestPreview?.();
        status?.("形变已更新");
        return true;
      }
    } catch (error) {
      if (activation === readActivation()) {
        reportError(error);
        syncControls();
      }
    }
    return false;
  }

  function beginStroke() {
    state.strokeIndex = (segment().liquify.strokes ?? []).length;
  }

  function previewStroke(points, baseline = readSegment(), opts = brushOptions(), brush = state.brush) {
    const seg = cloneSegment(baseline) ?? emptySegment();
    const id = nextId("s", seg);
    const freezeRef = seg.liquify.freeze.length ? seg.liquify.freeze_version : 0;
    const stroke = brush === "push"
      ? buildPushStroke({ id, points, ...opts, strength: fitPushStrength(points, opts), freezeRef })
      : buildRadialStroke({ id, point: points?.[0], kind: brush, ...opts, freezeRef });
    state.draft = draftStroke(seg, state.strokeIndex, stroke);
    renderStrokes(state.draft);
    return state.draft;
  }

  function brushOptions() {
    return {
      size: Number(el.size?.value ?? 40),
      strength: Number(el.strength?.value ?? 0.5),
      softness: Number(el.softness?.value ?? 0.5),
    };
  }

  function cancelStroke() {
    state.draggingPart = null;
    state.draft = null;
    syncControls();
  }

  function freezeDraft(points, baseline, size) {
    const seg = cloneSegment(baseline) ?? emptySegment();
    const stroke = buildFreezeStroke({
      id: nextId("f", seg, "freeze"),
      points,
      size,
    });
    return stroke ? applyFreeze(seg, stroke) : seg;
  }

  function restoreDraft(targets, center, baseline, size, strength) {
    const seg = cloneSegment(baseline) ?? emptySegment();
    return applyLiquifyRestore(seg, {
      id: nextId("r", seg, "restores"),
      targets,
      center,
      size,
      weights: targets.map(() => strength),
    });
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
  async function addEntry(personObjectId) {
    const seg = segment();
    const existing = seg.shaping.entries.find((entry) => entry.person_object_id === personObjectId);
    if (existing) {
      state.selectedEntry = existing.entry_id;
      renderEntries(seg);
      renderParts(seg);
      return;
    }
    const entryId = nextId("person-", seg);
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
      if (wire.entryId !== entryId || wire.revision !== revision || wire.activation !== activation
          || state.selectedEntry !== entryId || readActivation() !== activation || readRevision() !== revision) return;
      renderCandidates(wire.candidates ?? [], entryId);
      status?.("选择部位，核对后采用");
    } catch (error) {
      fail?.(String(error));
    }
  }

  function renderCandidates(candidates, entryId) {
    if (!el.candidates) return;
    el.candidates.hidden = false;
    el.candidates.replaceChildren?.();
    for (const c of candidates) {
      const row = doc.createElement?.("button");
      if (!row) continue;
      row.type = "button";
      row.textContent = `${partLabel(c.label)} · ${c.reliability > 0 ? "采用" : "手工标定"}`;
      row.dataset.refineCandidate = c.label;
      row.title = c.reason;
      row.addEventListener("click", async () => {
        if (state.selectedEntry !== entryId) return;
        if (!(c.reliability > 0)) {
          requestMarking(c, entryId);
          return;
        }
        state.selectedPart = c.label;
        if (await commit(adoptCandidate(segment(), entryId, c))) revealPart(c.label);
      });
      el.candidates.append?.(row);
    }
  }

  function revealPart(id) {
    el.candidates.hidden = true;
    el.parts.querySelector(`[data-refine-amount="${id}"]`)?.scrollIntoView({ block: "nearest" });
    requestOverlay?.();
  }

  async function markPart(candidate, entryId, points) {
    const [start, end] = points;
    const length = Math.hypot(end.x - start.x, end.y - start.y);
    if (length < 4) return false;
    const seg = segment();
    const entry = seg.shaping.entries.find((item) => item.entry_id === entryId);
    if (!entry || state.selectedEntry !== entryId) return false;
    const axis = [(end.x - start.x) / length, (end.y - start.y) / length];
    const geometry = {
      start, end,
      center: { x: (start.x + end.x) / 2, y: (start.y + end.y) / 2 },
      boundary: length * 0.5,
    };
    const previous = entry.parts.find((item) => item.part_id === candidate.label);
    const part = makePart({
      partId: candidate.label, kind: candidate.kind, side: candidate.side, geometry,
      params: {
        amount: previous?.params.amount ?? 0,
        axis: ["brow", "shoulder"].includes(candidate.kind) ? [axis[1], -axis[0]] : axis,
        inner: Math.max(1, length * 0.25), outer: Math.max(2, length * 0.8),
      },
      rangeObjectId: entry.person_object_id,
    });
    if (previous) {
      Object.assign(previous, { geometry: part.geometry, params: part.params });
    } else {
      entry.parts.push(part);
    }
    state.selectedPart = candidate.label;
    if (!(await commit(seg))) return false;
    revealPart(candidate.label);
    return true;
  }

  async function addEntryFromSelection() {
    // 通用入口：候选与人物蒙版先由页面选中，这里用选中项建条目；无选中时提示手绘。
    const picked = selectedCandidate?.();
    if (!picked) { status?.("请先在人物候选或蒙版中选中一人"); return; }
    await addEntry(picked.personObjectId);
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
    onCompare?.(state.compare);
    doc.querySelectorAll?.("[data-refine-compare]").forEach((button) => {
      button.setAttribute("aria-pressed", String(button.dataset.refineCompare === state.compare));
    });
    requestPreview?.();
  }

  function wire() {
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
    brushOptions,
    cancelStroke,
    freezeDraft,
    restoreDraft,
    suggest,
    addEntry,
    markPart,
    compare: () => state.compare,
    brush: () => state.brush,
    tab: () => state.tab,
    selectedPart: () => {
      const seg = state.draft ?? readSegment() ?? emptySegment();
      return seg.shaping.entries.find((entry) => entry.entry_id === state.selectedEntry)?.parts
        .find((part) => part.part_id === state.selectedPart) ?? null;
    },
    selectedEntry: () => state.selectedEntry,
    setSelectedEntry: (id) => { state.selectedEntry = id; renderParts(segment()); },
    setSegment: (seg) => { state.draft = null; syncControls(); },
  };
}
