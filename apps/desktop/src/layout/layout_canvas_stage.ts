// V4-19 任务7 · 排版画布舞台：适窗、连续缩放、抓手平移、统一命中与拖动（严格 TS）。
//
// 视图与手势派发：几何走 layout_canvas.js / layout_canvas_gesture.js（既有纯逻辑），
// 视口走 layout_viewport.ts。指针位置先逆向映射到设计像素，再驱动外框手势或
// 框内取景；一次手势一步提交，取消恢复确认画面。选择、参考线、柄属于视图覆盖。
//
// 像素仍由占位色显示：真实画面由任务 10 的共享场景求值接入（同一边界与坐标）。

import {
  beginGesture,
  previewGesture,
  commitGesture,
  cancelGesture,
} from "./layout_canvas_gesture.js";
import {
  clampCenter,
  designToViewport,
  framingCenterDelta,
  panBy,
  viewportToDesign,
  fitViewport,
  zoomAt,
  zoomPercent,
  createViewport,
  type ViewportState,
} from "./layout_viewport.js";

/** 画布文档对舞台的最小形状（Core serde snake_case 优先）。 */
interface StageDocument {
  canvasWidth?: number;
  canvas_width?: number;
  canvasHeight?: number;
  canvas_height?: number;
  root?: { children?: StageNode[] };
}

interface StageNode {
  node_id?: number;
  nodeId?: number;
  name?: string;
  kind?: string | Record<string, unknown>;
  transform?: Record<string, number | boolean>;
  visible?: boolean;
  locked?: boolean;
  children?: StageNode[];
}

/** 框内取景提交载荷（Core serde 口径）。 */
export interface FramingPayload {
  fit: string;
  scale_percent: number;
  center_x_permille: number;
  center_y_permille: number;
}

/** 画布切片叠加的一格：目标像素坐标（按目标尺寸换算到设计像素）。 */
export interface SliceOverlayLine {
  ordinal: number;
  index: number;
  row: number;
  column: number;
  x: number;
  y: number;
  width: number;
  height: number;
}

/** 画布前景覆盖叠加：可见内框设计坐标与覆盖预览（含旋转/翻转）。 */
export interface SliceOverlayForeground {
  nodeId: number;
  x: number;
  y: number;
  width: number;
  height: number;
  angleMillideg: number;
  flipH: boolean;
  flipV: boolean;
  previewWidth: number;
  previewHeight: number;
  preview: number[];
  coveragePermille: number;
}

/** 画布切片叠加数据：实际区域、序号、所选片与主体覆盖检查。 */
export interface SliceOverlayData {
  canvasWidth: number;
  canvasHeight: number;
  targetWidth: number;
  targetHeight: number;
  rows: number;
  columns: number;
  selectedIndex: number | null;
  lines: SliceOverlayLine[];
  showForeground: boolean;
  foregrounds: SliceOverlayForeground[];
}

export interface StageOptions {
  selectedId: number | null;
  /** 切片叠加（实际区域、序号、所选片与主体覆盖检查）；null 不显示。 */
  sliceOverlay?: SliceOverlayData | null;
  /** 框内取景中的画框 ID；null 表示未进入取景。 */
  framingNodeId: number | null;
  onSelect: (nodeId: number | null) => void;
  onCommit: (nodeId: number, transform: Record<string, unknown>) => Promise<boolean>;
  /** 框内取景提交（一次确认）。 */
  onFramingCommit: (nodeId: number, framing: FramingPayload) => Promise<boolean>;
  /** Esc / 指针取消：结束未确认动作并恢复确认画面。 */
  onEscape: () => void;
  /** 视口变化（不进修订；由上层序列化保存）。 */
  onViewChange: (viewport: ViewportState) => void;
}

