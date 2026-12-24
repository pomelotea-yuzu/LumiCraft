// V4-09/1.2-2.2 · 命名组图草稿、排序、布局、取景与差分的严格 TS 纯逻辑。
// 草稿成员按稳定 memberId 管理；新增/替换/换版分别携带已验候选引用或显式版本引用，
// 保存前即可备图；组图预览取景只属于本组，不改成员修图裁剪。

import type {
  PreparedCandidateWire,
  SetDetailWire,
  SetMemberWire,
} from "./photo_set_contracts.js";

export type PreviewMode = "pages" | "small_square" | "small_original";
export type PreviewCenter = [number, number];
export type GridEdge = "start" | "end";

export const SMALL_PAGE_SIZE = 9;
export const PREVIEW_MODES: PreviewMode[] = ["small_square", "small_original", "pages"];

export type PreparedCandidate = PreparedCandidateWire;
export type { SetDetailWire, SetMemberWire };

export interface DraftMember {
  memberId: string;
  path: string;
  sha256: string;
  displayName: string;
  variantId: string;
  variantName: string;
  variantToken: string;
  relPath: string | null;
  previewCenter: PreviewCenter | null;
  /** 新增或替换文件的服务候选引用；保存成功后清空。 */
  candidateRef: string | null;
  /** 已保存成员被替换文件后为真（保存前按候选引用备图）。 */
  replaced: boolean;
  origin: "saved" | "added" | "replaced";
  originalPath: string;
  originalSha256: string;
  originalDisplayName: string;
  originalVariantId: string;
  originalPreviewCenter: PreviewCenter | null;
}

export interface SetState {
  setId: string | null;
  displayName: string;
  revision: number;
  members: DraftMember[];
  perPage: number;
  aspectMode: "original" | "target";
  targetRatio: string;
  previewMode: PreviewMode;
  lastMemberId: string | null;
  page: number;
  savedSignature: string;
  savedDisplayName: string;
  savedPerPage: number;
  savedAspectMode: "original" | "target";
  savedTargetRatio: string;
  savedPreviewMode: PreviewMode;
  savedMembers: DraftMember[];
}

export function normalizePreviewMode(value: unknown): PreviewMode {
  return value === "small_square" || value === "small_original" || value === "pages"
    ? value
    : "pages";
}

function normalizeAspectMode(value: unknown): "original" | "target" {
  return value === "target" ? "target" : "original";
}

function cleanCenter(value: unknown): PreviewCenter | null {
  if (!Array.isArray(value) || value.length !== 2) return null;
  const cx = Number(value[0]);
  const cy = Number(value[1]);
  if (!Number.isFinite(cx) || !Number.isFinite(cy)) return null;
  return [Math.min(1, Math.max(0, cx)), Math.min(1, Math.max(0, cy))];
}

function draftMemberFromWire(wire: SetMemberWire): DraftMember {
  const variantId = wire.variantId ?? "";
  const previewCenter = cleanCenter(wire.previewCenter);
  return {
    memberId: wire.memberId,
    path: wire.path,
    sha256: (wire.sha256 ?? "").toLowerCase(),
    displayName: wire.displayName ?? wire.path,
    variantId,
    variantName: wire.variantName || (variantId ? "版本" : "原片"),
    variantToken: wire.variantToken ?? "",
    relPath: wire.relPath ?? null,
    previewCenter,
    candidateRef: null,
    replaced: false,
    origin: "saved",
    originalPath: wire.path,
    originalSha256: (wire.sha256 ?? "").toLowerCase(),
    originalDisplayName: wire.displayName ?? wire.path,
    originalVariantId: variantId,
    originalPreviewCenter: previewCenter,
  };
}

