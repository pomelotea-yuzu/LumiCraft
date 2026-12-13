// C28 · 辅助选片前端状态（纯逻辑，可单测）。
// 只持有建议投影与视图版本；组清单、星标、勾选、当前图仍由页面拥有。
// 状态更新不重建网格、不改筛选/星标/勾选、不启动比较；建议按原意图与版本接纳。

/** 四类建议的稳定原因文案（按 reason 码取，不上传自由文本）。 */
export const REASON_TEXT = {
  textured_blocks_detail_weak: "整图细节偏弱，可能拍糊",
  bright_area_near_clipping_large: "亮部大面积接近剪切，可能过曝",
  group_pair_low_distance: "与本组另一张相似",
  single_face_both_eyes_aperture_low: "单人双眼可能闭合",
};

/** 单项状态文案：只有 completed 才可称"未发现该类建议"。 */
export const STATE_TEXT = {
  completed: "已检查",
  undecidable: "证据不足，未判",
  unavailable: "不可用",
  failed: "检查失败",
  cancelled: "已停止",
};

/**
 * 建一个空的选片状态。
 * nextIntent 从 1 起，跨停止/重查只增不复用。
 */
export function createCullingState() {
  return {
    nextIntent: 1,
    activeIntent: null,
    runId: null,
    runSeq: 0,
    status: null,
    // 已落定建议：photoId -> { suggestions, states }
    suggestions: {},
    resultRevision: 0,
    // 当前可见视图与投影门
    view: null,
    viewSeq: 0,
    visible: false,
    hiddenAt: null,
    // 同步取页序列，避免重复回执
    pageToken: null,
  };
}

/** 在发出 Start/重查前分配意图号（回票前即可撤销）。 */
export function allocateIntent(state) {
  const intent = state.nextIntent;
  return { intent, state: { ...state, nextIntent: intent + 1 } };
}

/** 接受启动回票：只有仍等于活动意图才接纳，旧 run 不覆盖新状态。 */
export function adoptStart(state, intent, receipt) {
  if (state.activeIntent !== intent) return state;
  if (!receipt || typeof receipt.runId !== "number") return state;
  if (state.runId !== null && receipt.runId <= state.runId) return state;
  return {
    ...state,
    runId: receipt.runId,
    runSeq: state.runSeq + 1,
    status: null,
    suggestions: {},
    resultRevision: 0,
    view: null,
    pageToken: null,
    visible: false,
  };
}

/** 登记活动意图（start 发出时调用，先于回票）。 */
export function markStarted(state, intent) {
  return { ...state, activeIntent: intent };
}

/** 停止：记水位，撤销活动 run 的展示资格（不泛指服务当下 run）。 */
export function markStopped(state, intent) {
  if (state.activeIntent !== intent) return state;
  return {
    ...state,
    activeIntent: null, // 撤销后旧 Start 回票按原意图比对失败，不推进。
    status: { ...(state.status || {}), phase: "cancelled" },
    suggestions: {},
    view: null,
    pageToken: null,
    visible: false,
  };
}

/** 小摘要轮询：只在 run 仍当前时接纳；普通状态不打开投影门。 */
export function adoptStatus(state, status) {
  if (!status || state.runId === null) return state;
  if (typeof status.runId === "number" && status.runId !== state.runId) return state;
  return {
    ...state,
    status,
    resultRevision:
      typeof status.resultRevision === "number" ? status.resultRevision : state.resultRevision,
  };
}

/** 恢复可见：分配新 viewEpoch 并先关投影门。 */
export function beginView(state) {
  if (state.runId === null) return { ...state, visible: true };
  const epoch = state.viewSeq + 1;
  return {
    ...state,
    visible: true,
    hiddenAt: null,
    viewSeq: epoch,
    view: {
      runId: state.runId,
      viewEpoch: epoch,
      resultRevision: state.resultRevision,
    },
    pageToken: null,
  };
}

/** 隐藏：只改显示，不停止后台检查。 */
export function hideSuggestions(state) {
  return { ...state, visible: false, hiddenAt: Date.now(), view: null, pageToken: null };
}

/** 复验回执：绑定同一 run 与结果版本才打开投影门。 */
export function adoptAuthorized(state, result) {
  if (!state.view || !result || result.authorized !== true) return state;
  const stale = result.stale === true || result.resultRevision !== state.view.resultRevision;
  return { ...state, projectionOpen: !stale };
}

/** 落定一页建议：按页携带的 run/版本接纳，迟到或旧版本不覆盖。 */
export function adoptPage(state, page) {
  if (!page || !state.view || !state.projectionOpen) return state;
  if (page.runId !== state.view.runId) return state;
  if (page.viewEpoch !== state.view.viewEpoch) return state;
  if (typeof page.resultRevision === "number" && page.resultRevision !== state.view.resultRevision) {
    return state;
  }
  if (state.pageToken !== null && page.pageToken === state.pageToken) return state;
  const suggestions = { ...state.suggestions };
  for (const item of page.items || []) {
    suggestions[item.photoId] = {
      suggestions: item.suggestions || [],
      states: item.states || [],
    };
  }
  return { ...state, suggestions, pageToken: page.pageToken };
}

/**
 * 相似理由的对端显示：同名对端共用同一稳定组内序号；对端被星标筛选隐藏时给提示。
 * 不修改筛选、不切图、不打星、不进入比较。
 */
export function reasonFor(item, group, filter) {
  if (!item) return { text: "", counterpartIndex: null, hiddenHint: false };
  const parts = [];
  let counterpartIndex = null;
  let hiddenHint = false;
  for (const s of item.suggestions || []) {
    const text = REASON_TEXT[s.reason] || s.reason || "";
    if (s.kind === "similar" && s.counterpart) {
      const index = group?.entries?.findIndex((e) => e.photoId === s.counterpart) ?? -1;
      counterpartIndex = index >= 0 ? index + 1 : null;
      const starred = group?.starred?.includes?.(s.counterpart) || group?.entries?.find((e) => e.photoId === s.counterpart)?.starred;
      if (filter === "starred" && !starred) hiddenHint = true;
      parts.push(`${text}（#${counterpartIndex ?? "?"}）`);
    } else {
      parts.push(text);
    }
  }
  if (hiddenHint) parts.push("对端已滤掉，切回「全部」可查看");
  return { text: parts.join("；"), counterpartIndex, hiddenHint };
}

/** 一张照片是否"已检查完成且该类无建议"（避免把未判/失败当通过）。 */
export function checkedClean(item, category) {
  if (!item) return false;
  // 类别名与建议 kind 名不同：blur→maybe_blurry、overexposure→maybe_overexposed、
  // closed_eyes→maybe_eyes_closed、similar→similar。
  const kindFor = {
    blur: "maybe_blurry",
    overexposure: "maybe_overexposed",
    closed_eyes: "maybe_eyes_closed",
    similar: "similar",
  };
  const wantKind = kindFor[category] || category;
  const has = (item.suggestions || []).some((s) => s.kind === wantKind);
  if (has) return false;
  const states = item.states || [];
  const relevant = states.filter(([c]) => c === category || c === "all");
  return relevant.length > 0 && relevant.every(([, s]) => s === "completed");
}
