// V3-23 · 排版编辑预览调度：最新意图、迟到回执丢弃、停手补清、可见区缩略图。
// 纯逻辑，不碰 DOM、不上传像素：只管理请求代次与回执归属，供排版工作区共用。
// 原则：手势中用有预算的低分辨率画面，停手后补齐当前视图；迟到帧/题签/缩略图
// 回执不可覆盖当前状态；切作品/切行作废在途请求。

/** 建一个预览调度器。 */
export function createLayoutPreview() {
  return {
    // 单调递增的请求序号；切图/切作品时 reset 递增 generation 作废旧序列。
    seq: 0,
    generation: 0,
    // 当前在途请求：{ seq, generation, key, kind, intent }。
    pending: new Map(),
    // 最近一次已绘制的回执 key，用于去重。
    lastDrawn: null,
    // 停手补清定时器句柄（由调用方管理，这里只标记意图）。
    settleIntent: 0,
  };
}

/** 请求一个预览，返回本次请求令牌 { seq, generation, key, kind }。 */
export function request(state, { key, kind = "frame", intent = 0 } = {}) {
  state.seq += 1;
  const token = { seq: state.seq, generation: state.generation, key, kind, intent };
  state.pending.set(state.seq, token);
  return token;
}

/** 切作品/切行：递增 generation，废弃所有在途请求。 */
export function reset(state) {
  state.generation += 1;
  state.pending.clear();
  state.lastDrawn = null;
}

/** 判断回执是否属于当前有效请求（只保留最新待处理意图）。 */
export function isCurrent(state, receipt) {
  // 迟到帧：序号不是最新的一律丢弃，无论 key 是否相同。
  if (receipt?.seq !== state.seq) return false;
  const pending = state.pending.get(receipt.seq);
  if (!pending) return false;
  if (pending.generation !== state.generation) return false;
  if (receipt.generation !== state.generation) return false;
  if (pending.key !== receipt.key) return false;
  if (pending.kind !== receipt.kind) return false;
  return true;
}

/**
 * 采纳一个回执：只有属于当前请求才更新 lastDrawn 并清理该请求。
 * 返回 true 表示已绘制，false 表示迟到/过期被丢弃。
 */
export function adopt(state, receipt) {
  if (!isCurrent(state, receipt)) return false;
  state.pending.delete(receipt.seq);
  state.lastDrawn = receipt.key;
  return true;
}

/** 切到新意图前作废不属于该意图的在途请求（拖动改向）。 */
export function invalidateOtherIntents(state, intent) {
  for (const [seq, token] of state.pending) {
    if (token.intent !== intent) state.pending.delete(seq);
  }
}

/** 可见区缩略图：只为可见行发请求，复用核验结果。 */
export function visibleThumbnails(rows, { first, count, thumbKey }) {
  const visible = rows.slice(Math.max(0, first), Math.max(0, first) + Math.max(0, count));
  return visible.map((row) => ({
    rowId: row.rowId,
    key: thumbKey(row),
    // 已被排除/失联的行不取图，保留原因。
    skip: Boolean(row.excluded || row.reason),
  }));
}

/** 停手补清：标记一个新 settle 意图，返回是否应当发起高分辨率补齐。 */
export function beginSettle(state, intent) {
  if (intent <= state.settleIntent) return false;
  state.settleIntent = intent;
  return true;
}

/** 手势中是否应使用低分辨率代理（有 pending 且未补清）。 */
export function useProxy(state) {
  return state.pending.size > 0;
}

/** 在途请求数（供等待提示）。 */
export function pendingCount(state) {
  return state.pending.size;
}

/**
 * V3-24 · 修订绑定的请求键：把作品 ID、修订与视图意图一起绑定进 key。
 * 快速拖动/重开/切作品后，旧修订的回执即使 seq 相同也因 key 不同被丢弃。
 */
export function revisionBoundKey(assetId, revision, intent, suffix = "frame") {
  return `${assetId}:r${revision}:i${intent}:${suffix}`;
}

/** 判断一个回执的 key 是否仍与当前作品/修订匹配（在 isCurrent 之外再核一次身份）。 */
export function keyMatchesWork(state, receipt, expectedKey) {
  const pending = state.pending.get(receipt?.seq);
  if (!pending) return false;
  return pending.key === expectedKey && receipt.key === expectedKey;
}
