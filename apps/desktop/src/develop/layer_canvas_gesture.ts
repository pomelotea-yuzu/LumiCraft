// V4-18/7 · 内容手柄与数值变换的手势结算（严格 TypeScript）。
// 慢开始、快速反向、松手即改选、Esc 与回执丢失都只保留原意图的末值：
// 手势期间不写历史，松手一次确认；身份不符则取消并恢复原位置。

export interface LayerTransformValues {
  center_x_permille: number;
  center_y_permille: number;
  scale_percent: number;
  angle_millideg: number;
  flip_h: boolean;
  flip_v: boolean;
}

export interface LayerGestureIdentity {
  nodeId: number;
  activation: number;
  revision: number;
  generation: number;
}

export interface LayerGestureBox {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface LayerHandle {
  kind: "center" | "nw" | "ne" | "se" | "sw";
  x: number;
  y: number;
}

export interface Point {
  x: number;
  y: number;
}

export interface LayerCanvasGestureOptions {
  onCommit: (nodeId: number, transform: LayerTransformValues) => Promise<unknown> | unknown;
  onPreview?: (nodeId: number, transform: LayerTransformValues) => void;
  onCancel?: (nodeId: number) => void;
}

export const SCALE_MIN = 1;
export const SCALE_MAX = 800;
export const HANDLE_RADIUS = 12;

export function handlesOf(box: LayerGestureBox): LayerHandle[] {
  const { x, y, width, height } = box;
  return [
    { kind: "center", x: x + width / 2, y: y + height / 2 },
    { kind: "nw", x, y },
    { kind: "ne", x: x + width, y },
    { kind: "se", x: x + width, y: y + height },
    { kind: "sw", x, y: y + height },
  ];
}

export function hitHandle(pointer: Point, handles: LayerHandle[], radius = HANDLE_RADIUS): LayerHandle | null {
  let best: LayerHandle | null = null;
  let bestDistance = radius;
  for (const handle of handles) {
    const distance = Math.hypot(pointer.x - handle.x, pointer.y - handle.y);
    if (distance <= bestDistance) {
      best = handle;
      bestDistance = distance;
    }
  }
  return best;
}

export function transformFromMove(
  base: LayerTransformValues,
  start: Point,
  pointer: Point,
  width: number,
  height: number,
): LayerTransformValues {
  if (!width || !height) return { ...base };
  const dx = (pointer.x - start.x) / width;
  const dy = (pointer.y - start.y) / height;
  return {
    ...base,
    center_x_permille: Math.round(base.center_x_permille + dx * 1000),
    center_y_permille: Math.round(base.center_y_permille + dy * 1000),
  };
}

export function transformFromScale(
  base: LayerTransformValues,
  center: Point,
  anchor: Point,
  pointer: Point,
): LayerTransformValues {
  const d0 = Math.hypot(anchor.x - center.x, anchor.y - center.y);
  const d1 = Math.hypot(pointer.x - center.x, pointer.y - center.y);
  if (!d0 || !Number.isFinite(d0)) return { ...base };
  const scale = Math.round(base.scale_percent * (d1 / d0));
  return {
    ...base,
    scale_percent: Math.max(SCALE_MIN, Math.min(SCALE_MAX, scale)),
  };
}

export function sameTransform(a: LayerTransformValues, b: LayerTransformValues): boolean {
  return a.center_x_permille === b.center_x_permille
    && a.center_y_permille === b.center_y_permille
    && a.scale_percent === b.scale_percent
    && a.angle_millideg === b.angle_millideg
    && a.flip_h === b.flip_h
    && a.flip_v === b.flip_v;
}

export function createLayerCanvasGesture(options: LayerCanvasGestureOptions) {
  let active: {
    identity: LayerGestureIdentity;
    base: LayerTransformValues;
    candidate: LayerTransformValues;
    start: Point;
    box: LayerGestureBox;
    kind: "move" | "scale";
    anchor: Point;
  } | null = null;
  let generation = 0;

  function begin(
    identity: LayerGestureIdentity,
    base: LayerTransformValues,
    kind: "move" | "scale",
    start: Point,
    box: LayerGestureBox,
  ) {
    const handles = handlesOf(box);
    const center = handles[0];
    const anchor = kind === "scale" ? handles.find((h) => h.kind === "se") ?? center : center;
    active = {
      identity: { ...identity },
      base: { ...base },
      candidate: { ...base },
      start: { ...start },
      box: { ...box },
      kind,
      anchor: { x: anchor.x, y: anchor.y },
    };
  }

  function move(pointer: Point) {
    if (!active) return null;
    active.candidate = active.kind === "move"
      ? transformFromMove(active.base, active.start, pointer, active.box.width, active.box.height)
      : transformFromScale(active.base, handlesOf(active.box)[0], active.anchor, pointer);
    options.onPreview?.(active.identity.nodeId, active.candidate);
    return active.candidate;
  }

  function cancel() {
    if (!active) return;
    const nodeId = active.identity.nodeId;
    active = null;
    generation += 1;
    options.onCancel?.(nodeId);
  }

  function finish(currentIdentity: LayerGestureIdentity): Promise<unknown> | null {
    if (!active) return null;
    const identity = active.identity;
    const candidate = active.candidate;
    const base = active.base;
    // 松手即改选、切版本、回执丢失、Esc 取消：身份不符一律不提交。
    const valid = identity.nodeId === currentIdentity.nodeId
      && identity.activation === currentIdentity.activation
      && identity.revision === currentIdentity.revision
      && identity.generation === currentIdentity.generation;
    active = null;
    generation += 1;
    if (!valid || sameTransform(base, candidate)) return null;
    return Promise.resolve(options.onCommit(identity.nodeId, candidate));
  }

  function invalidate() {
    generation += 1;
    if (active) active = null;
  }

  function snapshot() {
    return active ? { ...active, identity: { ...active.identity }, candidate: { ...active.candidate } } : null;
  }

  return { begin, move, finish, cancel, invalidate, snapshot };
}
