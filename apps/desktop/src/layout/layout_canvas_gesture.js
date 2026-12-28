// V3-24 · 自由拼贴画布手势：外框拖动/缩放/旋转与层序编辑的可测状态机。
// 纯逻辑，不碰 DOM、不上传像素。一次手势只产出一次提交（一步历史），
// 中途取消恢复手势前状态；外框变换与框内取景互不串改。

import { frameRect, applySnap, snapGuides, rectCenterX, rectCenterY } from "./layout_canvas.js";

/** 手势类型：move 移动外框，resize 缩放，rotate 旋转，layer 调整层序。 */
export const GESTURE_KINDS = ["move", "resize", "rotate", "layer"];

/**
 * 开始一次手势：冻结起始变换与文档修订，登记意图。
 * `mode` 为 move/resize/rotate；`handle` 为 resize 的锚点（如 "se"）或 rotate 的中心。
 */
export function beginGesture(state, { nodeId, mode, handle, point, revision }) {
  if (!GESTURE_KINDS.includes(mode)) return null;
  const node = findNode(state.document, nodeId);
  if (!node || node.locked) return null;
  const gesture = {
    nodeId,
    mode,
    handle: handle || "se",
    revision,
    start: { ...toTransform(node.transform) },
    startPoint: { ...point },
    active: true,
  };
  state.gesture = gesture;
  return gesture;
}

/** 计算一次手势在 `point` 处的外框变换预览（不修改文档）。 */
export function previewGesture(state, point, options = {}) {
  const g = state.gesture;
  if (!g || !g.active) return null;
  const dx = point.x - g.startPoint.x;
  const dy = point.y - g.startPoint.y;
  let next = { ...g.start };
  if (g.mode === "move") {
    next.x = g.start.x + Math.round(dx);
    next.y = g.start.y + Math.round(dy);
    if (options.snap) {
      const guides = snapGuides({ transform: next }, options.others || [], options.canvas || { width: 0, height: 0 });
      const snapped = applySnap(next, guides, true);
      next = { ...next, x: snapped.rect.x, y: snapped.rect.y };
    }
  } else if (g.mode === "resize") {
    next = resizeTransform(g.start, g.handle, dx, dy, options.minSide || 1);
  } else if (g.mode === "rotate") {
    const cx = rectCenterX(g.start);
    const cy = rectCenterY(g.start);
    const a0 = Math.atan2(g.startPoint.y - cy, g.startPoint.x - cx);
    const a1 = Math.atan2(point.y - cy, point.x - cx);
    let deg = ((a1 - a0) * 180) / Math.PI;
    deg = Math.round(deg * 1000);
    next.angle_millideg = ((g.start.angle_millideg + deg) % 360000 + 360000) % 360000;
  }
  return next;
}

/** 提交手势：把预览变换写入文档（一次编辑），结束后清理手势。无变化不写历史。 */
export function commitGesture(state, transform) {
  const g = state.gesture;
  if (!g || !g.active || !transform) return false;
  const node = findNode(state.document, g.nodeId);
  if (!node || node.locked) {
    state.gesture = null;
    return false;
  }
  const next = toTransform(transform);
  if (sameTransform(next, g.start)) {
    state.gesture = null;
    return false;
  }
  node.transform = next;
  state.gesture = null;
  state.dirty = true;
  return true;
}

/** 取消手势：不写入任何变换，恢复手势前状态。 */
export function cancelGesture(state) {
  const g = state.gesture;
  if (!g) return false;
  state.gesture = null;
  return true;
}

/** 调整层序：把源节点移到目标位置（before/after 参照），返回新顺序的节点 ID 列表；不修改输入文档。 */
export function reorderFrames(document, sourceId, targetId, position = "before") {
  const list = document?.root?.children;
  if (!Array.isArray(list)) return null;
  const from = list.findIndex((n) => (n.node_id ?? n.nodeId) === sourceId);
  const to = list.findIndex((n) => (n.node_id ?? n.nodeId) === targetId);
  if (from < 0 || to < 0 || from === to) return null;
  if (list[from].locked) return null;
  const next = [...list];
  const [moved] = next.splice(from, 1);
  const adjust = from < to ? -1 : 0;
  const insert = to + adjust + (position === "after" ? 1 : 0);
  next.splice(Math.max(0, Math.min(next.length, insert)), 0, moved);
  return next.map((n) => n.node_id ?? n.nodeId);
}

function resizeTransform(start, handle, dx, dy, minSide) {
  const next = { ...start };
  const east = handle.includes("e");
  const west = handle.includes("w");
  const south = handle.includes("s");
  const north = handle.includes("n");
  if (east) next.width = Math.max(minSide, start.width + Math.round(dx));
  if (south) next.height = Math.max(minSide, start.height + Math.round(dy));
  if (west) {
    const w = Math.max(minSide, start.width - Math.round(dx));
    next.x = start.x + (start.width - w);
    next.width = w;
  }
  if (north) {
    const h = Math.max(minSide, start.height - Math.round(dy));
    next.y = start.y + (start.height - h);
    next.height = h;
  }
  return next;
}

function toTransform(t) {
  return {
    x: t?.x ?? 0,
    y: t?.y ?? 0,
    width: t?.width ?? 1,
    height: t?.height ?? 1,
    angle_millideg: t?.angle_millideg ?? t?.angleMillideg ?? 0,
    flip_h: t?.flip_h ?? t?.flipH ?? false,
    flip_v: t?.flip_v ?? t?.flipV ?? false,
  };
}

function sameTransform(a, b) {
  return a.x === b.x
    && a.y === b.y
    && a.width === b.width
    && a.height === b.height
    && a.angle_millideg === b.angle_millideg
    && a.flip_h === b.flip_h
    && a.flip_v === b.flip_v;
}

function findNode(doc, nodeId) {
  const walk = (node) => {
    if (!node) return null;
    if ((node.node_id ?? node.nodeId) === nodeId) return node;
    for (const child of node.children || []) {
      const found = walk(child);
      if (found) return found;
    }
    return null;
  };
  return walk(doc?.root);
}
