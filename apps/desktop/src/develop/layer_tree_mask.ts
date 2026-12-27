// V4-18/8 · 图层蒙版引用操作（严格 TypeScript）：创建/复制/链接解链/边缘与去边色。
// 只操作树里的 LayerMaskRef（对象引用 + 局部参数），笔迹本体在档库、由 manual_mask 工具管理。
// 重链接按内容变换的逆与蒙版当前变换的复合保存相对残差，避免经界面近似重建造成跳位。

export const MASK_INSET_MIN = -512;
export const MASK_INSET_MAX = 512;
export const MASK_EDGE_MAX = 512;

export interface MaskTransform {
  center_x_permille?: number;
  center_y_permille?: number;
  scale_percent?: number;
  angle_millideg?: number;
  flip_h?: boolean;
  flip_v?: boolean;
  mask_linked?: boolean;
  [key: string]: unknown;
}

export interface LayerMaskRef {
  object_id?: string;
  content_id?: string;
  enabled?: boolean;
  inset?: number;
  smooth?: number;
  feather?: number;
  defringe?: boolean;
  detached_transform?: MaskTransform | null;
  relative_transform?: MaskTransform | null;
  [key: string]: unknown;
}

export interface MaskNodeLike {
  transform?: MaskTransform;
  mask?: LayerMaskRef | null;
}

export function emptyMask(): LayerMaskRef {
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
export function maskFromObject(objectId: string, contentId: string): LayerMaskRef {
  return {
    ...emptyMask(),
    object_id: String(objectId ?? ""),
    content_id: String(contentId ?? ""),
  };
}

/** 白色全显 / 黑色全隐：用应用内固定对象标识，无外部文件。 */
export function maskWhite(): LayerMaskRef {
  return maskFromObject("builtin:white", "builtin:white");
}

export function maskBlack(): LayerMaskRef {
  return maskFromObject("builtin:black", "builtin:black");
}

/** 复制蒙版：保留范围与对象引用，去掉局部光色，清链接态为独立。 */
export function duplicateMask(mask: LayerMaskRef | null | undefined): LayerMaskRef | null {
  if (!mask) return null;
  const copy: LayerMaskRef = {
    object_id: mask.object_id,
    content_id: mask.content_id,
    enabled: mask.enabled !== false,
    inset: mask.inset ?? 0,
    smooth: mask.smooth ?? 0,
    feather: mask.feather ?? 0,
    defringe: Boolean(mask.defringe),
    detached_transform: mask.detached_transform ? { ...mask.detached_transform } : null,
  };
  if (mask.relative_transform !== undefined) {
    copy.relative_transform = mask.relative_transform ? { ...mask.relative_transform } : null;
  }
  return copy;
}

/** 边缘处理：内缩/外扩、平滑、羽化，值域夹紧。 */
export function setEdge(
  mask: LayerMaskRef | null | undefined,
  { inset, smooth, feather }: { inset?: number; smooth?: number; feather?: number },
): LayerMaskRef {
  const next: LayerMaskRef = { ...(mask ?? emptyMask()) };
  if (inset != null) next.inset = Math.max(MASK_INSET_MIN, Math.min(MASK_INSET_MAX, Math.round(inset)));
  if (smooth != null) next.smooth = Math.max(0, Math.min(MASK_EDGE_MAX, Math.round(smooth)));
  if (feather != null) next.feather = Math.max(0, Math.min(MASK_EDGE_MAX, Math.round(feather)));
  return next;
}

/** 独立移动蒙版：只改 detached_transform，不触碰内容变换。 */
export function setMaskDetachedTransform(
  mask: LayerMaskRef | null | undefined,
  base: MaskTransform,
  patch: MaskTransform,
): LayerMaskRef {
  const next: LayerMaskRef = { ...(mask ?? emptyMask()) };
  next.detached_transform = { ...base, ...patch };
  return next;
}

/**
 * 解链：记录内容当前变换为蒙版的独立基准，画面不跳。
 * 重新链接：按内容变换的逆与蒙版当前变换复合出相对残差，内容不动且此后带动蒙版。
 */
export function setMaskLinked<T extends MaskNodeLike>(node: T | null | undefined, linked: boolean): T | null {
  if (!node) return null;
  const next = { ...node, transform: { ...(node.transform ?? {}) } };
  const mask: LayerMaskRef = { ...(node.mask ?? emptyMask()) };
  const content: MaskTransform = {
    center_x_permille: 500, center_y_permille: 500, scale_percent: 100,
    angle_millideg: 0, flip_h: false, flip_v: false, ...(node.transform ?? {}),
  };
  if (linked) {
    const detached = mask.detached_transform;
    if (detached && (detached.center_x_permille != null || detached.scale_percent != null)) {
      const baseScale = Math.max(1, content.scale_percent ?? 100);
      mask.relative_transform = {
        center_x_permille: 500 + (detached.center_x_permille ?? 500) - (content.center_x_permille ?? 500),
        center_y_permille: 500 + (detached.center_y_permille ?? 500) - (content.center_y_permille ?? 500),
        scale_percent: Math.max(1, Math.min(800, Math.round(((detached.scale_percent ?? 100) / baseScale) * 100))),
        angle_millideg: (detached.angle_millideg ?? 0) - (content.angle_millideg ?? 0),
        flip_h: Boolean(detached.flip_h) !== Boolean(content.flip_h),
        flip_v: Boolean(detached.flip_v) !== Boolean(content.flip_v),
        mask_linked: true,
      };
    } else {
      mask.relative_transform = null;
    }
    mask.detached_transform = null;
  } else {
    mask.detached_transform = { ...(node.transform ?? {}) };
    mask.relative_transform = null;
  }
  next.mask = mask;
  next.transform.mask_linked = Boolean(linked);
  return next;
}

/** 蒙版是否真正有覆盖对象（空引用不算）。 */
export function maskIsEffective(mask: LayerMaskRef | null | undefined): boolean {
  return Boolean(mask && mask.enabled !== false && mask.object_id && mask.content_id);
}
