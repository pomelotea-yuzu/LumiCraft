// C15 · 人像精修控制器。只持有候选、槽位草稿与画布点位；共享修订与预览仍由页面负责。
// 导入没有 DOM/IPC 副作用，装配由页面显式调用。

function cloneSlot(slot) {
  if (!slot) return null;
  return JSON.parse(JSON.stringify(slot));
}

export function createSkinController({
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
    controls: doc.getElementById("skin-controls"),
    detect: doc.getElementById("skin-detect"),
    apply: doc.getElementById("skin-apply"),
    disable: doc.getElementById("skin-disable"),
    candidates: doc.getElementById("skin-candidates"),
    spots: doc.getElementById("skin-spots"),
    status: doc.getElementById("skin-status"),
    smooth: doc.getElementById("skin-smooth"),
    smoothOut: doc.getElementById("skin-smooth-out"),
    warm: doc.getElementById("skin-warm"),
    warmOut: doc.getElementById("skin-warm-out"),
    red: doc.getElementById("skin-red"),
    redOut: doc.getElementById("skin-red-out"),
    radius: doc.getElementById("skin-radius"),
    radiusOut: doc.getElementById("skin-radius-out"),
  };

  let candidate = null;
  let slot = null;
  let activeSpot = null;
  let pendingSpot = null;
  let busy = false;
  // V4-5.5/3.2：精修滑杆连续输入走正式草稿手势，松手一次确认。
  let draftGesture = null;
  let draftPending = Promise.resolve();

  function context() {
    return readContext();
  }

  function params() {
    return {
      smooth: Number(el.smooth.value),
      cool_warm: Number(el.warm.value),
      reduce_red: Number(el.red.value),
    };
  }

  function syncControls() {
    const p = slot?.params ?? params();
    el.smooth.value = String(p.smooth ?? 0);
    el.warm.value = String(p.cool_warm ?? 0);
    el.red.value = String(p.reduce_red ?? 0);
    el.smoothOut.textContent = Number(p.smooth ?? 0).toFixed(2);
    el.warmOut.textContent = Number(p.cool_warm ?? 0).toFixed(2);
    el.redOut.textContent = Number(p.reduce_red ?? 0).toFixed(2);
    el.disable.disabled = !slot;
    el.apply.disabled = !candidate && !slot;
    const spots = slot?.spots ?? [];
    el.spots.replaceChildren(
      ...spots.map((spot, index) => {
        const button = doc.createElement("button");
        button.type = "button";
        button.textContent = `点 ${index + 1} · r=${Math.round(spot.radius)}`;
        button.dataset.active = activeSpot === spot.id ? "1" : "0";
        button.addEventListener("click", () => {
          activeSpot = spot.id;
          el.radius.value = String(Math.round(spot.radius));
          el.radiusOut.textContent = el.radius.value;
          syncControls();
          requestPreview?.();
        });
        return button;
      }),
    );
    if (!el.radius.matches(":focus")) {
      el.radiusOut.textContent = el.radius.value;
    }
  }

  function syncFromDocument() {
    const next = cloneSlot(documentSkin());
    if (next && slot && next.object_id === slot.object_id) {
      slot = next;
    } else if (next) {
      slot = next;
      activeSpot = null;
    } else if (!pendingSpot) {
      slot = null;
    }
    syncControls();
  }

  function documentSkin() {
    // 页面把当前文档的精修槽投影到这里，避免在控制器里重复解释整份文档。
    return typeof readContext().skinSlot === "undefined" ? slot : readContext().skinSlot;
  }

  function nextSlot() {
    if (!slot) return null;
    return {
      ...cloneSlot(slot),
      params: params(),
    };
  }

  async function commitSlot(next, note) {
    if (!next || busy) return;
    const activation = context().activationId;
    busy = true;
    try {
      const out = await invoke("prod_skin_edit", { req: { slot: next, activation } });
      if (applyRevision?.(out, activation) === false) return;
      slot = cloneSlot(out.document.skin);
      status(note || "精修已更新");
      clearError();
      refreshStatus?.();
      requestPreview?.();
      syncControls();
    } catch (error) {
      if (activation === context().activationId) {
        syncFromDocument();
        fail(error?.message || String(error));
      }
    } finally {
      busy = false;
      drawOverlay?.();
    }
  }

  async function detect() {
    if (busy) return;
    busy = true;
    el.detect.disabled = true;
    el.status.textContent = "正在离线识别皮肤…";
    try {
      const detection = await invoke("prod_skin_detect");
      candidate = detection.candidates?.[0] ?? null;
      el.candidates.replaceChildren();
      const item = doc.createElement("button");
      item.type = "button";
      item.textContent = candidate
        ? `皮肤覆盖 ${(candidate.coverage * 100).toFixed(1)}% · 保护 ${(candidate.excluded_fraction * 100).toFixed(1)}%`
        : "无可应用候选";
      item.dataset.active = candidate ? "1" : "0";
      el.candidates.append(item);
      el.status.textContent = candidate
        ? "候选只在叠加层；加／擦修边后点「应用精修」才写入当前方案。"
        : detection.reason || "未检出可靠皮肤范围，基础编辑不受影响。";
      el.apply.disabled = !candidate;
      clearError();
    } catch (error) {
      el.status.textContent = error?.message || String(error);
      fail(error?.message || String(error));
    } finally {
      busy = false;
      el.detect.disabled = false;
      syncControls();
    }
  }

  async function apply() {
    if (busy) return;
    busy = true;
    const activation = context().activationId;
    try {
      const out = await invoke("prod_skin_confirm", {
        req: {
          params: params(),
          strokes: [],
          spots: slot?.spots ?? [],
          activation,
        },
      });
      if (applyRevision?.(out, activation) === false) return;
      slot = cloneSlot(out.document.skin);
      candidate = null;
      status("精修已确认，可继续调整滑杆与祛瑕点");
      clearError();
      refreshStatus?.();
      requestPreview?.();
    } catch (error) {
      fail(error?.message || String(error));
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
      const out = await invoke("prod_skin_disable", { req: { activation } });
      if (applyRevision?.(out, activation) === false) return;
      slot = null;
      candidate = null;
      status("已停用精修；档库对象保留可恢复");
      clearError();
      refreshStatus?.();
      requestPreview?.();
    } catch (error) {
      fail(error?.message || String(error));
    } finally {
      busy = false;
      syncControls();
    }
  }

  function onPointerDown(point, event) {
    const { width, height } = context().sourceSize ?? {};
    if (!slot || busy || !el.controls || el.controls.hidden || !point ||
      !(point.x >= 0 && point.x < width && point.y >= 0 && point.y < height)) return false;
    const radius = Number(el.radius.value);
    const hit = slot.spots.find(
      (spot) => Math.hypot(point.x - spot.x, point.y - spot.y) <= Math.max(radius, spot.radius),
    );
    if (event?.altKey && hit) {
      const next = nextSlot();
      next.spots = next.spots.filter((spot) => spot.id !== hit.id);
      activeSpot = null;
      void commitSlot(next, "已删除祛瑕点");
    } else if (hit) {
      activeSpot = hit.id;
      el.radius.value = String(Math.round(hit.radius));
      syncControls();
      pendingSpot = { spot: { ...hit }, origin: { ...point } };
      drawOverlay?.();
    } else {
      const next = nextSlot();
      const id = Math.max(0, ...next.spots.map((spot) => spot.id)) + 1;
      const donor = [Math.min(width - 1, point.x + width * 0.02), point.y];
      next.spots.push({ id, x: point.x, y: point.y, radius, donor });
      activeSpot = id;
      void commitSlot(next, "已落点；拖动可移动，Alt+点击删除");
    }
    return true;
  }

  function onPointerMove(point) {
    if (!pendingSpot || !point) return false;
    const { width, height } = context().sourceSize ?? {};
    if (point.x >= 0 && point.x < width && point.y >= 0 && point.y < height) {
      pendingSpot.spot.x = point.x;
      pendingSpot.spot.y = point.y;
      drawOverlay?.();
    }
    return true;
  }

  function onPointerUp() {
    if (!pendingSpot) return false;
    const { spot, origin } = pendingSpot;
    pendingSpot = null;
    if (slot && (spot.x !== origin.x || spot.y !== origin.y)) {
      const next = nextSlot();
      next.spots = next.spots.map((old) => old.id === spot.id ? spot : old);
      void commitSlot(next, "祛瑕点已移动");
    }
    drawOverlay?.();
    return true;
  }

  function setVisible(visible) {
    if (!el.controls) return;
    el.controls.hidden = !visible;
    if (visible) syncFromDocument();
    else pendingSpot = null;
  }

  function ensureSkinGesture() {
    if (!draftGesture) {
      draftGesture = invoke("prod_skin_gesture_begin").then((token) => ({
        token: { session: token.session, gesture: token.gesture },
      }));
    }
    return draftGesture;
  }

  function sendSkinDraft() {
    if (!slot) return;
    const activation = context().activationId;
    const next = nextSlot();
    const run = async () => {
      const gesture = await ensureSkinGesture();
      if (context().activationId !== activation) return;
      await invoke("prod_skin_gesture_draft", {
        req: { token: gesture.token, slot: next, activation },
      });
      requestPreview?.();
    };
    draftPending = draftPending.then(run, run).catch((error) => {
      draftGesture = null;
      fail?.(error?.message || String(error));
    });
  }

  function finishSkinGesture(note) {
    if (!draftGesture) return;
    const gesture = draftGesture;
    draftGesture = null;
    const activation = context().activationId;
    const run = async () => {
      try {
        const out = await invoke("prod_skin_gesture_commit", { req: { token: gesture.token } });
        if (applyRevision?.(out, activation) === false) return;
        slot = cloneSlot(out.document.skin);
        status(note || "精修参数已更新");
        clearError();
        refreshStatus?.();
        requestPreview?.();
        syncControls();
      } catch (error) {
        if (activation === context().activationId) {
          syncFromDocument();
          fail?.(error?.message || String(error));
        }
      }
    };
    draftPending = draftPending.then(run, run);
    void draftPending;
  }

  function cancelSkinGesture() {
    if (!draftGesture) return;
    const gesture = draftGesture;
    draftGesture = null;
    const activation = context().activationId;
    draftPending = draftPending.then(async () => {
      try {
        await invoke("prod_skin_gesture_cancel", { req: { token: gesture.token } });
      } catch {
        // 令牌可能已因切图/提交失效
      }
      if (activation === context().activationId) {
        slot = cloneSlot(documentSkin());
        syncControls();
        requestPreview?.();
      }
    });
    void draftPending;
  }

  el.detect?.addEventListener("click", detect);
  el.apply?.addEventListener("click", apply);
  el.disable?.addEventListener("click", disable);
  for (const input of [el.smooth, el.warm, el.red]) {
    input?.addEventListener("input", () => {
      const out = input === el.smooth ? el.smoothOut : input === el.warm ? el.warmOut : el.redOut;
      out.textContent = Number(input.value).toFixed(2);
      if (slot) sendSkinDraft();
    });
    input?.addEventListener("change", () => {
      if (!slot) return;
      if (draftGesture) finishSkinGesture("精修参数已更新");
      else void commitSlot(nextSlot(), "精修参数已更新");
    });
    input?.addEventListener("pointercancel", () => cancelSkinGesture());
  }
  el.radius?.addEventListener("input", () => {
    el.radiusOut.textContent = el.radius.value;
  });
  el.radius?.addEventListener("change", () => {
    if (!slot || activeSpot === null) return;
    const next = nextSlot();
    const spot = next.spots.find((candidateSpot) => candidateSpot.id === activeSpot);
    if (!spot) return;
    spot.radius = Number(el.radius.value);
    void commitSlot(next, "点半径已更新");
  });

  syncControls();
  return {
    setVisible,
    syncFromDocument,
    spots: () => (slot?.spots ?? []).map((spot) => pendingSpot?.spot.id === spot.id ? pendingSpot.spot : spot),
    activeSpot: () => activeSpot,
    onPointerDown,
    onPointerMove,
    onPointerUp,
    candidate: () => candidate,
  };
}
