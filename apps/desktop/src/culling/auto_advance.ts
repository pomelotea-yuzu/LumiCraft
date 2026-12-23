// V4-04/2.3 · 单张改标后的自动前进与本机偏好（严格 TS，纯逻辑，可单测）。
// 提交前记住当前结果顺序中的后继候选；成功且仍在原来源/原视图/原筛选/原焦点时前进。
// 同一已确认配对的共享标记已处理两侧，展开时跳过另一侧；没有后继保留当前项；
// 当前项被筛掉时按网格锚点规则定位。撤回后仍在落点且原项回到结果时把焦点交还原项。

import type { CurationProjectionEntry, CurationQuery } from "./contracts.js";
import { locateAnchor } from "./curation_query.js";

export const AUTO_ADVANCE_KEY = "lumicraft.culling.autoAdvance";

export interface PrefStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

/** 默认开启；仅显式存为 "0" 时关闭。 */
export function loadAutoAdvance(storage: PrefStorage | null | undefined): boolean {
  try {
    return storage?.getItem(AUTO_ADVANCE_KEY) !== "0";
  } catch {
    return true;
  }
}

export function saveAutoAdvance(storage: PrefStorage | null | undefined, enabled: boolean): void {
  try {
    storage?.setItem(AUTO_ADVANCE_KEY, enabled ? "1" : "0");
  } catch {
    // 存储不可用时仅保留内存态。
  }
}

/** 查询意图键：筛选、搜索、排序任一用户改动都会改变它。 */
export function queryKeyOf(query: CurationQuery): string {
  return JSON.stringify([
    query.search,
    [...query.flags].sort(),
    [...query.formats].sort(),
    [...query.devices].sort(),
    [...query.edited].sort(),
    query.sort,
    query.reverse,
    query.starredOnly,
  ]);
}

/** 提交前记住后继候选：从当前项之后取仍不是已处理成员（含配对另一侧）的条目。 */
export function advanceCandidates(
  order: string[],
  currentId: string,
  skipIds: Iterable<string> = [],
): string[] {
  const index = order.indexOf(currentId);
  if (index < 0) return [];
  const skip = new Set(skipIds);
  skip.add(currentId);
  return order.slice(index + 1).filter((id) => !skip.has(id));
}

export type AdvanceView = "grid" | "single-review" | "compare";

export interface AdvanceContext {
  sourceKey: string;
  view: AdvanceView;
  queryKey: string;
  focusId: string | null;
  order: string[];
  index: number;
  markedId: string;
  candidates: string[];
}

export function buildAdvanceContext(input: {
  sourceKey: string;
  view: AdvanceView;
  query: CurationQuery;
  focusId: string | null;
  order: string[];
  markedId: string;
  skipIds?: Iterable<string>;
}): AdvanceContext {
  const index = input.order.indexOf(input.markedId);
  return {
    sourceKey: input.sourceKey,
    view: input.view,
    queryKey: queryKeyOf(input.query),
    focusId: input.focusId,
    order: [...input.order],
    index,
    markedId: input.markedId,
    candidates: advanceCandidates(input.order, input.markedId, input.skipIds),
  };
}

export interface AdvanceCheckInput {
  enabled: boolean;
  sameSource: boolean;
  sameView: boolean;
  queryUnchanged: boolean;
  focusUnchanged: boolean;
  applied: number;
  context: AdvanceContext;
  entriesAfter: CurationProjectionEntry[];
  orderAfter: string[];
}

export type AdvanceReason =
  | "disabled"
  | "not-applied"
  | "compare"
  | "left-intent"
  | "successor"
  | "stay"
  | "anchor"
  | "none";

export interface AdvanceResolution {
  targetId: string | null;
  moved: boolean;
  reason: AdvanceReason;
}

export function resolveAdvance(input: AdvanceCheckInput): AdvanceResolution {
  const { enabled, sameSource, sameView, queryUnchanged, focusUnchanged, applied, context } = input;
  if (context.view === "compare") return { targetId: null, moved: false, reason: "compare" };
  if (!enabled) return { targetId: null, moved: false, reason: "disabled" };
  if (applied <= 0) return { targetId: null, moved: false, reason: "not-applied" };
  if (!sameSource || !sameView || !queryUnchanged || !focusUnchanged) {
    return { targetId: null, moved: false, reason: "left-intent" };
  }
  const visible = new Set(input.orderAfter);
  const successor = context.candidates.find((id) => visible.has(id));
  if (successor) return { targetId: successor, moved: true, reason: "successor" };
  if (visible.has(context.markedId)) {
    return { targetId: context.markedId, moved: false, reason: "stay" };
  }
  // 当前项已被筛掉：按网格锚点规则定位邻项。
  const anchor = locateAnchor(input.entriesAfter, context.markedId, Math.max(0, context.index));
  return anchor.photoId
    ? { targetId: anchor.photoId, moved: true, reason: "anchor" }
    : { targetId: null, moved: false, reason: "none" };
}

export interface LastAdvance {
  fromId: string;
  toId: string | null;
  sourceKey: string;
  queryKey: string;
}

/** 成功撤回后：仍留在该次自动前进的落点、原项已回到结果时，返回应恢复焦点的原项。 */
export function resolveUndoFocus(input: {
  lastAdvance: LastAdvance | null;
  currentFocusId: string | null;
  currentSourceKey: string;
  currentQueryKey: string;
  orderAfter: string[];
}): string | null {
  const last = input.lastAdvance;
  if (!last || last.toId === null) return null;
  if (last.sourceKey !== input.currentSourceKey || last.queryKey !== input.currentQueryKey) return null;
  if (input.currentFocusId !== last.toId) return null;
  if (!input.orderAfter.includes(last.fromId)) return null;
  return last.fromId;
}
