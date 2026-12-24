// C16 · 形变控制器。只持有候选、槽草稿与手推笔迹；共享修订与预览仍由页面负责。
// 导入没有 DOM/IPC 副作用，装配由页面显式调用。

const FEATURES = ["eyeSize", "noseWidth", "mouthWidth", "jawWidth", "waistWidth"];

function clone(value) {
  return value == null ? null : JSON.parse(JSON.stringify(value));
}

function clamp(v, lo, hi) {
  return Math.min(hi, Math.max(lo, v));
}

export function createWarpController({
  document: doc,
  invoke,
  readContext,
  status,
  clearError,
  fail,
  applyRevision,
  requestPreview,
  refreshStatus,
}) {
  const el = {
    controls: doc.getElementById("warp-controls"),
    automatic: doc.getElementById("warp-automatic"),
    manual: doc.getElementById("warp-manual"),
    detect: doc.getElementById("warp-detect"),
    apply: doc.getElementById("warp-apply"),
    disable: doc.getElementById("warp-disable"),
    candidates: doc.getElementById("warp-candidates"),
    status: doc.getElementById("warp-status"),
    strokeRadius: doc.getElementById("warp-radius"),
    strokeStrength: doc.getElementById("warp-strength"),
    strokes: doc.getElementById("warp-strokes"),
    clearStrokes: doc.getElementById("warp-clear-strokes"),
    sliders: FEATURES.map((name) => doc.getElementById(`warp-${name}`)),
    outs: FEATURES.map((name) => doc.getElementById(`warp-${name}-out`)),
  };

  let candidate = null;
  let slot = null;
  let busy = false;
  const pending = new Map();
  // V4-5.5/3.2：形变滑杆连续输入走正式草稿手势，松手一次确认。
  let draftGesture = null;
  let draftPending = Promise.resolve();
  let candidateActivation;
  let mode = null;
  let partsKey = null;
  let available = new Set();

  const partLabels = ["眼睛", "鼻子", "嘴", "下颌", "腰身"];

  function partNote(parts) {
    const missing = FEATURES.flatMap((name, i) => parts.has(name) ? [] : [partLabels[i]]);
    return missing.length ? `缺少可信几何：${missing.join("、")}；仅可用部位能调整。` : "五官与腰身均有可用几何。";
  }

  function reloadParts(ctx) {
    const { activationId, revision } = ctx;
    if (mode !== "warp" || !slot?.enabled || !slot.object_id) return;
    const key = JSON.stringify([activationId, revision, slot.object_id]);
    if (partsKey === key) return;
    partsKey = key;
    available = new Set();
    void invoke("prod_warp_parts", { activation: activationId, revision }).then((out) => {
      if (partsKey !== key || context().activationId !== activationId || context().revision !== revision) return;
      available = new Set(out.parts ?? []);
      if (!busy && !candidate && el.status) {
        el.status.textContent = out.reason
          ? `确认的几何不可用（${out.reason}）。可停用自动形变，或重新识别。`
          : partNote(available);
      }
      syncControls();
    }).catch(() => {
      if (partsKey === key && el.status) el.status.textContent = "无法核对已确认几何。可停用自动形变，或重新识别。";
    });
  }

  function context() {
    return readContext();
  }

  function controls() {
    const values = FEATURES.map((name, i) => {
      const raw = pending.has(i) ? pending.get(i) : Number(el.sliders[i]?.value ?? 0);
      return clamp(Number.isFinite(raw) ? raw : 0, -100, 100);
    });
    return values;
  }

  function syncControls() {
    const values = slot?.controls ?? [0, 0, 0, 0, 0];
    FEATURES.forEach((name, i) => {
      if (el.sliders[i]) {
        el.sliders[i].disabled = !slot?.enabled || !available.has(name) || busy;
        if (!pending.has(i)) el.sliders[i].value = String(values[i] ?? 0);
      }
      if (el.outs[i]) el.outs[i].textContent = Number(values[i] ?? 0).toFixed(0);
    });
    renderStrokes();
    if (el.apply) el.apply.disabled = !candidate || busy;
    if (el.disable) el.disable.disabled = !slot?.enabled || busy;
  }

  function renderStrokes() {
    if (!el.strokes) return;
    el.strokes.replaceChildren();
    const list = slot?.strokes ?? [];
    if (list.length === 0) {
      const empty = doc.createElement("span");
      empty.textContent = "无手推笔迹";
      el.strokes.append(empty);
      return;
    }
    list.forEach((stroke, index) => {
      const item = doc.createElement("button");
      item.type = "button";
      item.textContent = `笔迹 ${index + 1} · r${Math.round(stroke.radius)} · ${(stroke.strength * 100).toFixed(0)}%`;
      item.addEventListener("click", () => {
        const next = clone(slot);
        if (!next) return;
        next.strokes.splice(index, 1);
        void commitSlot(next, "已移除一条手推笔迹");
      });
      el.strokes.append(item);
    });
  }

  function ensureWarpGesture() {
    if (!draftGesture) {
      draftGesture = invoke("prod_warp_gesture_begin").then((token) => ({
        token: { session: token.session, gesture: token.gesture },
      }));
    }
    return draftGesture;
  }

  function sendWarpDraft() {
    if (!slot?.enabled) return;
    const activation = context().activationId;
    const next = clone(slot);
    next.controls = controls();
    const run = async () => {
      const gesture = await ensureWarpGesture();
      if (context().activationId !== activation) return;
      await invoke("prod_warp_gesture_draft", {
        req: { token: gesture.token, slot: next, activation },
      });
      requestPreview?.();
    };
    draftPending = draftPending.then(run, run).catch((error) => {
      draftGesture = null;
      fail?.(error?.message || String(error));
    });
  }

  function finishWarpGesture(note) {
    if (!draftGesture) return;
    const gesture = draftGesture;
    draftGesture = null;
    const activation = context().activationId;
    const run = async () => {
      try {
        const out = await invoke("prod_warp_gesture_commit", { req: { token: gesture.token } });
        if (applyRevision?.(out, activation) === false) return;
        slot = clone(out.document.warp);
        pending.clear();
        if (note) status?.(note);
        clearError?.();
        refreshStatus?.();
        requestPreview?.();
        syncControls();
      } catch (error) {
        fail?.(error?.message || String(error));
        pending.clear();
        syncControls();
      }
    };
    draftPending = draftPending.then(run, run);
    void draftPending;
  }

  function cancelWarpGesture() {
    if (!draftGesture) return;
    const gesture = draftGesture;
    draftGesture = null;
    const activation = context().activationId;
    draftPending = draftPending.then(async () => {
      try {
        await invoke("prod_warp_gesture_cancel", { req: { token: gesture.token } });
      } catch {
        // 令牌可能已失效
      }
      if (activation === context().activationId) {
        pending.clear();
        syncControls();
        requestPreview?.();
      }
    });
    void draftPending;
  }

  async function commitSlot(next, note) {
    if (!next || busy) return;
    const activation = context().activationId;
    busy = true;
    try {
      const out = await invoke("prod_warp_edit", { req: { slot: next, activation } });
      if (applyRevision?.(out, activation) === false) return;
      slot = clone(out.document.warp);
      pending.clear();
      if (note) status(note);
      clearError?.();
      refreshStatus?.();
      requestPreview?.();
    } catch (error) {
      fail?.(error?.message || String(error));
    } finally {
      busy = false;
      pending.clear();
      syncControls();
    }
  }

  async function detect() {
    if (busy) return;
    busy = true;
    if (el.detect) el.detect.disabled = true;
    if (el.status) el.status.textContent = "正在离线识别五官与腰身…";
    const activation = context().activationId;
    try {
      const detection = await invoke("prod_warp_detect");
      if (context().activationId !== activation) return;
      candidate = detection.candidates?.[0] ?? null;
      candidateActivation = activation;
      if (el.candidates) {
        el.candidates.replaceChildren();
        const item = doc.createElement("button");
        item.type = "button";
        item.textContent = candidate
          ? `形变几何 · ${candidate.anchors?.length ?? 0} 个锚点`
          : "无可应用候选";
        item.dataset.active = candidate ? "1" : "0";
        el.candidates.append(item);
      }
      if (el.status) {
        el.status.textContent = candidate
          ? `候选未生效。${partNote(new Set(candidate.anchors.map((anchor) => anchor.feature)))}确认后写入当前方案。`
          : detection.reason || "未检出可靠的五官/腰身几何，基础编辑不受影响。";
      }
      clearError?.();
    } catch (error) {
      if (el.status) el.status.textContent = error?.message || String(error);
      fail?.(error?.message || String(error));
    } finally {
      busy = false;
      if (el.detect) el.detect.disabled = false;
      syncControls();
    }
  }

  async function apply() {
    if (busy || !candidate || candidateActivation !== context().activationId) return;
    busy = true;
    const activation = context().activationId;
    const accepted = new Set(candidate.anchors.map((anchor) => anchor.feature));
    try {
      const out = await invoke("prod_warp_confirm", {
        req: {
          enabled: true,
          controls: [0, 0, 0, 0, 0],
          activation,
          revision: context().revision,
          handle: candidate.handle,
        },
      });
      if (applyRevision?.(out, activation) === false) return;
      slot = clone(out.document.warp);
      candidate = null;
      pending.clear();
      available = accepted;
      if (el.status) el.status.textContent = partNote(available);
      status?.("形变已确认，可继续调整滑杆或叠加手推");
      clearError?.();
      refreshStatus?.();
      requestPreview?.();
    } catch (error) {
      fail?.(error?.message || String(error));
    } finally {
      busy = false;
      syncControls();
    }
  }

  async function disable() {
    if (!slot || busy) return;
    const activation = context().activationId;
    busy = true;
    try {
      const out = await invoke("prod_warp_disable", { req: { activation } });
      if (applyRevision?.(out, activation) === false) return;
      slot = clone(out.document.warp);
      candidate = null;
      pending.clear();
      status?.("自动形变已停用，手推笔迹不变");
      clearError?.();
      refreshStatus?.();
      requestPreview?.();
    } catch (error) {
      fail?.(error?.message || String(error));
    } finally {
      busy = false;
      syncControls();
    }
  }

  // 滑杆：输入值先更新读数，change 时提交。
  FEATURES.forEach((name, i) => {
    const slider = el.sliders[i];
    if (!slider) return;
    slider.addEventListener("input", () => {
      const value = Number(slider.value);
      pending.set(i, value);
      if (el.outs[i]) el.outs[i].textContent = value.toFixed(0);
      if (slot?.enabled && available.has(name)) sendWarpDraft();
    });
    slider.addEventListener("change", () => {
      if (!slot?.enabled || !available.has(name)) return;
      if (draftGesture) {
        finishWarpGesture(`${partLabels[i]}已更新`);
        return;
      }
      const next = clone(slot);
      next.controls = controls();
      void commitSlot(next, `${partLabels[i]}已更新`);
    });
    slider.addEventListener("pointercancel", () => cancelWarpGesture());
  });

  el.detect?.addEventListener("click", () => void detect());
  el.apply?.addEventListener("click", () => void apply());
  el.disable?.addEventListener("click", () => void disable());
  el.clearStrokes?.addEventListener("click", () => {
    if (!slot?.strokes?.length) return;
    const next = clone(slot);
    next.strokes = [];
    void commitSlot(next, "手推笔迹已清空");
  });

  function setMode(nextMode) {
    mode = nextMode;
    if (el.controls) el.controls.hidden = !mode;
    if (el.automatic) el.automatic.hidden = mode !== "warp";
    if (el.manual) el.manual.hidden = mode !== "liquify";
    if (mode) syncFromDocument();
  }

  function syncFromDocument() {
    const ctx = context();
    if (candidateActivation !== ctx.activationId) {
      candidate = null;
      candidateActivation = ctx.activationId;
      pending.clear();
      el.candidates?.replaceChildren();
    }
    slot = clone(ctx.doc?.warp ?? null);
    reloadParts(ctx);
    syncControls();
  }

  syncControls();
  return {
    setMode,
    syncFromDocument,
    detect,
    apply,
    disable,
    candidate: () => candidate,
    slot: () => clone(slot),
  };
}
