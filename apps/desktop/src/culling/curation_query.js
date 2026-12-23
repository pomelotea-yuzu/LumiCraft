// V3-06/1.1 · 选片清单的查找、组合筛选、排序与结果修订分页（纯逻辑，可单测）。
// 只处理轻量投影：文件名、格式、设备、已保存修法、标记与拍摄时间。不读像素、不建会话。
// 合并卡片按"成员身份"参与筛选：同维度并集、跨维度交集；共享标记按拍摄项判断。

/** 四态标记的稳定码，与后端 SharedFlag 一致。 */
export const FLAG = { none: 0, picked: 1, selected: 2, rejected: 3 };

/** 成员提供的可筛选字段（调用方从清单投影填充，未读字段为 null/undefined）。 */
function fieldOf(member, name) {
  return member?.[name] ?? null;
}

/**
 * 建一份查询状态。各维度为值数组（同维度并集），空数组=不过滤；search 为文件名片段。
 * sort 取 "name" | "time"；reverse 仅翻序。
 */
export function createCurationQuery(init = {}) {
  return {
    search: init.search ?? "",
    flags: init.flags ?? [],
    formats: init.formats ?? [],
    devices: init.devices ?? [],
    edited: init.edited ?? [], // [] | ["edited"] | ["unedited"] | 两者
    sort: init.sort ?? "name",
    reverse: init.reverse ?? false,
    starredOnly: init.starredOnly ?? false,
  };
}

function normText(value) {
  return String(value ?? "").toLocaleLowerCase();
}

export function matchedMembers(entry, query) {
  if (query.flags.length && !query.flags.includes(entry.flag ?? 0)) return [];
  const members = entry.members?.length ? entry.members : [entry];
  const needle = normText(query.search).trim();
  return members.filter((member) => {
    if (query.starredOnly && !member.starred) return false;
    if (needle && !normText(member.name).includes(needle)) return false;
    if (query.formats.length && !query.formats.includes(normText(member.format))) return false;
    if (query.devices.length && !query.devices.includes(normText(member.device))) return false;
    if (query.edited.length) {
      if (member.edited == null) return false;
      if (!query.edited.includes(member.edited ? "edited" : "unedited")) return false;
    }
    return true;
  });
}

function sortAnchor(entry, query) {
  const matches = matchedMembers(entry, query);
  return matches.find((member) => member.primary) ?? matches[0] ?? entry;
}

function compareText(a, b) {
  const la = normText(a);
  const lb = normText(b);
  return la < lb ? -1 : la > lb ? 1 : 0;
}

function timeValue(entry, query) {
  const t = sortAnchor(entry, query);
  // 时间缺失置末尾：返回 null 由比较函数处理。
  const raw = t.time;
  return raw === null || raw === undefined || raw === "" ? null : String(raw);
}

/**
 * 执行查询，返回有序 visible 条目与结果修订标识。
 * 结果修订 = 查询序列化 + 成员身份/排序字段指纹；调用方用它作废旧页。
 */
export function runCurationQuery(entries, query) {
  const visible = (entries ?? []).filter((e) => matchedMembers(e, query).length > 0);
  const sortKey = query.sort === "time" ? "time" : "name";
  visible.sort((a, b) => {
    let cmp;
    if (sortKey === "time") {
      const ta = timeValue(a, query);
      const tb = timeValue(b, query);
      if (ta === null && tb === null) cmp = 0;
      else if (ta === null) cmp = 1; // 缺失时间末尾（不受 reverse 影响）
      else if (tb === null) cmp = -1;
      else cmp = compareText(ta, tb);
    } else {
      cmp = compareText(sortAnchor(a, query).name, sortAnchor(b, query).name);
    }
    // 同值用稳定成员键定序；时间缺失项不随 reverse 翻转到前面。
    if (cmp === 0) {
      cmp = compareText(a.photoId ?? a.id ?? "", b.photoId ?? b.id ?? "");
    } else if (query.reverse && !(sortKey === "time" && (timeValue(a, query) === null || timeValue(b, query) === null))) {
      cmp = -cmp;
    }
    return cmp;
  });
  const identity = visible.map((e) => {
    const a = sortAnchor(e, query);
    const matches = matchedMembers(e, query).map((m) => m.photoId ?? m.name);
    return `${e.photoId ?? e.id}:${normText(a.name)}:${a.time ?? ""}:${matches.join(",")}`;
  });
  return {
    visible,
    resultRevision: revisionOf(query, identity),
  };
}