/** 建一份组图草稿；旧组缺省保持既有分页与居中取景。 */
export function createSetState(detail: SetDetailWire | null | undefined): SetState {
  const members = (detail?.members ?? []).map(draftMemberFromWire);
  const perPage = Math.max(1, Math.min(64, Math.trunc(detail?.perPage ?? 9)));
  const previewMode = normalizePreviewMode(detail?.previewMode);
  const state: SetState = {
    setId: detail?.setId ?? null,
    displayName: detail?.displayName ?? "",
    revision: detail?.revision ?? 0,
    members,
    perPage,
    aspectMode: normalizeAspectMode(detail?.aspectMode),
    targetRatio: detail?.targetRatio ?? "1:1",
    previewMode,
    lastMemberId: detail?.lastMemberId ?? null,
    page: 0,
    savedSignature: "",
    savedDisplayName: "",
    savedPerPage: 9,
    savedAspectMode: "original",
    savedTargetRatio: "1:1",
    savedPreviewMode: "pages",
    savedMembers: [],
  };
  state.page = pageForMember(state, state.lastMemberId);
  const saved = savedFieldsOf(state);
  Object.assign(state, saved);
  state.savedSignature = contentSignature(state);
  return state;
}

function savedFieldsOf(state: SetState) {
  return {
    savedDisplayName: state.displayName,
    savedPerPage: state.perPage,
    savedAspectMode: state.aspectMode,
    savedTargetRatio: state.targetRatio,
    savedPreviewMode: state.previewMode,
    savedMembers: state.members.map((m) => ({ ...m, previewCenter: m.previewCenter ? [m.previewCenter[0], m.previewCenter[1]] as PreviewCenter : null })),
  };
}

/** 页面容量：小屏固定九张一页；分页预览沿用每页张数。 */
export function pageSize(state: SetState): number {
  if (state.previewMode === "pages") {
    return Math.max(1, Math.min(64, Math.trunc(state.perPage)));
  }
  return SMALL_PAGE_SIZE;
}

export function pageCount(state: SetState): number {
  if (!state.members.length) return 1;
  return Math.max(1, Math.ceil(state.members.length / pageSize(state)));
}

export function pageOfMember(state: SetState, memberId: string | null | undefined): number {
  if (!memberId) return 0;
  const index = state.members.findIndex((m) => m.memberId === memberId);
  if (index < 0) return 0;
  return Math.min(pageCount(state) - 1, Math.floor(index / pageSize(state)));
}

export function pageForMember(state: SetState, memberId: string | null | undefined): number {
  return pageOfMember(state, memberId);
}

export function currentPageMembers(state: SetState): DraftMember[] {
  const size = pageSize(state);
  const page = Math.max(0, Math.min(state.page, pageCount(state) - 1));
  return state.members.slice(page * size, page * size + size);
}

/** 小屏排列列数：1 一张、2 并排、3 一行三列、4 两行两列、5–9 每行最多三张且末行靠左。 */
export function gridShape(count: number): { columns: number; rows: number } {
  if (count <= 0) return { columns: 1, rows: 0 };
  if (count === 1) return { columns: 1, rows: 1 };
  if (count === 2) return { columns: 2, rows: 1 };
  if (count === 3) return { columns: 3, rows: 1 };
  if (count === 4) return { columns: 2, rows: 2 };
  const columns = 3;
  return { columns, rows: Math.ceil(count / columns) };
}

export function activeMember(state: SetState): DraftMember | null {
  if (!state.lastMemberId) return null;
  return state.members.find((m) => m.memberId === state.lastMemberId) ?? null;
}

/** 选中成员并以其为锚点定位所在页。 */
export function focusMember(state: SetState, memberId: string | null): SetState {
  if (memberId === null) return { ...state, lastMemberId: null };
  if (!state.members.some((m) => m.memberId === memberId)) return state;
  const next = { ...state, lastMemberId: memberId };
  return { ...next, page: pageForMember(next, memberId) };
}

/** 翻页并记录该页首项为最近位置。 */
export function setPage(state: SetState, page: number): SetState {
  const total = pageCount(state);
  const target = Math.max(0, Math.min(total - 1, Math.trunc(page)));
  const size = pageSize(state);
  const first = state.members[target * size];
  return {
    ...state,
    page: target,
    lastMemberId: first ? first.memberId : state.lastMemberId,
  };
}

