// V3-03/2.1：中间倍率的查看中心与取样区域（纯函数，可单测）。
//
// 坐标口径与 geometry.js 一致：pan 是可见窗口在**成片 O 网格**上的左上角，
// 倍率 zoom = 目标物理像素 / 成片像素（1 = 100%，<1 缩小，>1 放大）。
// 所有尺寸都是物理像素（canvas 已折算 DPR），不在此重建构图。

/** 适窗倍率：等比装进画布，且不放大于 1（与 Rust fit_extent「只缩不放」一致）。 */
export function fitZoom(output, canvas) {
  if (!output?.width || !output?.height || !canvas?.width || !canvas?.height) return 1;
  return Math.min(1, canvas.width / output.width, canvas.height / output.height);
}

/**
 * 给定倍率，求可见成片矩形（O 网格，半开区间）。
 * 可见物理框是整张画布；换算到成片就是 canvas/zoom 宽高，中心用 pan 的左上角表达。
 * 结果钳在 [0, output]：小图居中由 clampPan 负责，这里只做尺寸与边界收口。
 */
export function regionForZoom(output, canvas, pan, zoom) {
  const z = Math.max(0.01, zoom || 1);
  const wantW = canvas.width / z;
  const wantH = canvas.height / z;
  // 可见成片矩形不超过整幅；不足画布的由输出尺寸补齐（放大时 wantW<canvas）。
  const width = Math.max(1, Math.min(Math.round(wantW), output.width));
  const height = Math.max(1, Math.min(Math.round(wantH), output.height));
  const x = clampPanValue(pan?.x ?? 0, output.width, width);
  const y = clampPanValue(pan?.y ?? 0, output.height, height);
  return { x, y, width, height };
}

/** V4-12：自定倍率输出像素尺寸；整幅取整后必须钳在物理画布内，避免 1px 溢出被帧闸拒绝。 */
export function scaledTargetSize(region, canvas, zoom) {
  const z = Math.max(0.01, Number(zoom) || 1);
  const maxW = Math.max(1, Math.round(Number(canvas?.width) || 1));
  const maxH = Math.max(1, Math.round(Number(canvas?.height) || 1));
  return {
    width: Math.max(1, Math.min(maxW, Math.round((Number(region?.width) || 0) * z))),
    height: Math.max(1, Math.min(maxH, Math.round((Number(region?.height) || 0) * z))),
  };
}

function clampPanValue(value, extent, region) {
  const max = Math.max(0, extent - region);
  if (region >= extent) return 0; // 小图居中：可见矩形覆盖整幅时没有平移空间
  return Math.max(0, Math.min(Math.round(value), max));
}

/** 缩放后保持指针下的成片点不动：返回新的 pan（左上角，成片坐标）。 */
export function panAfterZoom(pan, zoomBefore, zoomAfter, canvas, anchorOut) {
  const z0 = Math.max(0.01, zoomBefore || 1);
  const z1 = Math.max(0.01, zoomAfter || 1);
  // 指针在成片上的位置（相对当前窗口左上角 + 画布内物理偏移/旧倍率）。
  const anchor = anchorOut ?? { x: canvas.width / 2, y: canvas.height / 2 };
  const outX = (pan?.x ?? 0) + anchor.x / z0;
  const outY = (pan?.y ?? 0) + anchor.y / z0;
  return { x: outX - anchor.x / z1, y: outY - anchor.y / z1 };
}

/** 从指针客户端坐标换算到画布内物理偏移（锚点）。 */
export function pointerAnchor(canvas, rect, clientX, clientY, dpr = 1) {
  return {
    x: Math.max(0, Math.min((clientX - rect.left) * dpr, canvas.width)),
    y: Math.max(0, Math.min((clientY - rect.top) * dpr, canvas.height)),
  };
}

/** 倍率钳：不小于适窗（能看到整幅），不高于 800%。 */
export function clampZoom(zoom, minZoom) {
  return Math.max(Math.max(0.01, minZoom || 0.01), Math.min(8, zoom || 1));
}

/** 生成取帧请求的 mode 与区域字段：适窗档走 fit，100% 走 full100，其余走 scaled。 */
export function viewRequest(view, zoom, fitZoomValue, output, canvas, pan) {
  if (view === "fit") return { mode: "fit" };
  const z = zoom || 1;
  if (Math.abs(z - 1) < 1e-6) {
    const region = regionForZoom(output, canvas, pan, 1);
    return { mode: "full100", ...region };
  }
  const region = regionForZoom(output, canvas, pan, z);
  return {
    mode: "scaled",
    x: region.x,
    y: region.y,
    regionWidth: region.width,
    regionHeight: region.height,
    width: canvas.width,
    height: canvas.height,
  };
}
