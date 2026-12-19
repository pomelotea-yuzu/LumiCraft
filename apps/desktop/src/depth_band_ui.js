// V3-14/2.4 · 深度区间控件的纯逻辑：与 core DepthBandRule 同口径。
// 只做规则构造、合法性校验与远近取点的方向映射，不缓存像素、不自行计算覆盖。

/** 与 core auto_select.rs::DEPTH_MIN_SPREAD 一致。 */
export const DEPTH_MIN_SPREAD = 0.02;

/** 端点与软过渡的滑杆值域（相对逆深度 1=近 / 0=远）。 */
export const DEPTH_RANGE = Object.freeze({ min: 0, max: 1, step: 0.01, softMax: 0.5 });

/**
 * 规则是否可用：端点有限且在 [0,1]、跨度足够、软过渡非负。
 * 与 core DepthBandRule::is_usable 同口径（顺序无关）。
 */
export function depthBandUsable(rule) {
  const { low, high, soft_low: softLow, soft_high: softHigh } = rule ?? {};
  const finite = [low, high, softLow, softHigh].every((v) => typeof v === "number" && Number.isFinite(v));
  if (!finite) return false;
  if (low < DEPTH_RANGE.min || low > DEPTH_RANGE.max) return false;
  if (high < DEPTH_RANGE.min || high > DEPTH_RANGE.max) return false;
  if (softLow < 0 || softHigh < 0) return false;
  return Math.abs(high - low) >= DEPTH_MIN_SPREAD;
}

/**
 * 由画面上「近端 / 远端」两次取点的逆深度值构造规则。
 * 逆深度 1=近、0=远，方向无关：自动把较大的值作为 low 端传给服务，
 * 但保留 orientation 供 UI 展示（near→far 或 far→near）。
 * soft 为两端软过渡半径，非有限时按 0 处理。
 */
export function depthBandFromPick(nearDepth, farDepth, soft = 0.05) {
  if (![nearDepth, farDepth].every((v) => typeof v === "number" && Number.isFinite(v))) return null;
  const lo = Math.min(nearDepth, farDepth);
  const hi = Math.max(nearDepth, farDepth);
  const s = Number.isFinite(soft) && soft >= 0 ? soft : 0;
  return {
    low: lo,
    high: hi,
    soft_low: s,
    soft_high: s,
    orientation: nearDepth >= farDepth ? "near-to-far" : "far-to-near",
  };
}

/** 从深度请求的 P02/P98 推出可显示的远近参考范围；无效时返回 null。 */
export function depthHints(request) {
  const p02 = request?.p02;
  const p98 = request?.p98;
  if (![p02, p98].every((v) => typeof v === "number" && Number.isFinite(v))) return null;
  const lo = Math.min(p02, p98);
  const hi = Math.max(p02, p98);
  if (Math.abs(hi - lo) < DEPTH_MIN_SPREAD) return null;
  return { near: hi, far: lo, distinguishable: true };
}

/** 构造发给 prod_auto_depth_range 的请求体（seen 为所见候选 key）。 */
export function depthRangeRequest(rule, seen) {
  return {
    low: rule.low,
    high: rule.high,
    softLow: rule.soft_low,
    softHigh: rule.soft_high,
    seen,
  };
}
