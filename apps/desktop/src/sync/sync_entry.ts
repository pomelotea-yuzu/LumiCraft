// V4-10/1 · 选片同步目标范围（严格 TS，纯逻辑，可单测）。
// 支持勾选与当前筛选两种范围，以实际文件计数；合并卡默认取一份明确文件，可显式改选多侧。
// 被当前筛选隐藏的勾选单独计数，默认不带入，由用户明确选择后才加入。

import type { CurationEntryMember, CurationProjectionEntry, CurationQuery } from "../culling/contracts.js";
import { matchedMembers, runCurationQuery } from "../culling/curation_query.js";
import { sideLabelOf } from "../culling/photo_set_create.js";

export type SyncScopeKind = "selected" | "filtered";

export interface SyncSideOption {
  photoId: string;
  name: string;
  side: string;
  primary: boolean;
  hidden: boolean;
}

export interface SyncScopeItem {
  key: string;
  photoId: string;
  entryId: string;
  pairId: string | null;
  name: string;
  side: string;
  sides: SyncSideOption[];
  hidden: boolean;
  failed: boolean;
  reason: string | null;
}

export interface SyncScopeInput {
  entries: readonly CurationProjectionEntry[];
  query: CurationQuery;
  selectedFiles: readonly string[];
  selectedPairCards: readonly string[];
  scope: SyncScopeKind;
  includeHidden?: boolean;
  sideChoices?: Record<string, readonly string[]>;
  entryOrder?: readonly string[];
}

export interface SyncScopePlan {
  scope: SyncScopeKind;
  items: SyncScopeItem[];
  count: number;
  photoIds: string[];
  selectedCount: number;
  filteredCount: number;
  hiddenCount: number;
  includeHidden: boolean;
  hiddenNote: string;
  emptyReason: string | null;
}

interface SelectedEntryItem {
  item: SyncScopeItem;
  hidden: boolean;
}

function emptyQuery(): CurationQuery {
  return {
    search: "",
    flags: [],
    formats: [],
    devices: [],
    edited: [],
    sort: "name",
    reverse: false,
    starredOnly: false,
  };
}

function sortOnly(query: CurationQuery): CurationQuery {
  return {
    ...query,
    search: "",
    flags: [],
    formats: [],
    devices: [],
    edited: [],
    starredOnly: false,
  };
}

