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

// 选区带内门槛：高光照进 HIGHLIGHT_START 之上、暗光照进 SHADOW_END 之下，用码值表示。
export const BRIGHT_MIN_CODE = 176;
export const DARK_MAX_CODE = 84;
export const MID_TARGET_CODE = 140;
export const NEUTRAL_LUMA_RANGE = [110, 200];

function pixelFields(buf) {
  const count = buf.width * buf.height;
  const luma = new Float64Array(count);
  const spread = new Float64Array(count);
  for (let i = 0, p = 0; p < count; i += 4, p += 1) {
    const r = buf.data[i];
    const g = buf.data[i + 1];
    const b = buf.data[i + 2];
    luma[p] = lumaOfPixel(r, g, b);
    spread[p] = Math.max(r, g, b) - Math.min(r, g, b);
  }
  return { luma, spread };
}

// 只认画面内容，避免等比适配留下的黑边被当成暗部或中性区。
function contentBox(buf, luma) {
  const lit = (x, y) => luma[y * buf.width + x] > 8;
  let x0 = 0;
  let y0 = 0;
  let x1 = buf.width - 1;
  let y1 = buf.height - 1;
  outer: for (let y = 0; y < buf.height; y += 1) {
    for (let x = 0; x < buf.width; x += 1) if (lit(x, y)) { y0 = y; break outer; }
  }
  outer2: for (let y = buf.height - 1; y >= 0; y -= 1) {
    for (let x = 0; x < buf.width; x += 1) if (lit(x, y)) { y1 = y; break outer2; }
  }
  outer3: for (let x = 0; x < buf.width; x += 1) {
    for (let y = 0; y < buf.height; y += 1) if (lit(x, y)) { x0 = x; break outer3; }
  }
  outer4: for (let x = buf.width - 1; x >= 0; x -= 1) {
    for (let y = 0; y < buf.height; y += 1) if (lit(x, y)) { x1 = x; break outer4; }
  }
  return { x0, y0, x1: x1 + 1, y1: y1 + 1 };
}

function windowStats(luma, spread, width, x, y, size) {
  let min = Infinity;
  let max = -Infinity;
  let sum = 0;
  let spreadSum = 0;
  const count = size * size;
  for (let j = 0; j < size; j += 1) {
    const row = (y + j) * width + x;
    for (let i = 0; i < size; i += 1) {
      const value = luma[row + i];
      if (value < min) min = value;
      if (value > max) max = value;
      sum += value;
      spreadSum += spread[row + i];
    }
  }
  return { x, y, size, min, max, mean: sum / count, spread: spreadSum / count };
}

function apart(list, cand, gap) {
  return list.every((done) => Math.abs(done.x - cand.x) > gap || Math.abs(done.y - cand.y) > gap);
}

// 按判据需要自动给五个角色出候选区，并把找不到的角色显式报出来。
export function suggestRegions(buf, { sizes = [48, 32, 24, 16], stride = 8 } = {}) {
  const { luma, spread } = pixelFields(buf);
  const width = buf.width;
  const box = contentBox(buf, luma);
  const all = [];
  const missing = [];
  const take = (role, filter, score) => {
    for (const size of sizes) {
      let best = null;
      for (let y = box.y0; y + size <= box.y1; y += stride) {
        for (let x = box.x0; x + size <= box.x1; x += stride) {
          const stats = windowStats(luma, spread, width, x, y, size);
          if (!filter(stats)) continue;
          if (!apart(all, stats, Math.max(size, 48))) continue;
          if (!best || score(stats) < score(best)) best = stats;
        }
      }
      if (best) {
        all.push(best);
        return { role, region: { x: best.x, y: best.y, width: best.size, height: best.size }, stats: { min: Math.round(best.min), max: Math.round(best.max), mean: Math.round(best.mean), spread: Number(best.spread.toFixed(2)) } };
      }
    }
    missing.push(role);
    return null;
  };

  const picked = [];
  const bright = take('bright', (w) => w.mean >= BRIGHT_MIN_CODE && w.max - w.min < 96, (w) => -w.mean);
  const dark = take('dark', (w) => w.mean <= DARK_MAX_CODE && w.max - w.min < 96, (w) => w.mean);
  const mid = take('midtone', (w) => Math.abs(w.mean - MID_TARGET_CODE) <= 24 && w.max - w.min > 8, (w) => Math.abs(w.mean - MID_TARGET_CODE));
  const neutral = take('neutral', (w) => w.mean >= NEUTRAL_LUMA_RANGE[0] && w.mean <= NEUTRAL_LUMA_RANGE[1], (w) => w.spread);
  const lowSat = take('lowSat', (w) => w.mean >= NEUTRAL_LUMA_RANGE[0] && w.mean <= NEUTRAL_LUMA_RANGE[1] && w.spread > 2, (w) => w.spread);

  const regions = {};
  for (const item of [bright, dark, mid, neutral, lowSat]) {
    if (item) {
      regions[item.role] = item.region;
      picked.push({ role: item.role, ...item.stats });
    }
  }
  return { regions, picked, missing, content: { x: box.x0, y: box.y0, width: box.x1 - box.x0, height: box.y1 - box.y0 } };
}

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
