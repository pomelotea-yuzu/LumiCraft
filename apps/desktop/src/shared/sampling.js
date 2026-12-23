// V3-08 · 画面取样的纯逻辑：请求序号守卫、取样值换算与标记状态。
// 取样只产生"查看状态"，不写历史；采用候选由调用方另发一次确认补丁。
// 与 Rust curve/mix 同口径：曲线横轴是 sRGB 编码值，分色中心是 0..360 色相度。

export const CURVE_TICKS = 4096;
const CHROMA_EPSILON = 1e-3;

/** sRGB 线性→编码（成片像素本就是编码值，这里给从工作图取值时用）。 */
export function srgbEncode(linear) {
  const v = Number.isFinite(linear) ? linear : 0;
  if (v < 0) return -srgbEncode(-v);
  if (v <= 0.0031308) return v * 12.92;
  return 1.055 * Math.pow(v, 1 / 2.4) - 0.055;
}

/** 亮度 Y（Rec.709）。 */
export function luma(rgb) {
  return 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
}

/** RGB(0..1 编码值) → 曲线横坐标刻度（0..4096）。明度用 Y 的码值。 */
export function curveTick(rgb, channel = "luma") {
  let code;
  if (channel === "luma") {
    code = luma(rgb);
  } else if (channel === "red") code = rgb[0];
  else if (channel === "green") code = rgb[1];
  else if (channel === "blue") code = rgb[2];
  else code = luma(rgb);
  const clamped = Math.max(0, Math.min(1, Number.isFinite(code) ? code : 0));
  return Math.round(clamped * CURVE_TICKS);
}

/** RGB(0..1 编码值) → HSL 色相（0..360）。色度不足返回 null（灰色不可定分色）。 */
export function hueOf(rgb) {
  const [r, g, b] = rgb.map((v) => (Number.isFinite(v) ? Math.max(0, Math.min(1, v)) : 0));
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const chroma = max - min;
  if (chroma <= CHROMA_EPSILON) return null;
  let sector;
  if (r >= g && r >= b) sector = (g - b) / chroma;
  else if (g >= b) sector = (b - r) / chroma + 2;
  else sector = (r - g) / chroma + 4;
  return ((sector * 60) % 360 + 360) % 360;
}

/** 半透明/全透明不可取样（构图空白与透明边缘）。 */
export function isSampleable(alpha, minAlpha = 0.02) {
  return Number.isFinite(alpha) && alpha >= minAlpha;
}

/**
 * 请求序号守卫：同一帧多次点击/开关覆盖时，只有最新序号的结果可归属。
 * 切图/切版本/切对照/编辑或视图变化时调用 reset 作废所有在途请求。
 */
export function createSampleGuard() {
  let generation = 0;
  let latest = 0;
  return {
    /** 发起一次取样，返回递增序号。 */
    request() {
      return ++latest;
    },
    /** 结果是否仍属于当前最新请求与当前画面代次。 */
    isCurrent(seq, atGeneration = generation) {
      return seq === latest && atGeneration === generation;
    },
    /** 画面/编辑身份变化：作废旧请求。 */
    reset() {
      generation += 1;
      latest = generation * 1_000_000;
      return generation;
    },
    generation: () => generation,
  };
}

/**
 * 分色候选：中心色相 + 半宽 + 软过渡。采用时整组一次确认；取消丢弃。
 * clamp 与 Rust CustomSplit 的范围一致。
 */
export function splitCandidate(hue, { width = 30, softness = 20 } = {}) {
  const center = Math.round(((hue % 360) + 360) % 360);
  return {
    center_hue_deg: center,
    width_deg: Math.max(0, Math.min(180, Math.round(width))),
    softness_deg: Math.max(0, Math.min(180, Math.round(softness))),
  };
}

/** 色相环最短距离，供影响范围覆盖层判断某像素是否落在该分色范围内。 */
export function hueDistance(a, b) {
  const d = (((a - b) % 360) + 360) % 360;
  return Math.min(d, 360 - d);
}

/** 某色相在自定义范围内的权重：内圈满效，软过渡平滑衰减，圈外为零。 */
export function splitWeight(hue, candidate) {
  const distance = hueDistance(hue, candidate.center_hue_deg);
  const width = candidate.width_deg ?? 0;
  const softness = candidate.softness_deg ?? 0;
  if (distance <= width) return 1;
  if (softness <= 0 || distance >= width + softness) return 0;
  const t = (distance - width) / softness;
  return 1 - t * t * (3 - 2 * t);
}
