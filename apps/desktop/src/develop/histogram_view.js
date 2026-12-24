// V3-08 · 直方图与黑白端点提示的绘制。纯函数部分可单测；draw 只碰传入的 canvas。
// 口径固定（设计 §3）：工作图 sRGB SDR 参考、alpha 加权、端外单列。

/** 把箱值归一到 0..1（按最大箱，忽略端外），供绘制高度。 */
export function normalizedBins(stats, channel = "luma") {
  const bins = stats?.[channel]?.bins ?? [];
  let peak = 0;
  for (const value of bins) peak = Math.max(peak, value);
  if (peak <= 0) return bins.map(() => 0);
  return bins.map((value) => value / peak);
}

/** 是否有有效样本；无样本时显示"无有效样本"。 */
export function hasSamples(stats) {
  return Boolean(stats && stats.sample_weight > 0);
}

/**
 * 绘制亮度与 RGB 叠加直方图。colors 用半透明叠加，先亮度后 RGB。
 * 端外（below/above）在两侧画实心窄条区分。
 */
export function drawHistogram(canvas, stats, { dark = false, endpoints = true } = {}) {
  const ctx = canvas?.getContext?.("2d");
  if (!ctx) return;
  const width = canvas.width;
  const height = canvas.height;
  ctx.clearRect(0, 0, width, height);
  if (!hasSamples(stats)) {
    ctx.fillStyle = dark ? "#b2b2b2" : "#585858";
    ctx.font = "22px sans-serif";
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.fillText("无有效样本", width / 2, height / 2);
    return;
  }
  const luma = normalizedBins(stats, "luma");
  const red = normalizedBins(stats, "red");
  const green = normalizedBins(stats, "green");
  const blue = normalizedBins(stats, "blue");
  const barWidth = width / Math.max(luma.length, 1);

  ctx.fillStyle = dark ? "rgba(255,255,255,0.12)" : "rgba(0,0,0,0.12)";
  for (const fraction of [0.25, 0.5, 0.75]) {
    ctx.fillRect(Math.round(width * fraction), 0, 1, height);
  }
  // 柱高采用平方根刻度，让强峰旁边的弱分布也可读。
  ctx.fillStyle = dark ? "rgba(232,232,232,0.3)" : "rgba(55,55,55,0.36)";
  luma.forEach((value, i) => {
    const h = Math.sqrt(value) * height;
    ctx.fillRect(i * barWidth, height - h, Math.ceil(barWidth), h);
  });
  // RGB 三通道叠加。
  const layers = [
    { bins: red, color: "rgba(230,70,70,0.45)" },
    { bins: green, color: "rgba(70,200,90,0.45)" },
    { bins: blue, color: "rgba(70,120,230,0.45)" },
  ];
  for (const layer of layers) {
    ctx.fillStyle = layer.color;
    layer.bins.forEach((value, i) => {
      const h = Math.sqrt(value) * height;
      ctx.fillRect(i * barWidth, height - h, Math.ceil(barWidth), h);
    });
  }
  // 端外窄条：左=below，右=above，用醒目色区分正常箱。
  if (!endpoints) return;
  const below = stats.luma?.below ?? 0;
  const above = stats.luma?.above ?? 0;
  const marker = Math.max(2, Math.round(width * 0.008));
  if (below > 0) {
    ctx.fillStyle = "rgba(255,200,0,0.9)";
    ctx.fillRect(0, 0, marker, height);
  }
  if (above > 0) {
    ctx.fillStyle = "rgba(255,80,80,0.9)";
    ctx.fillRect(width - marker, 0, marker, height);
  }
}

/** 端点提示文本：参考白/黑的加权计数，随视口标注口径。 */
export function endpointText(stats, framingLabel = "成片取景 · 近似") {
  if (!hasSamples(stats)) return `${framingLabel} · 无有效样本`;
  const white = Math.round(stats.clipped_white ?? 0);
  const black = Math.round(stats.clipped_black ?? 0);
  return `${framingLabel} · 工作图 sRGB SDR 参考 · 超白 ${white} / 纯黑 ${black}`;
}


/**
 * V4-08/3.3：曲线背景参考分布。
 * 明度用亮度箱；单通道用对应 RGB 箱；总通道用合并的 RGB 箱（逐箱相加）。
 * 无有效样本或缺少对应箱时返回 null，曲线仍可继续操作。
 */
export function curveReferenceBins(stats, channel = "rgb") {
  if (!hasSamples(stats)) return null;
  if (channel === "luma") {
    const bins = stats?.luma?.bins;
    return Array.isArray(bins) && bins.length ? bins : null;
  }
  if (channel === "rgb") {
    const parts = ["red", "green", "blue"].map((key) => stats?.[key]?.bins);
    if (parts.some((bins) => !Array.isArray(bins) || !bins.length)) return null;
    const length = Math.max(...parts.map((bins) => bins.length));
    return Array.from({ length }, (_, index) =>
      parts.reduce((sum, bins) => sum + (Number(bins[index]) || 0), 0),
    );
  }
  const bins = stats?.[channel]?.bins;
  return Array.isArray(bins) && bins.length ? bins : null;
}
