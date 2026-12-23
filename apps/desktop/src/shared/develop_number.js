// V3-04/3.1：显影旋钮的数值精确输入（0–100 整数强度）解析与校验。
//
// 显影四项基础旋钮与暗角/紫边都是 0–100 的整数强度，与全局滑杆的 EV/offset 口径不同，
// 因此单独一份纯逻辑。只解析与判定，越界/非法返回原因，绝不替用户夹取（design 口径）。
// 纯函数、无 DOM 依赖，便于单测。

export function parseDevelopNumber(text) {
  const raw = String(text ?? "").trim();
  if (!/^[+-]?\d+$/.test(raw)) return null; // 仅整数
  return Number(raw);
}

/**
 * @returns {{ ok: boolean, value: number|null, message: string }}
 */
export function validateDevelopNumber(text) {
  const value = parseDevelopNumber(text);
  if (value === null) {
    return { ok: false, value: null, message: "请输入 0–100 的整数" };
  }
  if (value < 0 || value > 100) {
    return { ok: false, value: null, message: "超出范围 0…100" };
  }
  return { ok: true, value, message: "" };
}
