// V3-08 · 工具偏好：常用固定、最近去重排序、已调整推导与快捷键配置。
// 纯逻辑，不碰 localStorage/DOM；持久化由调用方把 state 序列化后存/取。
// 本机偏好，不进照片历史、不影响成像。

const RECENT_LIMIT = 12;
export const TOOL_PREFS_KEY = "lumicraft.toolPrefs.v1";

/** 空偏好。 */
export function emptyPrefs() {
  return { favorites: [], recent: [], shortcuts: {} };
}

/** 从持久化对象读回并夹住形状（坏字段按空处理，不崩）。 */
export function loadPrefs(raw) {
  const p = raw && typeof raw === "object" ? raw : {};
  return {
    favorites: Array.isArray(p.favorites) ? p.favorites.filter((k) => typeof k === "string") : [],
    recent: Array.isArray(p.recent) ? p.recent.filter((k) => typeof k === "string").slice(0, RECENT_LIMIT) : [],
    shortcuts: p.shortcuts && typeof p.shortcuts === "object" && !Array.isArray(p.shortcuts)
      ? Object.fromEntries(Object.entries(p.shortcuts).filter(([, v]) => typeof v === "string"))
      : {},
  };
}

/** 固定/取消固定常用工具。 */
export function toggleFavorite(prefs, toolId) {
  const favorites = prefs.favorites.includes(toolId)
    ? prefs.favorites.filter((k) => k !== toolId)
    : [...prefs.favorites, toolId];
  return { ...prefs, favorites };
}

/**
 * 记录实际打开/操作的工具：去重、最近在前、有上限。
 * 查询、悬停与回显不调用它——只有真实操作才推进（规范 §1）。
 */
export function pushRecent(prefs, toolId) {
  const recent = [toolId, ...prefs.recent.filter((k) => k !== toolId)].slice(0, RECENT_LIMIT);
  return { ...prefs, recent };
}

/** 已调整：从当前版本的确认文档推导非默认项与其停用状态（查看状态）。 */
export function adjustedKeys(document, isDefault) {
  const out = [];
  const global = document?.global ?? {};
  for (const [key, value] of Object.entries(global)) {
    if (!isDefault(key, value)) out.push({ key, disabled: false });
  }
  // 停用组：即使值默认也列出并标明停用（规范场景「暂停后已调整标明曲线组停用」）。
  const groups = document?.light_color?.groups ?? {};
  const GROUP_TO_KEYS = {
    curves: ["curves"],
    split: ["color_mix", "split"],
    grading: ["grading"],
    base_tone: ["tone.brightness", "tone.contrast", "tone.highlights", "tone.shadows"],
    vibrance_saturation: ["color.vibrance", "color.saturation"],
    texture: ["detail.texture", "detail.clarity", "detail.dehaze"],
  };
  for (const [group, enabled] of Object.entries(groups)) {
    if (enabled === false) {
      for (const key of GROUP_TO_KEYS[group] ?? []) {
        if (!out.some((e) => e.key === key)) out.push({ key, disabled: true });
      }
    }
  }
  const refine = document?.refine;
  if (refine?.liquify?.strokes?.length || refine?.liquify?.freeze?.length) {
    out.push({ key: "tool.liquify", disabled: !refine.liquify.enabled });
  }
  // V4-17/1：逐人条目按八类入口定位到已调整项；停用组标明停用。
  const entries = document?.portrait?.entries ?? [];
  const anyEntry = (predicate) => entries.some((entry) => entry?.enabled !== false && predicate(entry));
  if (anyEntry((e) => (e.texture_enabled !== false && (e.texture?.smooth ?? 0) !== 0)
    || (e.restore_strokes?.length ?? 0) > 0)) {
    out.push({ key: "portrait.texture", disabled: false });
  }
  if (anyEntry((e) => (e.tone_enabled !== false && (
    (e.tone?.even ?? 0) !== 0 || (e.tone?.reduce_red ?? 0) !== 0
    || (e.tone?.cool_warm ?? 0) !== 0 || (e.tone?.neck ?? 0) !== 0))
    || (e.light_enabled !== false && (
      (e.light?.under_eye ?? 0) !== 0 || (e.light?.shine ?? 0) !== 0
      || (e.light?.fine_light ?? 0) !== 0)))) {
    out.push({ key: "portrait.tone", disabled: false });
  }
  if (entries.some((e) => (e.blemish_repair_ids?.length ?? 0) > 0)) {
    out.push({ key: "portrait.blemish", disabled: false });
  }
  if (entries.some((e) => e.features?.facial && Object.keys(e.features.facial).length)) {
    out.push({ key: "portrait.facial", disabled: entries.every((e) => e.features?.facial_enabled === false) });
  }
  if (entries.some((e) => e.features?.hair && Object.keys(e.features.hair).length)) {
    out.push({ key: "portrait.hair", disabled: entries.every((e) => e.features?.hair_enabled === false) });
  }
  if (entries.some((e) => e.features?.cosmetic && Object.keys(e.features.cosmetic).length)) {
    out.push({ key: "portrait.makeup", disabled: entries.every((e) => e.features?.cosmetic_enabled === false) });
  }
  const faceParts = new Set([
    "face_left", "face_right", "jaw", "eye_left", "eye_right",
    "brow_left", "brow_right", "nose", "mouth",
  ]);
  const shapingEntries = refine?.shaping?.entries ?? [];
  if (shapingEntries.some((entry) => (entry.parts ?? []).some((part) => faceParts.has(part.part_id)))) {
    out.push({ key: "portrait.faceShape", disabled: refine?.shaping?.enabled === false });
  }
  if (shapingEntries.some((entry) => (entry.parts ?? []).some((part) => !faceParts.has(part.part_id)))) {
    out.push({ key: "portrait.bodyShape", disabled: refine?.shaping?.enabled === false });
  }
  return out;
}

/**
 * 快捷键绑定：拒绝占用与系统保留键。
 * reserved 是已占用的组合集合（如 ⌘K/⌘Z）。返回 {ok, reason, shortcuts}。
 */
export function bindShortcut(prefs, toolId, combo, reserved = []) {
  const normalized = String(combo ?? "").trim();
  if (!normalized) return { ok: false, reason: "empty", prefs };
  if (reserved.includes(normalized)) {
    return { ok: false, reason: "conflict", prefs };
  }
  const owner = Object.entries(prefs.shortcuts).find(([, v]) => v === normalized);
  if (owner && owner[0] !== toolId) {
    return { ok: false, reason: "conflict", prefs };
  }
  return { ok: true, prefs: { ...prefs, shortcuts: { ...prefs.shortcuts, [toolId]: normalized } } };
}

/** 清除某工具的快捷键（保留系统既有命令）。 */
export function clearShortcut(prefs, toolId) {
  const shortcuts = { ...prefs.shortcuts };
  delete shortcuts[toolId];
  return { ...prefs, shortcuts };
}

/** 反查某组合定位到哪个工具（未绑定返回 null）。 */
export function toolForShortcut(prefs, combo) {
  return Object.entries(prefs.shortcuts).find(([, v]) => v === combo)?.[0] ?? null;
}
