// V4-11/2 · 选片纯浏览导出范围投影（严格 TS，纯函数，可单测）。
// 按网格当前排序展开明确范围，服务再核对工作区、绑定代次和有序实际文件 ID。
// 合并卡复用组图创建的取用规则：优先匹配筛选的默认侧，明确选择两侧时分别成行。
// 筛选隐藏的勾选单独计数、默认不带入；星标与整个来源跨当前筛选并显示隐藏张数。

import type {
  ConfirmedPairWire,
  CurationEntryMember,
  CurationMeta,
  CurationProjectionEntry,
  CurationQuery,
  FlagCode,
} from "../culling/contracts.js";
import { matchedMembers, runCurationQuery } from "../culling/curation_query.js";
import { buildCreatePlan, sideLabelOf } from "../culling/photo_set_create.js";

export type CullingExportScope = "current" | "selected" | "all" | "stars";

export interface CullingExportSide {
  photoId: string;
  name: string;
  side: string;
  primary: boolean;
  hidden: boolean;
}

export interface CullingExportItem {
  key: string;
  photoId: string;
  entryId: string | null;
  pairId: string | null;
  name: string;
  side: string;
  sides: CullingExportSide[];
  hidden: boolean;
  failed: boolean;
  reason: string | null;
}

export interface CullingExportWorkspace {
  workspaceId?: string | null;
  currentPhotoId?: string | null;
  bindingGeneration?: number;
  entries?: ReadonlyArray<{
    photoId: string;
    name: string;
    failed?: boolean;
    reason?: string | null;
  }>;
  selected?: readonly string[];
  starIds?: readonly string[];
  stars?: readonly string[];
}

export interface CullingExportInput {
  workspace: CullingExportWorkspace | null | undefined;
  entries: readonly CurationProjectionEntry[];
  query: CurationQuery;
  selectedFiles: readonly string[];
  selectedPairCards: readonly string[];
  flags: Record<string, FlagCode>;
  confirmedPairs: readonly ConfirmedPairWire[];
  meta: Pick<CurationMeta, "times" | "edited"> | null | undefined;
  sideChoices?: Record<string, string>;
  editSides?: Record<string, string>;
  /** 用户明确选择把被筛选隐藏的勾选也加入（仅“所选”范围使用）。 */
  includeHidden?: boolean;
}

export interface CullingExportPlan {
  scope: CullingExportScope;
  items: CullingExportItem[];
  count: number;
  hiddenCount: number;
  available: boolean;
  hiddenNote: string;
  emptyReason: string | null;
  orderedPhotoIds: string[];
}

function entryMembersOf(entry: CurationProjectionEntry): CurationEntryMember[] {
  if (entry.members?.length) return entry.members;
  return [{
    photoId: entry.photoId,
    name: entry.name,
    format: entry.format,
    device: entry.device,
    edited: entry.edited,
    time: entry.time,
    starred: false,
    primary: true,
  }];
}

function sideOf(member: CurationEntryMember, matched: ReadonlySet<string>): CullingExportSide {
  return {
    photoId: member.photoId,
    name: member.name,
    side: sideLabelOf(member.name),
    primary: Boolean(member.primary),
    hidden: !matched.has(member.photoId),
  };
}

function matchedIdSet(input: CullingExportInput): Set<string> {
  const visible = runCurationQuery(input.entries as CurationProjectionEntry[], input.query).visible;
  const matched = new Set<string>();
  for (const entry of visible) {
    for (const member of matchedMembers(entry, input.query)) matched.add(member.photoId);
    if ((entry.members?.length ?? 0) <= 1) matched.add(entry.photoId);
  }
  return matched;
}

function emptyPlan(scope: CullingExportScope, reason: string, hiddenCount = 0, hiddenNote = ""): CullingExportPlan {
  return {
    scope,
    items: [],
    count: 0,
    hiddenCount,
    available: false,
    hiddenNote,
    emptyReason: reason,
    orderedPhotoIds: [],
  };
}

