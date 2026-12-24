// V4-07/2.1 · 比较所选的实际文件解析（严格 TS，纯函数）。
// 合并卡片以锚点定位网格，但入格的一定是「实际显示且符合筛选条件」的文件身份：
// 整卡勾选取匹配成员中的主成员（仅 JPEG 命中则取 JPEG）；显式勾选成员优先，
// 显式成员全被筛掉时保留为隐藏勾选，不自动替换为另一侧。

import type { CurationProjectionEntry, CurationQuery } from "./contracts.js";
import { matchedMembers } from "./curation_query.js";

export interface CompareCandidateInput {
  entries: readonly CurationProjectionEntry[];
  query: CurationQuery;
  /** 文件级勾选（含展开后单侧勾选与合并项成员勾选）。 */
  selectedFiles: ReadonlySet<string>;
  /** 合并卡整卡勾选（以锚点 photoId 记）。 */
  selectedPairCards: ReadonlySet<string>;
}

export interface CompareCandidatePlan {
  /** 按当前查询顺序、以实际文件身份去重的候选。 */
  candidates: string[];
  /** 当前结果内可比较的实际文件数（含视口外）。 */
  comparableCount: number;
  /** 被筛选隐藏或不在当前结果内的勾选数。 */
  hiddenSelectedCount: number;
  /** 距离至少两张还差几张（0 表示可以进入比较）。 */
  missingCount: number;
}

export function resolveCompareCandidates(input: CompareCandidateInput): CompareCandidatePlan {
  const candidates: string[] = [];
  const seen = new Set<string>();
  const visibleMembers = new Set<string>();
  const push = (id: string) => {
    if (seen.has(id)) return;
    seen.add(id);
    candidates.push(id);
  };

  for (const entry of input.entries) {
    const matches = matchedMembers(entry, input.query);
    for (const member of matches) visibleMembers.add(member.photoId);
    const memberIds = (entry.members ?? []).map((member) => member.photoId);
    const explicitAll = memberIds.filter((id) => input.selectedFiles.has(id));
    const cardChecked = input.selectedPairCards.has(entry.photoId)
      || (memberIds.length <= 1 && input.selectedFiles.has(entry.photoId));

    if (memberIds.length > 1 && explicitAll.length > 0) {
      // 曾显式勾选过成员：只用仍匹配的明确选择，不因整卡勾选补另一侧。
      const stillMatched = new Set(matches.map((member) => member.photoId));
      for (const id of explicitAll) {
        if (stillMatched.has(id)) push(id);
      }
      continue;
    }
    if (!cardChecked && explicitAll.length === 0) continue;
    const primary = matches.find((member) => member.primary) ?? matches[0];
    if (primary) push(primary.photoId);
  }

  const hidden = new Set<string>();
  for (const id of input.selectedFiles) if (!visibleMembers.has(id)) hidden.add(id);
  for (const id of input.selectedPairCards) if (!visibleMembers.has(id)) hidden.add(id);
  // 整卡已解析为某个匹配成员时，锚点本身不是隐藏勾选。
  for (const entry of input.entries) {
    const matches = matchedMembers(entry, input.query);
    if (!matches.length) continue;
    hidden.delete(entry.photoId);
    if (input.selectedPairCards.has(entry.photoId)) {
      for (const member of matches) hidden.delete(member.photoId);
    }
  }

  return {
    candidates,
    comparableCount: candidates.length,
    hiddenSelectedCount: hidden.size,
    missingCount: Math.max(0, 2 - candidates.length),
  };
}

/** 按钮旁与不足两张时的中文说明。 */
export function compareButtonLabel(plan: CompareCandidatePlan): string {
  const base = "比较所选";
  const details: string[] = [];
  if (plan.comparableCount > 0) details.push(`可比较 ${plan.comparableCount} 张`);
  if (plan.hiddenSelectedCount > 0) details.push(`${plan.hiddenSelectedCount} 张勾选被筛掉`);
  return details.length ? `${base} · ${details.join(" · ")}` : base;
}

export function compareShortageText(plan: CompareCandidatePlan): string {
  if (plan.comparableCount >= 2) return "";
  const hidden = plan.hiddenSelectedCount > 0
    ? `；另有 ${plan.hiddenSelectedCount} 张勾选已被筛选隐藏`
    : "";
  return `还需勾选 ${plan.missingCount} 张照片才能比较${hidden}`;
}
