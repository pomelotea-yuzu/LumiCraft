// V3-21 · 景深与动态模糊控制器：前端构造整段，走服务草稿链；焦点/中心从画布拾取。
// 纯模块：DOM/IPC 由页面注入，模块导入没有副作用。

function clamp(value, lo, hi, fallback) {
  const n = Number(value);
  if (!Number.isFinite(n)) return fallback;
  return Math.max(lo, Math.min(hi, n));
}

const pct = (v, fb) => clamp(v, 0, 100, fb);

function manualDof() {
  return {
    enabled: false,
    source: "manual",
    focus_x: 0.5,
    focus_y: 0.5,
    focus_depth: 0.5,
    far_width: 0.15,
    near_width: 0.15,
    transition: 0.1,
    foreground_strength: 50,
    background_strength: 50,
    bokeh_shape: "circle",
    corrections: [],
    range: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
    protection: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
  };
}

function initialMotion() {
  return {
    enabled: false,
    mode: "directional",
    angle_degrees: 0,
    center_x: 0.5,
    center_y: 0.5,
    length: 0,
    falloff: 0,
    range: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
    protection: { mode: "whole", invert: false, refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] } },
  };
}

export function createPhotoBlurController({
  document: doc,
  invoke,
  activation,
  fail,
  applyRevision,
  requestPreview,
  isTrialActive,
}) {
  const el = (id) => doc.getElementById(id);
  const dofOn = el("dof-on");
  const dofSource = el("dof-source");
  const dofFar = el("dof-far");
  const dofNear = el("dof-near");
  const dofTransition = el("dof-transition");
  const dofFg = el("dof-fg");
  const dofBg = el("dof-bg");
  const dofBokeh = el("dof-bokeh");
  const dofHint = el("dof-hint");
  const dofStatus = el("dof-status");
  const dofReset = doc.querySelector(".dof-reset");
  const motionOn = el("motion-on");
  const motionMode = el("motion-mode");
  const motionAngle = el("motion-angle");
  const motionLength = el("motion-length");
  const motionFalloff = el("motion-falloff");
  const motionHint = el("motion-hint");
  const motionStatus = el("motion-status");
  const motionReset = doc.querySelector(".motion-reset");

  let segment = null; // 当前确认段（来自 status）
  let busy = false;
  let bound = false;
  let holding = null; // 按住对照时保存的段快照
  // V4-5.5/3.2：滑杆连续输入走正式草稿手势，松手一次确认。
  let draftGesture = null;
  let draftPending = Promise.resolve();

  const blocked = () => busy || (typeof isTrialActive === "function" && isTrialActive());

  function activationValue() {
    return typeof activation === "function" ? activation() : undefined;
  }

  function setHint(node, text) {
    if (!node) return;
    node.textContent = text || "";
    node.hidden = !text;
  }

  function currentDof() {
    const dof = segment?.depth ?? manualDof();
    return dof;
  }

  function currentMotion() {
    return segment?.motion ?? initialMotion();
  }

  function paint() {
    const dof = currentDof();
    const motion = currentMotion();
    if (dofOn && doc.activeElement !== dofOn) dofOn.checked = Boolean(dof.enabled);
    if (dofSource && doc.activeElement !== dofSource) dofSource.value = dof.source === "auto" ? "auto" : "manual";
    const fields = [
      [dofFar, dofFar?.parentElement?.querySelector("output"), Math.round(dof.far_width * 100)],
      [dofNear, dofNear?.parentElement?.querySelector("output"), Math.round(dof.near_width * 100)],
      [dofTransition, dofTransition?.parentElement?.querySelector("output"), Math.round(dof.transition * 100)],
      [dofFg, dofFg?.parentElement?.querySelector("output"), dof.foreground_strength],
      [dofBg, dofBg?.parentElement?.querySelector("output"), dof.background_strength],
    ];
    for (const [input, out, value] of fields) {
      if (input && doc.activeElement !== input) input.value = String(value);
      if (out) out.textContent = String(value);
    }
    if (dofBokeh && doc.activeElement !== dofBokeh) dofBokeh.value = dof.bokeh_shape === "hexagon" ? "hexagon" : "circle";
    if (dofReset) dofReset.disabled = blocked() || !segment?.depth;

    if (motionOn && doc.activeElement !== motionOn) motionOn.checked = Boolean(motion.enabled);
    if (motionMode && doc.activeElement !== motionMode) motionMode.value = motion.mode === "radial" ? "radial" : "directional";
    const mfields = [
      [motionAngle, el("motion-angle-out"), Math.round(motion.angle_degrees)],
      [motionLength, el("motion-length-out"), Math.round(motion.length / 10)],
      [motionFalloff, el("motion-falloff-out"), Math.round(motion.falloff / 10)],
    ];
    for (const [input, out, value] of mfields) {
      if (input && doc.activeElement !== input) input.value = String(value);
      if (out) out.textContent = String(value);
    }
    if (motionReset) motionReset.disabled = blocked() || !segment?.motion;
    const focusRow = el("dof-focus-row");
    if (focusRow) focusRow.hidden = dof.source !== "auto";
    const centerRow = el("motion-center-row");
    if (centerRow) centerRow.hidden = motion.mode !== "radial";
  }

  async function refresh() {
    try {
      const status = await invoke("prod_photo_blur_status");
      segment = status?.photoBlur ?? null;
      if (dofStatus) {
        dofStatus.textContent = status?.providerAvailable ? "离线深度可用" : "深度模型不可用（仍可手工指定）";
        dofStatus.hidden = false;
      }
      paint();
    } catch (error) {
      if (typeof fail === "function") fail(error);
    }
  }

  // 提交整段：只改景深或只改动态，保留另一子项。
  async function commit(nextSegment) {
    if (blocked()) return;
    busy = true;
    paint();
    try {
      const result = await invoke("prod_photo_blur_set", {
        req: { segment: nextSegment, activation: activationValue() },
      });
      // 段真相由服务 status 决定：提交成功后 refresh 重读，避免本地猜测。
      if (typeof applyRevision === "function") applyRevision(result);
      await refresh();
      if (typeof requestPreview === "function") requestPreview();
    } catch (error) {
      if (typeof fail === "function") fail(error);
    } finally {
      busy = false;
      paint();
    }
  }

  function dofSegment(patch) {
    const dof = { ...currentDof(), ...patch };
    return { version: segment?.version ?? 1, motion: segment?.motion ?? null, depth: dof };
  }

  function motionSegment(patch) {
    const motion = { ...currentMotion(), ...patch };
    return { version: segment?.version ?? 1, depth: segment?.depth ?? null, motion };
  }

  function mutateDof(patch) {
    void commit(dofSegment(patch));
  }

  function mutateMotion(patch) {
    void commit(motionSegment(patch));
  }

  function ensureBlurGesture() {
    if (!draftGesture) {
      draftGesture = invoke("prod_photo_blur_gesture_begin").then((token) => ({
        token: { session: token.session, gesture: token.gesture },
      }));
    }
    return draftGesture;
  }

  function sendBlurDraft(nextSegment) {
    if (!segment || blocked()) return;
    const activationId = activationValue();
    const run = async () => {
      const gesture = await ensureBlurGesture();
      if (activationId !== activationValue()) return;
      await invoke("prod_photo_blur_gesture_draft", {
        req: { token: gesture.token, segment: nextSegment, activation: activationId },
      });
      requestPreview?.();
    };
    draftPending = draftPending.then(run, run).catch((error) => {
      draftGesture = null;
      if (typeof fail === "function") fail(error);
    });
  }

  function finishBlurGesture(nextSegment) {
    if (!draftGesture) {
      void commit(nextSegment);
      return;
    }
    const gesture = draftGesture;
    draftGesture = null;
    const activationId = activationValue();
    const run = async () => {
      busy = true;
      paint();
      try {
        const result = await invoke("prod_photo_blur_gesture_commit", {
          req: { token: gesture.token, activation: activationId },
        });
        if (typeof applyRevision === "function") applyRevision(result);
        await refresh();
        if (typeof requestPreview === "function") requestPreview();
      } catch (error) {
        if (typeof fail === "function") fail(error);
        await refresh();
      } finally {
        busy = false;
        paint();
      }
    };
    draftPending = draftPending.then(run, run);
    void draftPending;
  }

  function cancelBlurGesture() {
    if (!draftGesture) return;
    const gesture = draftGesture;
    draftGesture = null;
    draftPending = draftPending.then(async () => {
      try {
        await invoke("prod_photo_blur_gesture_cancel", { req: { token: gesture.token } });
      } catch {
        // 令牌可能已因切图/提交失效
      }
      await refresh();
      requestPreview?.();
    });
    void draftPending;
  }

  function bindSlider(input, makeDraft, makeSegment) {
    input?.addEventListener("input", () => {
      const out = input.parentElement?.querySelector("output");
      if (out) out.textContent = String(input.value);
      if (segment) sendBlurDraft(makeDraft(input.value));
    });
    input?.addEventListener("change", () => {
      finishBlurGesture(makeSegment(input.value));
    });
    input?.addEventListener("pointercancel", () => cancelBlurGesture());
  }

  // 按住对照：设计要求查看过程不增加历史，需预览专用覆盖段路径。
  // 当前走草稿链会记一步，因此按钮禁用；此实现保留为接预览路径时的骨架，暂不启用。
  function hold(which) {
    if (blocked()) return;
    holding = which;
    const shown = { ...segment };
    if (which === "dof") shown.depth = null;
    else shown.motion = null;
    void commit(shown);
  }

  function releaseHold() {
    if (!holding) return;
    const which = holding;
    holding = null;
    const restored = { ...segment };
    if (which === "dof") restored.depth = currentDof();
    else restored.motion = currentMotion();
    void commit(restored);
  }

  // 画布取焦/中心：nx/ny 是照片归一化坐标。自动景深点焦走确认事务（v2 深度对象）。
  function setFocusFromCanvas(nx, ny) {
    const dof = currentDof();
    if (dof.source !== "auto") return false;
    const fx = clamp(nx, 0, 1, 0.5);
    const fy = clamp(ny, 0, 1, 0.5);
    setHint(dofHint, `焦点 (${fx.toFixed(2)}, ${fy.toFixed(2)})，正在确认…`);
    void confirmFocus(fx, fy);
    return true;
  }

  async function confirmFocus(fx, fy) {
    if (blocked()) return;
    busy = true;
    paint();
    try {
      const base = { ...segment, version: segment?.version ?? 1, depth: { ...currentDof(), source: "auto" } };
      const result = await invoke("prod_photo_blur_confirm", {
        req: { segment: base, focus_x: fx, focus_y: fy, activation: activationValue() },
      });
      if (typeof applyRevision === "function") applyRevision(result);
      await refresh();
      if (typeof requestPreview === "function") requestPreview();
      setHint(dofHint, "");
    } catch (error) {
      setHint(dofHint, `确认失败：${error?.message ?? error}`);
      if (typeof fail === "function") fail(error);
    } finally {
      busy = false;
      paint();
    }
  }

  function setCenterFromCanvas(nx, ny) {
    if (currentMotion().mode !== "radial") return false;
    mutateMotion({ center_x: clamp(nx, 0, 1, 0.5), center_y: clamp(ny, 0, 1, 0.5) });
    return true;
  }

  async function estimate() {
    if (blocked()) return;
    busy = true;
    paint();
    setHint(dofHint, "正在估计深度…");
    try {
      const result = await invoke("prod_photo_blur_estimate", { req: { activation: activationValue() } });
      if (result?.reason) {
        setHint(dofHint, `估计失败：${result.reason}`);
      } else {
        // 候选就绪：切到自动来源，焦点待点选（焦深由服务确认时采样）。
        mutateDof({ source: "auto", enabled: true });
        setHint(dofHint, "请在照片上点选焦点");
      }
    } catch (error) {
      if (typeof fail === "function") fail(error);
    } finally {
      busy = false;
      paint();
    }
  }

  async function cancelEstimate() {
    try {
      await invoke("prod_photo_blur_cancel", { req: { activation: activationValue() } });
    } catch (error) {
      if (typeof fail === "function") fail(error);
    }
    setHint(dofHint, "");
  }

  function bind() {
    if (bound) return;
    bound = true;
    dofOn?.addEventListener("change", () => mutateDof({ enabled: dofOn.checked }));
    dofSource?.addEventListener("change", () => {
      const auto = dofSource.value === "auto";
      mutateDof({ source: auto ? "auto" : "manual" });
      if (!auto) void cancelEstimate();
    });
    const rangeBind = [
      [dofFar, (v) => ({ far_width: pct(v, 15) / 100 })],
      [dofNear, (v) => ({ near_width: pct(v, 15) / 100 })],
      [dofTransition, (v) => ({ transition: pct(v, 10) / 100 })],
      [dofFg, (v) => ({ foreground_strength: pct(v, 50) })],
      [dofBg, (v) => ({ background_strength: pct(v, 50) })],
    ];
    for (const [input, make] of rangeBind) {
      bindSlider(input, (v) => dofSegment(make(v)), (v) => dofSegment(make(v)));
    }
    dofBokeh?.addEventListener("change", () => mutateDof({ bokeh_shape: dofBokeh.value === "hexagon" ? "hexagon" : "circle" }));
    dofReset?.addEventListener("click", () => void commit({ version: segment?.version ?? 1, depth: null, motion: segment?.motion ?? null }));

    motionOn?.addEventListener("change", () => mutateMotion({ enabled: motionOn.checked }));
    motionMode?.addEventListener("change", () => mutateMotion({ mode: motionMode.value === "radial" ? "radial" : "directional" }));
    bindSlider(
      motionAngle,
      (v) => motionSegment({ angle_degrees: clamp(v, -180, 180, 0) }),
      (v) => motionSegment({ angle_degrees: clamp(v, -180, 180, 0) }),
    );
    bindSlider(
      motionLength,
      (v) => motionSegment({ length: pct(v, 0) * 10 }),
      (v) => motionSegment({ length: pct(v, 0) * 10 }),
    );
    bindSlider(
      motionFalloff,
      (v) => motionSegment({ falloff: pct(v, 0) * 10 }),
      (v) => motionSegment({ falloff: pct(v, 0) * 10 }),
    );
    motionReset?.addEventListener("click", () => void commit({ version: segment?.version ?? 1, depth: segment?.depth ?? null, motion: null }));

    el("dof-estimate")?.addEventListener("click", () => void estimate());
    el("dof-cancel")?.addEventListener("click", () => void cancelEstimate());
    for (const [btn, which] of [[el("dof-hold"), "dof"], [el("motion-hold"), "motion"]]) {
      if (!btn) continue;
      btn.addEventListener("pointerdown", () => hold(which));
      btn.addEventListener("pointerup", releaseHold);
      btn.addEventListener("pointerleave", releaseHold);
    }
    refresh();
  }

  return {
    bind,
    refresh,
    estimate,
    setFocusFromCanvas,
    setCenterFromCanvas,
    get segment() { return segment; },
  };
}
