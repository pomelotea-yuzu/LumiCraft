// C01 原型：两个模式共用的像素变换与区域判据。纯函数，Node 与浏览器同一份。

import { PARAM_ORDER, neutralValues } from './dials.mjs';

export const LUMA_COEFFICIENTS = [0.2126, 0.7152, 0.0722];
export const HIGHLIGHT_START = 0.65;
export const SHADOW_END = 0.35;
export const TONE_STRENGTH = 0.6;
export const TEMP_STRENGTH = 0.2;
export const CONTRAST_STRENGTH = 0.5;
export const VIBRANCE_SPAN = 0.4;
export const DIRECTION_TEST_VALUE = 30;

const clamp01 = (v) => (v < 0 ? 0 : v > 1 ? 1 : v);

// 从不可变源缓冲逐像素计算，不以上一帧累加；末端统一输出 RGBA8。
export function applyParams(src, values) {
  const data = new Uint8ClampedArray(src.data.length);
  const e = values.exposure / 100;
  const t = values.temperature / 100;
  const h = values.highlights / 100;
  const s = values.shadows / 100;
  const c = values.contrast / 100;
  const b = values.vibrance / 100;

  const exposureGain = Math.pow(2, e);
  const redTint = 1 + TEMP_STRENGTH * t;
  const blueTint = 1 - TEMP_STRENGTH * t;
  const contrastCurve = 1 + CONTRAST_STRENGTH * c;
  const vibranceGain = b;
  const shadowSpan = SHADOW_END;
  const highlightSpan = 1 - HIGHLIGHT_START;

  for (let i = 0; i < src.data.length; i += 4) {
    let r = src.data[i] / 255;
    let g = src.data[i + 1] / 255;
    let bl = src.data[i + 2] / 255;

    r *= exposureGain * redTint;
    g *= exposureGain;
    bl *= exposureGain * blueTint;

    let luma = LUMA_COEFFICIENTS[0] * r + LUMA_COEFFICIENTS[1] * g + LUMA_COEFFICIENTS[2] * bl;
    const highlightWeight = clamp01((luma - HIGHLIGHT_START) / highlightSpan);
    const shadowWeight = clamp01((SHADOW_END - luma) / shadowSpan);
    const toneGain = 1 + (highlightWeight * h + shadowWeight * s) * TONE_STRENGTH;
    r *= toneGain;
    g *= toneGain;
    bl *= toneGain;

    if (contrastCurve !== 1) {
      r = 0.5 + (r - 0.5) * contrastCurve;
      g = 0.5 + (g - 0.5) * contrastCurve;
      bl = 0.5 + (bl - 0.5) * contrastCurve;
    }

    if (vibranceGain !== 0) {
      luma = clamp01(LUMA_COEFFICIENTS[0] * r + LUMA_COEFFICIENTS[1] * g + LUMA_COEFFICIENTS[2] * bl);
      const spread = Math.max(r, g, bl) - Math.min(r, g, bl);
      const weight = 1 - clamp01(spread / VIBRANCE_SPAN);
      const chromaGain = 1 + vibranceGain * weight;
      r = luma + (r - luma) * chromaGain;
      g = luma + (g - luma) * chromaGain;
      bl = luma + (bl - luma) * chromaGain;
    }

    data[i] = Math.round(clamp01(r) * 255);
    data[i + 1] = Math.round(clamp01(g) * 255);
    data[i + 2] = Math.round(clamp01(bl) * 255);
    data[i + 3] = src.data[i + 3];
  }

  return { width: src.width, height: src.height, data };
}

export function lumaOfPixel(r, g, b) {
  return LUMA_COEFFICIENTS[0] * r + LUMA_COEFFICIENTS[1] * g + LUMA_COEFFICIENTS[2] * b;
}

// region 为 {x, y, width, height}，坐标在显示图像内容内。
export function regionStats(buf, region) {
  const x0 = Math.max(0, Math.round(region.x));
  const y0 = Math.max(0, Math.round(region.y));
  const x1 = Math.min(buf.width, Math.round(region.x + region.width));
  const y1 = Math.min(buf.height, Math.round(region.y + region.height));
  if (x1 <= x0 || y1 <= y0) throw new Error('取样区域超出图像内容');

  let count = 0;
  let lumaSum = 0;
  let redSum = 0;
  let blueSum = 0;
  let spreadSum = 0;
  for (let y = y0; y < y1; y += 1) {
    for (let x = x0; x < x1; x += 1) {
      const i = (y * buf.width + x) * 4;
      const r = buf.data[i];
      const g = buf.data[i + 1];
      const b = buf.data[i + 2];
      lumaSum += lumaOfPixel(r, g, b);
      redSum += r;
      blueSum += b;
      spreadSum += Math.max(r, g, b) - Math.min(r, g, b);
      count += 1;
    }
  }
  return {
    pixels: count,
    luma: lumaSum / count,
    redMinusBlue: (redSum - blueSum) / count,
    spread: spreadSum / count,
  };
}

