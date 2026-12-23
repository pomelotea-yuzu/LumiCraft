// V3-03/1.3：全局滑杆数值输入的解析/钳制/格式化（纯函数，可单测）。
//
// 口径与 panel.js::formatValue 一一对应：
//   ev     —— 直接输入 EV 数值（-5.00…+5.00），内部值就是 EV；
//   offset —— 显示百分刻度（-100…100），内部值是显示值/100（-1…1）。
// 只解析与判定，**不替用户提交**：越界/非法返回原因，由调用方就地标明范围。

/** 内部值 → 显示文本（与 panel.js::formatValue 同口径）。 */
export function formatForInput(item, value) {
  const v = Number.isFinite(value) ? value : (Number(item.default) || 0);
  return item.unit === "ev" ? v.toFixed(2) : String(Math.round(v * 100));
}

/** 显示文本 → 内部值；非法返回 null（调用方据此标明范围，不提交）。 */
export function parseInput(item, text) {
  const raw = String(text ?? "").trim().replace(/^＋/, "+").replace(/^−/, "-");
  if (!raw) return null;
  const n = Number(raw);
  if (!Number.isFinite(n)) return null;
  return item.unit === "ev" ? n : n / 100;
}

/**
 * 校验输入：返回 { ok, value, message }。
 * 越界时 ok=false 且 message 含可见范围，绝不返回被夹住的值——design「不替用户提交」。
 */
export function validateInput(item, text) {
  const value = parseInput(item, text);
  const shown = item.unit === "ev"
    ? `${Number(item.min).toFixed(2)}…${Number(item.max).toFixed(2)}`
    : `${Math.round(Number(item.min) * 100)}…${Math.round(Number(item.max) * 100)}`;
  if (value === null) {
    return { ok: false, value: null, message: `请输入数字，范围 ${shown}` };
  }
  if (value < Number(item.min) - 1e-6 || value > Number(item.max) + 1e-6) {
    return { ok: false, value: null, message: `超出范围 ${shown}` };
  }
  return { ok: true, value, message: "" };
}

/** 方向键微调：上/右加一步、下/左减一步，钳在规格范围内。 */
export function stepValue(item, current, direction) {
  const step = Number.isFinite(Number(item.step)) && Number(item.step) > 0 ? Number(item.step) : 1;
  const base = Number.isFinite(current) ? current : (Number(item.default) || 0);
  const next = base + Math.sign(direction) * step;
  return Math.max(Number(item.min), Math.min(Number(item.max), next));
}

/**
 * 显示精度取舍：聚焦/编辑时保留原值文本（避免读数舍入损失），
 * 失焦且未编辑时按规格格式化。返回应当写进输入框的文本。
 */
export function displayText(item, value, editing) {
  return editing ? String(value) : formatForInput(item, value);
}
