// V3-06/3.2 · 命名组图的成员与布局纯逻辑（可单测）。
// 组图成员按稳定 memberId 管理：跨来源追加、替换、移出、换序都产出"整体重写"的成员数组，
// 交给后端按组修订条件写。同一确切文件在同组只出现一次；双格式来源需明确取哪一份。

/** 每页张数的可选档。 */
export const PER_PAGE_OPTIONS = [1, 4, 9, 12, 16];
export const ASPECT_MODES = ["original", "target"];

/**
 * 建一份组图编辑状态（从详情回执）。
 * member: {memberId, path, sha256, displayName, variantId}
 */
export function createSetState(detail) {
  return {
    setId: detail?.setId ?? null,
    displayName: detail?.displayName ?? "",
    revision: detail?.revision ?? 0,
    members: (detail?.members ?? []).map((m) => ({ ...m })),
    perPage: detail?.perPage ?? 9,
    aspectMode: detail?.aspectMode ?? "original",
    targetRatio: detail?.targetRatio ?? "1:1",
    lastMemberId: detail?.lastMemberId ?? null,
    page: 0,
  };
}

/** 成员身份键：已验源用摘要，否则用路径；同一文件据此判重。 */
function identityOf(member) {
  return member.sha256 ? `sha:${member.sha256}` : `path:${member.path}`;
}

/** 追加成员；同一文件已存在时提示并保留原成员的版本与位置。 */
export function addMember(state, member, newId) {
  if (!member) return { state, added: false, reason: null };
  const key = identityOf(member);
  if (state.members.some((m) => identityOf(m) === key)) {
    return { state, added: false, reason: "该文件已在组中，保留原有版本与位置" };
  }
  // 新增成员必须取新分配的稳定 ID，不沿用候选里可能带的旧 ID。
  const next = { ...member, memberId: newId || member.memberId };
  return {
    state: { ...state, members: [...state.members, next] },
    added: true,
    reason: null,
  };
}

/** 合并卡片解析成一份明确文件后加入；未指定时默认取RAW（调用方传入已解析成员）。 */
export function addResolvedPair(state, resolved, newId) {
  return addMember(state, resolved, newId);
}

/** 替换指定位置成员；新成员与组内其他成员冲突时拒绝。 */
export function replaceMember(state, index, member) {
  if (index < 0 || index >= state.members.length) return { state, replaced: false };
  const key = identityOf(member);
  if (state.members.some((m, i) => i !== index && identityOf(m) === key)) {
    return { state, replaced: false };
  }
  const members = [...state.members];
  members[index] = { ...member, memberId: members[index].memberId };
  return { state: { ...state, members }, replaced: true };
}

/** 移出成员：只改组图成员关系，不动文件/标记/编辑。 */
export function removeMember(state, memberId) {
  const members = state.members.filter((m) => m.memberId !== memberId);
  if (members.length === state.members.length) return state;
  return {
    ...state,
    members,
    lastMemberId: state.lastMemberId === memberId ? null : state.lastMemberId,
    page: clampPage(state.page, members.length, state.perPage),
  };
}

/** 换序：把 from 位置移动到 to 位置（按钮或拖动共用）。 */
export function moveMember(state, from, to) {
  if (from === to || from < 0 || to < 0 || from >= state.members.length || to >= state.members.length) {
    return state;
  }
  const members = [...state.members];
  const [moved] = members.splice(from, 1);
  members.splice(to, 0, moved);
  return { ...state, members };
}

/** 跨页换序：把成员移到相邻页的首/尾（page=±1 的目标边界）。 */
export function moveToAdjacentPage(state, memberId, direction) {
  const from = state.members.findIndex((m) => m.memberId === memberId);
  if (from < 0) return state;
  const targetPage = state.page + direction;
  if (targetPage < 0 || targetPage >= pageCount(state)) return state;
  const to = direction > 0 ? targetPage * state.perPage : (targetPage + 1) * state.perPage - 1;
  return moveMember(state, from, Math.max(0, Math.min(state.members.length - 1, to)));
}

/** 设置成员版本引用：memberId → variantId（空串=原片）。 */
export function setMemberVariant(state, memberId, variantId) {
  return {
    ...state,
    members: state.members.map((m) =>
      m.memberId === memberId ? { ...m, variantId: variantId ?? "" } : m),
  };
}

/** 设置布局；自定义每页张数落在 1..64。 */
export function setLayout(state, { perPage, aspectMode, targetRatio } = {}) {
  const next = { ...state };
  if (perPage !== undefined) {
    next.perPage = Math.max(1, Math.min(64, Math.trunc(perPage)));
    next.page = clampPage(state.page, state.members.length, next.perPage);
  }
  if (aspectMode === "original" || aspectMode === "target") next.aspectMode = aspectMode;
  if (targetRatio) next.targetRatio = targetRatio;
  return next;
}

export function pageCount(state) {
  if (!state.members.length) return 1;
  return Math.ceil(state.members.length / state.perPage);
}

function clampPage(page, count, perPage) {
  const pages = count ? Math.ceil(count / perPage) : 1;
  return Math.max(0, Math.min(page, pages - 1));
}

/** 当前页成员（末页允许不足）。组图取景只影响预览，不改成员构图。 */
export function currentPageMembers(state) {
  const start = state.page * state.perPage;
  return state.members.slice(start, start + state.perPage);
}

export function stepPage(state, delta) {
  return { ...state, page: clampPage(state.page + delta, state.members.length, state.perPage) };
}

export function focusMember(state, memberId) {
  if (state.members.some((m) => m.memberId === memberId)) return { ...state, lastMemberId: memberId };
  return state;
}

/** 导出后端重写的成员数组（不含 UI 独有字段）。 */
export function wireMembers(state) {
  return state.members.map((m) => ({
    memberId: m.memberId,
    path: m.path,
    sha256: m.sha256 ?? "",
    displayName: m.displayName ?? "",
    variantId: m.variantId ?? "",
    relPath: m.relPath ?? null,
  }));
}
