// V4-08/2.1：手动倍率取景锚点（纯函数）。
// 锚点是画布中心下的成片点（O 网格坐标）。布局变化时由锚点与固定倍率重算 pan，
// 再按实际画幅逐轴夹紧；放得下的轴 pan 为 0（由绘制居中），临时夹紧不改锚点本身。
import { regionForZoom } from "./zoom_view.js";

export function viewZoom(view, zoom) {
  if (view === "full100") return 1;
  return Math.max(0.01, Number(zoom) || 1);
}

export function clampPan(output, canvas, pan, zoom) {
  const region = regionForZoom(output, canvas, pan, zoom);
  return { x: region.x, y: region.y };
}

export function anchorFromPan(pan, canvas, zoom, output = null) {
  const z = Math.max(0.01, Number(zoom) || 1);
  const width = output ? Math.max(1, Math.min(Math.round(canvas.width / z), output.width)) : null;
  const height = output ? Math.max(1, Math.min(Math.round(canvas.height / z), output.height)) : null;
  const fitsX = output ? width >= output.width : false;
  const fitsY = output ? height >= output.height : false;
  return {
    x: fitsX ? output.width / 2 : (Number(pan?.x) || 0) + canvas.width / (2 * z),
    y: fitsY ? output.height / 2 : (Number(pan?.y) || 0) + canvas.height / (2 * z),
  };
}

export function panFromAnchor(anchor, output, canvas, zoom) {
  const z = Math.max(0.01, Number(zoom) || 1);
  const width = Math.max(1, Math.min(Math.round(canvas.width / z), output.width));
  const height = Math.max(1, Math.min(Math.round(canvas.height / z), output.height));
  const maxX = Math.max(0, output.width - width);
  const maxY = Math.max(0, output.height - height);
  const rawX = Math.round(Number(anchor?.x ?? output.width / 2) - canvas.width / (2 * z));
  const rawY = Math.round(Number(anchor?.y ?? output.height / 2) - canvas.height / (2 * z));
  return {
    x: Math.max(0, Math.min(rawX, maxX)),
    y: Math.max(0, Math.min(rawY, maxY)),
  };
}

/** 当前倍率下哪些轴可移动；用于抓手提示与只在有范围时接管拖动。 */
export function panRange(output, canvas, zoom) {
  const z = Math.max(0.01, Number(zoom) || 1);
  const width = Math.max(1, Math.min(Math.round(canvas.width / z), output.width));
  const height = Math.max(1, Math.min(Math.round(canvas.height / z), output.height));
  const x = output.width > width;
  const y = output.height > height;
  return { x, y, canPan: x || y };
}

export function clampAnchorToOutput(anchor, output) {
  return {
    x: Math.max(0, Math.min(output.width, Number(anchor?.x ?? output.width / 2))),
    y: Math.max(0, Math.min(output.height, Number(anchor?.y ?? output.height / 2))),
  };
}
