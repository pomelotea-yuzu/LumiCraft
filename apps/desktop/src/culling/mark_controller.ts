// V3-06/1.3 · 选片四态标记的前端状态机（纯逻辑，可单测）。
// 网格、大图和比较共用一份标记投影；只改当前项与批量改勾选项是两个明确入口。
// 提交前冻结目标与来源签名；回执按 scope 与修订接纳，迟到回执不覆盖新状态。
// V4-01/1.5：以严格模式 TypeScript 建模正式选片投影、冻结目标与回执；
// 稳定状态码与现有 IPC 载荷不改名，未补齐的现场字段按可缺省处理。
// V4-04/1.1：契约移入 contracts.ts；文件与配对目标分键域。

import type {
  BatchPlan,
  BatchPlanInput,
  BatchPlanReason,
  ConfirmedPairWire,
  CurationProjectionEntry,
  FlagCode,
  MarkApplyReceipt,
  MarkBatchRequestWire,
  MarkCommandItem,
  PlannedBatchTarget,
} from "./contracts.js";
import { matchedMembers } from "./curation_query.js";

/** 四态标记的稳定码，与后端 SharedFlag 一致。 */
export const MARK = { none: 0, picked: 1, selected: 2, rejected: 3 } as const;
export type MarkFlag = FlagCode;

export const MARK_LABEL: Record<number, string> = {
  0: "未标记",
  1: "初选",
  2: "精选",
  3: "淘汰",
};
export const MARK_KEY: Record<number, string> = { 1: "picked", 2: "selected", 3: "rejected", 0: "none" };
export const MARK_CYCLE: readonly MarkFlag[] = [1, 2, 3, 0]; // 点按循环：未标记→初选→精选→淘汰→未标记

export type FlagMap = Record<string, MarkFlag>;
export type RevisionMap = Record<string, number>;

export interface PendingBatch {
  intent: number;
  scope: string;
  signature: string;
  advanceTo: string | null;
  targetCount: number;
}

export interface MarkState {
  flags: FlagMap;
  revisions: RevisionMap;
  /** 在途批次：提交时的来源签名与意图；回执不符则忽略。 */
  pending: PendingBatch | null;
  nextIntent: number;
  lastUndone: boolean;
  canUndo?: boolean;
  /** 已确认配对（服务回执）：仅一侧在清单时另一侧为 null。 */
  confirmedPairs?: ConfirmedPairWire[];
}

export interface MarkStateInit {
  flags?: FlagMap;
  revisions?: RevisionMap;
  canUndo?: boolean;
  confirmedPairs?: ConfirmedPairWire[];
}

/** 冻结目标：正式三种 IPC 载荷（pair / confirmPair / file）。 */
export type BatchTarget = MarkCommandItem;

export type BatchReceipt = MarkApplyReceipt;

export interface AdoptOptions {
  signature?: string;
  flags?: FlagMap;
  revisions?: RevisionMap;
}

/** 建一份标记状态。flags 按 sha256 索引（配对共享标记同值）。 */
export function createMarkState(init: MarkStateInit = {}): MarkState {
  return {
    flags: { ...(init.flags ?? {}) },
    revisions: { ...(init.revisions ?? {}) },
    pending: null,
    nextIntent: 1,
    lastUndone: false,
    ...(init.canUndo === undefined ? {} : { canUndo: init.canUndo }),
    ...(init.confirmedPairs === undefined ? {} : { confirmedPairs: init.confirmedPairs }),
  };
}

/** 某条目的当前标记（未知按未标记）。键为工作区 photoId。 */
export function flagOf(state: Pick<MarkState, "flags">, key: string): MarkFlag {
  return state.flags?.[key] ?? MARK.none;
}

/** 点按循环到下一态。 */
export function nextFlag(current?: MarkFlag | number | null): MarkFlag {
  const idx = MARK_CYCLE.indexOf((current ?? MARK.none) as MarkFlag);
  return MARK_CYCLE[(idx + 1) % MARK_CYCLE.length];
}

export interface SourceIdentity {
  sourceId?: string | null;
  queryKey?: string | number | null;
  focusId?: string | null;
}

/** 来源签名：换来源、改筛选或改排序都会变；自动前进据此判断用户是否已离开提交时状态。 */
export function sourceSignature({ sourceId, queryKey, focusId }: SourceIdentity): string {
  return `${sourceId ?? ""}|${queryKey ?? ""}|${focusId ?? ""}`;
}

