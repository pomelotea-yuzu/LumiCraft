// V3-23 · 排版画布几何：辅助线、可关闭吸附、对齐分布、命中区与坐标。
// 纯逻辑，不碰 DOM、不上传像素：所有输入是未缩放的设计像素矩形与画布尺寸。
// 供排版工作区在拖框/框内取景/多选重排时共用同一套坐标与吸附口径。

export const SNAP_THRESHOLD = 6; // 设计像素
export const GUIDE_LIMIT = 16;

/** 框的外部矩形（设计像素）。transform 用左上角 x/y + width/height。 */
export function frameRect(node) {
  const t = node?.transform || {};
  return {
    x: t.x || 0,
    y: t.y || 0,
    width: t.width || 0,
    height: t.height || 0,
  };
}

/** 矩形右/下边界。 */
export function rectRight(r) { return r.x + r.width; }
export function rectBottom(r) { return r.y + r.height; }
export function rectCenterX(r) { return r.x + r.width / 2; }
export function rectCenterY(r) { return r.y + r.height / 2; }

/**
 * 生成候选吸附线：画布中线 + 其它框的边/中线与当前框的边/中线。
 * 返回 { vertical: number[], horizontal: number[] }（坐标，设计像素）。
 */
export function snapGuides(current, others, canvas, { limit = GUIDE_LIMIT } = {}) {
  const vertical = new Set();
  const horizontal = new Set();
  const r = frameRect(current);
  const c = { x: 0, y: 0, width: canvas.width, height: canvas.height };
  // 画布中线。
  vertical.add(rectCenterX(c));
  horizontal.add(rectCenterY(c));
  // 当前框自身的关键线（用于吸附到其它框）。
  const selfX = [r.x, rectCenterX(r), rectRight(r)];
  const selfY = [r.y, rectCenterY(r), rectBottom(r)];
  for (const other of others) {
    const o = frameRect(other);
    for (const v of [o.x, rectCenterX(o), rectRight(o)]) vertical.add(v);
    for (const h of [o.y, rectCenterY(o), rectBottom(o)]) horizontal.add(h);
  }
  // 只保留靠近当前框的线，避免远处框污染提示。
  const nearV = [...vertical]
    .filter((v) => selfX.some((x) => Math.abs(x - v) <= SNAP_THRESHOLD))
    .slice(0, limit);
  const nearH = [...horizontal]
    .filter((h) => selfY.some((y) => Math.abs(y - h) <= SNAP_THRESHOLD))
    .slice(0, limit);
  return { vertical: nearV, horizontal: nearH };
}

/**
 * 把拖动后的矩形吸附到最近候选线。返回 { rect, guide }，guide 为实际命中的线。
 * `enabled=false` 时原样返回（吸附可临时关闭）。
 */
export function applySnap(rect, guides, enabled = true) {
  if (!enabled) return { rect, guide: null };
  let x = rect.x;
  let y = rect.y;
  let bestV = null;
  let bestVD = SNAP_THRESHOLD + 1;
  let bestH = null;
  let bestHD = SNAP_THRESHOLD + 1;
  const selfX = [rect.x, rectCenterX(rect), rectRight(rect)];
  const selfY = [rect.y, rectCenterY(rect), rectBottom(rect)];
  for (const line of guides.vertical || []) {
    for (const ref of selfX) {
      const d = Math.abs(ref - line);
      if (d <= SNAP_THRESHOLD && d < bestVD) {
        bestVD = d;
        bestV = { line, delta: line - ref };
      }
    }
  }
  for (const line of guides.horizontal || []) {
    for (const ref of selfY) {
      const d = Math.abs(ref - line);
      if (d <= SNAP_THRESHOLD && d < bestHD) {
        bestHD = d;
        bestH = { line, delta: line - ref };
      }
    }
  }
  if (bestV) x += bestV.delta;
  if (bestH) y += bestH.delta;
  return {
    rect: { ...rect, x, y },
    guide: {
      vertical: bestV?.line ?? null,
      horizontal: bestH?.line ?? null,
    },
  };
}

