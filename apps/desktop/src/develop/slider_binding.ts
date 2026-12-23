// V4-05/2.1 · 正式滑杆绑定（严格 TS）：指针/键盘/辅助功能单步/失焦与控件即时回显。
// 控件在输入事件里立即更新读数与视觉；补丁交由手势控制器合并与确认。

import { createSliderGesture } from "../shared/slider_gesture.js";
import type { SliderAction } from "../shared/slider_gesture.js";

export interface SliderElement {
  value: string | number;
  addEventListener(type: string, listener: (event?: unknown) => void): void;
}

export interface WindowTarget {
  addEventListener(type: string, listener: () => void): void;
  removeEventListener(type: string, listener: () => void): void;
}

export interface SliderBindingDeps<Patch> {
  /** 读 el.value 后写读数。 */
  setReadout(): void;
  syncVisuals(): void;
  /** 记录滑杆原始输入（受控标签与数值）。 */
  traceTarget(value: number): void;
  apply(patches: Patch[]): Promise<unknown> | unknown;
  finish(): Promise<unknown> | unknown;
  cancel(): Promise<unknown> | unknown;
  fail(error: unknown): void;
  windowTarget: WindowTarget;
}

export function bindSliderControl<Patch>(
  el: SliderElement,
  patchOf: (value: number) => Patch,
  deps: SliderBindingDeps<Patch>,
): () => void {
  const gesture = createSliderGesture();
  const settle = (action: SliderAction | null): void => {
    if (!action) return;
    const run = action === "cancel" ? deps.cancel() : deps.finish();
    void Promise.resolve(run).catch((error) => deps.fail(error));
  };
  el.addEventListener("pointerdown", () => {
    gesture.pointerDown();
  });
  el.addEventListener("keydown", () => {
    gesture.keyPressed();
  });
  el.addEventListener("keyup", () => {
    settle(gesture.keyReleased());
  });
  el.addEventListener("input", () => {
    deps.setReadout();
    deps.syncVisuals();
    const value = Number(el.value);
    deps.traceTarget(value);
    void Promise.resolve(deps.apply([patchOf(value)])).catch((error) => deps.fail(error));
  });
  // 浏览器为键盘/辅助功能合成 change：只接受辅助功能单步的独立收尾。
  el.addEventListener("change", () => {
    settle(gesture.changed());
  });
  el.addEventListener("pointerup", () => {
    settle(gesture.pointerUp());
  });
  el.addEventListener("pointercancel", () => {
    settle(gesture.pointerCancel());
  });
  el.addEventListener("blur", () => {
    settle(gesture.elementBlur());
  });
  const onWindowBlur = (): void => {
    settle(gesture.windowBlur());
  };
  deps.windowTarget.addEventListener("blur", onWindowBlur);
  return () => deps.windowTarget.removeEventListener("blur", onWindowBlur);
}
