// V3-14/2.4 · 深度区间选择控制器：持有所见深度候选与近/远两次取点，确认时只发规则+key。
// 所有规则合法性由 depth_band_ui 纯函数判定；本模块不缓存像素、不自行算覆盖。

import { DEPTH_RANGE, depthBandFromPick, depthBandUsable, depthHints, depthRangeRequest } from "./depth_band_ui.js";

export function createDepthBandController({ invoke, activation, status, refresh }) {
  let generation = 0;
  let pendingCancel;
  let pendingPick;
  const current = (id, photo) => id === generation && photo === activation();
  const currentCandidate = () => state.candidate && state.candidateActivation === activation();
  const state = { candidate: null, candidateActivation: null, near: null, far: null, band: null, busy: false, reason: "", requestId: null };

  function hint() {
    if (state.reason) return state.reason;
    if (!state.candidate) return "先估计深度，再在画面上取近端与远端各一点。";
    const h = depthHints(state.candidate);
    if (!h) return "深度变化太小，选不出远近区间。";
    if (state.near == null || state.far == null) {
      return `深度可区分（近≈${h.near.toFixed(2)} / 远≈${h.far.toFixed(2)}），请取两点。`;
    }
    return `已取近 ${state.band.high.toFixed(2)} / 远 ${state.band.low.toFixed(2)}。`;
  }

  /** 取消：清候选与取点，让服务侧旧 seen 失效（只结算局部深度用途的原代次）。 */
  async function cancel() {
    ++generation;
    state.busy = false;
    state.candidate = null;
    state.near = null;
    state.far = null;
    state.band = null;
    pendingPick = null;
    state.reason = "";
    const requestId = state.requestId;
    state.requestId = null;
    refresh?.();
    const request = invoke("prod_depth_band_cancel", {
      req: { activation: activation(), requestId },
    }).catch(() => {});
    pendingCancel = request;
    await request;
    if (pendingCancel === request) pendingCancel = null;
  }

  async function estimate() {
    if (state.busy) return null;
    const id = ++generation;
    const photo = activation();
    state.busy = true;
    state.candidate = null;
    state.band = null;
    pendingPick = null;
    state.reason = "";
    status?.("正在本机估计深度…");
    refresh?.();
    try {
      if (pendingCancel) await pendingCancel;
      if (!current(id, photo)) return null;
      const result = await invoke("prod_depth_band_estimate", { req: { activation: photo } });
      if (!current(id, photo)) return null;
      if (result?.status === "cancelled" || result?.status === "stale") {
        // 已取消或被更新请求/版本取代：旧回执不呈现、不报旧错误。
        state.candidate = null;
        return null;
      }
      if (result?.reason || !result?.key) {
        state.candidate = null;
        state.reason = `估计失败：${result?.reason || "depth.unavailable"}`;
      } else {
        state.candidate = result;
        state.candidateActivation = photo;
        state.requestId = result.request_id ?? null;
        state.near = null;
        state.far = null;
      }
      status?.(hint());
      return state.candidate;
    } catch (error) {
      if (!current(id, photo)) return null;
      state.candidate = null;
      state.reason = error?.message ?? String(error);
      status?.(hint());
      return null;
    } finally {
      if (id === generation) {
        state.busy = false;
        refresh?.();
      }
    }
  }

  /**
   * 画布落点：x/y 为方向校正 S 的归一化坐标，先从所见候选采样相对逆深度，
   * 再按「近端→远端」顺序记录；第三次从近端重来。采样失败不动取点。
   */
  async function pick(x, y) {
    if (!currentCandidate() || state.busy || pendingPick || !Number.isFinite(x) || !Number.isFinite(y)) return false;
    const id = generation;
    const photo = activation();
    const key = state.candidate.key;
    const pick = Symbol();
    pendingPick = pick;
    let depth;
    try {
      const out = await invoke("prod_depth_sample_point", {
        req: { x, y, seen: key },
      });
      depth = out?.depth;
    } catch (error) {
      if (!current(id, photo) || state.candidate?.key !== key) return false;
      state.reason = error?.message ?? String(error);
      status?.(hint());
      refresh?.();
      return false;
    } finally {
      if (pendingPick === pick) pendingPick = null;
    }
    if (!current(id, photo) || state.candidate?.key !== key) return false;
    if (typeof depth !== "number" || !Number.isFinite(depth)) return false;
    if (state.near == null) state.near = depth;
    else if (state.far == null) state.far = depth;
    else { state.near = depth; state.far = null; } // 第三次从近端重新取
    state.band = state.far == null ? null : depthBandFromPick(state.near, state.far);
    state.reason = "";
    status?.(hint());
    refresh?.();
    return true;
  }

  /** 当前规则（近/远两次取点齐全时），供 UI 预览是否可用。 */
  function rule() {
    return currentCandidate() ? state.band : null;
  }

  function setRuleValue(key, value) {
    if (!rule() || state.busy || !Number.isFinite(value)) return;
    const soft = key === "soft_low" || key === "soft_high";
    if ((!soft && key !== "low" && key !== "high")
        || value < 0 || value > (soft ? DEPTH_RANGE.softMax : DEPTH_RANGE.max)) return;
    // Keep the low and high soft edges attached to their respective endpoints.
    if ((key === "low" && value > state.band.high) || (key === "high" && value < state.band.low)) return;
    state.band = { ...state.band, [key]: value };
    state.reason = "";
    refresh?.();
  }

  function restore(rule) {
    if (!currentCandidate() || state.busy || !depthBandUsable(rule) || rule.low > rule.high) return false;
    const { low, high, soft_low, soft_high } = rule;
    state.band = { low, high, soft_low, soft_high };
    state.near = high;
    state.far = low;
    state.reason = "";
    refresh?.();
    return true;
  }

  async function confirm() {
    const r = rule();
    if (state.busy || !r || !depthBandUsable(r) || !state.candidate?.key) return null;
    const id = generation;
    const photo = activation();
    state.busy = true;
    refresh?.();
    try {
      const confirmed = await invoke("prod_auto_depth_range", {
        req: depthRangeRequest(r, state.candidate.key),
      });
      if (!current(id, photo)) return null;
      state.candidate = null;
      state.near = null;
      state.far = null;
      state.band = null;
      return confirmed;
    } catch (error) {
      if (!current(id, photo)) return null;
      state.reason = error?.message ?? String(error);
      status?.(hint());
      return null;
    } finally {
      if (id === generation) {
        state.busy = false;
        refresh?.();
      }
    }
  }

  return { state, estimate, pick, rule, setRuleValue, restore, confirm, cancel, hint };
}
