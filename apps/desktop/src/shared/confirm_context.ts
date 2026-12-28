// FIX10 · 确认点上下文：从编辑器只读投影捕获工作区、照片、版本、激活、基线与令牌。
// 未提供的可选项不写入，避免拿空值冒充实际身份；真实桌面投影提供全部字段。

export interface ConfirmContextLike {
  activation?: number;
  workspaceId?: string;
  photoId?: string;
  sourceId?: string;
  sourceSha256?: string;
  variantId?: string;
  revision?: number;
  revisionToken?: string;
  intent?: number;
}

export function confirmContextFrom(
  ctx: Record<string, any> | null | undefined,
  intent?: number,
): ConfirmContextLike {
  const out: ConfirmContextLike = {
    activation: Number(ctx?.activationId ?? 0),
    revision: Number(ctx?.revision ?? 0),
  };
  const workspaceId = ctx?.workspaceState?.workspaceId ?? ctx?.workspaceId ?? ctx?.workspaceExportId;
  if (workspaceId) out.workspaceId = String(workspaceId);
  const photoId = ctx?.currentPhotoId ?? ctx?.photoId;
  if (photoId) out.photoId = String(photoId);
  if (ctx?.sourceId) out.sourceId = String(ctx.sourceId);
  if (ctx?.sourceSha256) out.sourceSha256 = String(ctx.sourceSha256);
  if (ctx && Object.hasOwn(ctx, "variant")) {
    out.variantId = String(ctx.variant?.variantId ?? "");
    out.revisionToken = String(ctx.variant?.revisionToken ?? "");
  }
  if (intent != null) out.intent = intent;
  return out;
}