function currentPlan(input: CullingExportInput): CullingExportPlan {
  const ws = input.workspace;
  const id = ws?.currentPhotoId ?? null;
  if (!ws?.workspaceId || !id) return emptyPlan("current", "当前没有打开的照片。");
  const entry = (ws.entries ?? []).find((item) => item.photoId === id);
  if (!entry) return emptyPlan("current", "当前照片不在选片清单中。");
  const item: CullingExportItem = {
    key: id,
    photoId: id,
    entryId: null,
    pairId: null,
    name: entry.name,
    side: sideLabelOf(entry.name),
    sides: [{ photoId: id, name: entry.name, side: sideLabelOf(entry.name), primary: true, hidden: false }],
    hidden: false,
    failed: Boolean(entry.failed),
    reason: entry.failed ? (entry.reason ?? "该文件暂不可用") : null,
  };
  return {
    scope: "current",
    items: [item],
    count: 1,
    hiddenCount: 0,
    available: true,
    hiddenNote: "",
    emptyReason: null,
    orderedPhotoIds: [id],
  };
}

function allPlan(input: CullingExportInput, matched: ReadonlySet<string>): CullingExportPlan {
  const sortOnly: CurationQuery = {
    ...input.query,
    search: "",
    flags: [],
    formats: [],
    devices: [],
    edited: [],
    starredOnly: false,
  };
  const sorted = runCurationQuery(input.entries as CurationProjectionEntry[], sortOnly).visible;
  const items: CullingExportItem[] = [];
  for (const entry of sorted) {
    const members = entryMembersOf(entry);
    if (members.length > 1) {
      const matchedMembersOfEntry = members.filter((member) => matched.has(member.photoId));
      const chosenId = input.sideChoices?.[entry.photoId];
      const chosen = members.find((member) => member.photoId === chosenId)
        ?? matchedMembersOfEntry.find((member) => member.primary)
        ?? matchedMembersOfEntry[0]
        ?? members.find((member) => member.primary)
        ?? members[0];
      const candidateSides = matchedMembersOfEntry.length ? matchedMembersOfEntry : members;
      items.push({
        key: entry.photoId,
        photoId: chosen.photoId,
        entryId: entry.photoId,
        pairId: entry.pair?.pairId ?? null,
        name: chosen.name,
        side: sideLabelOf(chosen.name),
        sides: candidateSides.map((member) => sideOf(member, matched)),
        hidden: !matched.has(chosen.photoId),
        failed: Boolean(entry.failed),
        reason: entry.failed ? "该文件暂不可用" : null,
      });
    } else {
      const member = members[0];
      items.push({
        key: entry.photoId,
        photoId: member.photoId,
        entryId: entry.photoId,
        pairId: entry.pair?.pairId ?? null,
        name: member.name,
        side: sideLabelOf(member.name),
        sides: [sideOf(member, matched)],
        hidden: !matched.has(member.photoId),
        failed: Boolean(entry.failed),
        reason: entry.failed ? "该文件暂不可用" : null,
      });
    }
  }
  const hiddenCount = items.filter((item) => item.hidden).length;
  if (!items.length) return emptyPlan("all", "选片清单为空。");
  return {
    scope: "all",
    items,
    count: items.length,
    hiddenCount,
    available: true,
    hiddenNote: hiddenCount ? `${hiddenCount} 张照片被当前筛选隐藏，仍按当前排序包含在本次范围` : "",
    emptyReason: null,
    orderedPhotoIds: items.map((item) => item.photoId),
  };
}