export function stepPage(state: SetState, delta: number): SetState {
  return setPage(state, state.page + delta);
}

/** 切换预览模式；活动成员保持可见页，没有活动成员时保留原页码并重新限位。 */
export function setPreviewMode(state: SetState, mode: PreviewMode): SetState {
  if (state.previewMode === mode) return state;
  const active = state.lastMemberId;
  const next = { ...state, previewMode: mode };
  next.page = active && next.members.some((m) => m.memberId === active)
    ? pageForMember(next, active)
    : Math.min(state.page, pageCount(next) - 1);
  return next;
}

/** 设置分页布局（仅页模式生效；小屏模式仍保存用户偏好以便切回）。 */
export function setLayout(
  state: SetState,
  { perPage, aspectMode, targetRatio }: { perPage?: number; aspectMode?: string; targetRatio?: string } = {},
): SetState {
  const next = { ...state };
  if (perPage !== undefined && Number.isFinite(Number(perPage))) {
    next.perPage = Math.max(1, Math.min(64, Math.trunc(Number(perPage))));
  }
  if (aspectMode === "original" || aspectMode === "target") next.aspectMode = aspectMode;
  if (typeof targetRatio === "string" && targetRatio) next.targetRatio = targetRatio;
  next.page = next.lastMemberId && next.members.some((m) => m.memberId === next.lastMemberId)
    ? pageForMember(next, next.lastMemberId)
    : Math.min(next.page, pageCount(next) - 1);
  return next;
}

/** 成员内容身份：已核验用摘要，否则退回路径（只用于旧未核验成员）。 */
export function identityOf(member: { sha256?: string; path?: string }): string {
  const sha = String(member.sha256 ?? "").toLowerCase();
  return sha ? `sha:${sha}` : `path:${member.path ?? ""}`;
}

export function addMemberFromCandidate(
  state: SetState,
  candidate: PreparedCandidate | null | undefined,
  newId: string,
): { state: SetState; added: boolean; reason: string | null; memberId?: string } {
  if (!candidate || !candidate.refId) return { state, added: false, reason: "候选已失效，请重新选择" };
  const key = identityOf(candidate);
  if (state.members.some((m) => identityOf(m) === key)) {
    return { state, added: false, reason: "该文件已在组中，保留原有版本与位置" };
  }
  if (!newId) return { state, added: false, reason: "无法分配成员身份" };
  const member: DraftMember = {
    memberId: newId,
    path: candidate.path,
    sha256: (candidate.sha256 ?? "").toLowerCase(),
    displayName: candidate.displayName || candidate.path,
    variantId: "",
    variantName: "原片",
    variantToken: "",
    relPath: candidate.relPath ?? null,
    previewCenter: null,
    candidateRef: candidate.refId,
    replaced: false,
    origin: "added",
    originalPath: candidate.path,
    originalSha256: (candidate.sha256 ?? "").toLowerCase(),
    originalDisplayName: candidate.displayName || candidate.path,
    originalVariantId: "",
    originalPreviewCenter: null,
  };
  const members = [...state.members, member];
  const next = { ...state, members };
  return {
    state: { ...next, lastMemberId: member.memberId, page: pageForMember(next, member.memberId) },
    added: true,
    reason: null,
    memberId: member.memberId,
  };
}

/** 兼容旧入口：按旧成员形状追加（仅无候选引用的测试/迁移路径使用）。 */
export function addMember(
  state: SetState,
  member: Omit<SetMemberWire, "memberId"> & { memberId?: string },
  newId?: string,
): { state: SetState; added: boolean; reason: string | null } {
  const id = newId || member.memberId || "";
  if (!id) return { state, added: false, reason: "无法分配成员身份" };
  const candidate: PreparedCandidate = {
    refId: "",
    path: member.path,
    sha256: member.sha256 ?? "",
    displayName: member.displayName ?? member.path,
    relPath: member.relPath ?? null,
  };
  const key = identityOf(candidate);
  if (state.members.some((m) => identityOf(m) === key)) {
    return { state, added: false, reason: "该文件已在组中，保留原有版本与位置" };
  }
  return addMemberFromCandidate(state, { ...candidate, refId: "legacy" }, id);
}

