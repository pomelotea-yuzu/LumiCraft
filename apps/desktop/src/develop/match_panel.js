// V3-20 · 参考匹配面板：渲染三项建议/不可用原因、逐项勾选与强度预览、采用。
// 只持有勾选项与分析回执；段合并走 creative_style_model.adoptMatch，确认走控制器。
// 模块导入没有 DOM/IPC 副作用，装配与事件绑定全部由页面显式调用。

export const MATCH_ITEMS = [
  { key: "luminance", label: "明暗" },
  { key: "hue", label: "色调" },
  { key: "saturation", label: "饱和度" },
];

// 把分析回执归一为逐项状态：可用项默认勾选，不可用项带原因且禁用。
export function matchRows(analysis) {
  return MATCH_ITEMS.map((item) => {
    const state = analysis?.[`${item.key}Available`] ?? "noData";
    const available = state === "available";
    return {
      key: item.key,
      label: item.label,
      available,
      checked: available,
      reason: reasonText(state),
      suggestion: analysis?.[item.key] ?? null,
    };
  });
}

function reasonText(state) {
  switch (state) {
    case "noTonalRange":
      return "缺少层次，不拉伸噪声";
    case "noHueDirection":
      return "灰阶或色相分散，不给色相建议";
    case "noSaturation":
      return "目标几乎无彩色，不放大噪声";
    case "noData":
      return "尚未分析";
    default:
      return "";
  }
}

// 从勾选状态构造 adoptMatch 的 selected 表。
export function selectionOf(rows) {
  const selected = {};
  for (const row of rows) selected[row.key] = Boolean(row.checked) && row.available;
  return selected;
}

// 是否至少有一项可用（否则禁用采用）。
export function anyAvailable(rows) {
  return rows.some((row) => row.available);
}
