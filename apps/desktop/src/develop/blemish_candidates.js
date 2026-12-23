// V3-15 补齐 · 逐人瑕疵候选列表的纯函数。
// 候选只在本人皮肤内、保护外；默认全部未勾选，勾选后才转成 V3-12 取样修复项。
// 浏览器与 node:test 共用，不在 DOM 里藏状态机。

import {
  allocateRepairId,
  anchorCenter,
  circleShape,
  newRepair,
  replaceItem,
  removeItem,
} from "./sampled_repair_tools.js";

/// 候选回执绑定条目、源、基础修订与激活；任一不符即迟到，整批丢弃。
export function acceptsSuggestion(suggestion, current) {
  if (!suggestion || !current) return false;
  return (
    suggestion.entry_id === current.entryId &&
    suggestion.source_hex === current.sourceHex &&
    suggestion.revision === current.revision &&
    suggestion.activation === current.activation
  );
}

/// 一个候选项对应的取样修复 ID 由候选稳定坐标派生，保证同候选反复勾选不改 ID。
export function repairIdForCandidate(candidate, items) {
  // 复用已存在项（同 donor_cover + 目标锚点），否则分配新 ID。
  const tx = candidate.x;
  const ty = candidate.y;
  const existing = (items ?? []).find((item) => {
    if (item?.entry !== "sampled" || item.donor_cover == null) return false;
    const a = item.target_anchor;
    return a && Math.abs(a.x - tx) < 0.75 && Math.abs(a.y - ty) < 0.75;
  });
  if (existing) return Number(existing.id);
  return allocateRepairId(items);
}

/// 勾选一处候选 → 一条点修取样项：目标在候选坐标，供体范围锁本人皮肤。
/// 供体锚点先落在目标附近（自动找源会按 V3-12 规则重选，且不越出 donor_cover）。
export function candidateToRepair(candidate, suggest, items) {
  const id = repairIdForCandidate(candidate, items);
  const donor = {
    object_id: suggest.skin_object_id,
    develop_prefix: suggest.skin_develop_prefix ?? "",
  };
  const center = anchorCenter({ x: candidate.x, y: candidate.y });
  const radius = Math.max(2, Math.min(64, Number(candidate.radius) || 6));
  const repair = newRepair({
    id,
    kind: "point",
    target: circleShape({ x: center.x, y: center.y }, radius, 0.5),
    targetAnchor: center,
    // 供体锚点取目标右下方一个偏移；自动找源在 donor_cover 内选实际来源。
    sourceAnchor: { x: center.x + radius * 2, y: center.y },
    auto: true,
    strength: 0.85,
    rangeRefs: [],
    boundary: null,
    protectionCover: null,
  });
  repair.entry = "sampled";
  repair.donor_cover = donor;
  return repair;
}

/// 勾选/取消勾选后重算取样段：勾选的候选都转成修复项，未勾选的候选对应项移除。
/// 只动本批候选派生的项（带同 donor_cover object_id），不碰用户手动修复。
export function syncCandidateRepairs(items, suggest, selectedIds) {
  const next = [...(items ?? [])];
  const skinId = suggest?.skin_object_id;
  const chosen = new Set(selectedIds ?? []);
  for (const candidate of suggest?.candidates ?? []) {
    const existingIndex = next.findIndex((item) => {
      if (item?.entry !== "sampled" || item.donor_cover?.object_id !== skinId) return false;
      const a = item.target_anchor;
      return a && Math.abs(a.x - candidate.x) < 0.75 && Math.abs(a.y - candidate.y) < 0.75;
    });
    if (chosen.has(candidate.id)) {
      const repair = candidateToRepair(candidate, suggest, next);
      if (existingIndex >= 0) next[existingIndex] = repair;
      else next.push(repair);
    } else if (existingIndex >= 0) {
      next.splice(existingIndex, 1);
    }
  }
  return next;
}

/// 候选展示读数：序号、半径、分数、是否已勾选。
export function candidateLabel(candidate, index, selected) {
  const score = Number(candidate.score ?? 0).toFixed(2);
  return `#${index + 1} r${candidate.radius} · ${score}${selected ? " · 已纳入" : ""}`;
}

export { replaceItem, removeItem };
