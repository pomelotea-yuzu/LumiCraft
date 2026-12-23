// C21 · 镜头虚化控制器：按需估计深度 → 候选点焦 → 确认 → 强度/开关设置。
// 只持有候选/确认状态与焦点拾取；当前照片、共享修订与预览调度由页面保留。
// 模块导入没有 DOM/IPC 副作用，装配与事件绑定全部由页面显式调用。

function clampPercent(value, fallback) {
  const n = Number(value);
  if (!Number.isFinite(n)) return fallback;
  return Math.max(0, Math.min(100, Math.round(n)));
}

function clampUnit(value, fallback) {
  const n = Number(value);
  if (!Number.isFinite(n)) return fallback;
  return Math.max(0, Math.min(1, n));
}

export function createLensController({
  document: doc,
  invoke,
  readContext,
  isTrialActive,
  fail,
  applyRevision,
  refreshStatus,
  refreshPanel,
  requestPreview,
  fix02,
}) {
  const estimateBtn = doc.getElementById("lens-estimate");
  const confirmBtn = doc.getElementById("lens-confirm");
  const cancelBtn = doc.getElementById("lens-cancel");
  const toggle = doc.getElementById("lens-on");
  const slider = doc.getElementById("lens-strength");
  const output = doc.getElementById("lens-output");
  const hint = doc.getElementById("lens-hint");
  const statusEl = doc.getElementById("lens-status");

  let confirmed = null; // 已确认段（来自 status）
  let candidate = null; // 最近一次估计回执（点焦前）
  let focus = null; // 候选焦点 { x, y }（深度栅格归一化）
  let replacement = false;
  let bound = false;
  let busy = false;

  function activation() {
    const ctx = typeof readContext === "function" ? readContext() : null;
    return ctx && typeof ctx.activation === "number" ? ctx.activation : undefined;
  }

  function trialBlocking() {
    return typeof isTrialActive === "function" && isTrialActive();
  }

  function setHint(text) {
    if (hint) {
      hint.textContent = text || "";
      // 有文案才显示提示条；「请点选焦点／估计失败」等状态必须让用户看得见。
      hint.hidden = !text;
    }
  }

  function paint() {
    const active = Boolean(confirmed && confirmed.enabled);
    const strength = clampPercent(confirmed?.strength_percent, 50);
    if (toggle && doc.activeElement !== toggle) toggle.checked = active;
    if (slider && doc.activeElement !== slider) slider.value = String(strength);
    if (output) output.textContent = String(strength);
    const blocked = trialBlocking() || busy;
    if (estimateBtn) estimateBtn.disabled = blocked;
    if (confirmBtn) confirmBtn.disabled = blocked || !candidate || !focus;
    if (cancelBtn) cancelBtn.disabled = blocked || !candidate;
    if (toggle) toggle.disabled = blocked || !confirmed;
    if (slider) slider.disabled = blocked || !confirmed;
  }

  async function refresh() {
    try {
      const status = await invoke("prod_lens_status");
      confirmed = status?.lensBlur ?? null;
      if (statusEl) {
        statusEl.textContent = status?.providerAvailable
          ? "离线深度可用"
          : "深度模型不可用";
        statusEl.hidden = false;
      }
      paint();
    } catch (error) {
      if (typeof fail === "function") fail(error);
    }
  }

  async function estimate() {
    if (busy || trialBlocking()) return;
    busy = true;
    paint();
    setHint("正在估计深度…");
    try {
      const result = await invoke("prod_lens_estimate", { req: { activation: activation() } });
      if (result?.reason) {
        candidate = null;
        focus = null;
        setHint(`估计失败：${result.reason}`);
      } else {
        candidate = result;
        focus = null;
        replacement = Boolean(confirmed && (confirmed.object_id || confirmed.objectId));
        setHint("请在照片上点选焦点");
      }
      if (typeof refreshPanel === "function") refreshPanel();
    } catch (error) {
      candidate = null;
      if (typeof fail === "function") fail(error);
    } finally {
      busy = false;
      paint();
    }
  }

  // 画布点击回调：nx/ny 是照片归一化坐标；首版按 1:1 映射到深度栅格归一化坐标。
  function setFocusFromCanvas(nx, ny) {
    if (!candidate) return false;
    focus = { x: clampUnit(nx, 0.5), y: clampUnit(ny, 0.5) };
    setHint(`焦点 (${focus.x.toFixed(2)}, ${focus.y.toFixed(2)})，可应用`);
    paint();
    return true;
  }

  async function confirm() {
    if (!candidate || !focus || busy || trialBlocking()) return;
    busy = true;
    paint();
    try {
      const result = await invoke("prod_lens_confirm", {
        req: {
          focusX: focus.x,
          focusY: focus.y,
          strengthPercent: clampPercent(confirmed?.strength_percent, 50),
          replace: replacement,
          activation: activation(),
        },
      });
      candidate = null;
      focus = null;
      if (typeof applyRevision === "function") applyRevision(result);
      setHint("");
      await refresh();
      // 保存角标/历史是服务侧真相，确认后必须重读（否则停在旧修订）。
      if (typeof refreshStatus === "function") await refreshStatus();
      if (typeof requestPreview === "function") requestPreview();
    } catch (error) {
      if (typeof fail === "function") fail(error);
    } finally {
      busy = false;
      paint();
    }
  }

  async function cancel() {
    if (!candidate) return;
    try {
      await invoke("prod_lens_cancel");
    } catch (error) {
      if (typeof fail === "function") fail(error);
    }
    candidate = null;
    focus = null;
    setHint("");
    paint();
  }

  async function setSettings(enabled, percent) {
    if (!confirmed || busy || trialBlocking()) return;
    busy = true;
    paint();
    try {
      const result = await invoke("prod_lens_set", {
        req: {
          enabled,
          strengthPercent: clampPercent(percent, 50),
          activation: activation(),
        },
      });
      if (typeof applyRevision === "function") applyRevision(result);
      setHint("");
      await refresh();
      if (typeof refreshStatus === "function") await refreshStatus();
      if (typeof requestPreview === "function") requestPreview();
    } catch (error) {
      if (typeof fail === "function") fail(error);
    } finally {
      busy = false;
      paint();
    }
  }

  function bind() {
    if (bound) return;
    bound = true;
    if (estimateBtn) estimateBtn.addEventListener("click", estimate);
    if (confirmBtn) confirmBtn.addEventListener("click", confirm);
    if (cancelBtn) cancelBtn.addEventListener("click", cancel);
    if (toggle) {
      toggle.addEventListener("change", () => {
        const value = Number(slider?.value ?? confirmed?.strength_percent ?? 50);
        setSettings(toggle.checked, value);
      });
    }
    if (slider) {
      slider.addEventListener("change", () => {
        // C23 D3：强度滑杆只在松手时提交；这里记末有效输入的绝对时刻与目标值，
        // 供「末输入→同确认修订 putImageData」复算；只写受控标签与数值。
        fix02?.("target", { label: "虚化强度", value: clampPercent(slider.value, 50) });
        setSettings(Boolean(toggle?.checked), Number(slider.value));
      });
    }
    refresh();
  }

  return {
    bind,
    refresh,
    estimate,
    confirm,
    cancel,
    setSettings,
    setFocusFromCanvas,
    get candidate() { return candidate; },
    get focus() { return focus; },
  };
}
