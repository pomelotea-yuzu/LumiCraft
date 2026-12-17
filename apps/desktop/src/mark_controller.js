// V3-06/1.3 · 选片四态标记的前端状态机（纯逻辑，可单测）。
// 网格、大图和比较共用一份标记投影；只改当前项与批量改勾选项是两个明确入口。
// 提交前冻结目标与来源签名；回执按 scope 与修订接纳，迟到回执不覆盖新状态。

/** 四态标记的稳定码，与后端 SharedFlag 一致。 */
export const MARK = { none: 0, picked: 1, selected: 2, rejected: 3 };
export const MARK_LABEL = {
  0: "未标记",
  1: "初选",
  2: "精选",
  3: "淘汰",
};
export const MARK_KEY = { 1: "picked", 2: "selected", 3: "rejected", 0: "none" };
export const MARK_CYCLE = [1, 2, 3, 0]; // 点按循环：未标记→初选→精选→淘汰→未标记

/** 建一份标记状态。flags 按 sha256 索引（配对共享标记同值）。 */
export function createMarkState(init = {}) {
  return {
    flags: { ...(init.flags ?? {}) },
    revisions: { ...(init.revisions ?? {}) },
    /** 在途批次：提交时的来源签名与意图；回执不符则忽略。 */
    pending: null,
    nextIntent: 1,
    lastUndone: false,
  };
}

/** 某条目的当前标记（未知按未标记）。 */
export function flagOf(state, sha) {
  return state.flags?.[sha] ?? MARK.none;
}

/** 点按循环到下一态。 */
export function nextFlag(current) {
  const idx = MARK_CYCLE.indexOf(current ?? MARK.none);
  return MARK_CYCLE[(idx + 1) % MARK_CYCLE.length];
}

/** 来源签名：换来源、改筛选或改排序都会变；自动前进据此判断用户是否已离开提交时状态。 */
export function sourceSignature({ sourceId, queryKey, focusId }) {
  return `${sourceId ?? ""}|${queryKey ?? ""}|${focusId ?? ""}`;
}

/**
 * 冻结一次批量提交。targets: [{sha, entity, flag, expectedRevision}]。
 * scope 通常为来源 id。返回带 intent 的新状态与待发请求描述。
 */
export function freezeBatch(state, { scope, targets, signature, advanceTo = null }) {
  const intent = state.nextIntent;
  return {
    state: {
      ...state,
      nextIntent: intent + 1,
      pending: { intent, scope, signature, advanceTo, targetCount: targets.length },
    },
    request: { scope, items: targets },
    intent,
  };
}

/**
 * 接纳批量回执。只有意图仍为在途且来源签名未变才更新 flags/revisions。
 * advanceTo 仅在"单项目标 + 用户焦点未变 + 成功"时给出自动前进目标；否则为 null。
 */
export function adoptBatch(state, intent, receipt, { signature, flags, revisions } = {}) {
  const pending = state.pending;
  if (!pending || pending.intent !== intent) return { state, advanceTo: null };
  if (signature !== pending.signature) {
    return { state: { ...state, pending: null }, advanceTo: null };
  }
  const nextFlags = { ...state.flags, ...(flags ?? {}) };
  const nextRevisions = { ...state.revisions, ...(revisions ?? {}) };
  const advanceTo = pending.targetCount === 1 ? pending.advanceTo : null;
  return {
    state: { ...state, flags: nextFlags, revisions: nextRevisions, pending: null },
    advanceTo,
  };
}

/** 失败：清在途，保留已提交标记；不自动前进。 */
export function rejectBatch(state, intent) {
  if (state.pending?.intent !== intent) return state;
  return { ...state, pending: null };
}

/** 撤回回执：undone=true 时用旧值投影刷新；false 表示无记录或冲突，保留现状。 */
export function adoptUndo(state, undone, oldFlags) {
  if (!undone) return { ...state, lastUndone: false };
  return {
    ...state,
    flags: { ...state.flags, ...(oldFlags ?? {}) },
    lastUndone: true,
    pending: null,
  };
}

/**
 * 批量目标去重：同一已配对照片的两个文件只算一个标记目标（按 pairId 或共享 sha）。
 * checked 为勾选 photoId 集合；entries 提供 photoId → {sha, pairId}。
 * onlyInResult 为当前查询结果 photoId 集合：视口外仍在结果中的勾选计入，筛选隐藏的保留但单列。
 */
export function collectBatchTargets(checked, entries, onlyInResult) {
  const byId = new Map((entries ?? []).map((e) => [e.photoId, e]));
  const result = new Set(onlyInResult ?? []);
  const seenPairs = new Set();
  const targets = [];
  const hidden = [];
  for (const photoId of checked ?? []) {
    const entry = byId.get(photoId);
    if (!entry) continue;
    if (!result.has(photoId)) {
      hidden.push(photoId);
      continue; // 筛选隐藏的勾选保留，但本批不改标
    }
    const key = entry.pairId ?? entry.sha;
    if (seenPairs.has(key)) continue;
    seenPairs.add(key);
    targets.push({
      photoId,
      sha: entry.sha,
      pairId: entry.pairId ?? null,
      entity: entry.pairId ? "pair" : "file",
      expectedRevision: entry.revision ?? 0,
    });
  }
  return { targets, hidden };
}

/** 批量操作的影响说明文案（含隐藏勾选的单列数量）。 */
export function batchNotice(flag, targets, hiddenCount) {
  const label = MARK_LABEL[flag] ?? "标记";
  const base = `将把 ${targets.length} 张照片标为「${label}」`;
  return hiddenCount > 0 ? `${base}；另有 ${hiddenCount} 张已勾选但不在当前结果中，保持不变` : base;
}

/** 建议配对两侧标记相容，可在首次改标时确认：返回 confirmPair 或冲突原因。 */
export function pairMarkDecision(pair, flags) {
  const raw = flags?.[pair.rawSha] ?? MARK.none;
  const jpeg = flags?.[pair.jpegSha] ?? MARK.none;
  if (raw === MARK.none || jpeg === MARK.none || raw === jpeg) {
    return { confirm: true, flag: raw !== MARK.none ? raw : jpeg };
  }
  return { confirm: false, reason: "两侧标记冲突，请先用配对确认入口选定共享值" };
}
