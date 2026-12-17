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
  };
}

function normText(value) {
  return String(value ?? "").toLocaleLowerCase();
}

/**
 * 一条成员是否命中查询。合并卡片的成员判定交给调用方：传入的 entry 需带
 * `members`（[{photoId, name, format, device, edited, flag, time, primary}]）与顶层共享字段。
 * - 单文件：members 缺省时用 entry 顶层字段。
 * - 合并卡片：某维度只要有一个成员命中即算该维度命中；标记按共享 flag（顶层）。
 */
function entryMatches(entry, query) {
  const members = Array.isArray(entry.members) && entry.members.length
    ? entry.members
    : [entry];
  // 文件名查找：任一成员名含片段（忽略大小写）。
  const needle = normText(query.search).trim();
  if (needle && !members.some((m) => normText(m.name).includes(needle))) return false;

  // 标记：按共享标记（顶层 flag），避免同一拍摄项两文件各算一次。
  if (query.flags.length) {
    const shared = entry.flag ?? 0;
    if (!query.flags.includes(shared)) return false;
  }
  // 格式：同维度并集，任一成员命中。
  if (query.formats.length && !members.some((m) => query.formats.includes(normText(m.format)))) {
    return false;
  }
  // 设备：只有"已确认未知/null"才参与；未读（pending）按不可判定处理，单独计入 unknown。
  if (query.devices.length) {
    const hit = members.some((m) => query.devices.includes(normText(m.device)));
    if (!hit) return false;
  }
  // 编辑状态：edited / unedited。待核实（edited === null）不判为未编辑。
  if (query.edited.length) {
    const hit = members.some((m) => {
      if (m.edited === null || m.edited === undefined) return false;
      return query.edited.includes(m.edited ? "edited" : "unedited");
    });
    if (!hit) return false;
  }
  return true;
}

/** 排序键：合并卡片按唯一命中成员，多成员命中用 primary 成员。 */
function sortAnchor(entry, query) {
  const members = Array.isArray(entry.members) && entry.members.length
    ? entry.members
    : [entry];
  const candidates = members.filter((m) => entryMatches({ ...entry, members: [m], flag: entry.flag }, {
    ...query,
    // 排序锚点只看文件名查找，其余维度已由 entryMatches 确认整卡命中。
    flags: [], formats: [], devices: [], edited: [],
  }));
  let anchor = null;
  if (candidates.length === 1) anchor = candidates[0];
  else if (candidates.length > 1) {
    anchor = members.find((m) => m.primary) ?? candidates[0];
  } else {
    anchor = members.find((m) => m.primary) ?? members[0];
  }
  return anchor ?? entry;
}

function compareText(a, b) {
  const la = normText(a);
  const lb = normText(b);
  return la < lb ? -1 : la > lb ? 1 : 0;
}

function timeValue(entry) {
  const t = sortAnchor(entry, createCurationQuery());
  // 时间缺失置末尾：返回 null 由比较函数处理。
  const raw = t.time;
  return raw === null || raw === undefined || raw === "" ? null : String(raw);
}

/**
 * 执行查询，返回有序 visible 条目与结果修订标识。
 * 结果修订 = 查询序列化 + 成员身份/排序字段指纹；调用方用它作废旧页。
 */
export function runCurationQuery(entries, query) {
  const visible = (entries ?? []).filter((e) => entryMatches(e, query));
  const sortKey = query.sort === "time" ? "time" : "name";
  visible.sort((a, b) => {
    let cmp;
    if (sortKey === "time") {
      const ta = timeValue(a);
      const tb = timeValue(b);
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
    } else if (query.reverse && !(sortKey === "time" && (timeValue(a) === null || timeValue(b) === null))) {
      cmp = -cmp;
    }
    return cmp;
  });
  const identity = visible.map((e) => {
    const a = sortAnchor(e, query);
    return `${e.photoId ?? e.id}:${normText(a.name)}:${a.time ?? ""}`;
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
