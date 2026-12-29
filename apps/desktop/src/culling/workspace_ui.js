// C09 组图视图状态：当前图、勾选集合、浏览模式三件事彼此独立。
// 纯函数模块：可被 node:test 直接复跑，不碰 DOM，也不缓存任何像素。

/** 一份临时组的前端状态；换组时整体替换，切图只改 currentId。 */
export function createWorkspaceState(workspace) {
  const entries = (workspace?.entries ?? []).map((entry) => ({
    photoId: entry.photoId,
    name: entry.name,
    failed: Boolean(entry.failed),
    reason: entry.reason ?? null,
  }));
  return {
    workspaceId: workspace?.workspaceId ?? null,
    entries,
    currentId: workspace?.currentPhotoId ?? null,
    selected: [],
    // C22：星标与勾选彼此独立；只认服务回执的权威有序集合与代次。
    stars: (workspace?.starIds ?? []).filter((id) => entries.some((e) => e.photoId === id)),
    starGeneration: workspace?.starGeneration ?? 0,
    // C27：项目身份与各代次，随回执走，供保存／定位／出票核对。
    projectId: workspace?.projectId ?? null,
    bindingGeneration: workspace?.bindingGeneration ?? 0,
    stateGeneration: workspace?.stateGeneration ?? 0,
    view: "strip",
  };
}

export function isGroup(state) {
  return Boolean(state?.entries?.length);
}

export function entryAt(state, photoId) {
  return state.entries.find((entry) => entry.photoId === photoId) ?? null;
}

/** 勾选只改集合，顺序永远跟随卡片顺序；取消勾选不换图。 */
export function toggleSelection(state, photoId) {
  if (!entryAt(state, photoId)) return state;
  const selected = state.selected.includes(photoId)
    ? state.selected.filter((id) => id !== photoId)
    : [...state.selected, photoId];
  selected.sort((a, b) => indexOf(state, a) - indexOf(state, b));
  return { ...state, selected };
}

export function clearSelection(state) {
  return state.selected.length ? { ...state, selected: [] } : state;
}

export function indexOf(state, photoId) {
  return state.entries.findIndex((entry) => entry.photoId === photoId);
}

/** 上一张／下一张跳过已知打不开项，首尾不循环。 */
export function stepPhotoId(state, direction) {
  if (!isGroup(state)) return null;
  const from = indexOf(state, state.currentId);
  if (from < 0) return null;
  const step = direction < 0 ? -1 : 1;
  for (let i = from + step; i >= 0 && i < state.entries.length; i += step) {
    if (state.entries[i].photoId === state.currentId) continue;
    if (!state.entries[i].failed) return state.entries[i].photoId;
  }
  return null;
}

/** 给 C10/C11 的有序读取接口：与显示同序，切图保留，换组重置。 */
export function selectedPhotoIds(state) {
  return (state?.selected ?? []).filter((id) => entryAt(state, id) !== null);
}

/** 激活成功后只换当前图；失败项被清掉后重新可见。 */
export function markCurrent(state, photoId, failed = false) {
  return {
    ...state,
    currentId: photoId,
    entries: state.entries.map((entry) =>
      entry.photoId === photoId ? { ...entry, failed } : entry,
    ),
  };
}

/** UI03 D1：单独标一个打不开项并记录原因，不动当前图、不动勾选。 */
export function markFailed(state, photoId, failed = true, reason = null) {
  if (!entryAt(state, photoId)) return state;
  return {
    ...state,
    entries: state.entries.map((entry) =>
      entry.photoId === photoId
        ? { ...entry, failed, reason: failed ? (reason ?? entry.reason ?? null) : null }
        : entry,
    ),
  };
}

/**
 * UI03 D1/T02：接纳同组激活回执。先比 workspaceId：同组只采用回执中的当前图与
 * 权威清单，旧勾选与新清单求交、按新清单顺序排列；成功换组或回单图才清空。
 * 切方案／另存方案走同一条"同组"路径，不清勾选。
 */
export function adoptActivation(state, info) {
  const incoming = info?.workspace ?? null;
  const incomingId = incoming?.workspaceId ?? info?.workspaceId ?? null;
  if (!state?.workspaceId || incomingId !== state.workspaceId) {
    // 换组或回到单图：整体替换，勾选清零。
    return createWorkspaceState(incoming ?? { workspaceId: incomingId });
  }
  const entries = (incoming?.entries ?? state.entries).map((entry) => ({
    photoId: entry.photoId,
    name: entry.name,
    failed: Boolean(entry.failed),
    reason: entry.reason ?? null,
  }));
  const order = new Map(entries.map((entry, index) => [entry.photoId, index]));
  const selected = (state.selected ?? [])
    .filter((id) => order.has(id))
    .sort((a, b) => order.get(a) - order.get(b));
  // C22：星标只认同组回执里的权威集合与代次；旧组/旧星标代次不覆盖新状态。
  const incomingStars = incoming?.starIds ?? state.stars ?? [];
  const starGeneration = incoming?.starGeneration ?? state.starGeneration ?? 0;
  const stars = incomingStars.filter((id) => order.has(id));
  return {
    ...state,
    entries,
    currentId: incoming?.currentPhotoId ?? info?.currentPhotoId ?? state.currentId,
    selected,
    stars,
    starGeneration,
    projectId: incoming?.projectId ?? state.projectId ?? null,
    bindingGeneration: incoming?.bindingGeneration ?? state.bindingGeneration ?? 0,
    stateGeneration: incoming?.stateGeneration ?? state.stateGeneration ?? 0,
  };
}

/**
 * C22 D1：合入一次打星回执。仅当组号与代次都匹配当前等待的意图才采用；
 * 过期的回执原样返回，避免晚到的旧星标覆盖新状态。打星不动当前图与勾选。
 */
export function adoptStarReceipt(state, receipt, expectedGeneration) {
  if (!receipt?.workspaceId || receipt.workspaceId !== state?.workspaceId) return state;
  if (expectedGeneration !== state?.starGeneration) return state;
  if (receipt.starGeneration === undefined) return state;
  const known = new Set((state.entries ?? []).map((e) => e.photoId));
  return {
    ...state,
    stars: (receipt.starIds ?? []).filter((id) => known.has(id)),
    starGeneration: receipt.starGeneration,
  };
}

export function starredPhotoIds(state) {
  return (state?.stars ?? []).filter((id) => entryAt(state, id) !== null);
}

/** UI03 D1：两处视图共用的有序勾选计数文案。 */
export function selectedCountLabel(state) {
  return `已勾选 ${selectedPhotoIds(state).length} 张`;
}

export function setView(state, view) {
  return view === state.view ? state : { ...state, view };
}