export interface FreezeBatchOptions {
  scope: string;
  bindingGeneration?: number;
  targets: BatchTarget[];
  signature: string;
  advanceTo?: string | null;
}

export interface FrozenBatch {
  state: MarkState;
  request: MarkBatchRequestWire;
  intent: number;
}

/**
 * 冻结一次批量提交。targets 为正式 IPC 载荷；scope 通常为来源 id。
 * 携带来源与绑定代次，服务据此在短提交区复核并裁决迟到申请。
 */
export function freezeBatch(state: MarkState, { scope, bindingGeneration, targets, signature, advanceTo = null }: FreezeBatchOptions): FrozenBatch {
  const intent = state.nextIntent;
  return {
    state: {
      ...state,
      nextIntent: intent + 1,
      pending: { intent, scope, signature, advanceTo, targetCount: targets.length },
    },
    request: {
      scope,
      ...(bindingGeneration === undefined ? {} : { bindingGeneration }),
      items: targets,
    },
    intent,
  };
}

export interface AdoptResult {
  state: MarkState;
  advanceTo: string | null;
}

/**
 * 接纳批量回执。意图仍在途时合入权威标记与修订；查询或焦点已切换仍刷新同一来源的标记，
 * 但只在来源签名未变、单项目标且成功时给出自动前进目标。
 */
export function adoptBatch(state: MarkState, intent: number, _receipt: BatchReceipt, { signature, flags, revisions }: AdoptOptions = {}): AdoptResult {
  const pending = state.pending;
  if (!pending || pending.intent !== intent) return { state, advanceTo: null };
  const nextFlags: FlagMap = { ...state.flags, ...(flags ?? {}) };
  const nextRevisions: RevisionMap = { ...state.revisions, ...(revisions ?? {}) };
  const sameIntent = signature !== undefined && signature === pending.signature;
  const advanceTo = sameIntent && pending.targetCount === 1 ? pending.advanceTo : null;
  return {
    state: { ...state, flags: nextFlags, revisions: nextRevisions, pending: null },
    advanceTo,
  };
}

/** 失败：清在途，保留已提交标记；不自动前进。 */
export function rejectBatch(state: MarkState, intent: number): MarkState {
  if (state.pending?.intent !== intent) return state;
  return { ...state, pending: null };
}

/** 撤回回执：undone=true 时用旧值投影刷新；false 表示无记录或冲突，保留现状。 */
export function adoptUndo(state: MarkState, undone: boolean, oldFlags?: FlagMap): MarkState {
  if (!undone) return { ...state, lastUndone: false };
  return {
    ...state,
    flags: { ...state.flags, ...(oldFlags ?? {}) },
    lastUndone: true,
    pending: null,
  };
}

/**
 * 按实际结果成员计算本批目标并冻结可写范围。
 * - 结果内但滚出视口的勾选继续计入（visibleEntryIds 是查询结果，不看视口）；
 * - 合并卡片按整组勾选，任一成员命中即计入；
 * - 明确勾选的文件按该文件自身是否命中判定，收起卡片也保留其身份；
 * - 隐藏勾选若是已纳入批次的已确认配对另一侧，单列为「随配对共享标记」；
 * - 给出 flag 时排除已是目标状态的成员，没有可写目标时给出原因。
 */
