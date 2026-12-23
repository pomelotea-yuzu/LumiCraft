// V3-03/2.2 · 同图分割对照的纯状态：分界线位置与临时查看（按住 \）。
// 不碰 DOM、不缓存像素、不改历史；可被 node:test 直接复跑。
// 分界线只是两帧的合成方式，不影响当前修法、历史或输出选择。

/** 分界线在 [0,1] 之间；两侧最小可见宽度由 MIN_FRACTION 保证。 */
export const MIN_FRACTION = 0.04;

/** 新建分割对照状态：默认基准为原图，分界线居中，不处于临时查看。 */
export function createSplitCompareState(base = "original") {
  return { active: false, base, fraction: 0.5, temporary: false, sessionId: null };
}

/**
 * 夹取分界线比例：保证左右各留 MIN_FRACTION，避免一侧被完全盖住。
 * 输入非数或不有限时回退到当前值，不产生 NaN 传给渲染。
 */
export function clampFraction(value, fallback = 0.5) {
  if (typeof value !== "number" || !Number.isFinite(value)) return fallback;
  return Math.min(1 - MIN_FRACTION, Math.max(MIN_FRACTION, value));
}

/**
 * 由指针 x 与画布宽度算分界线比例；画布宽度非法时保持不变。
 */
export function fractionFromPointer(state, clientX, rectLeft, rectWidth) {
  if (!(rectWidth > 0) || typeof clientX !== "number" || !Number.isFinite(clientX)) {
    return state.fraction;
  }
  return clampFraction((clientX - rectLeft) / rectWidth, state.fraction);
}

/**
 * 临时查看：按住 \ 时整幅显示某一侧，松开恢复分界线。
 * side="base" 全显基准侧，side="current" 全显当前，其他值视为退出临时查看。
 * 这个切换只改显示，不改 base 也不会记步骤。
 */
export function setTemporary(state, side) {
  if (!state.active) return state;
  const temporary = side === "base" || side === "current";
  return { ...state, temporary, tempSide: temporary ? side : null };
}

/**
 * 合成可见区域：给定分界比例与是否临时查看，返回两侧应占据的区间 [0,f] 与 [f,1]。
 * 临时查看时一侧占满（f=0 或 f=1），另一侧为零宽；正常时按分界线。
 */
export function splitRegions(state) {
  if (state.temporary) {
    return state.tempSide === "base"
      ? { base: [0, 1], current: [1, 1] }
      : { base: [0, 0], current: [0, 1] };
  }
  const f = clampFraction(state.fraction);
  return { base: [0, f], current: [f, 1] };
}

/** 是否可用「本次修改前」基准：至少有一条上一步文档。 */
export function canUseBefore(historyView) {
  return Boolean(historyView && Array.isArray(historyView.undo) && historyView.undo.length > 0);
}