/** 替换指定成员的文件：保留成员 ID、位置；取用新文件并重置取景，版本回到原片。 */
export function replaceMember(
  state: SetState,
  memberId: string,
  candidate: PreparedCandidate | null | undefined,
): { state: SetState; replaced: boolean; reason: string | null } {
  const index = state.members.findIndex((m) => m.memberId === memberId);
  if (index < 0) return { state, replaced: false, reason: "成员不在组内" };
  if (!candidate || !candidate.refId) return { state, replaced: false, reason: "候选已失效，请重新选择" };
  const key = identityOf(candidate);
  if (state.members.some((m, i) => i !== index && identityOf(m) === key)) {
    return { state, replaced: false, reason: "该文件已在组中" };
  }
  const target = state.members[index];
  const nextMember: DraftMember = {
    ...target,
    path: candidate.path,
    sha256: (candidate.sha256 ?? "").toLowerCase(),
    displayName: candidate.displayName || candidate.path,
    variantId: "",
    variantName: "原片",
    variantToken: "",
    relPath: candidate.relPath ?? null,
    previewCenter: null,
    candidateRef: candidate.refId,
    replaced: true,
    origin: "replaced",
  };
  const members = [...state.members];
  members[index] = nextMember;
  const next = { ...state, members };
  return { state: { ...next, page: pageForMember(next, memberId) }, replaced: true, reason: null };
}

/** 移出成员：只改成员关系；锚点择相邻项（后一项优先，否则前一项）。 */
export function removeMember(state: SetState, memberId: string): SetState {
  const index = state.members.findIndex((m) => m.memberId === memberId);
  if (index < 0) return state;
  const members = state.members.filter((m) => m.memberId !== memberId);
  let lastMemberId = state.lastMemberId;
  if (lastMemberId === memberId) {
    const neighbor = members[index] ?? members[index - 1] ?? null;
    lastMemberId = neighbor ? neighbor.memberId : null;
  }
  const next = { ...state, members, lastMemberId };
  return { ...next, page: lastMemberId ? pageForMember(next, lastMemberId) : Math.min(state.page, pageCount(next) - 1) };
}

/** 换序：把 from 移到 to（拖动/按钮共用），焦点随成员 ID 到新位置。 */
export function moveMember(state: SetState, from: number, to: number): SetState {
  if (from === to || from < 0 || to < 0 || from >= state.members.length || to >= state.members.length) {
    return state;
  }
  const members = [...state.members];
  const [moved] = members.splice(from, 1);
  members.splice(to, 0, moved);
  const next = { ...state, members, lastMemberId: moved.memberId };
  return { ...next, page: pageForMember(next, moved.memberId) };
}

export function moveMemberBy(state: SetState, memberId: string, delta: number): SetState {
  const from = state.members.findIndex((m) => m.memberId === memberId);
  if (from < 0) return state;
  const to = from + delta;
  if (to < 0 || to >= state.members.length) return state;
  return moveMember(state, from, to);
}

/** 移到相邻页边缘：向上为上一页末项，向下为下一页首项；越界保持原序。 */
export function moveToAdjacentPage(state: SetState, memberId: string, direction: -1 | 1): SetState {
  const from = state.members.findIndex((m) => m.memberId === memberId);
  if (from < 0) return state;
  const size = pageSize(state);
  const page = Math.floor(from / size);
  const targetPage = page + direction;
  if (targetPage < 0 || targetPage >= pageCount(state)) return state;
  const members = [...state.members];
  const [moved] = members.splice(from, 1);
  const insert = direction < 0 ? page * size - 1 : (page + 1) * size;
  const to = Math.max(0, Math.min(members.length, insert));
  members.splice(to, 0, moved);
  const next = { ...state, members, lastMemberId: memberId };
  return { ...next, page: pageForMember(next, memberId) };
}