function entryMembers(entry: CurationProjectionEntry): CurationEntryMember[] {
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

function sideOptionsOf(
  members: CurationEntryMember[],
  matched: ReadonlySet<string>,
): SyncSideOption[] {
  return members.map((member) => ({
    photoId: member.photoId,
    name: member.name,
    side: sideLabelOf(member.name),
    primary: Boolean(member.primary),
    hidden: !matched.has(member.photoId),
  }));
}

function cleanSideChoice(
  entry: CurationProjectionEntry,
  members: CurationEntryMember[],
  choices: Record<string, readonly string[]> | undefined,
): string[] {
  const raw = choices?.[entry.photoId];
  if (!Array.isArray(raw) || !raw.length) return [];
  const known = new Set(members.map((member) => member.photoId));
  const seen = new Set<string>();
  const out: string[] = [];
  for (const id of raw) {
    if (typeof id !== "string" || !known.has(id) || seen.has(id)) continue;
    seen.add(id);
    out.push(id);
  }
  return out;
}

function defaultCardMember(
  members: CurationEntryMember[],
  matched: ReadonlySet<string>,
): CurationEntryMember {
  const matchedMembers = members.filter((member) => matched.has(member.photoId));
  return matchedMembers.find((member) => member.primary)
    ?? matchedMembers[0]
    ?? members.find((member) => member.primary)
    ?? members[0];
}

function itemsFor(
  entry: CurationProjectionEntry,
  photoIds: readonly string[],
  matched: ReadonlySet<string>,
): SyncScopeItem[] {
  const members = entryMembers(entry);
  const byId = new Map(members.map((member) => [member.photoId, member]));
  const sides = sideOptionsOf(members, matched);
  return photoIds.flatMap((photoId) => {
    const member = byId.get(photoId);
    if (!member) return [];
    return [{
      key: `${entry.photoId}:${photoId}`,
      photoId,
      entryId: entry.photoId,
      pairId: entry.pair?.pairId ?? null,
      name: member.name,
      side: sideLabelOf(member.name),
      sides,
      hidden: !matched.has(photoId),
      failed: Boolean(entry.failed),
      reason: entry.failed ? "该文件暂不可用" : null,
    }];
  });
}

function selectedItemsForEntry(
  entry: CurationProjectionEntry,
  selectedFiles: ReadonlySet<string>,
  selectedPairCards: ReadonlySet<string>,
  matched: ReadonlySet<string>,
  sideChoices: Record<string, readonly string[]> | undefined,
): SelectedEntryItem[] {
  const members = entryMembers(entry);
  const explicit = members
    .filter((member) => selectedFiles.has(member.photoId))
    .map((member) => member.photoId);
  const cardChecked = selectedPairCards.has(entry.photoId)
    || (members.length <= 1 && selectedFiles.has(entry.photoId));
  if (!explicit.length && !cardChecked) return [];
  if (members.length > 1) {
    const choice = cleanSideChoice(entry, members, sideChoices);
    const ids = choice.length
      ? choice
      : explicit.length
        ? explicit
        : [defaultCardMember(members, matched).photoId];
    return itemsFor(entry, ids, matched).map((item) => ({ item, hidden: item.hidden }));
  }
  const member = members[0];
  const choice = cleanSideChoice(entry, members, sideChoices);
  const ids = choice.length ? choice : [member.photoId];
  return itemsFor(entry, ids, matched).map((item) => ({ item, hidden: item.hidden }));
}

function filteredItemsForEntry(
  entry: CurationProjectionEntry,
  matched: ReadonlySet<string>,
  sideChoices: Record<string, readonly string[]> | undefined,
): SyncScopeItem[] {
  const members = entryMembers(entry);
  if (members.length > 1) {
    const choice = cleanSideChoice(entry, members, sideChoices);
    const ids = choice.length ? choice : [defaultCardMember(members, matched).photoId];
    return itemsFor(entry, ids, matched);
  }
  const choice = cleanSideChoice(entry, members, sideChoices);
  const ids = choice.length ? choice : [members[0].photoId];
  return itemsFor(entry, ids, matched);
}

function orderedByEntryOrder(
  entries: readonly CurationProjectionEntry[],
  order: readonly string[] | undefined,
): CurationProjectionEntry[] {
  if (!order?.length) return [...entries];
  const index = new Map(order.map((id, at) => [id, at]));
  return [...entries].sort((a, b) => {
    const ia = index.get(a.photoId) ?? Number.MAX_SAFE_INTEGER;
    const ib = index.get(b.photoId) ?? Number.MAX_SAFE_INTEGER;
    return ia - ib;
  });
}

export function buildCullingSyncScope(input: SyncScopeInput): SyncScopePlan {
  const entries = input.entries ?? [];
  const selectedFiles = new Set(input.selectedFiles ?? []);
  const selectedPairCards = new Set(input.selectedPairCards ?? []);
  const includeHidden = Boolean(input.includeHidden);
  const sideChoices = input.sideChoices ?? {};
  const query = input.query ?? emptyQuery();
  const matchedByEntry = new Map<string, Set<string>>();
  for (const entry of entries) {
    matchedByEntry.set(
      entry.photoId,
      new Set(matchedMembers(entry, query).map((member) => member.photoId)),
    );
  }
  const matchedOf = (entry: CurationProjectionEntry) => matchedByEntry.get(entry.photoId) ?? new Set<string>();

  const sortedEntries = runCurationQuery(entries as CurationProjectionEntry[], sortOnly(query)).visible;
  const selectedSourceOrder = input.entryOrder?.length
    ? orderedByEntryOrder(entries, input.entryOrder)
    : sortedEntries;
  const selectedVisible: SyncScopeItem[] = [];
  const selectedHidden: SyncScopeItem[] = [];
  for (const entry of selectedSourceOrder) {
    const items = selectedItemsForEntry(
      entry,
      selectedFiles,
      selectedPairCards,
      matchedOf(entry),
      sideChoices,
    );
    for (const { item, hidden } of items) {
      if (hidden) selectedHidden.push(item);
      else selectedVisible.push(item);
    }
  }

  const visible = runCurationQuery(entries as CurationProjectionEntry[], query).visible;
  const filteredBase: SyncScopeItem[] = [];
  for (const entry of visible) {
    filteredBase.push(...filteredItemsForEntry(entry, matchedOf(entry), sideChoices));
  }

  const seen = new Set<string>();
  const take = (items: SyncScopeItem[]) => items.filter((item) => {
    if (seen.has(item.key)) return false;
    seen.add(item.key);
    return true;
  });

  let items: SyncScopeItem[];
  if (input.scope === "filtered") {
    items = take(filteredBase);
    if (includeHidden) items.push(...take(selectedHidden));
  } else {
    items = take(selectedVisible);
    if (includeHidden) items.push(...take(selectedHidden));
  }

  const hiddenCount = selectedHidden.length;
  const selectedCount = selectedVisible.length;
  const filteredCount = filteredBase.length;
  const photoIds = items.map((item) => item.photoId);
  let emptyReason: string | null = null;
  if (!items.length) {
    if (input.scope === "filtered") {
      emptyReason = hiddenCount > 0
        ? `当前筛选没有照片；另有 ${hiddenCount} 张已勾选被筛选隐藏，可勾选「带入隐藏勾选」或改选勾选范围。`
        : "当前筛选没有照片，请调整筛选或改选勾选范围。";
    } else if (hiddenCount > 0 && !includeHidden) {
      emptyReason = `当前筛选隐藏了 ${hiddenCount} 张已勾选照片，可勾选「带入隐藏勾选」加入。`;
    } else {
      emptyReason = "请先勾选照片，或选择当前筛选结果。";
    }
  }
  const hiddenNote = hiddenCount
    ? (includeHidden
      ? `已带入 ${hiddenCount} 张被筛选隐藏的勾选照片`
      : `另有 ${hiddenCount} 张已勾选照片被当前筛选隐藏`)
    : "";
  return {
    scope: input.scope,
    items,
    count: items.length,
    photoIds,
    selectedCount,
    filteredCount,
    hiddenCount,
    includeHidden,
    hiddenNote,
    emptyReason,
  };
}

/** 修图入口沿用明确勾选：不按当前筛选隐藏，合并卡仍按默认一份文件解析。 */
export function buildSelectedSyncTargets(
  input: Omit<SyncScopeInput, "query" | "scope" | "includeHidden">,
): { items: SyncScopeItem[]; photoIds: string[]; count: number } {
  const plan = buildCullingSyncScope({
    ...input,
    query: emptyQuery(),
    scope: "selected",
    includeHidden: true,
  });
  return { items: plan.items, photoIds: plan.photoIds, count: plan.count };
}
