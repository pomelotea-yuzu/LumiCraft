// V4-09/1.1 · 创建组图的精选／勾选范围投影（严格 TS，纯函数，可单测）。
// 勾选保留已选的隐藏项并单独提示；合并卡默认取匹配成员的主侧，用户可显式改选侧。
// 精选沿用 V4-04 的精选投影与选片排序；无精选时只提示如何选择，不以全部照片冒充精选。

import type {
  ConfirmedPairWire,
  CurationEntryMember,
  CurationMeta,
  CurationProjectionEntry,
  CurationQuery,
  FlagCode,
} from "./contracts.js";
import { matchedMembers, runCurationQuery } from "./curation_query.js";
import { projectStrip, type StripSort } from "./strip_projection.js";

export type CreateScope = "selected" | "starred";

export interface CreateSideOption {
  photoId: string;
  name: string;
  side: string;
  primary: boolean;
  hidden: boolean;
}

export interface CreateCandidateItem {
  key: string;
  photoId: string;
  entryId: string | null;
  pairId: string | null;
  name: string;
  side: string;
  sides: CreateSideOption[];
  hidden: boolean;
  failed: boolean;
  reason: string | null;
}

export interface CreatePlan {
  scope: CreateScope;
  items: CreateCandidateItem[];
  count: number;
  hiddenCount: number;
  hiddenNote: string;
  emptyReason: string | null;
  photoIds: string[];
}

export interface CreatePlanWorkspace {
  workspaceId?: string;
  currentPhotoId?: string | null;
  entries?: ReadonlyArray<{ photoId: string; name: string; failed?: boolean; reason?: string | null }>;
  selected?: readonly string[];
  stars?: readonly string[];
  starIds?: readonly string[];
}

export interface CreatePlanInput {
  workspace: CreatePlanWorkspace | null | undefined;
  entries: readonly CurationProjectionEntry[];
  query: CurationQuery;
  selectedFiles: ReadonlySet<string>;
  selectedPairCards: ReadonlySet<string>;
  flags: Record<string, FlagCode>;
  confirmedPairs: readonly ConfirmedPairWire[];
  meta: Pick<CurationMeta, "times" | "edited"> | null | undefined;
  scope: CreateScope;
  /** 创建确认界面里用户显式选择的取用侧：key -> photoId。 */
  sideChoices?: Record<string, string>;
  editSides?: Record<string, string>;
}

export function sideLabelOf(name: string): string {
  const ext = String(name ?? "").split(".").pop()?.toLowerCase() ?? "";
  if (["nef", "cr3", "cr2", "arw", "raf", "dng", "orf", "rw2", "nrw"].includes(ext)) return "RAW";
  if (ext === "jpg" || ext === "jpeg") return "JPEG";
  if (ext === "tif" || ext === "tiff") return "TIFF";
  if (ext === "heic") return "HEIC";
  if (ext === "png") return "PNG";
  if (ext === "webp") return "WebP";
  if (ext === "avif") return "AVIF";
  return ext ? ext.toUpperCase() : "原片";
}

export function defaultCreateScope(selectedFiles: ReadonlySet<string>, selectedPairCards: ReadonlySet<string>): CreateScope {
  return selectedFiles.size > 0 || selectedPairCards.size > 0 ? "selected" : "starred";
}

