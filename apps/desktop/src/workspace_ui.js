// C09 组图视图状态：当前图、勾选集合、浏览模式三件事彼此独立。
// 纯函数模块：可被 node:test 直接复跑，不碰 DOM，也不缓存任何像素。

/** 一份临时组的前端状态；换组时整体替换，切图只改 currentId。 */
export function createWorkspaceState(workspace) {
  const entries = (workspace?.entries ?? []).map((entry) => ({
    photoId: entry.photoId,
    name: entry.name,
    failed: Boolean(entry.failed),
  }));
  return {
    workspaceId: workspace?.workspaceId ?? null,
    entries,
    currentId: workspace?.currentPhotoId ?? null,
    selected: [],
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

export function setView(state, view) {
  return view === state.view ? state : { ...state, view };
}
