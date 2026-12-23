// V3-20 · 渐变色标编辑器（纯函数）：色标增删、移动、赋色与双色调端点。
// 位置用 0…1000 千分刻度，首末固定 0/1000；内部色标严格递增。只产出 JSON 段数据，
// 不含 DOM/IPC 副作用，供色标控件与参考赋色共用。

export const STYLE_TICKS = 1000;
export const MIN_STOPS = 2;
export const MAX_STOPS = 16;

export function clampTick(value, fallback = 0) {
  const n = Number(value);
  if (!Number.isFinite(n)) return fallback;
  return Math.max(0, Math.min(STYLE_TICKS, Math.round(n)));
}

function clampChannel(value) {
  const n = Number(value);
  if (!Number.isFinite(n)) return 0;
  return Math.max(0, Math.min(255, Math.round(n)));
}

export function normalizeColor(value, fallback = [0, 0, 0]) {
  if (!Array.isArray(value) || value.length < 3) return [...fallback];
  return [clampChannel(value[0]), clampChannel(value[1]), clampChannel(value[2])];
}

// 末端色标：首 0、末 1000。少于两个用黑白补齐。
export function normalizeStops(stops) {
  if (!Array.isArray(stops)) {
    return [
      { position: 0, color: [0, 0, 0] },
      { position: STYLE_TICKS, color: [255, 255, 255] },
    ];
  }
  const cleaned = stops
    .filter((s) => s && typeof s === "object")
    .map((s, i) => ({
      position: clampTick(s.position),
      color: normalizeColor(s.color, i === 0 ? [0, 0, 0] : [255, 255, 255]),
    }))
    .sort((a, b) => a.position - b.position);
  if (cleaned.length < MIN_STOPS) {
    return [
      { position: 0, color: [0, 0, 0] },
      { position: STYLE_TICKS, color: [255, 255, 255] },
    ];
  }
  cleaned[0].position = 0;
  cleaned[cleaned.length - 1].position = STYLE_TICKS;
  return cleaned.slice(0, MAX_STOPS);
}

// 内部色标位置严格递增；端点固定，移动时不越过相邻色标。
export function moveStop(stops, index, position) {
  const out = normalizeStops(stops).map((s) => ({ position: s.position, color: [...s.color] }));
  if (index <= 0 || index >= out.length - 1) return out; // 端点不可移动
  const low = out[index - 1].position;
  const high = out[index + 1].position;
  const wanted = clampTick(position);
  out[index].position = Math.max(low + 1, Math.min(high - 1, wanted));
  return out;
}

// 在两相邻色标之间插入新色标（取中点色）；满容量或越界返回原样。
export function addStop(stops, index) {
  const out = normalizeStops(stops).map((s) => ({ position: s.position, color: [...s.color] }));
  if (out.length >= MAX_STOPS || index < 0 || index >= out.length - 1) return out;
  const a = out[index];
  const b = out[index + 1];
  const position = Math.round((a.position + b.position) / 2);
  if (position <= a.position || position >= b.position) return out;
  const color = [0, 1, 2].map((c) => Math.round((a.color[c] + b.color[c]) / 2));
  out.splice(index + 1, 0, { position, color });
  return out;
}

// 删除内部色标；端点不可删。
export function removeStop(stops, index) {
  const out = normalizeStops(stops).map((s) => ({ position: s.position, color: [...s.color] }));
  if (index <= 0 || index >= out.length - 1 || out.length <= MIN_STOPS) return out;
  out.splice(index, 1);
  return out;
}

// 给某色标赋色（sRGB 8 位三元组）。
export function setStopColor(stops, index, color) {
  const out = normalizeStops(stops).map((s) => ({ position: s.position, color: [...s.color] }));
  if (index < 0 || index >= out.length) return out;
  out[index].color = normalizeColor(color, out[index].color);
  return out;
}

// 双色调两端色：分别指定暗部/亮部颜色 + 平衡点 + 过渡宽度。
export function duotoneEnds(shadow, highlight, balance, transition) {
  return {
    shadow: normalizeColor(shadow, [0, 0, 0]),
    highlight: normalizeColor(highlight, [255, 255, 255]),
    balance: clampTick(balance, 500),
    transition: clampTick(transition, 500),
  };
}
