// V3-02 · 并排比较选侧的纯逻辑。
// 同一原片里选两个不同方案：默认左侧为当前版本，右侧优先给唯一候选；
// 两侧必须不同，换侧后旧会话由调用方重建。纯函数，便于单测。

/**
 * 计算比较两侧的初始方案 ID。
 * @param {Array<{variantId:string}>} variants 同一原片的方案列表
 * @param {string} currentId 当前方案 ID
 * @returns {{left:string, right:string|null}} 右侧无候选时为 null
 */
export function defaultCompareSides(variants, currentId) {
  const list = Array.isArray(variants) ? variants : [];
  const left = currentId || list[0]?.variantId || "";
  const others = list.filter((v) => v.variantId && v.variantId !== left);
  const right = others.length === 1 ? others[0].variantId : (others[0]?.variantId ?? null);
  return { left, right };
}

/**
 * 应用用户选侧：忽略空值两侧相同的组合，返回可用选择或 null。
 * @param {string} left
 * @param {string} right
 * @returns {{left:string, right:string}|null}
 */
export function resolveCompareSides(left, right) {
  if (!left || !right || left === right) return null;
  return { left, right };
}

/**
 * 换侧：交换左右；只有两侧都非空且不同才交换。
 * @param {{left:string, right:string}} sides
 * @returns {{left:string, right:string}}
 */
export function swapCompareSides(sides) {
  if (!sides?.left || !sides?.right || sides.left === sides.right) return sides;
  return { left: sides.right, right: sides.left };
}
