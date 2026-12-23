// V3-14/3.3 · 双覆盖对照的纯逻辑：把两个蒙版 ID 投影成两次只读覆盖请求，
// 并用请求序号守卫丢弃迟到回包。像素仍由服务 prod_mask_overlay 生成，前端不自行算权重。

/** 由蒙版列表投影成可对照的选项（只含稳定 id/name）。 */
export function compareOptions(masks) {
  if (!Array.isArray(masks)) return [];
  return masks
    .filter((m) => m && m.id != null && Number.isFinite(Number(m.id)))
    .map((m) => ({ id: Number(m.id), name: m.name || `蒙版 ${m.id}` }));
}

/** 找到蒙版 ID 在段内的序号（服务 maskIndex 用），找不到返回 null。 */
export function maskIndexById(masks, id) {
  const idx = (masks ?? []).findIndex((m) => Number(m.id) === Number(id));
  return idx < 0 ? null : idx;
}

/** 构造一次覆盖请求；缺蒙版或隐藏模式返回 null。 */
export function compareRequest(mode, maskIndex) {
  if (mode === "hidden" || maskIndex == null) return null;
  return { mode: mode === "grayscale" ? "gray" : "color", maskIndex };
}

/**
 * 创建两路对照的请求序号守卫。每路各自递增，回包按 (slot, seq) 判定归属；
 * 迟到或换目标后的旧回包一律丢弃，避免两路串图。
 */
export function createCompareGuard() {
  const seq = [0, 0];
  const target = [null, null];
  return {
    begin(slot, targetId) {
      seq[slot] = (seq[slot] ?? 0) + 1;
      target[slot] = targetId;
      return seq[slot];
    },
    accepts(slot, seenSeq, seenTargetId) {
      return seq[slot] === seenSeq && target[slot] === seenTargetId;
    },
    clear() { seq[0] += 1; seq[1] += 1; target[0] = null; target[1] = null; },
  };
}

/** 两路都有效且指向不同蒙版时才值得对照（相同则退化为单路）。 */
export function canCompare(leftId, rightId) {
  return leftId != null && rightId != null && leftId !== rightId;
}
