// C27 项目界面状态：只做列表/结果投影与意图选择，不碰 DOM、不发 IPC。
// 纯函数模块，可被 node:test 直接复跑；权威状态始终在服务侧。

/** 项目列表投影：稳定 ID 作键，展示名与成员数来自服务只读列表。 */
export function projectListModel(payload) {
  return (payload?.projects ?? []).map((p) => ({
    projectId: p.projectId,
    displayName: p.displayName,
    memberCount: p.memberCount ?? 0,
    hasRoot: Boolean(p.hasRoot),
    lastOpened: p.lastOpened ?? 0,
  }));
}

/** 目录定位结果投影：只把 outcome 明确为 match 的成员列入可确认集。 */
export function relocationModel(payload) {
  const rows = (payload?.matches ?? []).map((m) => ({
    memberId: m.memberId,
    displayName: m.displayName,
    relativePath: m.relativePath ?? null,
    outcome: m.outcome,
    reason: m.reason ?? null,
  }));
  return {
    projectId: payload?.projectId ?? null,
    root: payload?.root ?? null,
    rows,
    matchedIds: rows.filter((r) => r.outcome === "match").map((r) => r.memberId),
  };
}

/** 重连逐成员结果的统一文案；预检与提交回执共用。 */
export function relocationOutcomeLabel(outcome) {
  switch (outcome) {
    case "match": return "可重连";
    case "moved": return "已重连";
    case "unselected": return "未选入本次重连";
    case "needs_identity": return "需建立身份";
    case "mismatch": return "内容不符";
    case "no_candidate": return "未匹配";
    default: return "未匹配";
  }
}

/** 无项目重连的旧身份清单投影。 */
export function reconnectListModel(payload) {
  return (payload?.sources ?? []).map((s) => ({
    sha256: s.sha256,
    fileName: s.fileName,
    oldLocation: s.oldLocation,
  }));
}

/** 迟到回执守卫：只有仍等待的意图序号才被采用。 */
export function projectIntent(stale, incoming) {
  return incoming > stale ? incoming : stale;
}
