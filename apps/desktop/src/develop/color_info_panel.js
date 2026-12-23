// V3-03/3.1：「文件与色彩」详情渲染 + 无声明 JPEG 的输入配置请求（纯函数，便于单测）。
// 只格式化后端 colorInfo 回执与构造补丁请求，不碰 DOM 生命周期；那部分由 production.js 编排。

const ROWS = [
  ["源格式", "container"],
  ["位深", "bitDepth"],
  ["动态范围", "dynamicRange"],
  ["文件声明", "declared"],
  ["实际解释", "effective"],
  ["工作空间", "workingSpace"],
];

/** 把 colorInfo 回执渲染成稳定的「标签：值」行；缺字段显示"未知"，不臆造。 */
export function colorInfoRows(info) {
  if (!info || typeof info !== "object") return [];
  return ROWS.map(([label, key]) => {
    const value = info[key];
    const shown = value === undefined || value === null || value === "" ? "未知" : String(value);
    return { label, value: shown };
  });
}

/** 该源是否可为手动指定输入配置：仅无有效 ICC 的普通图（后端 profile_override_applies 同口径）。 */
export function canChooseInputProfile(info, sourceKind) {
  if (!info || sourceKind === "raw") return false;
  const declared = String(info.declared || "");
  return declared === "无声明（假定 sRGB）" || declared === "EXIF 声明 sRGB";
}

/**
 * 输入配置补丁请求（交给 prod_gesture_apply / prod_gesture_apply_intent 的 PatchReq）。
 * value 为 null / "auto" 表示恢复自动，与后端 to_patch 对齐。
 */
export function inputProfilePatch(value) {
  if (value === null || value === undefined || value === "auto") {
    return { kind: "inputProfile", profile: "auto" };
  }
  if (value !== "srgb" && value !== "p3") return null;
  return { kind: "inputProfile", profile: value };
}