/** 直接把成员移到组首或组尾；已在目标位置返回原状态。 */
export function moveToEdge(state: SetState, memberId: string, edge: GridEdge): SetState {
  const from = state.members.findIndex((m) => m.memberId === memberId);
  if (from < 0) return state;
  const to = edge === "start" ? 0 : state.members.length - 1;
  return moveMember(state, from, to);
}

/** 设置 / 清除成员版本引用；改选版本时预览取景回到居中。 */
export function setMemberVariant(
  state: SetState,
  memberId: string,
  variantId: string,
  meta: { name?: string; token?: string } = {},
): SetState {
  const index = state.members.findIndex((m) => m.memberId === memberId);
  if (index < 0) return state;
  const current = state.members[index];
  const nextVariant = variantId ?? "";
  if (current.variantId === nextVariant) return state;
  const members = [...state.members];
  members[index] = {
    ...current,
    variantId: nextVariant,
    variantName: meta.name ?? (nextVariant ? current.variantName : "原片"),
    variantToken: meta.token ?? "",
    previewCenter: null,
  };
  return { ...state, members };
}

/** 当前成员是否携带会改变保存引用的版本草稿。 */
export function memberVariantDirty(member: DraftMember): boolean {
  return !member.candidateRef && member.variantId !== member.originalVariantId;
}

export function setPreviewCenter(
  state: SetState,
  memberId: string,
  center: PreviewCenter | null,
): SetState {
  const index = state.members.findIndex((m) => m.memberId === memberId);
  if (index < 0) return state;
  const cleaned = cleanCenter(center);
  const current = state.members[index];
  if (current.previewCenter === cleaned) return state;
  if (cleaned && current.previewCenter
    && cleaned[0] === current.previewCenter[0] && cleaned[1] === current.previewCenter[1]) {
    return state;
  }
  const members = [...state.members];
  members[index] = { ...current, previewCenter: cleaned };
  return { ...state, members };
}

/** 归一化取景中心按有效画幅的可移动范围钳制：方形框始终完整落在画幅内。 */
export function clampPreviewCenter(
  center: PreviewCenter | null | undefined,
  effectiveWidth: number,
  effectiveHeight: number,
): PreviewCenter {
  const cx = Number(center?.[0] ?? 0.5);
  const cy = Number(center?.[1] ?? 0.5);
  const w = Number(effectiveWidth);
  const h = Number(effectiveHeight);
  if (!Number.isFinite(w) || !Number.isFinite(h) || w <= 0 || h <= 0) {
    return [0.5, 0.5];
  }
  if (w >= h) {
    const frac = h / w;
    const half = frac / 2;
    const lo = half;
    const hi = 1 - half;
    const x = Number.isFinite(cx) ? Math.min(hi, Math.max(lo, cx)) : 0.5;
    return [x, 0.5];
  }
  const frac = w / h;
  const half = frac / 2;
  const lo = half;
  const hi = 1 - half;
  const y = Number.isFinite(cy) ? Math.min(hi, Math.max(lo, cy)) : 0.5;
  return [0.5, y];
}

/** 方框内取景是否可移动（宽≠高且有效画幅足够）；接近正方形时固定居中。 */
export function previewCenterMovable(effectiveWidth: number, effectiveHeight: number): {
  x: boolean;
  y: boolean;
} {
  const w = Number(effectiveWidth);
  const h = Number(effectiveHeight);
  if (!Number.isFinite(w) || !Number.isFinite(h) || w <= 0 || h <= 0) {
    return { x: false, y: false };
  }
  const ratio = w / h;
  return { x: ratio > 1.001, y: ratio < 0.999 };
}

