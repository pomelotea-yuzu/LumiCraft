// 滑块输入来源与收尾决策（C05 / B03；V4-05 迁为严格 TS）。
// 一段输入只有一个收尾：指针在 pointerup、键盘在 keyup、辅助功能在单次 change。
// 浏览器为键盘与辅助功能合成 change，这类 change 不得二次确认；窗口失焦取消优先。

export type SliderSource = "pointer" | "key" | "assist";
export type SliderAction = "finish" | "cancel";

export interface SliderGesture {
  pointerDown(): boolean;
  keyPressed(): boolean;
  keyReleased(): SliderAction | null;
  changed(): SliderAction | null;
  pointerUp(): SliderAction | null;
  elementBlur(): SliderAction | null;
  windowBlur(): SliderAction | null;
  pointerCancel(): SliderAction | null;
  readonly active: boolean;
}

export function createSliderGesture(): SliderGesture {
  let source: SliderSource | null = null;
  let keyDown = false;
  let justSettled = false; // 刚由 keyup/pointerup 收尾：紧随的合成 change 不再确认

  function pointerDown(): boolean {
    // 同窗口另一输入不得接管在途键盘手势
    if (source === "key" && keyDown) return false;
    source = "pointer";
    return true;
  }

  function keyPressed(): boolean {
    if (source === "pointer") return false;
    source = "key";
    keyDown = true; // 自动重复不会翻转它：连发至抬键是一段
    justSettled = false;
    return true;
  }

  function keyReleased(): SliderAction | null {
    if (source !== "key") return null;
    keyDown = false;
    source = null;
    justSettled = true;
    return "finish";
  }

  function changed(): SliderAction | null {
    // 键盘抬键紧跟的 change 是合成事件，不再确认
    if (justSettled) {
      justSettled = false;
      return null;
    }
    if (source === "pointer" || keyDown) return null; // 在途的合成 change 不二次确认
    // 无在途指针/键盘：辅助功能单步的 change，独立一段、即时收尾
    return "finish";
  }

  function pointerUp(): SliderAction | null {
    if (source !== "pointer") return null;
    source = null;
    justSettled = true;
    return "finish";
  }

  function elementBlur(): SliderAction | null {
    // 同窗口控件失焦只允许键盘手势收尾
    if (source === "key" && keyDown) {
      keyDown = false;
      source = null;
      return "finish";
    }
    return null;
  }

  function windowBlur(): SliderAction | null {
    // 窗口失焦取消优先，任何来源的在途手势都作废
    const had = source !== null;
    source = null;
    keyDown = false;
    justSettled = true;
    return had ? "cancel" : null;
  }

  function pointerCancel(): SliderAction | null {
    const had = source !== null;
    source = null;
    keyDown = false;
    justSettled = true;
    return had ? "cancel" : null;
  }

  return {
    pointerDown, keyPressed, keyReleased, changed, pointerUp,
    elementBlur, windowBlur, pointerCancel,
    get active(): boolean { return source !== null; },
  };
}