/**
 * 对齐一组框：mode 决定按哪条边/中线对齐到基准框（第一个）。
 * 返回按 nodeId 索引的 { x, y } 位置补丁，不改原对象。
 */
export function alignFrames(nodes, mode) {
  if (nodes.length < 2) return {};
  const base = frameRect(nodes[0]);
  const out = {};
  for (let i = 1; i < nodes.length; i += 1) {
    const node = nodes[i];
    const r = frameRect(node);
    let x = r.x;
    let y = r.y;
    switch (mode) {
      case "left": x = base.x; break;
      case "centerX": x = rectCenterX(base) - r.width / 2; break;
      case "right": x = rectRight(base) - r.width; break;
      case "top": y = base.y; break;
      case "centerY": y = rectCenterY(base) - r.height / 2; break;
      case "bottom": y = rectBottom(base) - r.height; break;
      default: break;
    }
    out[node.nodeId] = { x, y };
  }
  return out;
}

/**
 * 分布一组框：mode=horizontal/vertical，按首尾框边界等间距排中间框。
 * 返回按 nodeId 索引的 { x, y } 补丁。
 */
export function distributeFrames(nodes, mode) {
  if (nodes.length < 3) return {};
  const sorted = [...nodes].sort((a, b) => {
    const ra = frameRect(a);
    const rb = frameRect(b);
    return mode === "horizontal" ? ra.x - rb.x : ra.y - rb.y;
  });
  const first = frameRect(sorted[0]);
  const last = frameRect(sorted[sorted.length - 1]);
  const out = {};
  if (mode === "horizontal") {
    const span = rectRight(last) - first.x;
    const totalWidth = sorted.reduce((sum, n) => sum + frameRect(n).width, 0);
    const gap = (span - totalWidth) / (sorted.length - 1);
    let cursor = first.x;
    for (const node of sorted) {
      const r = frameRect(node);
      out[node.nodeId] = { x: cursor, y: r.y };
      cursor += r.width + gap;
    }
  } else {
    const span = rectBottom(last) - first.y;
    const totalHeight = sorted.reduce((sum, n) => sum + frameRect(n).height, 0);
    const gap = (span - totalHeight) / (sorted.length - 1);
    let cursor = first.y;
    for (const node of sorted) {
      const r = frameRect(node);
      out[node.nodeId] = { x: r.x, y: cursor };
      cursor += r.height + gap;
    }
  }
  return out;
}

/** 命中测试：返回包含点的顶层框（按数组顺序，后者在上）。 */
export function hitTestFrame(nodes, point, padding = 0) {
  for (let i = nodes.length - 1; i >= 0; i -= 1) {
    const r = frameRect(nodes[i]);
    if (point.x >= r.x - padding && point.x <= rectRight(r) + padding
      && point.y >= r.y - padding && point.y <= rectBottom(r) + padding) {
      return nodes[i];
    }
  }
  return null;
}

/** 框内取景命中区：内留白缩进后的可见照片区。 */
export function innerPhotoRect(node) {
  const r = frameRect(node);
  let inner = 0;
  if (node?.kind?.frame?.border) {
    const b = node.kind.frame.border;
    inner = ((b.outerPadPermille || 0) + (b.innerPadPermille || 0)) / 1000
      * Math.min(r.width, r.height);
  }
  return {
    x: r.x + inner,
    y: r.y + inner,
    width: Math.max(0, r.width - 2 * inner),
    height: Math.max(0, r.height - 2 * inner),
  };
}

/** 画布坐标 → 视口坐标（适窗倍率 + 平移），与 zoom_view 口径一致。 */
export function designToViewport(point, zoom, pan) {
  return {
    x: point.x * zoom + (pan?.x || 0),
    y: point.y * zoom + (pan?.y || 0),
  };
}

/** 视口坐标 → 画布坐标。 */
export function viewportToDesign(point, zoom, pan) {
  return {
    x: (point.x - (pan?.x || 0)) / zoom,
    y: (point.y - (pan?.y || 0)) / zoom,
  };
}
