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

/** 投影后的范围对象：归一表达按新目标网格保存的覆盖，保留启用与去边色，边缘已并入覆盖。 */
export function projectedMask(objectId: string, contentId: string, base?: LayerMaskRef | null): LayerMaskRef {
  return {
    object_id: String(objectId ?? ""),
    content_id: String(contentId ?? ""),
    enabled: base?.enabled !== false,
    inset: 0,
    smooth: 0,
    feather: 0,
    defringe: Boolean(base?.defringe),
    detached_transform: {
      center_x_permille: 500,
      center_y_permille: 500,
      scale_percent: 100,
      angle_millideg: 0,
      flip_h: false,
      flip_v: false,
      mask_linked: true,
    },
    relative_transform: null,
  };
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
function transformLinear(t: Required<Pick<MaskTransform, "angle_millideg" | "flip_h" | "flip_v">>): number[][] {
  const angle = (Number(t.angle_millideg ?? 0) / 1000) * Math.PI / 180;
  const cos = Math.cos(angle);
  const sin = Math.sin(angle);
  const fx = t.flip_h ? -1 : 1;
  const fy = t.flip_v ? -1 : 1;
  return [[fx * cos, fx * sin], [-fy * sin, fy * cos]];
}

export function setMaskLinked<T extends MaskNodeLike>(
  node: T | null | undefined,
  linked: boolean,
  size?: { width?: number; height?: number },
): T | null {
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
      const contentScale = Math.max(1, content.scale_percent ?? 100) / 100;
      const detachedScale = Math.max(1, detached.scale_percent ?? 100);
      const width = Math.max(1, Number(size?.width ?? 1));
      const height = Math.max(1, Number(size?.height ?? 1));
      const flipH = Boolean(detached.flip_h) !== Boolean(content.flip_h);
      const flipV = Boolean(detached.flip_v) !== Boolean(content.flip_v);
      const matrixC = transformLinear({
        angle_millideg: content.angle_millideg ?? 0,
        flip_h: Boolean(content.flip_h),
        flip_v: Boolean(content.flip_v),
      });
      const matrixD = transformLinear({
        angle_millideg: detached.angle_millideg ?? 0,
        flip_h: Boolean(detached.flip_h),
        flip_v: Boolean(detached.flip_v),
      });
      // B_rel = B_D * B_C^T（B 为正交矩阵：F·R(-θ)）；再按相对翻转提取角度。
      const relativeLinear = [
        [
          matrixD[0][0] * matrixC[0][0] + matrixD[0][1] * matrixC[0][1],
          matrixD[0][0] * matrixC[1][0] + matrixD[0][1] * matrixC[1][1],
        ],
        [
          matrixD[1][0] * matrixC[0][0] + matrixD[1][1] * matrixC[0][1],
          matrixD[1][0] * matrixC[1][0] + matrixD[1][1] * matrixC[1][1],
        ],
      ];
      const fx = flipH ? -1 : 1;
      const relCos = fx * relativeLinear[0][0];
      const relSin = fx * relativeLinear[0][1];
      const relAngle = Math.round((Math.atan2(relSin, relCos) * 180 / Math.PI) * 1000);
      const dxPx = ((detached.center_x_permille ?? 500) - (content.center_x_permille ?? 500)) * width / 1000;
      const dyPx = ((detached.center_y_permille ?? 500) - (content.center_y_permille ?? 500)) * height / 1000;
      const relDxPx = (matrixC[0][0] * dxPx + matrixC[0][1] * dyPx) / contentScale;
      const relDyPx = (matrixC[1][0] * dxPx + matrixC[1][1] * dyPx) / contentScale;
      mask.relative_transform = {
        center_x_permille: Math.round(500 + relDxPx / width * 1000),
        center_y_permille: Math.round(500 + relDyPx / height * 1000),
        scale_percent: Math.max(1, Math.min(800, Math.round((detachedScale / (content.scale_percent ?? 100)) * 100))),
        angle_millideg: relAngle,
        flip_h: flipH,
        flip_v: flipV,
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
