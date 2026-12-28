// C22 D2/D3 · 双图比较选取模式的纯状态：左右按点选顺序、两张不同照片才启用。
// 不碰 DOM、不缓存像素，可被 node:test 直接复跑。

/** 进入选取模式时状态清零；从不借用星标或勾选集合。 */
export function createPhotoCompareState() {
  return { active: false, left: null, right: null };
}

/**
 * 点选一个 photoId：未选则依次填左/右，再点已选项取消，选满后可改选。
 * 两张必须是不同照片；点第三张时替换最后一张（右），保持左右顺序。
 */
export function pickForCompare(state, photoId) {
  if (!state.active) return state;
  if (state.left === photoId) return { ...state, left: null, right: state.right === photoId ? null : state.right };
  if (state.right === photoId) return { ...state, right: null };
  if (state.left === null) return { ...state, left: photoId };
  if (state.right === null) return { ...state, right: photoId };
  // 已满：点新照片替换右，左保持不变；原左若与新右相同则交换。
  if (state.left === photoId) return { ...state, right: null };
  return { ...state, right: photoId };
}

export function compareReady(state) {
  return Boolean(state.active && state.left && state.right && state.left !== state.right);
}

export function sideOf(state, photoId) {
  if (state.left === photoId) return "L";
  if (state.right === photoId) return "R";
  return null;
}

export function compareStatusText(state, nameOf = (id) => id) {
  if (!state.active) return "请选择两张不同照片";
  if (!state.left) return "请选择左侧照片";
  if (!state.right) return `左：${nameOf(state.left)} · 请选择右侧照片`;
  if (state.left === state.right) return "需要两张不同照片";
  return `左：${nameOf(state.left)} · 右：${nameOf(state.right)}`;
}
