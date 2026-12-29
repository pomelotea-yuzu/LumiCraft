// V4-08/1.2 · 右栏项目展开与固定状态（纯逻辑，可单测）。
// 光色页的项目：曲线、颜色混合、分级与黑白、HDR 高光；基础光色参数常驻。
// 各项目可同时展开；固定的项目靠前并保持展开。

export const PANEL_PROJECTS = ["curve", "mix", "lightColor", "hdr"];

export const PROJECT_FOLDS = {
  curve: "curve-fold",
  mix: "mix-fold",
  lightColor: "light-color-fold",
  hdr: "hdr-fold",
};

export const PROJECT_TITLES = {
  curve: "曲线",
  mix: "颜色混合",
  lightColor: "分级与黑白",
  hdr: "HDR 高光",
};

function known(id) {
  return PANEL_PROJECTS.includes(id);
}

function copyState(state) {
  const open = Array.isArray(state?.open) ? state.open.filter(known) : [];
  const pinned = Array.isArray(state?.pinned) ? state.pinned.filter(known) : [];
  return { open: [...new Set(open)], pinned: [...new Set(pinned)] };
}

/** 初始状态：没有展开的项目，也没有固定项。 */
export function emptyProjectState() {
  return { open: [], pinned: [] };
}

/** 从持久化对象读回；坏字段与未知项目按缺省处理。 */
export function loadProjectState(raw) {
  const p = raw && typeof raw === "object" ? raw : {};
  const out = copyState({ open: Array.isArray(p.open) ? p.open : [], pinned: p.pinned });
  // 兼容旧版单展开 active 字段：读作已展开的一项。
  if (typeof p.active === "string" && known(p.active) && !out.open.includes(p.active)) {
    out.open.push(p.active);
  }
  return out;
}

/** 某项目是否展开：已展开的项目与固定项都展开，其余收起。 */
export function projectOpenMap(state) {
  const open = new Set(Array.isArray(state?.open) ? state.open : []);
  const pinned = new Set(Array.isArray(state?.pinned) ? state.pinned : []);
  const out = {};
  for (const id of PANEL_PROJECTS) {
    out[id] = open.has(id) || pinned.has(id);
  }
  return out;
}

/** 项目呈现顺序：固定项按固定顺序靠前，其余保持默认顺序。 */
export function projectOrder(state) {
  const pinned = (state?.pinned ?? []).filter((id, index, list) => known(id) && list.indexOf(id) === index);
  return [...pinned, ...PANEL_PROJECTS.filter((id) => !pinned.includes(id))];
}

/** 展开项目：加入已展开集合；其余已展开项目保持展开。 */
export function activateProject(state, id) {
  const base = copyState(state);
  if (!known(id) || base.open.includes(id)) return base;
  return { ...base, open: [...base.open, id] };
}

/** 收起项目：从已展开集合移除；固定状态保留（固定项仍保持展开）。 */
export function closeProject(state, id) {
  const base = copyState(state);
  if (!base.open.includes(id)) return base;
  return { ...base, open: base.open.filter((x) => x !== id) };
}

/** 按用户展开/收起动作更新状态（折叠组 toggle 事件入口）。 */
export function setProjectOpen(state, id, open) {
  return open ? activateProject(state, id) : closeProject(state, id);
}

/** 固定/取消固定项目；取消固定不改变已展开集合。 */
export function togglePinnedProject(state, id) {
  const base = copyState(state);
  if (!known(id)) return base;
  const pinned = base.pinned;
  return {
    ...base,
    pinned: pinned.includes(id) ? pinned.filter((x) => x !== id) : [...pinned, id],
  };
}

/** 查找定位目标项目时使用：返回项目 id（未知返回 null）。 */
export function projectForFold(foldId) {
  return PANEL_PROJECTS.find((id) => PROJECT_FOLDS[id] === foldId) ?? null;
}