/** 方形展示框的 object-position（百分比）换算：取景中心对应可见窗口中心。 */
export function squareObjectPosition(
  center: PreviewCenter | null | undefined,
  effectiveWidth: number,
  effectiveHeight: number,
): [number, number] {
  const [cx, cy] = clampPreviewCenter(center, effectiveWidth, effectiveHeight);
  const w = effectiveWidth;
  const h = effectiveHeight;
  if (!(w > 0) || !(h > 0)) return [50, 50];
  if (w > h) {
    const frac = h / w;
    const range = 1 - frac;
    const start = cx - frac / 2;
    return [Math.min(100, Math.max(0, (start / range) * 100)), 50];
  }
  if (h > w) {
    const frac = w / h;
    const range = 1 - frac;
    const start = cy - frac / 2;
    return [50, Math.min(100, Math.max(0, (start / range) * 100))];
  }
  return [50, 50];
}

/** 内容签名：不含修订号与最近位置；用于区分草稿与上次保存。 */
export function contentSignature(state: SetState): string {
  return JSON.stringify([
    state.displayName.trim(),
    state.perPage,
    state.aspectMode,
    state.targetRatio,
    state.previewMode,
    state.members.map((m) => [
      m.memberId,
      m.path,
      m.sha256,
      m.displayName,
      m.variantId,
      m.previewCenter,
    ]),
  ]);
}

export function isDirty(state: SetState): boolean {
  return contentSignature(state) !== state.savedSignature;
}

/** 后端重写载荷：已有成员仅带稳定 ID 与版本/取景；新增/替换带候选引用；换版带 token。 */
export function wireMembers(state: SetState): Array<Record<string, unknown>> {
  return state.members.map((m) => ({
    memberId: m.memberId,
    ...(m.candidateRef ? { candidateRef: m.candidateRef } : {}),
    variantId: m.variantId ?? "",
    ...(m.variantToken ? { variantToken: m.variantToken } : {}),
    previewCenter: m.previewCenter,
  }));
}

export function wireLayout(state: SetState): Record<string, unknown> {
  return {
    perPage: state.perPage,
    aspectMode: state.aspectMode,
    targetRatio: state.targetRatio,
    previewMode: state.previewMode,
  };
}

/** 保存成功回执：更新修订并把草稿候选转为已保存成员。 */
export function applySaveReceipt(state: SetState, revision: number): SetState {
  const members = state.members.map((m) => {
    const previewCenter = cleanCenter(m.previewCenter);
    return {
      ...m,
      sha256: m.sha256.toLowerCase(),
      previewCenter,
      candidateRef: null,
      replaced: false,
      origin: "saved" as const,
      originalPath: m.path,
      originalSha256: m.sha256.toLowerCase(),
      originalDisplayName: m.displayName,
      originalVariantId: m.variantId,
      originalPreviewCenter: previewCenter,
    };
  });
  const next: SetState = { ...state, members, revision };
  Object.assign(next, savedFieldsOf(next));
  next.savedSignature = contentSignature(next);
  return next;
}

/** 放弃草稿：回到上次保存内容（版本/替换/取景/顺序/布局/名称全部还原）。 */
export function discardDraft(state: SetState): SetState {
  const members: DraftMember[] = state.savedMembers.map((m) => ({
    ...m,
    previewCenter: m.previewCenter ? [m.previewCenter[0], m.previewCenter[1]] as PreviewCenter : null,
  }));
  const next: SetState = {
    ...state,
    displayName: state.savedDisplayName,
    perPage: state.savedPerPage,
    aspectMode: state.savedAspectMode,
    targetRatio: state.savedTargetRatio,
    previewMode: state.savedPreviewMode,
    members,
  };
  next.page = state.lastMemberId && members.some((m) => m.memberId === state.lastMemberId)
    ? pageForMember(next, state.lastMemberId)
    : Math.min(state.page, pageCount(next) - 1);
  next.savedSignature = contentSignature(next);
  return next;
}

/** 成员是否可作为小屏取景调整：需实际版本帧（非内嵌参考）与可信绑定。 */
export function canAdjustFraming(member: DraftMember, previewSource?: string | null): boolean {
  if (!member.sha256 && !member.candidateRef) return false;
  return previewSource !== "embedded_preview";
}
