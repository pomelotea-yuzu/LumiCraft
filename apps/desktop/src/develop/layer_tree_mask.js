// V3-22 · 图层蒙版引用操作：创建/复制/链接解链/边缘与去边色。
// 只操作树里的 LayerMaskRef（对象引用 + 局部参数），笔迹本体在档库、由 manual_mask 工具管理。
// 无本地颜色：复制命名蒙版时保留范围与不可变对象引用，去掉局部光色。

export const MASK_INSET_MIN = -512;
export const MASK_INSET_MAX = 512;
export const MASK_EDGE_MAX = 512;

/** 一份空蒙版引用（尚未建立覆盖对象）。 */
export function emptyMask() {
  return {
    object_id: "",
    content_id: "",
    enabled: true,
    inset: 0,
    smooth: 0,
    feather: 0,
    defringe: false,
    detached_transform: null,
  };
}

/** 从已核验的覆盖对象引用建立蒙版。 */
export function maskFromObject(objectId, contentId) {
  return {
    ...emptyMask(),
    object_id: String(objectId ?? ""),
    content_id: String(contentId ?? ""),
  };
}

/** 白色全显 / 黑色全隐：用应用内固定对象标识，无外部文件。 */
export function maskWhite() {
  return maskFromObject("builtin:white", "builtin:white");
}

export function maskBlack() {
  return maskFromObject("builtin:black", "builtin:black");
}

/** 复制蒙版：保留范围与对象引用，去掉局部光色（LayerMaskRef 本就不含光色），清链接态为独立。 */
export function duplicateMask(mask) {
  if (!mask) return null;
  return {
    object_id: mask.object_id,
    content_id: mask.content_id,
    enabled: mask.enabled !== false,
    inset: mask.inset ?? 0,
    smooth: mask.smooth ?? 0,
    feather: mask.feather ?? 0,
    defringe: Boolean(mask.defringe),
    detached_transform: mask.detached_transform ? { ...mask.detached_transform } : null,
  };
}

/** 边缘处理：内缩/外扩、平滑、羽化，值域夹紧。 */
export function setEdge(mask, { inset, smooth, feather }) {
  const next = { ...(mask ?? emptyMask()) };
  if (inset != null) next.inset = Math.max(MASK_INSET_MIN, Math.min(MASK_INSET_MAX, Math.round(inset)));
  if (smooth != null) next.smooth = Math.max(0, Math.min(MASK_EDGE_MAX, Math.round(smooth)));
  if (feather != null) next.feather = Math.max(0, Math.min(MASK_EDGE_MAX, Math.round(feather)));
  return next;
}

/**
 * 解链：记录内容当前变换为蒙版的独立基准，画面不跳。
 * 重新链接：清掉独立变换，蒙版回到跟随内容；先算相对变换再清，确保不跳位。
 */
export function setMaskLinked(node, linked) {
  if (!node) return null;
  const next = { ...node, transform: { ...(node.transform ?? {}) } };
  const mask = node.mask ? { ...node.mask } : null;
  if (!mask) return next;
  if (linked) {
    // 重新链接：只清独立变换，保留内容变换；相对变换归零故画面不跳。
    mask.detached_transform = null;
  } else {
    // 解链：以当前内容变换作为蒙版独立基准。
    mask.detached_transform = { ...(node.transform ?? {}) };
  }
  next.mask = mask;
  next.transform.mask_linked = Boolean(linked);
  return next;
}

/** 蒙版是否真正有覆盖对象（空引用不算）。 */
export function maskIsEffective(mask) {
  return Boolean(mask && mask.enabled !== false && mask.object_id && mask.content_id);
}
