// UI03 D2/T06 · V4-10/2 · 同步确认窗的纯逻辑：来源身份 + 逐目标方案选择 + 严格请求。
// 不碰 DOM、不缓存像素；可被 node:test 直接复跑。
// V4-10：预查行携带位置与文件键；重复组图引用合并为一行，同文件不同版本分别列出，
// 同内容不同文件各自保留；不可用行显示原因但不阻挡其它有效目标。

import { sideLabelOf } from "../culling/photo_set_create.js";
import type {
  PresentTargetsResult,
  SyncMaskCandidate,
  SyncPrecheckRowWire,
  SyncPrecheckStatus,
  SyncProjectRequestOptions,
  SyncRequestBase,
  SyncRequestWire,
  SyncSegmentOptions,
  SyncSourceConfirmation,
  SyncTargetChoiceWire,
  SyncTargetRow,
  SyncVariantWire,
} from "./sync_contracts.js";

export interface SyncEditorContextLike {
  variant?: { variantId?: string | null; revisionToken?: string | null; name?: string | null } | null;
  currentPhotoId?: string | null;
  currentId?: string | null;
  sourceSha256?: string | null;
  activationId?: number | null;
  editContext?: number | null;
  revision?: number | null;
  baseRevision?: number | null;
}

/**
 * 从权威上下文捕获来源身份（展示时固定，不含路径）。
 * 方案头为空（尚未物化身份）时走显式 no_record 分支，绝不靠空值通配。
 */
export function captureSyncSource(context: SyncEditorContextLike): SyncSourceConfirmation {
  const variant = context.variant ?? null;
  const noRecord = !variant || !variant.variantId || !variant.revisionToken;
  return {
    sourcePhotoId: context.currentPhotoId ?? context.currentId ?? "",
    bindingSha256: context.sourceSha256 ?? "",
    activationId: Number(context.activationId ?? 0),
    editContext: Number(context.editContext ?? 0),
    noRecord,
    variantId: variant?.variantId ?? null,
    revision: context.revision ?? context.baseRevision ?? 0,
    revisionToken: variant?.revisionToken ?? null,
  };
}

interface RowGroup {
  key: string;
  photoId: string;
  name: string;
  location: string;
  fileKey: string;
  status: SyncPrecheckStatus;
  bindingSha256: string | null;
  reason: string | null;
  variants: SyncVariantWire[];
  preferredIds: string[];
  currentId: string | null;
  sourceMatch: boolean;
}

export interface PresentTargetsOptions {
  namedSet?: boolean;
}

/**
 * 把一份预查行投影成展示行：状态、可选方案、默认选择。
 * 重复引用同文件合并一行；无档明确标首次保存；失联行保留原因并默认排除；
 * 组图成员只引用原片且文件已有版本时须显式选定目标版本。
 */
