// V3-04/1.3（审阅 R1）：单张打开时的路径接替决策。
//
// 「候选文件」与「当前会话」必须一起切换：只有打开成功）才让候选路径接替
// state.sourcePath。打开失败时保留原路径——会话、路径与版本仍指向原片，
// 「另存副本 / 重连 / 导出」才不会用到坏片路径。
//
// 纯逻辑、无 Tauri 依赖，便于单测钉住失败不换路径这一条。

/**
 * 返回打开后应采用的 sourcePath。
 * @param {string | null} currentPath 当前已开片的规范路径（空白态为 null）。
 * @param {{ ok: boolean, path?: string }} outcome 打开候选的结果。
 * @returns {string | null} 成功时为候选路径，失败时保持原路径。
 */
export function sourcePathAfterOpen(currentPath, outcome) {
  return outcome.ok ? outcome.path ?? null : currentPath;
}

/**
 * 单张打开的回执序号守卫（R1：过期回执丢弃）。
 *
 * 快速连续打开 A、B 时，A 的 `prod_open` 可能晚于 B 返回；若照常落地会把
 * 会话、路径与激活代次改回 A。`next()` 在发起新打开时推进序号，`isCurrent()`
 * 在两次 await 之后判定该回执是否仍属于最近一次打开；过期的直接丢弃。
 */
export function createOpenSequence() {
  let latest = 0;
  return {
    next() {
      latest += 1;
      return latest;
    },
    isCurrent(seq) {
      return seq === latest;
    },
  };
}