export function planBatchMark({
  selection,
  entries,
  query,
  visibleEntryIds,
  flag,
}: BatchPlanInput): BatchPlan {
  const entryByMember = new Map<string, CurationProjectionEntry>();
  const matchedByEntry = new Map<string, Set<string>>();
  for (const entry of entries) {
    entryByMember.set(entry.photoId, entry);
    for (const member of entry.members) entryByMember.set(member.photoId, entry);
    matchedByEntry.set(
      entry.photoId,
      new Set(matchedMembers(entry, query).map((member) => member.photoId)),
    );
  }
  const visible = new Set<string>(visibleEntryIds);
  const targets = new Map<string, PlannedBatchTarget>();
  const hiddenChecks = new Set<string>();
  const addTarget = (entry: CurationProjectionEntry, checkedId: string) => {
    if (entry.pair) {
      // 配对目标按服务 pairId 去重：一次拍摄共享只计一次、只写一次。
      const key = `pair:${entry.pair.pairId}`;
      if (!targets.has(key)) {
        targets.set(key, {
          target: { kind: "pair", pairId: entry.pair.pairId, expectedRevision: entry.pair.revision },
          entryPhotoId: entry.photoId,
          photoIds: entry.members.map((member) => member.photoId),
        });
      }
      return;
    }
    // 文件目标按各自身份去重：缺摘要或同内容文件仍各自独立。
    const key = `file:${checkedId}`;
    if (!targets.has(key)) {
      targets.set(key, {
        target: { kind: "file", photoId: checkedId, expectedRevision: entry.revision ?? 0 },
        entryPhotoId: entry.photoId,
        photoIds: [checkedId],
      });
    }
  };

  for (const anchorId of selection.pairCards ?? []) {
    const entry = entryByMember.get(anchorId);
    if (!entry) continue;
    if (!entry.pair) {
      // 非配对卡片（旧状态残留）按独立文件勾选处理。
      if (matchedByEntry.get(entry.photoId)?.has(entry.photoId)) addTarget(entry, entry.photoId);
      else hiddenChecks.add(entry.photoId);
      continue;
    }
    if (visible.has(entry.photoId)) addTarget(entry, entry.photoId);
    else hiddenChecks.add(entry.photoId);
  }
  for (const photoId of selection.files ?? []) {
    const entry = entryByMember.get(photoId);
    if (!entry) continue;
    if (matchedByEntry.get(entry.photoId)?.has(photoId)) addTarget(entry, photoId);
    else hiddenChecks.add(photoId);
  }

  const hidden: string[] = [];
  const hiddenShared: string[] = [];
  for (const photoId of hiddenChecks) {
    const entry = entryByMember.get(photoId);
    const pairKey = entry?.pair ? `pair:${entry.pair.pairId}` : null;
    if (pairKey && targets.has(pairKey)) hiddenShared.push(photoId);
    else hidden.push(photoId);
  }
  const allTargets = [...targets.values()];
  let writable = allTargets;
  const alreadyTarget: string[] = [];
  if (flag !== undefined) {
    writable = [];
    for (const planned of allTargets) {
      const entry = entryByMember.get(planned.entryPhotoId);
      const currentFlag: FlagCode = planned.target.kind === "pair"
        ? (entry?.pair?.sharedFlag ?? 0)
        : (entry?.flag ?? 0);
      if (currentFlag === flag) alreadyTarget.push(...planned.photoIds);
      else writable.push(planned);
    }
  }
  const writablePhotoIds = [...new Set(writable.flatMap((planned) => planned.photoIds))];
  let reason: BatchPlanReason | null = null;
  if (flag !== undefined && writable.length === 0) {
    if (allTargets.length > 0) reason = "already-target";
    else if (hidden.length + hiddenShared.length > 0) reason = "all-hidden";
    else reason = "none-checked";
  }
  return {
    targetCount: allTargets.length,
    targets: allTargets,
    hidden,
    hiddenShared,
    alreadyTarget,
    writable,
    writablePhotoIds,
    reason,
  };
}

/** 批量操作提交前的说明文案（会改的张数、已是目标状态与隐藏勾选）。 */
export function batchPlanNotice(flag: FlagCode, plan: BatchPlan): string {
  const label = MARK_LABEL[flag] ?? "标记";
  const parts = [`将把 ${plan.writable.length} 个目标标为「${label}」`];
  if (plan.alreadyTarget.length > 0) parts.push(`${plan.alreadyTarget.length} 张已是目标状态已排除`);
  if (plan.hidden.length > 0) parts.push(`${plan.hidden.length} 张隐藏勾选不变`);
  if (plan.hiddenShared.length > 0) parts.push(`${plan.hiddenShared.length} 张随配对共享标记`);
  return parts.join("；");
}

/** 没有可写目标时的原因说明。 */
export function batchPlanBlockedReason(plan: BatchPlan, flag?: FlagCode): string {
  if (plan.reason === "already-target") {
    const label = flag === undefined ? "目标状态" : `「${MARK_LABEL[flag] ?? "目标"}」`;
    return `所选目标已是${label}，没有需要改标的成员`;
  }
  if (plan.reason === "all-hidden") {
    return "勾选的照片都被当前筛选隐藏，本批未改标；可清除筛选或重新勾选";
  }
  if (plan.reason === "none-checked") return "请先在当前结果中勾选照片";
  return "当前结果内没有可改目标";
}
