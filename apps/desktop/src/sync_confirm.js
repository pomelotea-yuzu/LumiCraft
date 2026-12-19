// UI03 D2/T06 · 同步确认窗的纯逻辑：来源身份 + 逐目标方案选择 + 严格请求。
// 不碰 DOM、不缓存像素；可被 node:test 直接复跑。

/**
 * 从权威上下文捕获来源身份（展示时固定，不含路径）。
 * 方案头为空（尚未物化身份）时走显式 no_record 分支，绝不靠空值通配。
 */
export function captureSyncSource(context) {
  const variant = context.variant ?? null;
  const noRecord = !variant || !variant.variantId || !variant.revisionToken;
  return {
    sourcePhotoId: context.currentPhotoId ?? context.currentId,
    bindingSha256: context.sourceSha256 ?? "",
    activationId: Number(context.activationId ?? 0),
    editContext: Number(context.editContext ?? 0),
    noRecord,
    variantId: variant?.variantId ?? null,
    revision: context.revision ?? context.baseRevision ?? 0,
    revisionToken: variant?.revisionToken ?? null,
  };
}

/**
 * 把一份预查行投影成展示行：状态、可选方案、默认选择。
 * 不可用行保留原因；无档明确标默认基线；多方案默认当前指针方案。
 */
export function presentTargets(precheck, selectedChoice) {
  const rows = (precheck?.rows ?? []).map((row) => {
    const variants = row.variants ?? [];
    const chosen = selectedChoice?.[row.photoId]
      ?? variants.find((v) => v.current)?.variantId
      ?? variants[0]?.variantId
      ?? null;
    return {
      photoId: row.photoId,
      name: row.name,
      status: row.status,
      bindingSha256: row.bindingSha256 ?? null,
      reason: row.reason ?? null,
      variants,
      chosen,
    };
  });
  const unavailable = rows.filter((row) => row.status === "unavailable" || !row.bindingSha256);
  return { rows, unavailable, confirmable: rows.length > 0 && unavailable.length === 0 };
}

/**
 * 构造正式同步请求：来源完整确认 + 逐目标二选一期望（确切头或显式无档）。
 * 不可用／缺绑定时不返回请求（调用方禁用确认）。
 */
export function buildFormalSyncRequest(
  base,
  source,
  targetRows,
  choices,
  keys,
  segments = {},
  autoMaskIds = [],
) {
  const hasSegments = segments?.rawDevelop === true || segments?.geometry === true;
  // V3-14/4.1：只选蒙版也能走完同步（无标量键、无段选项时蒙版选择即为有效意图）。
  const maskIds = (autoMaskIds ?? []).filter((id) => id != null).map(Number);
  const hasMasks = maskIds.length > 0;
  if (!source?.bindingSha256 || (!keys?.length && !hasSegments && !hasMasks) || !targetRows?.length) return null;
  // C20：胶片选择键投影为类型化 film 分支；V3-10 光色键投影为 lightColorKeys；
  // C05 标量键仍走原 keys。三者互斥，避免同一键被合并两次。
  const filmKeys = keys.filter((key) => String(key).startsWith("style.film_"));
  const lightKeys = keys.filter((key) => String(key).startsWith("light."));
  const scalarKeys = keys.filter(
    (key) => !String(key).startsWith("style.film_") && !String(key).startsWith("light."),
  );
  const targetVariants = [];
  for (const row of targetRows) {
    if (row.status === "unavailable" || !row.bindingSha256) return null;
    const chosenId = choices?.[row.photoId] ?? row.chosen;
    const variant = (row.variants ?? []).find((v) => v.variantId === chosenId);
    const expectation = variant
      ? {
          kind: "exact",
          variantId: variant.variantId,
          revision: Number(variant.revision),
          revisionToken: variant.revisionToken,
        }
      : { kind: "noRecord" };
    targetVariants.push({
      photoId: row.photoId,
      variantId: variant?.variantId ?? null,
      expectedRevision: variant ? Number(variant.revision) : null,
      expectation,
      bindingSha256: row.bindingSha256,
    });
  }
  return {
    ...base,
    sourceConfirmation: source,
    targetVariants,
    keys: scalarKeys,
    film: { keys: filmKeys },
    lightColorKeys: lightKeys,
    segments: {
      rawDevelop: segments?.rawDevelop === true,
      geometry: segments?.geometry === true,
    },
    // V3-14/4.1：只传选中的蒙版 ID（参考版本内的稳定 ID），不传轮廓/笔迹。
    autoMaskIds: maskIds,
  };
}

/**
 * V3-14/4.1：从参考文档提取可同步的自动蒙版候选，供确认窗渲染勾选列表。
 * 只输出稳定 ID、名称、自动组成区种类与是否手工修边，不返回轮廓、点、笔迹或人物编号。
 * 只有启用且含启用自动组成区的蒙版才列出；手绘/渐变等无自动区的蒙版由服务判不适用。
 */
export function syncMaskCandidates(document) {
  const masks = document?.manual_masks?.masks ?? [];
  if (!Array.isArray(masks)) return [];
  const out = [];
  for (const mask of masks) {
    if (!mask?.enabled || !Array.isArray(mask.components)) continue;
    const kinds = mask.components
      .filter((c) => c?.enabled && c?.geometry?.kind === "automatic")
      .map((c) => c.geometry.selection)
      .filter((s) => typeof s === "string" && s.length > 0);
    if (!kinds.length) continue;
    const id = Number(mask.id);
    if (!Number.isFinite(id)) continue;
    out.push({
      id,
      name: mask.name || `蒙版 ${id}`,
      kinds,
      refined: (mask.refine?.length ?? 0) > 0 || Boolean(mask.boundary || mask.protection),
      params: Object.keys(mask.params ?? {}).length,
    });
  }
  return out;
}
