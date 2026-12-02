// C03 6.2：100% 视图的裁片区域钳制。纯函数，浏览器与 node:test 共用。
// 画布是视口物理像素，可能与源图有效尺寸差异很大（小图 320×192 vs 画布 2560×1280）。
// 服务按契约只接受落在源图内的半开区间，越界必须报 geometry.invalid_region，
// 所以钳制只能在前端发请求前做，不能放宽服务侧校验。

/**
 * @param {{width:number,height:number}} canvas 画布物理尺寸
 * @param {{width:number,height:number}} source 源图有效尺寸（方向调整后）
 * @param {number} x 水平 pan
 * @param {number} y 垂直 pan
 * @param {"fit"|"full100"} mode 视图模式
 * @returns {{x:number,y:number,width:number,height:number}}
 */
export function clampRegion(canvas, source, x, y, mode) {
  if (mode !== "full100") {
    return { x: 0, y: 0, width: canvas.width, height: canvas.height };
  }
  // 源图比画布小的时候可平移范围是 0：整图 1:1 居中显示，不放大。
  const maxPanX = Math.max(0, source.width - canvas.width);
  const maxPanY = Math.max(0, source.height - canvas.height);
  const sx = Math.max(0, Math.min(Math.trunc(x), maxPanX));
  const sy = Math.max(0, Math.min(Math.trunc(y), maxPanY));
  return {
    x: sx,
    y: sy,
    width: Math.max(1, Math.min(canvas.width, source.width - sx)),
    height: Math.max(1, Math.min(canvas.height, source.height - sy)),
  };
}
