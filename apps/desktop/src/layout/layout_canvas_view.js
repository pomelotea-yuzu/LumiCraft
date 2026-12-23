// V3-24 · 排版画布 DOM 视图：把文档的画框渲染成可点选、可拖动的框。
// 只做视图与手势派发：几何走 layout_canvas_gesture.js，变换提交走回调。
// 不上传像素：框内以占位色显示，真实画面由服务预览另行填充。

import { beginGesture, previewGesture, commitGesture, cancelGesture } from "./layout_canvas_gesture.js";

/** 收集所有照片框节点（含嵌套），按层序返回。 */
export function collectFrames(document) {
  const out = [];
  const walk = (node) => {
    if (!node) return;
    if (node.kind && typeof node.kind === "object" && "Frame" in node.kind) {
      out.push(node);
    }
    for (const child of node.children || []) walk(child);
  };
  walk(document?.root);
  return out;
}

function nodeId(node) {
  return node.node_id ?? node.nodeId ?? 0;
}

/**
 * 把画布文档渲染到容器，返回 disposer。
 * `onSelect(nodeId)` 点选回调；`onCommit(nodeId, transform)` 手势提交回调；
 * `onViewState()` 视图状态变化回调。
 */
export function renderCanvas(container, document, { onSelect = () => {}, onCommit = () => {}, selectedId = null } = {}) {
  container.replaceChildren();
  if (!document) {
    container.textContent = "尚未新建或打开作品";
    return () => {};
  }
  const cw = document.canvasWidth ?? document.canvas_width ?? 1920;
  const ch = document.canvasHeight ?? document.canvas_height ?? 1080;
  const surface = globalThis.document.createElement("div");
  surface.className = "layout-canvas-surface";
  surface.style.position = "relative";
  surface.style.width = `${cw}px`;
  surface.style.height = `${ch}px`;
  surface.style.transformOrigin = "top left";
  container.appendChild(surface);

  const state = { document, gesture: null, revision: 0 };
  const frames = collectFrames(document);
  for (const frame of frames) {
    const t = frame.transform || {};
    const el = globalThis.document.createElement("div");
    el.className = "layout-frame" + (nodeId(frame) === selectedId ? " selected" : "");
    el.dataset.nodeId = String(nodeId(frame));
    el.style.position = "absolute";
    el.style.left = `${t.x ?? 0}px`;
    el.style.top = `${t.y ?? 0}px`;
    el.style.width = `${t.width ?? 100}px`;
    el.style.height = `${t.height ?? 100}px`;
    el.style.boxSizing = "border-box";
    el.style.transform = `rotate(${((t.angle_millideg ?? t.angleMillideg ?? 0) / 1000)}deg)`;
    el.style.border = frame.locked ? "2px dashed #888" : "1px solid #c9a961";
    el.style.background = "rgba(201,169,97,0.12)";
    el.style.cursor = frame.locked ? "not-allowed" : "move";
    el.setAttribute("role", "button");
    el.setAttribute("aria-label", frame.name || `画框 ${nodeId(frame)}`);
    el.tabIndex = 0;

    el.addEventListener("pointerdown", (event) => {
      onSelect(nodeId(frame));
      if (frame.locked) return;
      const pt = { x: event.clientX, y: event.clientY };
      beginGesture(state, { nodeId: nodeId(frame), mode: "move", point: pt, revision: state.revision });
      el.setPointerCapture?.(event.pointerId);
      event.preventDefault();
    });
    el.addEventListener("pointermove", (event) => {
      if (!state.gesture || !state.gesture.active) return;
      const next = previewGesture(state, { x: event.clientX, y: event.clientY });
      if (!next) return;
      el.style.left = `${next.x}px`;
      el.style.top = `${next.y}px`;
    });
    el.addEventListener("pointerup", (event) => {
      if (!state.gesture || !state.gesture.active) return;
      const next = previewGesture(state, { x: event.clientX, y: event.clientY });
      if (commitGesture(state, next)) onCommit(nodeId(frame), next);
    });
    el.addEventListener("pointercancel", () => cancelGesture(state));
    surface.appendChild(el);
  }
  return () => {
    cancelGesture(state);
    container.replaceChildren();
  };
}
