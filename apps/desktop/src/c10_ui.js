// C10 桌面入口的纯逻辑：项选择、目标范围、意图号与批次汇总。
// DOM 装配留在 production.js，这里只做可以用 Node 钉住的规则。

/** 按组清单顺序取目标，排除来源，去重。 */
export function orderedTargets(group, sourceId, selectedIds) {
  const selected = new Set(selectedIds || []);
  const seen = new Set();
  const targets = [];
  for (const entry of group?.entries || []) {
    const id = entry.photoId;
    if (!selected.has(id) || id === sourceId || seen.has(id)) continue;
    seen.add(id);
    targets.push(id);
  }
  return targets;
}

/** 项选择器：默认全不勾；圆盘两轴是独立 key，不合并。 */
export function createItemSelection(items) {
  const picked = new Set();
  const known = new Set((items || []).map((item) => item.key));
  return {
    toggle(key) {
      if (!known.has(key)) return;
      if (picked.has(key)) picked.delete(key);
      else picked.add(key);
    },
    set(keys) {
      picked.clear();
      for (const key of keys || []) if (known.has(key)) picked.add(key);
    },
    clear() {
      picked.clear();
    },
    keys() {
      return (items || []).filter((item) => picked.has(item.key)).map((item) => item.key);
    },
    count() {
      return picked.size;
    },
  };
}

/** 前端在发请求前分配递增意图号；服务按水位拒绝迟到命令。 */
export function nextIntent(current) {
  return (Number(current) || 0) + 1;
}

/** 批次回执汇总：不把跳过、无变化或失败报成已保存。 */
export function outcomeSummary(batch) {
  const tally = { saved: 0, unchanged: 0, skipped: 0, failed: 0, notRun: 0 };
  for (const item of batch?.items || []) {
    const kind = item?.outcome?.kind;
    if (kind && Object.hasOwn(tally, kind)) tally[kind] += 1;
    else tally.notRun += 1;
  }
  return tally;
}

/** 预设目录里可试用的条目；坏项保留但禁用。 */
export function usablePresets(entries) {
  return (entries || []).filter((entry) => entry.usable !== false);
}