/** 计算稳定结果修订标识（字符串，便于协议传输与比较）。 */
export function revisionOf(query, identity) {
  const q = [
    normText(query.search),
    [...query.flags].sort().join(","),
    [...query.formats].sort().join(","),
    [...query.devices].sort().join(","),
    [...query.edited].sort().join(","),
    query.sort,
    query.reverse ? "1" : "0",
    query.starredOnly ? "1" : "0",
  ].join("|");
  let hash = 2166136261;
  const text = `${q}#${identity.join(";")}`;
  for (let i = 0; i < text.length; i += 1) {
    hash ^= text.charCodeAt(i);
    hash = Math.imul(hash, 16777619);
  }
  return (hash >>> 0).toString(16);
}

/**
 * 结果变化后按成员身份找回锚点：优先原锚点仍在结果中的位置；否则取邻项；空结果返回 null。
 */
export function locateAnchor(visible, anchorId, fallbackIndex = 0) {
  if (!visible.length) return { index: null, photoId: null };
  const found = visible.findIndex((e) => (e.photoId ?? e.id) === anchorId);
  if (found >= 0) return { index: found, photoId: anchorId };
  const clamped = Math.max(0, Math.min(fallbackIndex, visible.length - 1));
  return { index: clamped, photoId: visible[clamped].photoId ?? visible[clamped].id };
}

/** 分页窗口：按结果修订取页，越界返回空。 */
export function pageWindow(visible, offset, limit) {
  const size = Math.max(1, Math.min(64, limit));
  const start = Math.max(0, Math.min(offset, visible.length));
  const end = Math.min(start + size, visible.length);
  return {
    items: visible.slice(start, end),
    offset: start,
    hasMore: end < visible.length,
  };
}

/** 条件计数字段：待读取与已确认未知分开，UI 用 pending 数量显示进度。 */
export function countPending(entries, field) {
  return (entries ?? []).filter((e) => {
    if (Array.isArray(e.members) && e.members.length) {
      return e.members.some((m) => m[field] === null || m[field] === undefined);
    }
    return e[field] === null || e[field] === undefined;
  }).length;
}

/** 活动查询条件的可读标签（供 UI 逐项移除）。 */
export function activeConditions(query) {
  const out = [];
  if (normText(query.search).trim()) out.push({ kind: "search", value: query.search });
  for (const f of query.flags) out.push({ kind: "flag", value: f });
  for (const f of query.formats) out.push({ kind: "format", value: f });
  for (const d of query.devices) out.push({ kind: "device", value: d });
  for (const e of query.edited) out.push({ kind: "edited", value: e });
  return out;
}

/** 移除一个条件（复制语义，不改原状态）。 */
export function removeCondition(query, condition) {
  const next = { ...query };
  const drop = (key, value) => {
    next[key] = (next[key] ?? []).filter((v) => String(v) !== String(value));
  };
  switch (condition.kind) {
    case "search": next.search = ""; break;
    case "flag": drop("flags", condition.value); break;
    case "format": drop("formats", condition.value); break;
    case "device": drop("devices", condition.value); break;
    case "edited": drop("edited", condition.value); break;
    default: break;
  }
  return next;
}

/** 清空全部筛选条件，保留排序。 */
export function clearConditions(query) {
  return { ...query, search: "", flags: [], formats: [], devices: [], edited: [] };
}

/** 同维度切换一个值（并集）；用于 UI 多选筛选按钮。 */
export function toggleFacet(query, dimension, value) {
  const next = { ...query };
  const list = next[dimension] ?? [];
  next[dimension] = list.includes(value)
    ? list.filter((v) => v !== value)
    : [...list, value];
  return next;
}