function sideOptionOf(
  member: { photoId: string; name: string; primary?: boolean },
  hiddenSet: ReadonlySet<string>,
): CreateSideOption {
  return {
    photoId: member.photoId,
    name: member.name,
    side: sideLabelOf(member.name),
    primary: Boolean(member.primary),
    hidden: hiddenSet.has(member.photoId),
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

function pickSideChoice(sides: CreateSideOption[], choice: string | undefined, fallback: string): string {
  if (choice && sides.some((side) => side.photoId === choice)) return choice;
  if (sides.some((side) => side.photoId === fallback)) return fallback;
  return sides[0]?.photoId ?? fallback;
}

function selectedPlan(input: CreatePlanInput): CreatePlan {
  const sortOnly: CurationQuery = {
    ...input.query,
    search: "",
    flags: [],
    formats: [],
    devices: [],
    edited: [],
    starredOnly: false,
  };
  const allSorted = runCurationQuery(input.entries as CurationProjectionEntry[], sortOnly).visible;
  const visible = runCurationQuery(input.entries as CurationProjectionEntry[], input.query).visible;
  const visibleMembers = new Set<string>();
  const matchedByEntry = new Map<string, Set<string>>();
  for (const entry of visible) {
    const ids = new Set(matchedMembers(entry, input.query).map((member) => member.photoId));
    matchedByEntry.set(entry.photoId, ids);
    for (const id of ids) visibleMembers.add(id);
    if (entry.members.length <= 1) visibleMembers.add(entry.photoId);
  }
  const items: CreateCandidateItem[] = [];
  const choices = input.sideChoices ?? {};
  for (const entry of allSorted) {
    const members = entryMembers(entry);
    const matchedIds = matchedByEntry.get(entry.photoId) ?? new Set<string>();
    const memberIds = members.map((member) => member.photoId);
    const explicit = memberIds.filter((id) => input.selectedFiles.has(id));
    const cardChecked = input.selectedPairCards.has(entry.photoId)
      || (members.length <= 1 && input.selectedFiles.has(entry.photoId));
    if (members.length > 1) {
      const allSides = members.map((member) => sideOptionOf(member, matchedIds));
      if (explicit.length === 1) {
        const fallback = explicit[0];
        const chosenId = pickSideChoice(allSides, choices[entry.photoId], fallback);
        const chosen = members.find((member) => member.photoId === chosenId) ?? members[0];
        items.push({
          key: entry.photoId,
          photoId: chosen.photoId,
          entryId: entry.photoId,
          pairId: entry.pair?.pairId ?? null,
          name: chosen.name,
          side: sideLabelOf(chosen.name),
          sides: allSides,
          hidden: !matchedIds.has(chosen.photoId),
          failed: Boolean(entry.failed),
          reason: null,
        });
        continue;
      }
      if (explicit.length > 1) {
        // 显式勾选多个成员时逐个保留；隐藏项也保留文件身份。
        for (const member of members) {
          if (!explicit.includes(member.photoId)) continue;
          const sides = [sideOptionOf(member, matchedIds)];
          items.push({
            key: `${entry.photoId}:${member.photoId}`,
            photoId: member.photoId,
            entryId: entry.photoId,
            pairId: entry.pair?.pairId ?? null,
            name: member.name,
            side: sideLabelOf(member.name),
            sides,
            hidden: !matchedIds.has(member.photoId),
            failed: Boolean(entry.failed),
            reason: null,
          });
        }
        continue;
      }
      if (!cardChecked) continue;
      // 未筛掉的合并卡按已匹配成员的默认侧；隐藏整卡回到该卡默认（主）侧。
      const matched = members.filter((member) => matchedIds.has(member.photoId));
      const candidateSides = (matched.length ? matched : members).map((member) => sideOptionOf(member, matchedIds));
      const fallbackMember = matched.find((member) => member.primary)
        ?? matched[0]
        ?? members.find((member) => member.primary)
        ?? members[0];
      const allMemberSides = members.map((member) => sideOptionOf(member, matchedIds));
      const chosenId = pickSideChoice(allMemberSides, choices[entry.photoId], fallbackMember.photoId);
      const chosen = members.find((member) => member.photoId === chosenId) ?? fallbackMember;
      items.push({
        key: entry.photoId,
        photoId: chosen.photoId,
        entryId: entry.photoId,
        pairId: entry.pair?.pairId ?? null,
        name: chosen.name,
        side: sideLabelOf(chosen.name),
        sides: candidateSides.some((side) => side.photoId === chosen.photoId) ? candidateSides : allMemberSides,
        hidden: !matchedIds.has(chosen.photoId),
        failed: false,
        reason: null,
      });
    } else {
      const member = members[0];
      if (!cardChecked && !explicit.includes(member.photoId)) continue;
      const side = sideOptionOf(member, matchedIds);
      items.push({
        key: entry.photoId,
        photoId: member.photoId,
        entryId: entry.photoId,
        pairId: null,
        name: member.name,
        side: side.side,
        sides: [side],
        hidden: !matchedIds.has(member.photoId),
        failed: Boolean(entry.failed),
        reason: entry.failed ? "该文件暂不可用" : null,
      });
    }
  }
  const hiddenCount = items.filter((item) => item.hidden).length;
  void visibleMembers;
  return finishPlan("selected", items, hiddenCount,
    "还没有勾选照片。在选片网格勾选照片，或切换到「精选」范围。");
}

function starredPlan(input: CreatePlanInput): CreatePlan {
  const ws = input.workspace;
  if (!ws?.workspaceId) {
    return finishPlan("starred", [], 0, "选片清单尚未就绪，无法读取精选照片。");
  }
  const sort: StripSort = { key: input.query.sort, reverse: input.query.reverse };
  const projection = projectStrip({
    workspace: {
      workspaceId: ws.workspaceId,
      currentPhotoId: ws.currentPhotoId ?? null,
      entries: (ws.entries ?? []).map((entry) => ({
        photoId: entry.photoId,
        name: entry.name,
        failed: Boolean(entry.failed),
      })),
      starIds: [...(ws.starIds ?? ws.stars ?? [])],
    },
    marksState: "ready",
    flags: input.flags,
    confirmedPairs: [...input.confirmedPairs],
    meta: input.meta,
    sort,
    currentId: ws.currentPhotoId ?? null,
    editSides: input.editSides,
  });
  if (projection.status === "unselected") {
    return finishPlan("starred", [], 0, "还没有精选照片。先给照片标记精选（2），或切换到「勾选」范围。");
  }
  if (projection.status !== "selected") {
    return finishPlan("starred", [], 0, "精选暂不可读取，请稍后重试或切换到「勾选」范围。");
  }
  const choices = input.sideChoices ?? {};
  const items: CreateCandidateItem[] = projection.entries.map((entry) => {
    const sides: CreateSideOption[] = entry.sides.map((side) => ({
      photoId: side.photoId,
      name: side.name,
      side: sideLabelOf(side.name),
      primary: side.photoId === entry.photoId,
      hidden: false,
    }));
    const chosenId = pickSideChoice(sides, choices[entry.anchorId] ?? choices[entry.photoId], entry.photoId);
    const chosen = sides.find((side) => side.photoId === chosenId) ?? sides[0];
    return {
      key: entry.anchorId,
      photoId: chosen.photoId,
      entryId: entry.pairId ? entry.anchorId : null,
      pairId: entry.pairId,
      name: chosen.name,
      side: chosen.side,
      sides,
      hidden: false,
      failed: Boolean(entry.failed),
      reason: entry.failed ? (entry.reason ?? "该文件暂不可用") : null,
    };
  });
  return finishPlan("starred", items, 0, "还没有精选照片。先给照片标记精选（2），或切换到「勾选」范围。");
}

function finishPlan(scope: CreateScope, items: CreateCandidateItem[], hiddenCount: number, emptyText: string): CreatePlan {
  return {
    scope,
    items,
    count: items.length,
    hiddenCount,
    hiddenNote: hiddenCount > 0 ? `${hiddenCount} 张已勾选照片被当前筛选隐藏，仍会按所选文件加入` : "",
    emptyReason: items.length ? null : emptyText,
    photoIds: items.map((item) => item.photoId),
  };
}

export function buildCreatePlan(input: CreatePlanInput): CreatePlan {
  return input.scope === "starred" ? starredPlan(input) : selectedPlan(input);
}

/** 切换某一项的取用侧，返回新的 sideChoices。 */
export function chooseCreateSide(
  plan: CreatePlan,
  key: string,
  photoId: string,
  choices: Record<string, string>,
): Record<string, string> {
  const item = plan.items.find((candidate) => candidate.key === key);
  if (!item || !item.sides.some((side) => side.photoId === photoId)) return choices;
  return { ...choices, [key]: photoId };
}
