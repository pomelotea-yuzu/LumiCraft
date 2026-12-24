// V4-08/1.2 · 右栏项目展开与固定状态（纯逻辑，可单测）。
// 光色页的项目：曲线、颜色混合、分级与黑白、HDR 高光；基础光色参数常驻。
// 默认只展开当前项目；固定的项目可靠前，并在切换项目时保持展开。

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

/** 初始状态：没有展开的项目，也没有固定项。 */
export function emptyProjectState() {
  return { active: null, pinned: [] };
}

/** 从持久化对象读回；坏字段与未知项目按缺省处理。 */
export function loadProjectState(raw) {
  const p = raw && typeof raw === "object" ? raw : {};
  const active = typeof p.active === "string" && known(p.active) ? p.active : null;
  const seen = new Set();
  const pinned = [];
  if (Array.isArray(p.pinned)) {
    for (const id of p.pinned) {
      if (known(id) && !seen.has(id)) {
        seen.add(id);
        pinned.push(id);
      }
    }
  }
  return { active, pinned };
}

/** 某项目是否展开：固定项始终展开；当前项目展开；其余收起。 */
export function projectOpenMap(state) {
  const pinned = new Set(state?.pinned ?? []);
  const out = {};
  for (const id of PANEL_PROJECTS) {
    out[id] = pinned.has(id) || state?.active === id;
  }
  return out;
}

/** 项目呈现顺序：固定项按固定顺序靠前，其余保持默认顺序。 */
export function projectOrder(state) {
  const pinned = (state?.pinned ?? []).filter((id, index, list) => known(id) && list.indexOf(id) === index);
  return [...pinned, ...PANEL_PROJECTS.filter((id) => !pinned.includes(id))];
}

/** 展开项目：成为当前项目；固定项目不受影响，其余非固定项目随之收起。 */
export function activateProject(state, id) {
  if (!known(id)) return { ...(state ?? emptyProjectState()), active: null };
  return { ...(state ?? emptyProjectState()), active: id };
}

/** 收起项目：若它是当前项目则清空当前项目；固定状态保留（取消固定由独立入口处理）。 */
export function closeProject(state, id) {
  const base = state ?? emptyProjectState();
  if (base.active !== id) return { ...base, pinned: [...(base.pinned ?? [])] };
  return { ...base, active: null, pinned: [...(base.pinned ?? [])] };
}

/** 按用户展开/收起动作更新状态（折叠组 toggle 事件入口）。 */
export function setProjectOpen(state, id, open) {
  return open ? activateProject(state, id) : closeProject(state, id);
}

/** 固定/取消固定项目；取消固定不回写当前项目。 */
export function togglePinnedProject(state, id) {
  const base = state ?? emptyProjectState();
  if (!known(id)) return { ...base, pinned: [...(base.pinned ?? [])] };
  const pinned = base.pinned ?? [];
  return {
    ...base,
    pinned: pinned.includes(id) ? pinned.filter((x) => x !== id) : [...pinned, id],
  };
}

/** 查找定位目标项目时使用：返回项目 id（未知返回 null）。 */
export function projectForFold(foldId) {
  return PANEL_PROJECTS.find((id) => PROJECT_FOLDS[id] === foldId) ?? null;
}
