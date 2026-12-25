// V3-04 · 显影面板纯逻辑：把打开回执的 developInfo + 当前文档段，映射成控件规格与请求体。
// 这里只做纯数据变换，不碰 DOM、不调用服务；DOM 挂载与命令调用在 production.js。
// 能力按回执逐文件决定，前端不按扩展名猜；受限项给稳定说明，不给"能拖却无效"的滑杆。

/** 四项基础旋钮的 key / 中文名 / 回执能力字段 / 初值字段。 */
const KNOBS = [
  { key: "highlightRecovery", label: "高光恢复", supported: "highlightRecoverySupported", default: "highlightRecoveryDefault" },
  { key: "luminanceDenoise", label: "亮度降噪", supported: "luminanceDenoiseSupported", default: "luminanceDenoiseDefault" },
  { key: "colorDenoise", label: "彩色降噪", supported: "colorDenoiseSupported", default: "colorDenoiseDefault" },
  { key: "sharpen", label: "基础锐化", supported: "sharpenSupported", default: "sharpenDefault" },
];

// 存档文档是 core serde 的 snake_case；线上/测试夹具可能已是 camelCase，两边都认。
const OVERRIDE_FIELDS = {
  highlightRecovery: "highlight_recovery",
  luminanceDenoise: "luminance_denoise",
  colorDenoise: "color_denoise",
  sharpen: "sharpen",
};
const LENS_FIELDS = {
  distortionCorrection: "distortion_correction",
  lateralCa: "lateral_ca",
  vignette: "vignette",
  defringe: "defringe",
};

function wireField(record, camel, snake) {
  if (!record || typeof record !== "object") return undefined;
  if (record[camel] !== undefined) return record[camel];
  return record[snake];
}

/** 镜头/暗角/紫边三项：初值恒关/零，能力由 lensCorrectionSupported 与手动项决定。 */
const LENS_ITEMS = [
  { key: "distortionCorrection", label: "畸变校正" },
  { key: "lateralCa", label: "横向色差" },
  { key: "vignette", label: "暗角提亮" },
  { key: "defringe", label: "去紫边" },
];

/**
 * 从打开回执构建显影面板规格。
 * 返回 { decoder, wbBasis, wbText, neutralTemperatureK, knobs, lens, style }。
 * 每项 knob: { key, label, supported, initial }；lens 项: { key, label, initial }。
 * style 恒为 "无"（本 Change 不引入创意风格）。
 */
export function buildDevelopSpec(developInfo, document) {
  if (!developInfo) {
    return null;
  }
  const seg = document?.raw_develop ?? document?.rawDevelop ?? null;
  const override = (key) => wireField(seg?.overrides, key, OVERRIDE_FIELDS[key]) ?? null;
  const lensValue = (key) => wireField(seg?.lens, key, LENS_FIELDS[key]) ?? null;

  const knobs = KNOBS.map((k) => ({
    key: k.key,
    label: k.label,
    supported: developInfo[k.supported] !== false,
    // 用户覆盖优先；否则显示本片初值（能力不支持时初值仍展示，但控件禁用）。
    initial: override(k.key) ?? developInfo[k.default] ?? (k.key === "highlightRecovery" ? false : 0),
  }));
  const lens = LENS_ITEMS.map((item) => ({
    key: item.key,
    label: item.label,
    supported: lensSupported(item.key, developInfo),
    initial: lensValue(item.key) ?? (isBoolItem(item.key) ? false : 0),
  }));

  return {
    decoder: developInfo.decoder ?? "",
    wbBasis: developInfo.wbBasis ?? "estimated",
    wbText: developInfo.wbBasis === "as_shot" ? "拍摄值" : "估算值",
    neutralTemperatureK: developInfo.neutralTemperatureK ?? 0,
    knobs,
    lens,
    style: "无",
  };
}

function isBoolItem(key) {
  return key === "distortionCorrection" || key === "lateralCa";
}

/**
 * 镜头项是否可独立调节：
 * - 畸变：回执 lensCorrectionSupported 为真才给控件（系统校正，已真接后端）；
 * - 横向色差：无可靠分通道位移数据且未实现独立重采样，恒不可用——按 design 不声称
 *   完成了没有依据的校正（给稳定说明，而不是一个能拖却无效的开关）；
 * - 暗角/紫边：LumiCraft 自研算子，恒可调（不依赖 Apple）。
 */
export function lensSupported(key, developInfo) {
  if (key === "vignette" || key === "defringe") return true;
  if (key === "lateralCa") return false;
  return developInfo?.lensCorrectionSupported === true;
}

/** 受限项的稳定说明（前端据此显示原因，而不是藏一个无效滑杆）。 */
export function limitationText(key, developInfo) {
  if (key === "highlightRecovery" && developInfo?.highlightRecoverySupported === false) {
    return "当前解码器不支持单独控制高光恢复";
  }
  if (key === "luminanceDenoise" && developInfo?.luminanceDenoiseSupported === false) {
    return "当前解码器不允许单独调节亮度降噪";
  }
  if (key === "colorDenoise" && developInfo?.colorDenoiseSupported === false) {
    return "当前解码器不允许单独调节彩色降噪";
  }
  if (key === "sharpen" && developInfo?.sharpenSupported === false) {
    return "当前解码器不允许单独调节基础锐化";
  }
  if (key === "lateralCa") {
    return "缺少可靠的分通道色差数据，未启用自动校正";
  }
  if (key === "distortionCorrection" && developInfo?.lensCorrectionSupported !== true) {
    return "缺少可靠的镜头校正数据，此项不可用";
  }
  return null;
}

/**
 * 从当前控件值构建 prod_set_raw_develop 请求体。
 * values: { highlightRecovery, luminanceDenoise, colorDenoise, sharpen,
 *           distortionCorrection, lateralCa, vignette, defringe }
 * 每项 null/缺省 = 继承本版初值；显式 0/false = 关闭。
 */
export function developRequest(values, activation) {
  const pick = (k) => (values?.[k] === undefined ? null : values[k]);
  return {
    highlightRecovery: pick("highlightRecovery"),
    luminanceDenoise: pick("luminanceDenoise"),
    colorDenoise: pick("colorDenoise"),
    sharpen: pick("sharpen"),
    distortionCorrection: pick("distortionCorrection"),
    lateralCa: pick("lateralCa"),
    vignette: pick("vignette"),
    defringe: pick("defringe"),
    ...(activation === undefined || activation === null ? {} : { activation }),
  };
}

/** 从当前段反向构造控件值（用于重开/切版后回填），与 developRequest 互逆。 */
export function developValues(document) {
  const seg = document?.raw_develop ?? document?.rawDevelop;
  if (!seg) {
    return {};
  }
  const out = {};
  for (const k of ["highlightRecovery", "luminanceDenoise", "colorDenoise", "sharpen"]) {
    const value = wireField(seg.overrides, k, OVERRIDE_FIELDS[k]);
    if (value !== undefined && value !== null) out[k] = value;
  }
  for (const k of ["distortionCorrection", "lateralCa", "vignette", "defringe"]) {
    const value = wireField(seg.lens, k, LENS_FIELDS[k]);
    if (value !== undefined && value !== null) out[k] = value;
  }
  return out;
}