export function buildCullingExportPlan(
  input: CullingExportInput,
  scope: CullingExportScope,
): CullingExportPlan {
  if (scope === "current") return currentPlan(input);
  const matched = matchedIdSet(input);
  if (scope === "all") return allPlan(input, matched);
  const plan = buildCreatePlan({
    workspace: input.workspace as Parameters<typeof buildCreatePlan>[0]["workspace"],
    entries: input.entries,
    query: input.query,
    selectedFiles: new Set(input.selectedFiles),
    selectedPairCards: new Set(input.selectedPairCards),
    flags: input.flags,
    confirmedPairs: input.confirmedPairs,
    meta: input.meta,
    scope: scope === "stars" ? "starred" : "selected",
    sideChoices: input.sideChoices,
    editSides: input.editSides,
  });
  const items: CullingExportItem[] = plan.items.map((item) => ({
    key: item.key,
    photoId: item.photoId,
    entryId: item.entryId,
    pairId: item.pairId,
    name: item.name,
    side: item.side,
    sides: item.sides.map((side) => ({ ...side })),
    hidden: scope === "stars" ? !matched.has(item.photoId) : item.hidden,
    failed: item.failed,
    reason: item.reason,
  }));
  if (scope === "selected") {
    const hiddenCount = items.filter((item) => item.hidden).length;
    const included = input.includeHidden ? items : items.filter((item) => !item.hidden);
    const hiddenNote = hiddenCount
      ? `${hiddenCount} 张已勾选照片被当前筛选隐藏，${input.includeHidden ? "已包含在本次范围" : "未包含；勾选后可加入"}`
      : "";
    return {
      scope,
      items: included,
      count: included.length,
      hiddenCount,
      available: included.length > 0,
      hiddenNote,
      emptyReason: included.length
        ? null
        : (hiddenCount ? "勾选的照片均被当前筛选隐藏，可明确选择包含隐藏项。" : plan.emptyReason),
      orderedPhotoIds: included.map((item) => item.photoId),
    };
  }
  const hiddenCount = items.filter((item) => item.hidden).length;
  return {
    scope,
    items,
    count: items.length,
    hiddenCount,
    available: items.length > 0,
    hiddenNote: hiddenCount ? `${hiddenCount} 张照片被当前筛选隐藏，仍按当前排序包含在本次范围` : "",
    emptyReason: items.length ? null : plan.emptyReason,
    orderedPhotoIds: items.map((item) => item.photoId),
  };
}

/** 默认范围：有可见勾选时优先所选；否则让用户从可用范围里选，这里落到整个来源。 */
export function defaultCullingExportScope(input: CullingExportInput): CullingExportScope {
  const selected = buildCullingExportPlan({ ...input, includeHidden: false }, "selected");
  if (selected.count > 0) return "selected";
  const all = buildCullingExportPlan(input, "all");
  if (all.count > 0) return "all";
  return "selected";
}

export interface CullingManifestCapture {
  workspaceId: string;
  bindingGeneration: number;
}

export interface CullingManifestView {
  manifestId?: number;
  source?: string;
  workspaceId?: string | null;
  bindingGeneration?: number | null;
  rows?: ReadonlyArray<{ photoId: string }>;
  [key: string]: unknown;
}

export function buildCullingManifestRequest(
  captured: CullingManifestCapture,
  orderedPhotoIds: readonly string[],
  intent: number,
): Record<string, unknown> | null {
  if (!captured.workspaceId || !orderedPhotoIds.length) return null;
  return {
    workspaceId: captured.workspaceId,
    currentPhotoId: "",
    activationId: 0,
    scope: {
      scope: "culling",
      ordered_ids: [...orderedPhotoIds],
      binding_generation: captured.bindingGeneration,
    },
    intent,
  };
}

export function cullingManifestStale(
  manifest: CullingManifestView | null,
  captured: CullingManifestCapture,
  orderedPhotoIds: readonly string[],
): boolean {
  if (!manifest || manifest.source !== "culling") return true;
  if (manifest.workspaceId !== captured.workspaceId) return true;
  if (manifest.bindingGeneration !== captured.bindingGeneration) return true;
  const ids = (manifest.rows ?? []).map((row) => row.photoId);
  return ids.length !== orderedPhotoIds.length || ids.some((id, index) => id !== orderedPhotoIds[index]);
}

export function buildCullingExportRequest(
  manifest: CullingManifestView,
  captured: CullingManifestCapture,
  orderedPhotoIds: readonly string[],
  format: string,
  size: unknown,
  directory: string | null | undefined,
  options?: {
    naming?: unknown;
    privacy?: unknown;
  } | null,
): Record<string, unknown> {
  return {
    workspaceId: manifest.workspaceId,
    currentPhotoId: "",
    activationId: 0,
    baseRevision: 0,
    variantId: null,
    baseRevisionToken: null,
    manifestId: manifest.manifestId,
    targetVariants: [],
    format,
    size,
    targetDir: directory,
    scope: {
      scope: "culling",
      ordered_ids: [...orderedPhotoIds],
      binding_generation: captured.bindingGeneration,
    },
    ...(options?.naming ? { naming: options.naming } : {}),
    ...(options?.privacy ? { privacy: options.privacy } : {}),
  };
}
