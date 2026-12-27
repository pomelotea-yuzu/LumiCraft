// V3-03/1.3：全局滑杆数值输入的解析/钳制/格式化（纯函数，可单测）。
//
// 口径与 panel.js::formatValue 一一对应：
//   ev      —— 直接输入 EV 数值（-5.00…+5.00），内部值就是 EV；
//   offset  —— 显示百分刻度（-100…100），内部值是显示值/100（-1…1）；
//   percent —— 内部为千分数（1000=100%），显示为百分比（100）；
//   degree  —— 内部为 0.1°（10=1°），显示为角度（1.0）；
//   raw     —— 显示与内部同为整数（透视、位移等）。
// V4-08/1.1：显示换算只在前端边界完成，成像单位与已发布 key 沿用内部值。
// 只解析与判定，**不替用户提交**：越界/非法返回原因，由调用方就地标明范围。

function unitOf(item) {
  const unit = item?.unit;
  return unit === "ev" || unit === "percent" || unit === "degree" || unit === "raw" || unit === "float"
    ? unit : "offset";
}

/** 单位后缀（读数旁单独显示，不进入数值文本）。 */
export function unitLabel(item) {
  switch (unitOf(item)) {
    case "ev": return "EV";
    case "percent": return "%";
    case "degree": return "°";
    default: return "";
  }
}

/** 内部值 → 显示文本（与 panel.js::formatValue 同口径）。 */
export function formatForInput(item, value) {
  const v = Number.isFinite(value) ? value : (Number(item.default) || 0);
  switch (unitOf(item)) {
    case "ev": return v.toFixed(2);
    case "percent": return String(Math.round(v) / 10);
    case "degree": return (Math.round(v) / 10).toFixed(1);
    case "raw": return String(Math.round(v));
    case "float": return String(Math.round(v * 1000) / 1000);
    default: return String(Math.round(v * 100));
  }
}

/** 显示文本 → 内部值；非法返回 null（调用方据此标明范围，不提交）。 */
export function parseInput(item, text) {
  const raw = String(text ?? "").trim().replace(/^＋/, "+").replace(/^−/, "-");
  if (!raw) return null;
  const unit = unitOf(item);
  let cleaned = raw;
  if (unit === "percent") cleaned = cleaned.replace(/[%％]$/, "");
  if (unit === "degree") cleaned = cleaned.replace(/[°度]$/, "");
  const n = Number(cleaned);
  if (!Number.isFinite(n)) return null;
  switch (unit) {
    case "ev": return n;
    case "percent": return Math.round(n * 10);
    case "degree": return Math.round(n * 10);
    case "raw": return Math.round(n);
    case "float": return n;
    default: return n / 100;
  }
}

export function rangeText(item) {
  switch (unitOf(item)) {
    case "ev": return `${Number(item.min).toFixed(2)}…${Number(item.max).toFixed(2)} EV`;
    case "percent":
      return `${Number(item.min) / 10}…${Number(item.max) / 10} %`;
    case "degree":
      return `${(Number(item.min) / 10).toFixed(1)}…${(Number(item.max) / 10).toFixed(1)} °`;
    case "raw": return `${Number(item.min)}…${Number(item.max)}`;
    case "float":
      return `${Math.round(Number(item.min) * 1000) / 1000}…${Math.round(Number(item.max) * 1000) / 1000}`;
    default:
      return `${Math.round(Number(item.min) * 100)}…${Math.round(Number(item.max) * 100)}`;
  }
}

/**
 * 校验输入：返回 { ok, value, message }。
 * 越界时 ok=false 且 message 含可见范围，绝不返回被夹住的值——design「不替用户提交」。
 */
export function validateInput(item, text) {
  const value = parseInput(item, text);
  const shown = rangeText(item);
  if (value === null) {
    return { ok: false, value: null, message: `请输入数字，范围 ${shown}` };
  }
  const unit = unitOf(item);
  const tolerance = unit === "ev" || unit === "offset" || unit === "float" ? 1e-6 : 0;
  if (value < Number(item.min) - tolerance || value > Number(item.max) + tolerance) {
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
  if (!editing) return formatForInput(item, value);
  const unit = unitOf(item);
  if (unit === "percent" || unit === "degree") return String(value / 10);
  return String(value);
}
