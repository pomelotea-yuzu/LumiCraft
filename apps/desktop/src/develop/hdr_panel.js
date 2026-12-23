// V3-19 · HDR 高光的纯逻辑：从候选文档读冻结解释与高光意图，生成补丁值。
// 与 Rust hdr.rs 同口径：EV 用百分之一整数刻度（150 → +1.5），范围 [−200, 200]。
// 输入解释、版本、受阻状态都不由前端提交——只提交高光 EV 与开关，服务层从冻结段继承。

export const HDR_EV_MIN = -200;
export const HDR_EV_MAX = 200;
export const HDR_EV_STEP = 5;
export const HDR_EV_SCALE = 100;
export const HDR_EV_DEFAULT = 0;

/** 文档是否为 HDR 版本（带冻结 HDR 段）。非 HDR 源没有滑杆入口。 */
export function isHdrDocument(document) {
  return Boolean(document?.hdr);
}

/** 冻结的输入解释标签（只读展示，不提交）。 */
export function inputLabel(document) {
  const input = document?.hdr?.input;
  if (!input) return "未知";
  const names = { pq_master: "PQ 主项", iso_gain_map: "ISO 增益图", apple_gain_map: "Apple 增益图" };
  return names[input.branch] ?? String(input.branch);
}

/** 输入解释是否失联（失联时高光控件禁用）。 */
export function isBlocked(document) {
  return Boolean(document?.hdr?.blocked);
}

/** 当前高光 EV 的百分之一整数值；无段/停用返回 0。 */
export function highlightCentiEv(document) {
  const seg = document?.hdr;
  if (!seg || seg.enabled === false) return 0;
  const ev = Number(seg.highlight_ev);
  if (!Number.isFinite(ev)) return 0;
  return Math.round(ev * HDR_EV_SCALE);
}

/** 高光段是否启用。 */
export function isHighlightEnabled(document) {
  return document?.hdr?.enabled !== false;
}

/** 把滑杆整数值夹到合法范围；非有限数回默认。 */
export function clampCentiEv(value) {
  const n = Number(value);
  if (!Number.isFinite(n)) return HDR_EV_DEFAULT;
  return Math.min(HDR_EV_MAX, Math.max(HDR_EV_MIN, Math.round(n)));
}

/** 百分之一整数 → 显示串（+1.5 EV / 0.0 EV）。 */
export function formatEv(centiEv) {
  const ev = clampCentiEv(centiEv) / HDR_EV_SCALE;
  const sign = ev > 0 ? "+" : "";
  return `${sign}${ev.toFixed(1)} EV`;
}

/** 生成高光补丁请求（PatchReq 口径）。`reset` 走 EV=0。 */
export function highlightPatch(centiEv, enabled = true) {
  return {
    kind: "hdr",
    highlightEv: clampCentiEv(centiEv),
    enabled: enabled !== false,
  };
}

/** 复位补丁：EV 归零、段保持启用。 */
export function resetPatch() {
  return highlightPatch(HDR_EV_DEFAULT, true);
}
