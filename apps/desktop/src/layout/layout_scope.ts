// V4-19 任务1 · 排版工作区的作用域、交接与释放（纯逻辑，严格 TS）。
// 从桌面壳抽出的排版接线状态：键盘只落在激活的排版工作区，
// 组图交接与监听登记随实例释放。本模块不碰 DOM、不发命令。

/** 撤销／重做快捷键在当前上下文的去向。 */
export type LayoutKeyAction = "layout-undo" | "layout-redo" | "none";

/** ⌘Z/⇧⌘Z 判定所需的按键信息。 */
export interface KeyEventShape {
  metaKey?: boolean;
  ctrlKey?: boolean;
  shiftKey?: boolean;
  key: string;
}

/**
 * 排版激活时的撤销／重做作用域判定。
 * 只有排版工作区激活且无对话框遮挡时接走 ⌘Z/⇧⌘Z；其余一律交还壳层（none）。
 */
export function layoutKeyAction(
  active: boolean,
  dialogOpen: boolean,
  event: KeyEventShape,
): LayoutKeyAction {
  if (!active || dialogOpen) return "none";
  if (!(event.metaKey === true || event.ctrlKey === true)) return "none";
  if (event.key.toLowerCase() !== "z") return "none";
  return event.shiftKey ? "layout-redo" : "layout-undo";
}

/** 排版作品定位：组图交接与最近作品恢复共用。 */
export interface LayoutTarget {
  assetId: string;
  revision: number;
  name: string;
}

/** 组图→排版的待带入交接。 */
export interface LayoutHandoff {
  setId: string;
  displayName: string;
  onReady?: (target: LayoutTarget) => void;
  onCancel?: () => void;
}

/** 交接状态机：同一时刻至多一件待带入的组图。 */
export interface HandoffState {
  handoff: LayoutHandoff | null;
}

export function createHandoffState(): HandoffState {
  return { handoff: null };
}

/** 登记待带入组图：已有交接先按取消归还，再落新交接。 */
export function setHandoff(state: HandoffState, handoff: LayoutHandoff): void {
  const previous = state.handoff;
  state.handoff = { ...handoff };
  if (previous?.onCancel) previous.onCancel();
}

/** 取走待带入组图（供「带入组图…」按钮）：取走后不再持有。 */
export function takeHandoff(state: HandoffState): LayoutHandoff | null {
  const handoff = state.handoff;
  state.handoff = null;
  return handoff;
}

/** 丢弃待带入组图并触发取消归还（关闭工作区时）。 */
export function clearHandoff(state: HandoffState): void {
  const handoff = state.handoff;
  state.handoff = null;
  if (handoff?.onCancel) handoff.onCancel();
}

/** 当前是否有待带入交接（按钮显隐与可用性）。 */
export function hasHandoff(state: HandoffState): boolean {
  return state.handoff !== null;
}

/** 交接是否仍指向同一件组图（核对完成前的归属核对）。 */
export function handoffForSet(state: HandoffState, setId: string): boolean {
  return state.handoff !== null && state.handoff.setId === setId;
}

/** 一次性监听登记：dispose 时全部移除，返回反注册函数。 */
export interface ListenerRegistry {
  /** 目标允许为 null（可选元素不存在时登记成为空操作）。 */
  add(target: EventTarget | null, type: string, handler: EventListener, options?: AddEventListenerOptions): void;
  addTimer(id: number): void;
  addDisposer(fn: () => void): void;
  /** 移除指定目标上指定类型的登记监听（关闭工作区时移除键盘作用域）。 */
  remove(target: EventTarget, type: string): void;
  dispose(): void;
  /** 已登记的监听数（测试观察用）。 */
  readonly size: number;
}

export function createListenerRegistry(): ListenerRegistry {
  const listeners: Array<{ target: EventTarget; type: string; handler: EventListener; options?: AddEventListenerOptions }> = [];
  const timers: number[] = [];
  const disposers: Array<() => void> = [];
  let disposed = false;
  const removeFromIndex = (index: number): void => {
    const item = listeners[index];
    if (!item) return;
    item.target.removeEventListener(item.type, item.handler, item.options);
    listeners.splice(index, 1);
  };
  return {
    add(target, type, handler, options) {
      if (disposed || !target) return;
      target.addEventListener(type, handler, options);
      listeners.push({ target, type, handler, options });
    },
    addTimer(id) {
      if (disposed) return;
      timers.push(id);
    },
    addDisposer(fn) {
      if (disposed) return;
      disposers.push(fn);
    },
    remove(target, type) {
      for (let i = listeners.length - 1; i >= 0; i -= 1) {
        if (listeners[i].target === target && listeners[i].type === type) removeFromIndex(i);
      }
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      for (const item of listeners.reverse()) {
        item.target.removeEventListener(item.type, item.handler, item.options);
      }
      listeners.length = 0;
      for (const id of timers) clearTimeout(id);
      timers.length = 0;
      for (const fn of disposers.reverse()) {
        try {
          fn();
        } catch {
          // 释放失败不阻断其余释放。
        }
      }
      disposers.length = 0;
    },
    get size() {
      return listeners.length + timers.length + disposers.length;
    },
  };
}

/** 视图状态载荷：选择、倍率与平移，不进修订。 */
export interface LayoutViewState {
  selection: number[];
  zoom: number;
  panX: number;
  panY: number;
}

/** 组装视图状态序列化输入（供 serializeView 使用）。 */
export function viewStatePayload(
  selection: number[],
  zoom: number,
  panX: number,
  panY: number,
): LayoutViewState {
  return { selection: [...selection], zoom, panX, panY };
}
