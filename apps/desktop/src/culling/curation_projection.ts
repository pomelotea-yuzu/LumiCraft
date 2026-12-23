// V4-04/1.1 · 正式选片列表投影（严格 TS，纯函数，可单测）。
// 把工作区清单、已存标记、配对确认与候选建议投影成查询/卡片/批量目标共用的条目。
// 已确认配对优先于候选建议；待确认候选在确认前不共享标记。

import type {
  ConfirmedPairWire,
  CurationEntryMember,
  CurationMeta,
  CurationPairRef,
  CurationProjectionEntry,
  FlagCode,
  PairSuggestionWire,
  WorkspaceWire,
} from "./contracts.js";

export interface PairViewLike {
  byAnchor?: Map<string, { anchorId: string; rawId: string; jpegId: string }>;
  anchorOf?: Map<string, string>;
}

/** 工作区投影输入：线上线格式用 starIds，前端工作区状态以 stars 保存同一集合。 */
export type ProjectionWorkspace = Omit<WorkspaceWire, "starIds"> & {
  starIds?: string[];
  stars?: string[];
};

export interface CurationProjectionInput {
  workspace: ProjectionWorkspace | null | undefined;
  flags: Record<string, FlagCode>;
  revisions: Record<string, number>;
  confirmedPairs: ConfirmedPairWire[];
  meta: CurationMeta | null | undefined;
  pairView: PairViewLike | null | undefined;
  expandedPairs: ReadonlySet<string>;
}

export function formatOfName(name = ""): string {
  const ext = String(name).split(".").pop()?.toLowerCase();
  if (["nef", "cr3", "cr2", "arw", "raf", "dng", "orf", "rw2"].includes(ext ?? "")) return "raw";
  return ext === "jpg" ? "jpeg" : (ext ?? "");
}

export function projectCurationEntries(input: CurationProjectionInput): CurationProjectionEntry[] {
  const ws = input.workspace;
  if (!ws?.workspaceId) return [];
  const stars = new Set(ws.starIds ?? ws.stars ?? []);
  const byId = new Map(ws.entries.map((entry) => [entry.photoId, entry]));
  const flags = input.flags ?? {};
  const revisions = input.revisions ?? {};
  const meta = input.meta ?? { devices: {}, times: {}, edited: {}, pending: 0 };
  const deviceOf = (id: string) => meta.devices?.[id] ?? null;
  const timeOf = (id: string) => meta.times?.[id] ?? null;
  const editedOf = (id: string) => meta.edited?.[id] ?? null;

  const confirmedByPhoto = new Map<string, ConfirmedPairWire>();
  const confirmedIds = new Set<string>();
  for (const pair of input.confirmedPairs ?? []) {
    if (pair.rawId) {
      confirmedByPhoto.set(pair.rawId, pair);
      confirmedIds.add(pair.rawId);
    }
    if (pair.jpegId) {
      confirmedByPhoto.set(pair.jpegId, pair);
      confirmedIds.add(pair.jpegId);
    }
  }
  // 待确认候选只作为就近提示：候选两侧各自独立呈现；涉及已确认配对的候选让位。
  const suggestionByPhoto = new Map<string, PairSuggestionWire>();
  for (const group of input.pairView?.byAnchor?.values() ?? []) {
    if (confirmedIds.has(group.rawId) || confirmedIds.has(group.jpegId)) continue;
    const suggested = { rawId: group.rawId, jpegId: group.jpegId };
    suggestionByPhoto.set(group.rawId, suggested);
    suggestionByPhoto.set(group.jpegId, suggested);
  }

  const entries: CurationProjectionEntry[] = [];
  for (const e of ws.entries) {
    const confirmed = confirmedByPhoto.get(e.photoId) ?? null;
    if (!confirmed) {
      // 独立文件与待确认候选各自成卡，参与筛选、快捷键与批量计数。
      entries.push({
        photoId: e.photoId,
        name: e.name,
        flag: flags[e.photoId] ?? 0,
        explicitSide: false,
        members: [{
          photoId: e.photoId,
          name: e.name,
          format: formatOfName(e.name),
          device: deviceOf(e.photoId),
          edited: editedOf(e.photoId),
          time: timeOf(e.photoId),
          starred: stars.has(e.photoId),
          primary: true,
        }],
        format: formatOfName(e.name),
        device: deviceOf(e.photoId),
        edited: editedOf(e.photoId),
        time: timeOf(e.photoId),
        pair: null,
        suggestedPair: suggestionByPhoto.get(e.photoId) ?? null,
        revision: revisions[e.photoId] ?? 0,
        failed: Boolean(e.failed),
      });
      continue;
    }
    const anchorId = confirmed.rawId && byId.has(confirmed.rawId)
      ? confirmed.rawId
      : confirmed.jpegId;
    const explicitSide = anchorId != null && input.expandedPairs.has(anchorId);
    if (!explicitSide && anchorId != null && anchorId !== e.photoId) continue;
    const sides = [confirmed.rawId, confirmed.jpegId]
      .filter((id): id is string => typeof id === "string" && byId.has(id));
    const memberIds = explicitSide ? [e.photoId] : sides;
    const primaryId = confirmed.rawId ?? confirmed.jpegId;
    const members: CurationEntryMember[] = memberIds.map((id) => {
      const raw = byId.get(id);
      return {
        photoId: id,
        name: raw?.name ?? id,
        format: formatOfName(raw?.name),
        device: deviceOf(id),
        edited: editedOf(id),
        time: timeOf(id),
        starred: stars.has(id),
        primary: primaryId === null || id === primaryId,
      };
    });
    const pair: CurationPairRef = {
      pairId: confirmed.pairId,
      rawId: confirmed.rawId ?? null,
      jpegId: confirmed.jpegId ?? null,
      sharedFlag: confirmed.sharedFlag,
      revision: confirmed.revision,
      ...(confirmed.editSource === undefined ? {} : { editSource: confirmed.editSource }),
    };
    entries.push({
      photoId: e.photoId,
      name: e.name,
      flag: flags[e.photoId] ?? 0,
      explicitSide,
      members,
      format: formatOfName(e.name),
      device: deviceOf(e.photoId),
      edited: editedOf(e.photoId),
      time: timeOf(e.photoId),
      pair,
      suggestedPair: null,
      revision: revisions[e.photoId] ?? 0,
      failed: Boolean(e.failed),
    });
  }
  return entries;
}
