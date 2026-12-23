// C17 · 本地美妆右栏控制器。只持有候选、草稿手势与当前查看部位；
// 修订、准确帧与成片仍由页面和服务权威状态决定。

export function makeupStrength(slot, part) {
  if (!slot?.params) return 0;
  return part === "lip" ? slot.params.lip ?? 0 : slot.params.blush ?? 0;
}

export function confirmParams(slot, candidate, lipValue, blushValue) {
  const lip = candidate?.parts?.includes("lip") ? lipValue : 0;
  const blush = candidate?.parts?.includes("blush") ? blushValue : 0;
  if (!slot) return { lip, blush };
  // 找不到可信替代的非零项不静默清零；调用方必须先显式复位。
  return {
    lip: candidate?.parts?.includes("lip") ? lip : makeupStrength(slot, "lip"),
    blush: candidate?.parts?.includes("blush") ? blush : makeupStrength(slot, "blush"),
  };
}

function clone(value) {
  return value ? JSON.parse(JSON.stringify(value)) : null;
}

export function createMakeupController({
  document: doc,
  invoke,
  readContext,
  status,
  clearError,
  fail,
  applyRevision,
  requestPreview,
  refreshStatus,
  drawOverlay,
}) {
  const el = {
    controls: doc.getElementById("makeup-controls"),
    detect: doc.getElementById("makeup-detect"),
    apply: doc.getElementById("makeup-apply"),
    disable: doc.getElementById("makeup-disable"),
    candidates: doc.getElementById("makeup-candidates"),
    status: doc.getElementById("makeup-status"),
    lip: doc.getElementById("makeup-lip"),
    lipOut: doc.getElementById("makeup-lip-out"),
    blush: doc.getElementById("makeup-blush"),
    blushOut: doc.getElementById("makeup-blush-out"),
    resetLip: doc.getElementById("makeup-reset-lip"),
    resetBlush: doc.getElementById("makeup-reset-blush"),
  };
  let slot = null;
  let candidate = null;
  let view = "lip";
  let token = null;
  let busy = false;
  let lateGeneration = 0;

  const context = () => readContext();
  const strength = (part) => {
    const input = part === "lip" ? el.lip : el.blush;
    return Number(input?.value ?? 0) / 100;
  };
  const documentSlot = () => {
    const value = context().makeupSlot;
    return typeof value === "undefined" ? slot : value;
  };

  function available(part) {
    if (!slot) return Boolean(candidate?.parts?.includes(part));
    return part === "lip" ? slot.lip_available : slot.blush_available;
  }

  function unresolved(part) {
    return slot && !available(part) && makeupStrength(slot, part) > 0;
  }

  function reasons() {
    const parts = [];
    if (slot && !slot.lip_available) {
      parts.push(candidate?.lip_reason || "唇部不可用：请先复位或重新识别");
    }
    if (slot && !slot.blush_available) {
      parts.push(candidate?.blush_reason || "面颊不可用：请先复位或重新识别");
    }
    if (candidate && !candidate.parts?.length) parts.push(candidate.reason || "未发现可靠部位");
    return parts.join("；");
  }

  function syncControls() {
    if (!el.controls) return;
    for (const part of ["lip", "blush"]) {
      const input = part === "lip" ? el.lip : el.blush;
      const out = part === "lip" ? el.lipOut : el.blushOut;
      const value = Math.round(makeupStrength(slot, part) * 100);
      if (input && doc.activeElement !== input) input.value = String(value);
      if (out) out.textContent = String(value);
      if (input) input.disabled = !available(part) || busy;
    }
    if (el.apply) el.apply.disabled = busy || (!candidate && !slot);
    if (el.disable) el.disable.disabled = !slot || busy;
    if (el.resetLip) el.resetLip.disabled = !unresolved("lip") || busy;
    if (el.resetBlush) el.resetBlush.disabled = !unresolved("blush") || busy;
    if (el.status && !busy) {
      el.status.textContent = reasons() || "候选不改动照片；确认后逐项调整，离开自动收起叠加。";
    }
    if (el.candidates) {
      const parts = candidate?.parts ?? (slot ? ["lip", "blush"].filter(available) : []);
      el.candidates.replaceChildren(
        ...parts.map((part) => {
          const button = doc.createElement("button");
          button.type = "button";
          button.textContent = part === "lip" ? "唇色（候选/已确认）" : "腮红（候选/已确认）";
          button.dataset.active = view === part ? "1" : "0";
          button.addEventListener("click", () => {
            view = part;
            syncControls();
            drawOverlay?.();
          });
          return button;
        }),
      );
    }
  }

  function syncFromDocument() {
    if (token) {
      // 外部改档时丢弃旧手势，不把草稿当成新确认值。
      token = null;
    }
    const next = clone(documentSlot());
    slot = next;
    if (!slot) candidate = null;
    syncControls();
    drawOverlay?.();
  }

  async function detect() {
    if (busy) return;
    busy = true;
    const generation = ++lateGeneration;
    if (el.status) el.status.textContent = "正在离线识别唇部与面颊…";
    syncControls();
    try {
      const result = await invoke("prod_makeup_detect");
      if (generation !== lateGeneration || context().serviceFrozen) return;
      candidate = result.candidates?.[0] ?? null;
      if (!candidate) {
        if (el.status) el.status.textContent = result.reason || "未发现可靠部位";
        return;
      }
      if (!candidate.parts?.includes(view)) view = candidate.parts[0];
      status("候选仅用于查看作用区；确认后才可上色");
      clearError();
      syncControls();
      drawOverlay?.();
    } catch (error) {
      if (generation === lateGeneration) fail(error?.message || String(error));
    } finally {
      busy = false;
      if (el.detect) el.detect.disabled = false;
      if (generation === lateGeneration) syncControls();
    }
  }

  async function apply() {
    if (busy || (!candidate && !slot)) return;
    const unresolvedPart = ["lip", "blush"].find(unresolved);
    if (unresolvedPart && !candidate?.parts?.includes(unresolvedPart)) {
      status("请先显式复位仍不可用的部位，再确认其余项");
      return;
    }
    const activation = context().activationId;
    busy = true;
    try {
      const params = confirmParams(slot, candidate, strength("lip"), strength("blush"));
      const out = await invoke("prod_makeup_confirm", { req: { params, activation } });
      if (applyRevision?.(out, activation) === false) return;
      slot = clone(out.document.makeup);
      candidate = null;
      status("已确认；可逐项调整强度");
      clearError();
      refreshStatus?.();
      requestPreview?.();
    } catch (error) {
      if (activation === context().activationId) fail(error?.message || String(error));
    } finally {
      busy = false;
      syncControls();
      drawOverlay?.();
    }
  }

  async function commitSlot(next, note) {
    if (!next || busy) return;
    const activation = context().activationId;
    busy = true;
    try {
      const out = await invoke("prod_makeup_edit", { req: { slot: next, activation } });
      if (applyRevision?.(out, activation) === false) return;
      slot = clone(out.document.makeup);
      status(note);
      clearError();
      refreshStatus?.();
      requestPreview?.();
    } catch (error) {
      if (activation === context().activationId) fail(error?.message || String(error));
    } finally {
      busy = false;
      syncControls();
      drawOverlay?.();
    }
  }

  async function reset(part) {
    if (!slot) return;
    const next = clone(slot);
    if (part === "lip") next.params.lip = 0;
    else next.params.blush = 0;
    await commitSlot(next, part === "lip" ? "唇色已复位" : "腮红已复位");
  }

  async function disable() {
    if (!slot || busy) return;
    const activation = context().activationId;
    busy = true;
    try {
      const out = await invoke("prod_makeup_disable", { req: { activation } });
      if (applyRevision?.(out, activation) === false) return;
      slot = null;
      candidate = null;
      status("已移除美妆槽；档库对象保留可恢复");
      clearError();
      refreshStatus?.();
      requestPreview?.();
    } catch (error) {
      if (activation === context().activationId) fail(error?.message || String(error));
    } finally {
      busy = false;
      syncControls();
      drawOverlay?.();
    }
  }

  async function beginDrag() {
    if (token || !slot || busy) return;
    const result = await invoke("prod_makeup_gesture_begin");
    token = { session: result.session, gesture: result.gesture };
  }

  async function drag(part) {
    if (!slot || !available(part)) return;
    await beginDrag();
    if (!token) return;
    const next = clone(slot);
    if (part === "lip") next.params.lip = strength("lip");
    else next.params.blush = strength("blush");
    const activation = context().activationId;
    await invoke("prod_makeup_gesture_draft", { req: { token, slot: next, activation } });
    requestPreview?.();
    drawOverlay?.();
  }

  async function endDrag() {
    if (!token) return;
    const finish = token;
    token = null;
    const activation = context().activationId;
    try {
      const out = await invoke("prod_makeup_gesture_commit", { req: { token: finish, activation } });
      if (applyRevision?.(out, activation) === false) return;
      slot = clone(out.document.makeup);
      if (out.changed) refreshStatus?.();
      requestPreview?.();
    } catch (error) {
      if (activation === context().activationId) fail(error?.message || String(error));
      syncFromDocument();
    } finally {
      syncControls();
    }
  }

  async function leave() {
    lateGeneration += 1;
    if (token) {
      const old = token;
      token = null;
      await invoke("prod_makeup_gesture_cancel", { req: { token: old } }).catch(() => {});
    }
    candidate = null;
    syncFromDocument();
    drawOverlay?.();
  }

  el.detect?.addEventListener("click", detect);
  el.apply?.addEventListener("click", apply);
  el.disable?.addEventListener("click", disable);
  el.resetLip?.addEventListener("click", () => reset("lip"));
  el.resetBlush?.addEventListener("click", () => reset("blush"));
  for (const [part, input, out] of [
    ["lip", el.lip, el.lipOut],
    ["blush", el.blush, el.blushOut],
  ]) {
    input?.addEventListener("input", () => {
      if (out) out.textContent = input.value;
      void drag(part);
    });
    input?.addEventListener("change", () => void endDrag());
  }

  syncControls();
  return {
    setVisible(visible) {
      if (!el.controls) return;
      el.controls.hidden = !visible;
      if (visible) syncFromDocument();
      else void leave();
    },
    syncFromDocument,
    overlay: () => {
      if (!el.controls || el.controls.hidden) return null;
      const rect = candidate?.parts?.includes(view)
        ? { x0: candidate.x0, y0: candidate.y0, x1: candidate.x1, y1: candidate.y1 }
        : context().makeupRect ?? null;
      return rect ? { rect, view, strength: makeupStrength(slot, view) } : null;
    },
    candidate: () => candidate,
    viewPart: () => view,
  };
}
