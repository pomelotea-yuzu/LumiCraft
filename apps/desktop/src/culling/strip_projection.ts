// V4-04/3.1 · 修图照片带投影（严格 TS，纯逻辑，可单测）。
// 从当前目录/多选/项目成员读取已保存的精选（选片标记「精选」），顺序沿用该工作区的选片排序与方向。
// 无精选时显示全部照片（暂无精选）；标记未读/失败保留当前编辑并给出状态；已确认配对合并为一条目。

import type {
  ConfirmedPairWire,
  CurationMeta,
  FlagCode,
  WorkspaceWire,
} from "./contracts.js";

export const SELECTED_FLAG: FlagCode = 2;

export type StripSortKey = "name" | "time";
export interface StripSort {
  key: StripSortKey;
  reverse?: boolean;
}

export type StripMarksState = "idle" | "loading" | "ready" | "failed" | "stale";

export interface StripSide {
  photoId: string;
  name: string;
  failed: boolean;
}

export interface StripEntry {
  /** 导航与激活目标（合并项取当前编辑侧或续修偏好侧）。 */
  photoId: string;
  /** 卡片定位与稳定键（合并项为 RAW 锚点）。 */
  anchorId: string;
  name: string;
  memberIds: string[];
  pairId: string | null;
  rawId: string | null;
  jpegId: string | null;
  /** 在场可切换的文件（合并双侧两项；单侧/独立一项）。 */
  sides: StripSide[];
  flag: FlagCode;
  failed: boolean;
  reason: string | null;
}

export type StripStatus = "loading" | "failed" | "selected" | "unselected";

export interface StripProjection {
  status: StripStatus;
  entries: StripEntry[];
  currentIndex: number;
  currentOutside: boolean;
  note: string;
}

export interface StripProjectionInput {
  workspace: WorkspaceWire | null | undefined;
  marksState: StripMarksState;
  flags: Record<string, FlagCode>;
  confirmedPairs?: ConfirmedPairWire[];
  meta?: Pick<CurationMeta, "times" | "edited"> | null;
  sort?: StripSort;
  currentId?: string | null;
  /** 显式切侧后记住的续修侧：pairId → "raw" | "jpeg" | photoId。 */
  editSides?: Record<string, string>;
}

interface WorkspaceItem {
  kind: "pair" | "file";
  pairId: string | null;
  rawId: string | null;
  jpegId: string | null;
  entries: Array<{ photoId: string; name: string; failed: boolean; reason: string | null }>;
}

function normalizedName(value: string): string {
  return value.toLocaleLowerCase();
}

function compareText(a: string, b: string): number {
  const la = normalizedName(a);
  const lb = normalizedName(b);
  return la < lb ? -1 : la > lb ? 1 : 0;
}

function timeOf(item: WorkspaceItem, meta: StripProjectionInput["meta"]): string | null {
  const rep = item.entries[0];
  const raw = rep ? meta?.times?.[rep.photoId] : null;
  return raw === null || raw === undefined || raw === "" ? null : String(raw);
}

function sortItems(
  items: WorkspaceItem[],
  sort: StripSort | undefined,
  meta: StripProjectionInput["meta"],
): WorkspaceItem[] {
  const key: StripSortKey = sort?.key === "time" ? "time" : "name";
  const reverse = Boolean(sort?.reverse);
  return [...items].sort((a, b) => {
    let cmp: number;
    if (key === "time") {
      const ta = timeOf(a, meta);
      const tb = timeOf(b, meta);
      if (ta === null && tb === null) cmp = 0;
      else if (ta === null) cmp = 1;
      else if (tb === null) cmp = -1;
      else cmp = compareText(ta, tb);
    } else {
      cmp = compareText(a.entries[0]?.name ?? "", b.entries[0]?.name ?? "");
    }
    if (cmp === 0) {
      cmp = compareText(a.rawId ?? a.entries[0]?.photoId ?? "", b.rawId ?? b.entries[0]?.photoId ?? "");
    } else if (reverse && !(key === "time" && (timeOf(a, meta) === null || timeOf(b, meta) === null))) {
      cmp = -cmp;
    }
    return cmp;
  });
}

function emptyProjection(status: StripStatus, note: string): StripProjection {
  return { status, entries: [], currentIndex: -1, currentOutside: true, note };
}

