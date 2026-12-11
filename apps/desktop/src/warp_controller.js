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
  let pending = new Map();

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
      if (el.sliders[i] && !pending.has(i)) el.sliders[i].value = String(values[i] ?? 0);
      if (el.outs[i]) el.outs[i].textContent = Number(values[i] ?? 0).toFixed(0);
    });
    renderStrokes();
    if (el.apply) el.apply.disabled = !candidate || busy;
    if (el.disable) el.disable.disabled = !slot || busy;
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

  async function commitSlot(next, note) {
    if (!next || busy) return;
    const activation = context().activationId;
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
      syncControls();
    }
  }

  async function detect() {
    if (busy) return;
    busy = true;
    if (el.detect) el.detect.disabled = true;
    if (el.status) el.status.textContent = "正在离线识别五官与腰身…";
    try {
      const detection = await invoke("prod_warp_detect");
      candidate = detection.candidates?.[0] ?? null;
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
          ? "候选只作参考；点「确认形变」后写入当前方案。"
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
    if (busy || !candidate) return;
    busy = true;
    const activation = context().activationId;
    try {
      const out = await invoke("prod_warp_confirm", {
        req: {
          enabled: true,
          controls: controls(),
          strokes: slot?.strokes ?? [],
          activation,
        },
      });
      if (applyRevision?.(out, activation) === false) return;
      slot = clone(out.document.warp);
      candidate = null;
      pending.clear();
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
      slot = null;
      candidate = null;
      pending.clear();
      status?.("形变已停用，档库对象保留可恢复");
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

  // 滑杆：草稿值先进 pending，变更走既有手势事务（与皮肤同源）。
  FEATURES.forEach((name, i) => {
    const slider = el.sliders[i];
    if (!slider) return;
    slider.addEventListener("input", () => {
      const value = Number(slider.value);
      pending.set(i, value);
      if (el.outs[i]) el.outs[i].textContent = value.toFixed(0);
    });
    slider.addEventListener("change", () => {
      if (!slot) return;
      const next = clone(slot);
      next.controls = controls();
      void commitSlot(next, `${name} 已更新`);
    });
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

  function setVisible(visible) {
    if (el.controls) el.controls.hidden = !visible;
    if (visible) syncFromDocument();
  }

  function syncFromDocument() {
    const current = context().doc;
    slot = clone(current?.warp ?? null);
    syncControls();
  }

  // 手推笔迹的数据入口：由画布指针事件按 W 像素中心追加，走同一事务。
  function addStroke(points, radius, strength) {
    if (!slot || !Array.isArray(points) || points.length === 0) return;
    const next = clone(slot);
    next.strokes = [
      ...(next.strokes ?? []),
      {
        radius: clamp(Number(radius) || 8, 1, 256),
        strength: clamp(Number(strength) || 0.5, 0, 1),
        points: points.map((p) => ({ x: Number(p.x), y: Number(p.y) })),
      },
    ];
    void commitSlot(next, "已添加手推笔迹");
  }

  syncControls();
  return {
    setVisible,
    syncFromDocument,
    detect,
    apply,
    disable,
    addStroke,
    candidate: () => candidate,
    slot: () => clone(slot),
  };
}
