// V3-14/2.4 · 深度区间选择控制器：持有所见深度候选与近/远两次取点，确认时只发规则+key。
// 所有规则合法性由 depth_band_ui 纯函数判定；本模块不缓存像素、不自行算覆盖。

import { depthBandFromPick, depthBandUsable, depthHints, depthRangeRequest } from "./depth_band_ui.js";

export function createDepthBandController({ invoke, activation, status, refresh }) {
  const state = { candidate: null, near: null, far: null, busy: false, reason: "" };

  function hint() {
    if (state.reason) return state.reason;
    if (!state.candidate) return "先估计深度，再在画面上取近端与远端各一点。";
    const h = depthHints(state.candidate);
    if (!h) return "深度变化太小，选不出远近区间。";
    if (state.near == null || state.far == null) {
      return `深度可区分（近≈${h.near.toFixed(2)} / 远≈${h.far.toFixed(2)}），请取两点。`;
    }
    return `已取近 ${state.near.toFixed(2)} / 远 ${state.far.toFixed(2)}。`;
  }

  /** 取消：清候选与取点，让服务侧旧 seen 失效。 */
  async function cancel() {
    state.candidate = null;
    state.near = null;
    state.far = null;
    state.reason = "";
    try {
      await invoke("prod_lens_cancel");
    } catch { /* 本地已放弃，后端失败不影响 UI */ }
    refresh?.();
  }

  async function estimate() {
    if (state.busy) return null;
    state.busy = true;
    state.reason = "";
    status?.("正在本机估计深度…");
    try {
      const result = await invoke("prod_lens_estimate", { req: { activation: activation() } });
      if (result?.reason || !result?.key) {
        state.candidate = null;
        state.reason = `估计失败：${result?.reason || "depth.unavailable"}`;
      } else {
        state.candidate = result;
        state.near = null;
        state.far = null;
      }
      status?.(hint());
      return state.candidate;
    } catch (error) {
      state.candidate = null;
      state.reason = error?.message ?? String(error);
      status?.(hint());
      return null;
    } finally {
      state.busy = false;
      refresh?.();
    }
  }

  /**
   * 画布落点：x/y 为方向校正 S 的归一化坐标，先从所见候选采样相对逆深度，
   * 再按「近端→远端」顺序记录；第三次从近端重来。采样失败不动取点。
   */
  async function pick(x, y) {
    if (!state.candidate?.key || typeof x !== "number" || typeof y !== "number") return false;
    let depth;
    try {
      const out = await invoke("prod_depth_sample_point", {
        req: { x, y, seen: state.candidate.key },
      });
      depth = out?.depth;
    } catch (error) {
      state.reason = error?.message ?? String(error);
      status?.(hint());
      refresh?.();
      return false;
    }
    if (typeof depth !== "number" || !Number.isFinite(depth)) return false;
    if (state.near == null) state.near = depth;
    else if (state.far == null) state.far = depth;
    else { state.near = depth; state.far = null; } // 第三次从近端重新取
    status?.(hint());
    refresh?.();
    return true;
  }

  /** 当前规则（近/远两次取点齐全时），供 UI 预览是否可用。 */
  function rule() {
    if (state.near == null || state.far == null) return null;
    return depthBandFromPick(state.near, state.far, 0.05);
  }

  async function confirm() {
    const r = rule();
    if (!r || !depthBandUsable(r) || !state.candidate?.key) return null;
    state.busy = true;
    try {
      const confirmed = await invoke("prod_auto_depth_range", {
        req: depthRangeRequest(r, state.candidate.key),
      });
      status?.("已应用深度区间范围。");
      return confirmed;
    } catch (error) {
      state.reason = error?.message ?? String(error);
      status?.(hint());
      return null;
    } finally {
      state.busy = false;
      refresh?.();
    }
  }

  return { state, estimate, pick, rule, confirm, cancel, hint };
}