export function bufferHash(buf) {
  let h1 = 0x811c9dc5;
  let h2 = 0x01000193;
  const data = buf.data;
  for (let i = 0; i < data.length; i += 1) {
    h1 = Math.imul(h1 ^ data[i], 16777619) >>> 0;
    h2 = (Math.imul(h2 + data[i], 2654435761) + i) >>> 0;
  }
  return `${h1.toString(16).padStart(8, '0')}${h2.toString(16).padStart(8, '0')}:${data.length}`;
}

export function compareBuffers(a, b) {
  const length = Math.max(a.data.length, b.data.length);
  let maxDiff = 0;
  let diffPixels = 0;
  for (let i = 0; i < length; i += 4) {
    const dr = Math.abs(a.data[i] - b.data[i]);
    const dg = Math.abs(a.data[i + 1] - b.data[i + 1]);
    const db = Math.abs(a.data[i + 2] - b.data[i + 2]);
    const da = Math.abs(a.data[i + 3] - b.data[i + 3]);
    const local = Math.max(dr, dg, db, da);
    if (local > 0) diffPixels += 1;
    if (local > maxDiff) maxDiff = local;
  }
  return {
    sameSize: a.width === b.width && a.height === b.height,
    maxDiff,
    diffPixels,
    hashA: bufferHash(a),
    hashB: bufferHash(b),
  };
}

export const REGION_ROLES = ['midtone', 'neutral', 'bright', 'dark', 'lowSat'];

export function valuesOf(vector) {
  return Object.fromEntries(PARAM_ORDER.map((key, index) => [key, vector[index] ?? 0]));
}

export const MIXED_VECTOR = [18, -16, -22, 24, -20, 17];
export const ZERO_VECTOR = [0, 0, 0, 0, 0, 0];

const CRITERIA = [
  { param: 'exposure', region: 'midtone', metric: 'luma', guard: null },
  { param: 'temperature', region: 'neutral', metric: 'redMinusBlue', guard: null },
  { param: 'highlights', region: 'bright', metric: 'luma', guard: { region: 'dark', metric: 'luma' } },
  { param: 'shadows', region: 'dark', metric: 'luma', guard: { region: 'bright', metric: 'luma' } },
  { param: 'contrast', region: 'contrastSeparation', metric: 'luma', guard: null },
  { param: 'vibrance', region: 'lowSat', metric: 'spread', guard: null },
];

function separation(buf, regions) {
  return regionStats(buf, regions.bright).luma - regionStats(buf, regions.dark).luma;
}

function metricOf(buf, criterion, regions) {
  if (criterion.region === 'contrastSeparation') return separation(buf, regions);
  return regionStats(buf, regions[criterion.region])[criterion.metric];
}

// 六项正反区域判据：从全零只设一项为 ±30，正输入提升、负输入降低，绝对变化至少一个码值；
// 高光与阴影另查对侧取样区变化不超过一个码值。门槛只确认原型有方向可辨的实际反馈。
export function directionReport(source, regions, threshold = 1) {
  const baseline = applyParams(source, neutralValues());
  const rows = [];
  for (const criterion of CRITERIA) {
    for (const sign of [1, -1]) {
      const adjusted = applyParams(source, { ...neutralValues(), [criterion.param]: sign * DIRECTION_TEST_VALUE });
      const before = metricOf(baseline, criterion, regions);
      const after = metricOf(adjusted, criterion, regions);
      const delta = after - before;
      const row = {
        param: criterion.param,
        sign,
        region: criterion.region,
        metric: criterion.metric,
        baseline: Number(before.toFixed(4)),
        adjusted: Number(after.toFixed(4)),
        delta: Number(delta.toFixed(4)),
        moves: sign > 0 ? delta >= threshold : delta <= -threshold,
        magnitude: Math.abs(delta) >= threshold,
      };
      if (criterion.guard) {
        const guardBefore = regionStats(baseline, regions[criterion.guard.region])[criterion.guard.metric];
        const guardAfter = regionStats(adjusted, regions[criterion.guard.region])[criterion.guard.metric];
        row.guardRegion = criterion.guard.region;
        row.guardDelta = Number((guardAfter - guardBefore).toFixed(4));
        row.guardStable = Math.abs(guardAfter - guardBefore) <= 1;
      }
      row.pass = row.moves && row.magnitude && (criterion.guard ? row.guardStable === true : true);
      rows.push(row);
    }
  }
  return rows;
}
