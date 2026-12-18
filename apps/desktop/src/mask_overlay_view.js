// V3-11 · 蒙版权重覆盖的前端绘制。权重来自服务 prod_mask_overlay
// （与成像共用 CompiledMasks::weight_at），前端只做 S→设备坐标的仿射贴图和染色。
// 不自行计算任何覆盖权重，避免预览/导出配方分歧。

/**
 * 由三个源→设备点对求 2D 仿射矩阵。
 * 输出与 CanvasRenderingContext2D.setTransform(a,b,c,d,e,f) 同序：
 *   x' = a*x + c*y + e ;  y' = b*x + d*y + f
 */
export function affineFromPoints(p0, p1, p2, q0, q1, q2) {
  // 源相对 p0 的两条边
  const ax = p1.x - p0.x, ay = p1.y - p0.y;
  const bx = p2.x - p0.x, by = p2.y - p0.y;
  const det = ax * by - ay * bx;
  if (!Number.isFinite(det) || Math.abs(det) < 1e-6) return null;
  // 目标相对 q0 的两条边
  const ex = q1.x - q0.x, ey = q1.y - q0.y;
  const fx = q2.x - q0.x, fy = q2.y - q0.y;
  // 对 x' 解 [a, c]；对 y' 解 [b, d]
  const a = (ex * by - bx * ey) / det;
  const c = (ey * ax - ex * ay) / det;
  const b = (fx * by - bx * fy) / det;
  const d = (fy * ax - fx * ay) / det;
  const e = q0.x - a * p0.x - c * p0.y;
  const f = q0.y - b * p0.x - d * p0.y;
  return { a, b, c, d, e, f };
}

/** 把服务回执的 RGBA 数组包成 ImageData（网格尺寸必须匹配）。 */
export function imageDataFromOverlay(ctx, overlay) {
  const { rgba, width, height } = overlay;
  if (!width || !height || rgba.length !== width * height * 4) return null;
  return new ImageData(new Uint8ClampedArray(rgba), width, height);
}

/**
 * 在覆盖画布上绘制权重图。mapPoint 把源坐标投到设备坐标。
 * mode: hidden → 不画；gray → 直接灰度；color → 青色染色（服务已按 mode 生成 RGBA）。
 */
export function drawMaskOverlay(ctx, overlay, mapPoint, mode) {
  ctx.save();
  if (mode === "hidden" || !overlay || !overlay.width) {
    ctx.restore();
    return false;
  }
  const data = imageDataFromOverlay(ctx, overlay);
  if (!data) { ctx.restore(); return false; }
  const off = ctx.createImageData(data.width, data.height);
  off.data.set(data.data);
  const scratch = document.createElement("canvas");
  scratch.width = data.width; scratch.height = data.height;
  scratch.getContext("2d").putImageData(off, 0, 0);

  const w = data.width, h = data.height;
  const p0 = { x: 0, y: 0 };
  const p1 = { x: w, y: 0 };
  const p2 = { x: 0, y: h };
  const q0 = mapPoint(p0), q1 = mapPoint(p1), q2 = mapPoint(p2);
  if (!q0 || !q1 || !q2) { ctx.restore(); return false; }
  const m = affineFromPoints(p0, p1, p2, q0, q1, q2);
  if (!m) { ctx.restore(); return false; }
  ctx.setTransform(m.a, m.b, m.c, m.d, m.e, m.f);
  ctx.globalAlpha = mode === "color" ? 0.55 : 0.85;
  ctx.drawImage(scratch, 0, 0);
  ctx.restore();
  return true;
}