export function presentTargets(
  precheck: { rows?: SyncPrecheckRowWire[] } | null | undefined,
  selectedChoice: Record<string, unknown> | null | undefined,
  source?: { sourcePhotoId?: string; variantId?: string | null } | null,
  options: PresentTargetsOptions = {},
): PresentTargetsResult {
  const namedSet = Boolean(options?.namedSet);
  const sourcePhotoId = source?.sourcePhotoId ?? null;
  const sourceVariantId = source?.variantId ?? null;
  const precheckRows = precheck?.rows ?? [];
  const sourceRow = sourcePhotoId ? precheckRows.find((row) => row.photoId === sourcePhotoId) : undefined;
  const sourceFileKey = sourceRow?.fileKey ?? null;
  const groups = new Map<string, RowGroup>();
  for (const row of precheckRows) {
    const fileKey = row.fileKey ?? "";
    const key = fileKey || row.photoId;
    let group = groups.get(key);
    if (!group) {
      group = {
        key,
        photoId: row.photoId,
        name: row.name,
        location: row.location ?? "",
        fileKey: fileKey || row.photoId,
        status: row.status,
        bindingSha256: row.bindingSha256 ?? null,
        reason: row.reason ?? null,
        variants: [],
        preferredIds: [],
        currentId: row.currentVariantId ?? null,
        sourceMatch: false,
      };
      groups.set(key, group);
    }
    for (const variant of row.variants ?? []) {
      if (!group.variants.some((entry) => entry.variantId === variant.variantId)) {
        group.variants.push({ ...variant });
      }
    }
    if (row.preferredVariantId && !group.preferredIds.includes(row.preferredVariantId)) {
      group.preferredIds.push(row.preferredVariantId);
    }
    if (!group.currentId && row.currentVariantId) group.currentId = row.currentVariantId;
    if (sourcePhotoId && row.photoId === sourcePhotoId) group.sourceMatch = true;
  }
  const rows: SyncTargetRow[] = [];
  for (const group of groups.values()) {
    const isSource = group.sourceMatch || (sourceFileKey !== null && group.fileKey === sourceFileKey);
    const variants = isSource && sourceVariantId !== null
      ? group.variants.filter((variant) => variant.variantId !== sourceVariantId)
      : group.variants;
    if (isSource && !variants.length) continue;
    const unavailable = group.status === "unavailable" || !group.bindingSha256;
    const validIds = new Set(variants.map((variant) => variant.variantId));
    const preferredIds = group.preferredIds.filter((id) => validIds.has(id));
    const needsChoice = namedSet && !isSource && !unavailable
      && variants.length > 0 && preferredIds.length === 0;
    let defaults: Array<string | null>;
    if (unavailable || isSource) {
      defaults = [];
    } else if (namedSet) {
      if (variants.length) defaults = preferredIds.length ? preferredIds : [];
      else defaults = [null];
    } else {
      const defaultId = preferredIds[0]
        ?? variants.find((variant) => variant.current)?.variantId
        ?? variants[0]?.variantId
        ?? null;
      defaults = [defaultId];
    }
    const provided = Object.hasOwn(selectedChoice ?? {}, group.photoId)
      ? selectedChoice?.[group.photoId]
      : defaults;
    const raw = Array.isArray(provided) ? provided : [provided];
    let chosenIds: Array<string | null>;
    if (variants.length) {
      chosenIds = raw.filter((id): id is string => typeof id === "string" && validIds.has(id));
    } else {
      chosenIds = raw.some((id) => id == null) ? [null] : [];
    }
    if (unavailable) chosenIds = [];
    rows.push({
      photoId: group.photoId,
      name: group.name,
      location: group.location,
      fileKey: group.fileKey,
      status: group.status,
      bindingSha256: group.bindingSha256,
      reason: group.reason,
      variants,
      preferredVariantId: preferredIds[0] ?? null,
      needsChoice,
      chosen: chosenIds[0] ?? null,
      chosenIds,
    });
  }
  const unavailable = rows.filter((row) => row.status === "unavailable" || !row.bindingSha256);
  const needsSelection = namedSet && rows.some((row) => row.needsChoice && !row.chosenIds.length);
  const selected = rows.some((row) => row.chosenIds.length);
  return {
    rows,
    unavailable,
    needsSelection,
    confirmable: selected && !needsSelection,
  };
}

/**
 * 构造正式同步请求：来源完整确认 + 逐目标二选一期望（确切头或显式无档）。
 * 不可用／缺绑定时不返回请求（调用方禁用确认）；重复目标的同一版本只列一次。
 */
export function buildFormalSyncRequest(
  base: SyncRequestBase | Record<string, unknown>,
  source: SyncSourceConfirmation | null | undefined,
  targetRows: ReadonlyArray<Partial<SyncTargetRow>> | null | undefined,
  choices: Record<string, unknown> | null | undefined,
  keys: readonly string[] | null | undefined,
  segments: SyncSegmentOptions = {},
  autoMaskIds: ReadonlyArray<number | string | null | undefined> = [],
  options: SyncProjectRequestOptions = {},
): SyncRequestWire | null {
  const hasSegments = segments?.rawDevelop === true || segments?.geometry === true;
  // V3-14/4.1：只选蒙版也能走完同步（无标量键、无段选项时蒙版选择即为有效意图）。
  const maskIds = (autoMaskIds ?? []).filter((id) => id != null).map(Number);
  const hasMasks = maskIds.length > 0;
  // V4-10/6：显式 LUT 与可复用全图创意项与标量键并行进入正式请求。
  const lutFromSource = options?.lutFromSource === true;
  const creativeKeys = [...(options?.creativeKeys ?? [])];
  const hasCreative = creativeKeys.length > 0;
  // V4-10/7：来源人像强度与逐目标条目确认进入正式请求。
  const portraitKeys = [...(options?.portraitKeys ?? [])];
  const portraitTargets = [...(options?.portraitTargets ?? [])];
  const hasPortrait = portraitKeys.length > 0;
  const rowActions = [...(options?.rowActions ?? [])];
  if (!source?.bindingSha256
    || (!keys?.length && !hasSegments && !hasMasks && !lutFromSource && !hasCreative && !hasPortrait)
    || !targetRows?.length) return null;
  // C20：胶片选择键投影为类型化 film 分支；V3-10 光色键投影为 lightColorKeys；
  // C05 标量键仍走原 keys。三者互斥，避免同一键被合并两次。
  const keyList = keys ?? [];
  const filmKeys = keyList.filter((key) => String(key).startsWith("style.film_"));
  const lightKeys = keyList.filter((key) => String(key).startsWith("light."));
  const scalarKeys = keyList.filter(
    (key) => !String(key).startsWith("style.film_") && !String(key).startsWith("light."),
  );
  const targetVariants: SyncTargetChoiceWire[] = [];
  const seenTargets = new Set<string>();
  for (const row of targetRows) {
    const variants = row.variants ?? [];
    const selected = choices?.[row.photoId ?? ""] ?? row.chosenIds ?? row.chosen
      ?? variants.find((variant) => variant.current)?.variantId ?? variants[0]?.variantId;
    const targetIds = (Array.isArray(selected) ? selected : [selected]) as Array<string | null | undefined>;
    if (!targetIds.length) continue;
    if (row.status === "unavailable" || !row.bindingSha256) return null;
    for (const variantId of new Set(targetIds)) {
      const variant = variants.find((entry) => entry.variantId === variantId);
      if (variants.length && (!variant?.revisionToken
          || (row.photoId === source.sourcePhotoId && variantId === source.variantId))) return null;
      if (!variants.length && row.photoId === source.sourcePhotoId) return null;
      const expectation: SyncTargetChoiceWire["expectation"] = variant
        ? {
            kind: "exact",
            variantId: variant.variantId,
            revision: Number(variant.revision),
            revisionToken: variant.revisionToken,
          }
        : { kind: "noRecord" };
      const targetKey = `${row.fileKey || row.photoId}|${variant ? `exact:${variant.variantId}` : "noRecord"}`;
      if (seenTargets.has(targetKey)) continue;
      seenTargets.add(targetKey);
      targetVariants.push({
        photoId: row.photoId ?? "",
        variantId: variant?.variantId ?? null,
        expectedRevision: variant ? Number(variant.revision) : null,
        expectation,
        bindingSha256: row.bindingSha256,
      });
    }
  }
  if (!targetVariants.length) return null;
  return {
    ...base,
    targetIds: [...new Set(targetVariants.map((row) => row.photoId))],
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
    lut: lutFromSource ? "from_source" : "unselected",
    creativeKeys,
    portraitKeys,
    portraitTargets,
    rowActions,
  };
}

