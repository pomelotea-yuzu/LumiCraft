// C28 · 辅助选片前端状态（纯逻辑，可单测）。
// 只持有建议投影与视图版本；组清单、星标、勾选、当前图仍由页面拥有。
// 状态更新不重建网格、不改筛选/星标/勾选、不启动比较；建议按原意图与版本接纳。

/** 四类建议的稳定原因文案（按 reason 码取，不上传自由文本）。
 * 规则层用点分码（如 group_pair.low_distance），这里同时登记下划线别名兼容旧投影。 */
export const REASON_TEXT = {
  textured_blocks_detail_weak: "整图细节偏弱，可能拍糊",
  "textured_blocks.detail_weak": "整图细节偏弱，可能拍糊",
  bright_area_near_clipping_large: "亮部大面积接近剪切，可能过曝",
  "bright_area.near_clipping.large": "亮部大面积接近剪切，可能过曝",
  group_pair_low_distance: "与本组另一张相似",
  "group_pair.low_distance": "与本组另一张相似",
  group_pair_burst_like: "疑似连拍，画面相近",
  "group_pair.burst_like": "疑似连拍，画面相近",
  single_face_both_eyes_aperture_low: "单人双眼可能闭合",
  "single_face.both_eyes.aperture_low": "双眼可能闭合",
  "face.both_eyes.aperture_low": "双眼可能闭合",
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
    // V3-13/3.4：本轮已忽略的提示键（仅会话内，不占改标撤回，翻页保留）。
    ignored: {},
  };
}

/** 一条提示的稳定键：照片 + 类别 + 对端（相似项区分具体对端）。 */
export function suggestionKey(photoId, s) {
  const face = s?.faceBox ?? s?.face_box;
  const key = `${photoId}|${s?.kind ?? ""}|${s?.counterpart ?? ""}`;
  return face ? `${key}|${face.join(",")}` : key;
}

/** 忽略/恢复一条提示（纯状态，不写档库、不占撤回记录）。 */
export function toggleIgnored(state, photoId, suggestion) {
  const key = suggestionKey(photoId, suggestion);
  const ignored = { ...state.ignored };
  if (ignored[key]) delete ignored[key];
  else ignored[key] = true;
  return { ...state, ignored };
}

export function isIgnored(state, photoId, suggestion) {
  return Boolean(state.ignored?.[suggestionKey(photoId, suggestion)]);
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
    ignored: {},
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
  const stale = result.stale === true || result.resultRevision !== state.view.resultRevision
    || (result.runId != null && result.runId !== state.view.runId)
    || (result.viewEpoch != null && result.viewEpoch !== state.view.viewEpoch);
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
 * V3-13/2.1：按当前查询结果确定本次检查范围（纯逻辑，不动网格/筛选/勾选）。
 *
 * - scope = "selected"：结果内的勾选项（跨页勾选也算，但被筛掉的勾选排除）；
 * - scope = "result"：当前筛选结果的全部有序成员；
 * - visibleIds 是 curation_query 的有序结果 ID；selectedIds 是本次勾选 ID。
 * - 返回 memberIds 按 visibleIds 的浏览顺序去重排列；空交集保持空，不自动扩大。
 */
export function computeCullingScope(visibleIds, selectedIds, scope) {
  const visible = Array.isArray(visibleIds) ? visibleIds : [];
  const selected = Array.isArray(selectedIds) ? selectedIds : [];
  const selectedSet = new Set(selected);
  const hiddenSelected = selected.filter((id) => !visible.includes(id));
  const ordered = visible.filter((id, i) => visible.indexOf(id) === i);
  let memberIds;
  if (scope === "selected") {
    memberIds = ordered.filter((id) => selectedSet.has(id));
    // 勾选里可能有不在 visible 的（跨页但被筛掉）——一律排除，不补进来。
  } else {
    memberIds = ordered.slice();
  }
  return {
    memberIds,
    count: memberIds.length,
    selectedCount: selected.length,
    resultCount: ordered.length,
    hiddenSelectedCount: hiddenSelected.length,
  };
}

/**
 * V3-13/3.4：用户改范围时按"有勾选默认勾选、否则默认结果"给初始值，且空勾选不自动扩大。
 */
export function defaultCullingScope(selectedCount) {
  return selectedCount > 0 ? "selected" : "result";
}

/** V3-13/3.4：把一组勾选的项目码转成服务 checks 结构（纯逻辑，可单测）。 */
export function checksFromFlags(flags) {
  const on = (k) => Boolean(flags?.[k]);
  return {
    blur: on("blur"),
    overexposure: on("overexposure"),
    similar: on("similar"),
    closed_eyes: on("closed_eyes"),
  };
}

/** 是否至少启用一项检查。 */
export function anyCheck(checks) {
  return Boolean(checks && (checks.blur || checks.overexposure || checks.similar || checks.closed_eyes));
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
    const faceBox = s.faceBox ?? s.face_box;
    if (faceBox && s.kind === "maybe_eyes_closed") {
      // V3-13/2.5：脸框相对位置（原点左下）译成可读方位，复核时定位该脸。
      const [x, y, w, h] = faceBox;
      const cx = x + w / 2;
      const horiz = cx < 0.34 ? "左" : cx > 0.66 ? "右" : "中";
      const cy = y + h / 2;
      const vert = cy > 0.62 ? "上" : cy < 0.38 ? "下" : "中";
      parts.push(`${text}（${vert}${horiz}部的脸）`);
      continue;
    }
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
