// V3-06/2.1-2.2 · 多格比较的纯状态（选片→固定参考→换候选→独立/联动取景）。
// 只读：不激活会话、不写编辑。候选按浏览顺序，参考格固定后轮换只改候选格。

/** 每格的取景：归一化中心 + 相对适窗倍率（1 = 适窗）。 */
function fitFraming() {
  return { cx: 0.5, cy: 0.5, scale: 1, mode: "fit" };
}

/**
 * 建比较状态。candidates 为 photoId 数组（浏览顺序）；slots 为每格 photoId 或 null。
 * 默认前两张入格；reference 为固定格下标或 null。
 */
export function createCompareState(candidates = [], slotCount = 2) {
  const list = dedup(candidates);
  const count = Math.max(1, Math.min(4, slotCount));
  const slots = new Array(count).fill(null);
  for (let i = 0; i < count && i < list.length; i += 1) slots[i] = list[i];
  const framings = {};
  for (const id of list) framings[id] = fitFraming();
  return {
    open: list.length >= Math.min(count, 2),
    candidates: list,
    slotCount: count,
    slots,
    reference: null,
    active: slots.findIndex((id) => id !== null),
    framings,
    linked: false,
    linkBase: null, // 开启联动时的基准格下标
    cursor: 0, // 候选轮换游标
    filterFeedback: null, // 退出后待应用的筛选反馈
  };
}

function dedup(list) {
  const seen = new Set();
  const out = [];
  for (const id of list ?? []) {
    if (seen.has(id)) continue;
    seen.add(id);
    out.push(id);
  }
  return out;
}

/** 候选是否已在某格（含参考格）。 */
function slotOf(state, id) {
  return state.slots.findIndex((s) => s === id);
}

/** 固定一格为参考；重复点击取消。 */
export function toggleReference(state, index) {
  if (!state.open || index < 0 || index >= state.slotCount || !state.slots[index]) return state;
  return { ...state, reference: state.reference === index ? null : index };
}

/**
 * 轮换候选：把 `photoId` 放入 `index` 格。参考格不接受换图；同一候选不重复占格。
 * 达不到条件返回原状态（单格失败不影响其余格）。
 */
export function rotateCandidate(state, index, photoId) {
  if (!state.open || index < 0 || index >= state.slotCount) return state;
  if (state.reference === index) return state;
  if (state.slots[index] === photoId) return state;
  const other = slotOf(state, photoId);
  if (other >= 0) return state; // 已在别格，不重复占格
  const slots = [...state.slots];
  const old = slots[index];
  slots[index] = photoId;
  const framings = { ...state.framings };
  if (old && !slots.includes(old)) {
    // 旧候选离格：若联动中，新候选继承基准格换算后的取景；独立则从适窗开始。
    framings[photoId] = state.linked && state.linkBase !== null
      ? { ...(framings[state.slots[state.linkBase]] ?? fitFraming()) }
      : fitFraming();
    delete framings[old];
  }
  return { ...state, slots, framings };
}

/** 下一/上一候选（跳过已占格），只作用于激活且非参考的格。 */
export function stepCandidate(state, direction) {
  if (!state.open) return state;
  const index = state.active;
  if (index < 0 || state.reference === index) return state;
  const list = state.candidates;
  if (!list.length) return state;
  let cursor = (state.cursor + direction + list.length) % list.length;
  for (let tried = 0; tried < list.length; tried += 1) {
    const id = list[cursor];
    if (slotOf(state, id) < 0) {
      const next = rotateCandidate(state, index, id);
      return { ...next, cursor };
    }
    cursor = (cursor + direction + list.length) % list.length;
  }
  return state; // 所有候选都已占格
}

/** 激活一格；联动模式下同时记录基准。 */
export function setActiveSlot(state, index) {
  if (!state.open || index < 0 || index >= state.slotCount || !state.slots[index]) return state;
  return {
    ...state,
    active: index,
    linkBase: state.linked ? index : state.linkBase,
  };
}

/** 开启/关闭联动。开启以当前激活格为基准；关闭保留各格当时取景。 */
export function setLinked(state, linked) {
  if (!state.open) return state;
  return { ...state, linked, linkBase: linked ? state.active : null };
}

/**
 * 应用一次取景操作。独立模式只改激活格；联动模式按归一化中心与相对倍率换算到所有非空格。
 * framing: {cx, cy, scale}；bounds 为每 photoId 的 {maxScale}（限位由格自身画面范围决定）。
 */
export function applyFraming(state, framing, bounds = {}) {
  if (!state.open) return state;
  const activeId = state.slots[state.active];
  if (!activeId) return state;
  const framings = { ...state.framings };
  if (!state.linked) {
    framings[activeId] = clampFraming({ ...(framings[activeId] ?? fitFraming()), ...framing }, bounds[activeId]);
    return { ...state, framings };
  }
  const baseId = state.slots[state.linkBase ?? state.active] ?? activeId;
  const base = clampFraming({ ...(framings[baseId] ?? fitFraming()), ...framing }, bounds[baseId]);
  framings[baseId] = base;
  for (let i = 0; i < state.slotCount; i += 1) {
    const id = state.slots[i];
    if (!id || id === baseId) continue;
    // 归一化中心 + 相对倍率：以基准格为源，各格按自身限位裁切；
    // 100% 由每格自己判断是否可用，不把受限格误标为原尺寸。
    const targetMode = base.mode === "original" && bounds[id]?.originalAvailable === true
      ? "original"
      : "fit";
    framings[id] = clampFraming({
      cx: base.cx,
      cy: base.cy,
      scale: targetMode === "original" ? 1 : base.scale,
      mode: targetMode,
    }, bounds[id]);
  }
  return { ...state, framings };
}

function clampFraming(framing, bound) {
  const maxScale = Math.max(1, bound?.maxScale ?? 8);
  const scale = Math.min(maxScale, Math.max(1, framing.scale ?? 1));
  const original = framing.mode === "original" && scale <= 1.001 && bound?.originalAvailable !== false;
  return {
    ...framing,
    cx: Math.min(1, Math.max(0, framing.cx ?? 0.5)),
    cy: Math.min(1, Math.max(0, framing.cy ?? 0.5)),
    scale,
    mode: original ? "original" : (scale > 1.001 ? "zoom" : "fit"),
  };
}

/** 100% 是否可用：只有当前画面来源支持原尺寸（内嵌小图/低清占位禁用）。 */
export function canInspectOriginal(state, index, slotInfo = {}) {
  const id = state.slots[index];
  if (!id) return false;
  const info = slotInfo[id];
  if (!info) return false;
  return info.originalAvailable === true;
}

/** 每格请求的取景目标：给只读备图的适窗／100% 输入。 */
export function requestTargets(state) {
  return state.slots
    .map((id, index) => {
      if (!id) return null;
      const f = state.framings[id] ?? fitFraming();
      return {
        index,
        photoId: id,
        reference: state.reference === index,
        active: state.active === index,
        mode: f.mode === "original" ? "original" : (f.scale > 1.001 ? "zoom" : "fit"),
        cx: f.cx,
        cy: f.cy,
        scale: f.scale,
      };
    })
    .filter(Boolean);
}

/** 退出比较：只回传筛选反馈，让调用方应用最新结果并恢复浏览锚点。 */
export function closeCompare(state) {
  return { ...createCompareState([]), filterFeedback: state.filterFeedback };
}

/** 比较中打标只作用于明确激活格：返回该格 photoId。 */
export function activeSlotId(state) {
  return state.open ? state.slots[state.active] ?? null : null;
}