export function projectStrip(input: StripProjectionInput): StripProjection {
  const ws = input.workspace;
  if (!ws?.workspaceId) return emptyProjection("loading", "正在读取精选…");
  if (input.marksState === "idle" || input.marksState === "loading") {
    return emptyProjection("loading", "正在读取精选…");
  }
  if (input.marksState === "failed" || input.marksState === "stale") {
    return emptyProjection("failed", "精选读取失败，可重试");
  }
  const byId = new Map(ws.entries.map((entry) => [entry.photoId, entry]));
  const pairs = input.confirmedPairs ?? [];
  const pairedIds = new Set<string>();
  const items: WorkspaceItem[] = [];
  for (const pair of pairs) {
    const raw = pair.rawId ? byId.get(pair.rawId) : undefined;
    const jpeg = pair.jpegId ? byId.get(pair.jpegId) : undefined;
    const sides = [raw, jpeg].filter((entry): entry is NonNullable<typeof entry> => Boolean(entry));
    if (!sides.length) continue;
    for (const side of sides) pairedIds.add(side.photoId);
    items.push({
      kind: "pair",
      pairId: pair.pairId,
      rawId: raw?.photoId ?? null,
      jpegId: jpeg?.photoId ?? null,
      entries: sides.map((entry) => ({
        photoId: entry.photoId,
        name: entry.name,
        failed: Boolean(entry.failed),
        reason: entry.reason ?? null,
      })),
    });
  }
  for (const entry of ws.entries) {
    if (pairedIds.has(entry.photoId)) continue;
    items.push({
      kind: "file",
      pairId: null,
      rawId: null,
      jpegId: null,
      entries: [{ photoId: entry.photoId, name: entry.name, failed: Boolean(entry.failed), reason: entry.reason ?? null }],
    });
  }

  const flagOfItem = (item: WorkspaceItem): FlagCode => {
    const id = item.entries[0]?.photoId;
    return id ? (input.flags[id] ?? 0) : 0;
  };
  const selectedItems = items.filter((item) => flagOfItem(item) === SELECTED_FLAG);
  const useAll = selectedItems.length === 0;
  const ordered = sortItems(useAll ? items : selectedItems, input.sort, input.meta);

  const entries: StripEntry[] = ordered.map((item) => {
    const pair = item.pairId ? pairs.find((p) => p.pairId === item.pairId) ?? null : null;
    const rawSide = item.entries.find((entry) => entry.photoId === item.rawId) ?? null;
    const jpegSide = item.entries.find((entry) => entry.photoId === item.jpegId) ?? null;
    const sides: StripSide[] = item.entries.map((entry) => ({
      photoId: entry.photoId,
      name: entry.name,
      failed: entry.failed,
    }));
    let active = item.entries[0];
    if (item.kind === "pair" && item.entries.length > 1) {
      const currentIsRaw = input.currentId != null && input.currentId === item.rawId;
      const currentIsJpeg = input.currentId != null && input.currentId === item.jpegId;
      const explicit = item.pairId ? input.editSides?.[item.pairId] : undefined;
      const metaEdited = input.meta?.edited;
      const rawEdited = item.rawId ? metaEdited?.[item.rawId] === true : false;
      const jpegEdited = item.jpegId ? metaEdited?.[item.jpegId] === true : false;
      if (currentIsRaw && rawSide) active = rawSide;
      else if (currentIsJpeg && jpegSide) active = jpegSide;
      else if (explicit === "raw" && rawSide) active = rawSide;
      else if (explicit === "jpeg" && jpegSide) active = jpegSide;
      else if (explicit && explicit === item.rawId && rawSide) active = rawSide;
      else if (explicit && explicit === item.jpegId && jpegSide) active = jpegSide;
      else if (pair?.editSource === "raw" && rawSide) active = rawSide;
      else if (pair?.editSource === "jpeg" && jpegSide) active = jpegSide;
      else if (rawEdited !== jpegEdited) active = rawEdited && rawSide ? rawSide : jpegSide && jpegEdited ? jpegSide : active;
      else if (rawSide) active = rawSide;
      else if (jpegSide) active = jpegSide;
    }
    return {
      photoId: active.photoId,
      anchorId: item.rawId ?? active.photoId,
      name: active.name,
      memberIds: item.entries.map((entry) => entry.photoId),
      pairId: item.pairId,
      rawId: item.rawId,
      jpegId: item.jpegId,
      sides,
      flag: flagOfItem(item),
      failed: active.failed,
      reason: active.reason,
    };
  });

  const currentId = input.currentId ?? ws.currentPhotoId ?? null;
  const currentIndex = currentId === null
    ? -1
    : entries.findIndex((entry) => entry.photoId === currentId || entry.memberIds.includes(currentId));
  const currentOutside = currentIndex < 0;
  const status: StripStatus = useAll ? "unselected" : "selected";
  const note = status === "selected"
    ? (currentOutside ? "当前照片不在精选中" : "精选")
    : "全部照片（暂无精选）";
  return { status, entries, currentIndex, currentOutside, note };
}

/**
 * 照片带前后导航：点击、左右按钮和方向键共用这一序列。
 * 当前图不在精选时「下一张」进入第一张可用精选，「上一张」不可用；
 * 序列内略过已确认不可用卡片，首尾不绕回。
 */
export function stripNeighbor(
  projection: StripProjection,
  direction: -1 | 1,
  currentId?: string | null,
): string | null {
  const { entries, currentIndex, currentOutside } = projection;
  if (!entries.length) return null;
  if (currentOutside || currentIndex < 0) {
    if (direction < 0) return null;
    return entries.find((entry) => !entry.failed)?.photoId ?? null;
  }
  const index = currentId ? entries.findIndex((entry) => entry.photoId === currentId) : -1;
  const from = index >= 0 ? index : currentIndex;
  const step = direction < 0 ? -1 : 1;
  for (let i = from + step; i >= 0 && i < entries.length; i += step) {
    if (!entries[i].failed) return entries[i].photoId;
  }
  return null;
}
