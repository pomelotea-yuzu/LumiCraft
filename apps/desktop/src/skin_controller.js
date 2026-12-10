// C15 · 人像精修控制器。只持有候选、槽位草稿与画布点位；共享修订与预览仍由页面负责。
// 导入没有 DOM/IPC 副作用，装配由页面显式调用。

let spotSeq = 1;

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
  refreshPanel,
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

  function commitSlot(next, note) {
    if (!next) return;
    slot = next;
    status(note || "精修已更新");
    return invoke("prod_skin_edit", {
      req: {
        slot: next,
        activation: context().activationId,
      },
    })
      .then((out) => {
        applyRevision?.({ revision: out.revision, renderGeneration: out.revision });
        clearError();
        refreshStatus?.();
        refreshPanel?.();
        requestPreview?.();
        syncControls();
      })
      .catch((error) => fail(error?.message || String(error)));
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
    try {
      const out = await invoke("prod_skin_confirm", {
        req: {
          params: params(),
          strokes: [],
          spots: slot?.spots ?? [],
          activation: context().activationId,
        },
      });
      slot = {
        object_id: out.object_id,
        person_object_id: "",
        provider_version: "",
        enabled: true,
        params: params(),
        strokes: [],
        spots: slot?.spots ?? [],
      };
      candidate = null;
      applyRevision?.({ revision: out.revision, renderGeneration: out.revision });
      status("精修已确认，可继续调整滑杆与祛瑕点");
      clearError();
      refreshStatus?.();
      refreshPanel?.();
      requestPreview?.();
    } catch (error) {
      fail(error?.message || String(error));
    } finally {
      busy = false;
      syncControls();
    }
  }

  async function disable() {
    if (!slot) return;
    try {
      const out = await invoke("prod_skin_disable", {
        req: { activation: context().activationId },
      });
      slot = null;
      candidate = null;
      applyRevision?.({ revision: out.revision, renderGeneration: out.revision });
      status("已停用精修；档库对象保留可恢复");
      clearError();
      refreshStatus?.();
      refreshPanel?.();
      requestPreview?.();
    } catch (error) {
      fail(error?.message || String(error));
    }
    syncControls();
  }

  function onPointerDown(point, event) {
    if (!slot || !point || !el.controls || el.controls.hidden) return false;
    const radius = Number(el.radius.value);
    const hit = slot.spots.find(
      (spot) => Math.hypot(point.x - spot.x, point.y - spot.y) <= Math.max(radius, spot.radius),
    );
    if (event?.altKey && hit) {
      slot.spots = slot.spots.filter((spot) => spot.id !== hit.id);
      activeSpot = null;
      commitSlot(nextSlot(), "已删除祛瑕点");
      return true;
    }
    if (hit) {
      activeSpot = hit.id;
      pendingSpot = { mode: "move", spot: hit, start: { ...point } };
      return true;
    }
    const id = spotSeq++;
    const donor = {
      x: Math.min(0.999, point.x / Math.max(1, context().sourceSize?.width ?? 4096) + 0.02)
        * (context().sourceSize?.width ?? 4096),
      y: point.y,
    };
    const spot = { id, x: point.x, y: point.y, radius, donor: [donor.x, donor.y] };
    slot.spots.push(spot);
    activeSpot = id;
    pendingSpot = { mode: "add", spot, start: { ...point } };
    commitSlot(nextSlot(), "已落点；拖动可移动，Alt+点击删除");
    return true;
  }

  function onPointerMove(point) {
    if (!pendingSpot || !point) return false;
    pendingSpot.spot.x = point.x;
    pendingSpot.spot.y = point.y;
    scheduleOverlay?.();
    return true;
  }

  function onPointerUp() {
    if (!pendingSpot) return false;
    const mode = pendingSpot.mode;
    pendingSpot = null;
    if (mode === "move" && slot) commitSlot(nextSlot(), "祛瑕点已移动");
    scheduleOverlay?.();
    return true;
  }

  function scheduleOverlay() {
    refreshPanel?.();
  }

  function setVisible(visible) {
    if (!el.controls) return;
    el.controls.hidden = !visible;
    if (visible) syncFromDocument();
  }

  el.detect?.addEventListener("click", detect);
  el.apply?.addEventListener("click", apply);
  el.disable?.addEventListener("click", disable);
  for (const input of [el.smooth, el.warm, el.red]) {
    input?.addEventListener("input", () => {
      const out = input === el.smooth ? el.smoothOut : input === el.warm ? el.warmOut : el.redOut;
      out.textContent = Number(input.value).toFixed(2);
      if (slot) commitSlot(nextSlot(), "精修参数已更新");
      else requestPreview?.();
    });
  }
  el.radius?.addEventListener("input", () => {
    const radius = Number(el.radius.value);
    el.radiusOut.textContent = String(radius);
    const spot = slot?.spots.find((candidateSpot) => candidateSpot.id === activeSpot);
    if (spot) {
      spot.radius = radius;
      commitSlot(nextSlot(), "点半径已更新");
    }
  });

  syncControls();
  return {
    setVisible,
    syncFromDocument,
    spots: () => slot?.spots ?? [],
    activeSpot: () => activeSpot,
    onPointerDown,
    onPointerMove,
    onPointerUp,
    candidate: () => candidate,
  };
}