/**
 * V3-14/4.1：从参考文档提取可同步的自动蒙版候选，供确认窗渲染勾选列表。
 * 只输出稳定 ID、名称、自动组成区种类与是否手工修边，不返回轮廓、点、笔迹或人物编号。
 * 只有启用且含启用自动组成区的蒙版才列出；手绘/渐变等无自动区的蒙版由服务判不适用。
 */
export function syncMaskCandidates(document: unknown): SyncMaskCandidate[] {
  const masks = (document as { manual_masks?: { masks?: Array<Record<string, unknown>> } } | null)
    ?.manual_masks?.masks ?? [];
  if (!Array.isArray(masks)) return [];
  const out: SyncMaskCandidate[] = [];
  for (const mask of masks) {
    const components = Array.isArray(mask?.components)
      ? (mask.components as Array<Record<string, unknown>>)
      : [];
    if (!mask?.enabled || !Array.isArray(mask.components)) continue;
    const kinds = components
      .filter((c) => {
        const geometry = c?.geometry as { kind?: unknown; selection?: unknown } | undefined;
        return c?.enabled && geometry?.kind === "automatic";
      })
      .map((c) => (c.geometry as { selection: string }).selection)
      .filter((selection) => typeof selection === "string" && selection.length > 0);
    if (!kinds.length) continue;
    const id = Number(mask.id);
    if (!Number.isFinite(id)) continue;
    out.push({
      id,
      name: typeof mask.name === "string" && mask.name ? mask.name : `蒙版 ${id}`,
      kinds,
      refined: Array.isArray(mask.refine) && mask.refine.length > 0
        || Boolean(mask.boundary || mask.protection),
      params: Object.keys((mask.params as Record<string, unknown> | undefined) ?? {}).length,
    });
  }
  return out;
}

const UNAVAILABLE_REASONS: Record<string, string> = {
  "source.unavailable": "原片不可用",
  "source.changed": "原片内容已变化",
  "archive.token_missing": "版本缺少修订令牌",
  "archive.pointer_missing": "当前版本指针缺失",
  "archive.variant_missing": "当前版本不存在",
  "archive.unavailable": "档库暂不可读",
  "archive.detached": "档库未连接",
};

/** 预查不可用原因的稳定中文说明；未知稳定码保留原码便于核对。 */
export function syncUnavailableReason(reason: string | null | undefined): string {
  if (!reason) return "档库不可用";
  return UNAVAILABLE_REASONS[reason] ?? reason;
}

/** 文件类型徽标（RAW/JPEG/HEIC/PNG 等）。 */
export function syncFileType(name: string | null | undefined): string {
  return sideLabelOf(name ?? "");
}