export interface StageHandle {
  dispose(): void;
  /** 应用外部视口（适窗、窗口变化时）。 */
  setViewport(viewport: ViewportState): void;
  /** 当前视口。 */
  viewport(): ViewportState;
  /** 适窗到当前容器尺寸。 */
  fit(): void;
  /** 倍率显示（如「150%」）。 */
  zoomLabel(): string;
  /** 场景实像（PNG 对象 URL；控制器负责 revoke）。 */
  setSceneImage(url: string | null): void;
  /** 当前视口下画布可见设计尺寸（实像请求的目标参考）。 */
  visibleCanvasExtent(): { width: number; height: number };
  /** 更新切片叠加（不重建舞台与视口）。 */
  setSliceOverlay(data: SliceOverlayData | null): void;
}

interface FrameBox {
  node: StageNode;
  id: number;
  el: HTMLDivElement;
}

interface GestureRef {
  gesture: {
    active: boolean;
    mode: string;
    handle: string;
    start: Record<string, number | boolean>;
    startPoint: { x: number; y: number };
    nodeId: number;
  } | null;
  startZoom?: number;
  startTransform?: Record<string, number | boolean>;
  rotateCenter?: { x: number; y: number };
}

export function renderCanvasStage(
  container: HTMLElement,
  document: StageDocument | null,
  options: StageOptions,
): StageHandle {
  container.replaceChildren();
  if (!document) {
    container.textContent = "尚未新建或打开作品";
    return {
      dispose: () => {},
      setViewport: () => {},
      viewport: () => createViewport(),
      fit: () => {},
      zoomLabel: () => "100%",
      setSceneImage: () => {},
      visibleCanvasExtent: () => ({ width: 0, height: 0 }),
      setSliceOverlay: () => {},
    };
  }
  const doc = globalThis.document;
  const cw = document.canvasWidth ?? document.canvas_width ?? 1920;
  const ch = document.canvasHeight ?? document.canvas_height ?? 1080;
  let viewport = createViewport();
  // 首次打开：适窗到容器尺寸。
  const rect = container.getBoundingClientRect();
  viewport = fitViewport(viewport, cw, ch, rect.width || 800, rect.height || 600);

  const surface = doc.createElement("div");
  surface.className = "layout-canvas-surface";
  surface.style.position = "relative";
  surface.style.width = `${cw}px`;
  surface.style.height = `${ch}px`;
  surface.style.transformOrigin = "top left";
  container.appendChild(surface);

  // V4-19 任务10 · 主画布实像：共享场景求值的整幅 PNG 铺在画布底层，
  // 框覆盖层只画选择柄与占位描边；URL 由控制器创建并随新帧替换。
  const sceneImage = doc.createElement("img");
  sceneImage.className = "layout-scene-image";
  sceneImage.alt = "排版实像";
  sceneImage.style.position = "absolute";
  sceneImage.style.left = "0";
  sceneImage.style.top = "0";
  sceneImage.style.width = `${cw}px`;
  sceneImage.style.height = `${ch}px`;
  sceneImage.hidden = true;
  surface.appendChild(sceneImage);

  // V4-20 任务10 · 切片叠加：实际切片区域、序号、所选片与主体覆盖检查（不拦截手势）。
  const sliceLayer = doc.createElement("div");
  sliceLayer.className = "layout-slice-overlay";
  sliceLayer.style.position = "absolute";
  sliceLayer.style.left = "0";
  sliceLayer.style.top = "0";
  sliceLayer.style.width = `${cw}px`;
  sliceLayer.style.height = `${ch}px`;
  sliceLayer.style.pointerEvents = "none";
  sliceLayer.hidden = true;
  surface.appendChild(sliceLayer);
  let sliceOverlay: SliceOverlayData | null = options.sliceOverlay ?? null;
  function renderSliceOverlay(): void {
    sliceLayer.replaceChildren();
    const data = sliceOverlay;
    if (!data) {
      sliceLayer.hidden = true;
      return;
    }
    sliceLayer.hidden = false;
    const scaleX = data.canvasWidth / Math.max(1, data.targetWidth);
    const scaleY = data.canvasHeight / Math.max(1, data.targetHeight);
    for (const line of data.lines ?? []) {
      const selected = data.selectedIndex !== null && line.index === data.selectedIndex;
      const box = doc.createElement("div");
      box.className = "layout-slice-box" + (selected ? " selected" : "");
      box.dataset.sliceIndex = String(line.index);
      box.dataset.ordinal = String(line.ordinal);
      box.style.position = "absolute";
      box.style.left = `${line.x * scaleX}px`;
      box.style.top = `${line.y * scaleY}px`;
      box.style.width = `${Math.max(1, line.width * scaleX)}px`;
      box.style.height = `${Math.max(1, line.height * scaleY)}px`;
      box.style.boxSizing = "border-box";
      box.style.border = selected ? "2px solid #ffd166" : "1px dashed rgba(255,255,255,0.85)";
      box.style.background = selected ? "rgba(255,209,102,0.16)" : "transparent";
      const label = doc.createElement("span");
      label.className = "layout-slice-ordinal";
      label.textContent = String(line.ordinal);
      box.appendChild(label);
      sliceLayer.appendChild(box);
    }
    if (data.showForeground) {
      for (const fg of data.foregrounds ?? []) {
        const canvas = doc.createElement("canvas");
        canvas.className = "layout-fg-coverage-layer";
        canvas.dataset.nodeId = String(fg.nodeId);
        canvas.dataset.coveragePermille = String(fg.coveragePermille);
        canvas.width = Math.max(1, fg.previewWidth);
        canvas.height = Math.max(1, fg.previewHeight);
        canvas.style.position = "absolute";
        canvas.style.left = `${fg.x}px`;
        canvas.style.top = `${fg.y}px`;
        canvas.style.width = `${fg.width}px`;
        canvas.style.height = `${fg.height}px`;
        canvas.style.transformOrigin = "center";
        const flipX = fg.flipH ? " scaleX(-1)" : "";
        const flipY = fg.flipV ? " scaleY(-1)" : "";
        canvas.style.transform = `rotate(${fg.angleMillideg / 1000}deg)${flipX}${flipY}`;
        const ctx = typeof canvas.getContext === "function" ? canvas.getContext("2d") : null;
        if (ctx && typeof ctx.createImageData === "function") {
          try {
            const image = ctx.createImageData(canvas.width, canvas.height);
            for (let i = 0; i < canvas.width * canvas.height; i += 1) {
              const alpha = Math.max(0, Math.min(255, Number(fg.preview[i] ?? 0)));
              image.data[i * 4] = 255;
              image.data[i * 4 + 1] = 80;
              image.data[i * 4 + 2] = 180;
              image.data[i * 4 + 3] = Math.round(alpha * 0.5);
            }
            ctx.putImageData(image, 0, 0);
          } catch {
            /* 无真实画布时仅保留叠加节点 */
          }
        }
        sliceLayer.appendChild(canvas);
      }
    }
  }
  renderSliceOverlay();

  // 手势编辑只作用于临时副本与 DOM 预览；确认后由上层重新渲染。
  const gestureState: GestureRef & { document: StageDocument | null } = {
    document: cloneDocument(document),
    gesture: null,
  };
  const panState = { active: false, startX: 0, startY: 0, panX: 0, panY: 0, moved: false };
  // 框内取景：起点与起始中心。
  const framing = {
    active: false,
    nodeId: 0,
    startX: 0,
    startY: 0,
    centerStartX: 500,
    centerStartY: 500,
    scaleStart: 100,
    previewCenterX: 500,
    previewCenterY: 500,
    previewScale: 100,
  };

  function cloneDocument(d: StageDocument | null): StageDocument | null {
    if (!d) return null;
    return JSON.parse(JSON.stringify(d)) as StageDocument;
  }

  function nodeIdOf(node: StageNode | null): number | null {
    const id = node?.node_id ?? node?.nodeId;
    return typeof id === "number" ? id : null;
  }

  function collectFrames(node: StageNode | null, out: StageNode[] = []): StageNode[] {
    if (!node) return out;
    if (node.kind && typeof node.kind === "object" && "Frame" in node.kind) out.push(node);
    for (const child of node.children ?? []) collectFrames(child, out);
    return out;
  }

  function findNode(node: StageNode | null, id: number): StageNode | null {
    if (!node) return null;
    if (nodeIdOf(node) === id) return node;
    for (const child of node.children ?? []) {
      const found = findNode(child, id);
      if (found) return found;
    }
    return null;
  }

  function applyViewport(): void {
    surface.style.transform = `translate(${viewport.panX}px, ${viewport.panY}px) scale(${viewport.zoom})`;
  }

  function notifyView(): void {
    options.onViewChange({ ...viewport });
  }

  /** 内留白后的可见照片区（设计像素）。 */
  function innerRect(node: StageNode): { x: number; y: number; width: number; height: number } {
    const t = node.transform ?? {};
    const x = Number(t.x ?? 0);
    const y = Number(t.y ?? 0);
    const width = Number(t.width ?? 0);
    const height = Number(t.height ?? 0);
    let inner = 0;
    const kind = node.kind;
    if (kind && typeof kind === "object" && "Frame" in kind) {
      const border = (kind as { Frame?: { border?: Record<string, number> } }).Frame?.border;
      inner = (((border?.outer_pad_permille ?? 0) + (border?.inner_pad_permille ?? 0)) / 1000)
        * Math.min(width, height);
    }
    return {
      x: x + inner,
      y: y + inner,
      width: Math.max(0, width - 2 * inner),
      height: Math.max(0, height - 2 * inner),
    };
  }

  function makeHandle(kind: "nw" | "ne" | "sw" | "se" | "rot", frameId: number): HTMLDivElement {
    const handle = doc.createElement("div");
    handle.className = `layout-handle layout-handle-${kind}`;
    handle.dataset.handle = kind;
    handle.dataset.nodeId = String(frameId);
    handle.tabIndex = -1;
    return handle;
  }

  const frames: FrameBox[] = [];
  const frameNodes = collectFrames(document.root ?? null);
  for (const node of frameNodes) {
    const id = nodeIdOf(node);
    if (id === null) continue;
    const t = node.transform ?? {};
    const el = doc.createElement("div");
    el.className = "layout-frame" + (id === options.selectedId ? " selected" : "");
    el.dataset.nodeId = String(id);
    el.style.position = "absolute";
    el.style.left = `${t.x ?? 0}px`;
    el.style.top = `${t.y ?? 0}px`;
    el.style.width = `${t.width ?? 100}px`;
    el.style.height = `${t.height ?? 100}px`;
    el.style.boxSizing = "border-box";
    el.style.transform = `rotate(${(Number(t.angle_millideg ?? 0)) / 1000}deg)`;
    el.style.border = node.locked ? "2px dashed #888" : "1px solid #c9a961";
    el.style.background = "rgba(201,169,97,0.12)";
    el.style.cursor = node.locked ? "not-allowed" : (options.framingNodeId === id ? "grab" : "move");
    el.setAttribute("role", "button");
    el.setAttribute("aria-label", node.name || `画框 ${id}`);
    el.tabIndex = 0;

    const revert = (start: Record<string, number | boolean>): void => {
      el.style.left = `${start.x ?? 0}px`;
      el.style.top = `${start.y ?? 0}px`;
      el.style.width = `${start.width ?? 100}px`;
      el.style.height = `${start.height ?? 100}px`;
      el.style.transform = `rotate(${Number(start.angle_millideg ?? 0) / 1000}deg)`;
    };

    // 框内取景：拖动改中心，滚轮改相对缩放；一次提交（或 Esc 取消）。
    el.addEventListener("pointerdown", (event: Event) => {
      const e = event as PointerEvent;
      if (options.framingNodeId !== id) {
        options.onSelect(id);
        if (node.locked) return;
        // 命中点映射到设计像素；手势按设计像素推进。
        const start = { ...toTransform(node.transform) };
        beginGesture(gestureState, { nodeId: id, mode: "move", handle: undefined, point: { x: e.clientX, y: e.clientY }, revision: 0 });
        gestureState.startZoom = viewport.zoom;
        gestureState.startTransform = start;
        el.setPointerCapture?.(e.pointerId);
        e.preventDefault();
        return;
      }
      // 框内取景拖动。
      const inner = innerRect(node);
      const frame = findNode(document.root ?? null, id);
      const kind = frame?.kind as { Frame?: { framing?: Record<string, number> } } | undefined;
      framing.active = true;
      framing.nodeId = id;
      framing.startX = e.clientX;
      framing.startY = e.clientY;
      framing.centerStartX = Number(kind?.Frame?.framing?.center_x_permille ?? 500);
      framing.centerStartY = Number(kind?.Frame?.framing?.center_y_permille ?? 500);
      framing.scaleStart = Number(kind?.Frame?.framing?.scale_percent ?? 100);
      framing.previewCenterX = framing.centerStartX;
      framing.previewCenterY = framing.centerStartY;
      framing.previewScale = framing.scaleStart;
      el.setPointerCapture?.(e.pointerId);
      e.preventDefault();
    });
    el.addEventListener("pointermove", (event: Event) => {
      const e = event as PointerEvent;
      // 外框手势：视口位移 → 设计像素。
      const gesture = gestureState.gesture;
      if (gesture?.active) {
        const zoomNow = viewport.zoom;
        const dxDesign = (e.clientX - gesture.startPoint.x) / zoomNow;
        const dyDesign = (e.clientY - gesture.startPoint.y) / zoomNow;
        const start = gesture.start;
        const next = { ...start };
        if (gesture.mode === "move") {
          next.x = Number(start.x) + Math.round(dxDesign);
          next.y = Number(start.y) + Math.round(dyDesign);
        }
        previewTransform(el, next);
        return;
      }
      if (framing.active && framing.nodeId === id) {
        const frame = findNode(document.root ?? null, id);
        const inner = innerRect(frame ?? ({} as StageNode));
        const dxDesign = (e.clientX - framing.startX) / viewport.zoom;
        const dyDesign = (e.clientY - framing.startY) / viewport.zoom;
        const delta = framingCenterDelta(dxDesign, dyDesign, inner.width, inner.height);
        framing.previewCenterX = clampCenter(framing.centerStartX + delta.dxPermille);
        framing.previewCenterY = clampCenter(framing.centerStartY + delta.dyPermille);
        // 取景预览叠加：用取景标记显示中心位置。
        el.style.setProperty("--framing-cx", `${framing.previewCenterX / 10}%`);
        el.style.setProperty("--framing-cy", `${framing.previewCenterY / 10}%`);
      }
    });
    const endPointer = (event: Event): void => {
      const e = event as PointerEvent;
      const gesture = gestureState.gesture;
      if (gesture?.active && gesture.mode === "move") {
        const zoomNow = viewport.zoom;
        const dxDesign = (e.clientX - gesture.startPoint.x) / zoomNow;
        const dyDesign = (e.clientY - gesture.startPoint.y) / zoomNow;
        const start = gesture.start;
        const next = { ...start };
        next.x = Number(start.x) + Math.round(dxDesign);
        next.y = Number(start.y) + Math.round(dyDesign);
        const unchanged = Number(next.x) === Number(start.x) && Number(next.y) === Number(start.y);
        gestureState.gesture = null;
        if (unchanged) {
          revert(start);
          return;
        }
        const onFailure = (): void => revert(start);
        void options.onCommit(gesture.nodeId, next).then((ok) => {
          if (!ok) onFailure();
        }, onFailure);
        return;
      }
      if (framing.active && framing.nodeId === id) {
        framing.active = false;
        const changed = framing.previewCenterX !== framing.centerStartX
          || framing.previewCenterY !== framing.centerStartY;
        if (!changed) return;
        void options.onFramingCommit(id, {
          fit: "Fill",
          scale_percent: framing.previewScale,
          center_x_permille: framing.previewCenterX,
          center_y_permille: framing.previewCenterY,
        });
      }
    };
    el.addEventListener("pointerup", endPointer);
    el.addEventListener("pointercancel", () => {
      const gesture = gestureState.gesture;
      cancelGesture(gestureState);
      if (gesture?.start) revert(gesture.start);
      if (framing.active) {
        framing.active = false;
        options.onEscape();
      }
    });

    // 选中框：四角缩放柄 + 旋转柄。
    if (id === options.selectedId && !node.locked) {
      for (const kind of ["nw", "ne", "sw", "se", "rot"] as const) {
        const handle = makeHandle(kind, id);
        if (kind === "rot") {
          handle.style.position = "absolute";
          handle.style.left = "50%";
          handle.style.top = "-22px";
          handle.style.marginLeft = "-6px";
        }
        handle.addEventListener("pointerdown", (event: Event) => {
          const e = event as PointerEvent;
          const frame = findNode(gestureState.document?.root ?? null, id);
          if (!frame) return;
          const mode = kind === "rot" ? "rotate" : "resize";
          beginGesture(gestureState, {
            nodeId: id,
            mode,
            handle: kind === "rot" ? undefined : kind,
            point: { x: e.clientX, y: e.clientY },
            revision: 0,
          });
          gestureState.startZoom = viewport.zoom;
          if (mode === "rotate") {
            // 旋转中心在视图坐标下固定（旋转不改中心）；角度差对均匀缩放不变。
            const t = frame.transform ?? {};
            const cx = Number(t.x ?? 0) + Number(t.width ?? 0) / 2;
            const cy = Number(t.y ?? 0) + Number(t.height ?? 0) / 2;
            const centerView = designToViewport(viewport, cx, cy);
            gestureState.rotateCenter = centerView;
          }
          el.setPointerCapture?.(e.pointerId);
          e.preventDefault();
          e.stopPropagation();
        });
        handle.addEventListener("pointermove", (event: Event) => {
          const e = event as PointerEvent;
          const gesture = (gestureState as GestureRef).gesture;
          if (!gesture?.active) return;
          const dxDesign = (e.clientX - gesture.startPoint.x) / viewport.zoom;
          const dyDesign = (e.clientY - gesture.startPoint.y) / viewport.zoom;
          const next = gesture.mode === "rotate"
            ? rotatePreview(gesture, e.clientX, e.clientY)
            : resizePreview(gesture, dxDesign, dyDesign);
          previewTransform(el, next);
        });
        const endHandle = (event: Event): void => {
          const e = event as PointerEvent;
          const gesture = gestureState.gesture;
          if (!gesture?.active) return;
          const dxDesign = (e.clientX - gesture.startPoint.x) / viewport.zoom;
          const dyDesign = (e.clientY - gesture.startPoint.y) / viewport.zoom;
          const next = gesture.mode === "rotate"
            ? rotatePreview(gesture, e.clientX, e.clientY)
            : resizePreview(gesture, dxDesign, dyDesign);
          gestureState.gesture = null;
          if (sameNumbers(next, gesture.start)) {
            revert(gesture.start);
            return;
          }
          void options.onCommit(id, next).then(() => undefined, () => revert(gesture.start));
        };
        handle.addEventListener("pointerup", endHandle);
        handle.addEventListener("pointercancel", () => {
          const gesture = gestureState.gesture;
          cancelGesture(gestureState);
          if (gesture?.start) revert(gesture.start);
        });
        el.appendChild(handle);
      }
    }
    surface.appendChild(el);
    frames.push({ node, id, el });
  }

  function previewTransform(el: HTMLElement, next: Record<string, number | boolean>): void {
    el.style.left = `${next.x ?? 0}px`;
    el.style.top = `${next.y ?? 0}px`;
    el.style.width = `${next.width ?? 100}px`;
    el.style.height = `${next.height ?? 100}px`;
    el.style.transform = `rotate(${Number(next.angle_millideg ?? 0) / 1000}deg)`;
  }

  function resizePreview(
    gesture: { handle: string; start: Record<string, number | boolean> },
    dxDesign: number,
    dyDesign: number,
  ): Record<string, number | boolean> {
    const start = gesture.start;
    const next = { ...start };
    const minSide = 1;
    const east = gesture.handle.includes("e");
    const west = gesture.handle.includes("w");
    const south = gesture.handle.includes("s");
    const north = gesture.handle.includes("n");
    if (east) next.width = Math.max(minSide, Number(start.width) + Math.round(dxDesign));
    if (south) next.height = Math.max(minSide, Number(start.height) + Math.round(dyDesign));
    if (west) {
      const w = Math.max(minSide, Number(start.width) - Math.round(dxDesign));
      next.x = Number(start.x) + (Number(start.width) - w);
      next.width = w;
    }
    if (north) {
      const h = Math.max(minSide, Number(start.height) - Math.round(dyDesign));
      next.y = Number(start.y) + (Number(start.height) - h);
      next.height = h;
    }
    return next;
  }

  /** 旋转预览：视图坐标下相对框中心的角度差（均匀缩放不改变角度）。 */
  function rotatePreview(
    gesture: { start: Record<string, number | boolean>; startPoint: { x: number; y: number } },
    currentX: number,
    currentY: number,
  ): Record<string, number | boolean> {
    const center = (gestureState as GestureRef).rotateCenter ?? { x: 0, y: 0 };
    const a0 = Math.atan2(gesture.startPoint.y - center.y, gesture.startPoint.x - center.x);
    const a1 = Math.atan2(currentY - center.y, currentX - center.x);
    const deg = Math.round(((a1 - a0) * 180) / Math.PI * 1000);
    return {
      ...gesture.start,
      angle_millideg: ((Number(gesture.start.angle_millideg) + deg) % 360000 + 360000) % 360000,
    };
  }

  interface GestureRef {
    gesture: {
      active: boolean;
      mode: string;
      handle: string;
      start: Record<string, number | boolean>;
      startPoint: { x: number; y: number };
      nodeId: number;
    } | null;
    startZoom?: number;
    startTransform?: Record<string, number | boolean>;
    rotateCenter?: { x: number; y: number };
  }

  function sameNumbers(a: Record<string, number | boolean>, b: Record<string, number | boolean>): boolean {
    return Number(a.x) === Number(b.x)
      && Number(a.y) === Number(b.y)
      && Number(a.width) === Number(b.width)
      && Number(a.height) === Number(b.height)
      && Number(a.angle_millideg) === Number(b.angle_millideg);
  }

  function toTransform(t?: Record<string, number | boolean>): Record<string, number | boolean> {
    return {
      x: Number(t?.x ?? 0),
      y: Number(t?.y ?? 0),
      width: Number(t?.width ?? 1),
      height: Number(t?.height ?? 1),
      angle_millideg: Number(t?.angle_millideg ?? 0),
      flip_h: t?.flip_h === true,
      flip_v: t?.flip_v === true,
    };
  }

  // 空白区：拖动平移（抓手），单击取消选择。
  container.style.cursor = "grab";
  const onPointerDown = (event: Event): void => {
    const e = event as PointerEvent;
    if (e.target !== container) return;
    panState.active = true;
    panState.moved = false;
    panState.startX = e.clientX;
    panState.startY = e.clientY;
    panState.panX = viewport.panX;
    panState.panY = viewport.panY;
    container.setPointerCapture?.(e.pointerId);
  };
  const onPointerMove = (event: Event): void => {
    const e = event as PointerEvent;
    if (!panState.active) return;
    const dx = e.clientX - panState.startX;
    const dy = e.clientY - panState.startY;
    if (dx !== 0 || dy !== 0) panState.moved = true;
    viewport = panBy({ zoom: viewport.zoom, panX: panState.panX, panY: panState.panY }, dx, dy);
    applyViewport();
  };
  const onPointerUp = (event: Event): void => {
    const e = event as PointerEvent;
    if (!panState.active) return;
    panState.active = false;
    if (!panState.moved && e.target === container) {
      options.onSelect(null);
    }
    notifyView();
  };
  const onWheel = (event: Event): void => {
    const e = event as WheelEvent;
    e.preventDefault();
    const rectNow = container.getBoundingClientRect();
    const anchorX = e.clientX - rectNow.left;
    const anchorY = e.clientY - rectNow.top;
    // 连续缩放：滚轮向下缩小。
    const factor = Math.pow(1.0015, -e.deltaY);
    viewport = zoomAt(viewport, factor, anchorX, anchorY);
    applyViewport();
    notifyView();
  };
  const onEscapeKey = (event: Event): void => {
    const e = event as KeyboardEvent;
    if (e.key !== "Escape") return;
    if (framing.active || options.framingNodeId !== null) {
      options.onEscape();
    }
  };

  container.addEventListener("pointerdown", onPointerDown);
  container.addEventListener("pointermove", onPointerMove);
  container.addEventListener("pointerup", onPointerUp);
  container.addEventListener("wheel", onWheel, { passive: false });
  const ownerWindow = container.ownerDocument?.defaultView ?? null;
  ownerWindow?.addEventListener("keydown", onEscapeKey);

  applyViewport();

  return {
    dispose(): void {
      cancelGesture(gestureState as never);
      ownerWindow?.removeEventListener("keydown", onEscapeKey);
      container.removeEventListener("pointerdown", onPointerDown);
      container.removeEventListener("pointermove", onPointerMove);
      container.removeEventListener("pointerup", onPointerUp);
      container.removeEventListener("wheel", onWheel);
      container.replaceChildren();
    },
    setViewport(next: ViewportState): void {
      viewport = { ...next };
      applyViewport();
    },
    viewport(): ViewportState {
      return { ...viewport };
    },
    fit(): void {
      const rectNow = container.getBoundingClientRect();
      viewport = fitViewport(createViewport(), cw, ch, rectNow.width || 800, rectNow.height || 600);
      applyViewport();
      notifyView();
    },
    zoomLabel(): string {
      return `${zoomPercent(viewport)}%`;
    },
    setSceneImage(url: string | null): void {
      if (url === null) {
        sceneImage.hidden = true;
        sceneImage.removeAttribute("src");
        return;
      }
      sceneImage.src = url;
      sceneImage.hidden = false;
    },
    setSliceOverlay(data: SliceOverlayData | null): void {
      sliceOverlay = data;
      renderSliceOverlay();
    },
    visibleCanvasExtent(): { width: number; height: number } {
      // 视口内可见的画布设计尺寸（左右/上下取交集）。
      const rectNow = container.getBoundingClientRect();
      const left = Math.max(0, -viewport.panX) / viewport.zoom;
      const top = Math.max(0, -viewport.panY) / viewport.zoom;
      const right = Math.min(cw, (rectNow.width - viewport.panX) / viewport.zoom);
      const bottom = Math.min(ch, (rectNow.height - viewport.panY) / viewport.zoom);
      return {
        width: Math.max(0, Math.round(right - left)),
        height: Math.max(0, Math.round(bottom - top)),
      };
    },
  };
}

/** 画布舞台返回类型。 */
export type CanvasStage = ReturnType<typeof renderCanvasStage>;
