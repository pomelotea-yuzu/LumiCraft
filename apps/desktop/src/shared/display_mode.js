// V3-03/3.4：送显模式判定与显示环境代次（纯逻辑，可单测）。
//
// 这里只回答两件事：当前该按哪个色域出帧，以及显示环境是否变了。
// 它不猜屏幕物理色域——没有可靠依据或广色域画布不可用时一律回退 sRGB，
// 与 design「绘制目标不确定就切回 sRGB」「不凭屏幕名推断色域」一致。
export const SRGB = "srgb";
export const DISPLAY_P3 = "display-p3";

/**
 * 依据「画布能否用 P3 上下文且色块读回未被钳死」决定送显目标。
 *
 * @param {object} probe
 * @param {boolean} probe.p3ContextUsable 能否创建 display-p3 的 2D 上下文
 * @param {boolean} probe.p3RoundTripOk   色块读回证明 P3 码值未被当作 sRGB 改写
 * @returns {"srgb"|"display-p3"}
 */
export function chooseDisplayTarget(probe) {
  if (probe?.p3ContextUsable && probe?.p3RoundTripOk) return DISPLAY_P3;
  return SRGB;
}

/**
 * 创建一份显示模式状态：目标 + 环境代次。换屏时推进代次并按需改目标。
 * 代次只增不减，连续通知合并成一次递增即可（何时通知由宿主编排）。
 */
export function createDisplayMode(initial = SRGB) {
  let target = initial === DISPLAY_P3 ? DISPLAY_P3 : SRGB;
  let generation = 0;
  return {
    get target() {
      return target;
    },
    get generation() {
      return generation;
    },
    /** 显示环境变化：合并后的通知调用一次。返回是否真的变化。 */
    onEnvironmentChange(nextTarget, forceGeneration = false) {
      const next = nextTarget === DISPLAY_P3 ? DISPLAY_P3 : SRGB;
      const changed = next !== target || forceGeneration;
      target = next;
      if (changed) generation += 1;
      return changed;
    },
    snapshot() {
      return { target, generation };
    },
  };
}

/**
 * 探测画布的 Display P3 能力：创建 display-p3 上下文、写入已知 P3 色块、读回比对。
 * 浏览器/WebView 不支持该色域或读回被改写时返回不可用，宿主导回 sRGB。
 * 纯函数式：依赖注入 canvas 工厂，便于在 Node 测试里用替身验证两条分支。
 *
 * @param {() => {getContext: Function, width: number, height: number}} makeCanvas
 */
export function probeDisplayP3(makeCanvas) {
  try {
    const canvas = makeCanvas();
    if (!canvas || typeof canvas.getContext !== "function") {
      return { p3ContextUsable: false, p3RoundTripOk: false };
    }
    const ctx = canvas.getContext("2d", { colorSpace: DISPLAY_P3 });
    if (!ctx || typeof ctx.getContextAttributes !== "function") {
      return { p3ContextUsable: false, p3RoundTripOk: false };
    }
    // 有的实现忽略 colorSpace 选项：读回实际上下文色域，不是 P3 就不算可用。
    const attrs = ctx.getContextAttributes();
    const usable = attrs?.colorSpace === DISPLAY_P3;
    let roundTripOk = false;
    if (usable && typeof ctx.putImageData === "function" && typeof ctx.getImageData === "function") {
      const sample = [240, 0, 0, 255];
      const image = { data: new Uint8ClampedArray(sample), width: 1, height: 1 };
      ctx.putImageData(image, 0, 0);
      const back = ctx.getImageData(0, 0, 1, 1).data;
      // 允许量化误差 ±1；关键是不能把 P3 红钳成 sRGB 的 255 或被改写。
      roundTripOk = Math.abs(back[0] - sample[0]) <= 1
        && Math.abs(back[1] - sample[1]) <= 1
        && Math.abs(back[2] - sample[2]) <= 1;
    }
    return { p3ContextUsable: usable, p3RoundTripOk: roundTripOk };
  } catch {
    return { p3ContextUsable: false, p3RoundTripOk: false };
  }
}
