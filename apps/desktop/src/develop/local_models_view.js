// V3-13 · 本机模型页的纯逻辑（可单测）：能力目录投影、筛选、离线结论。
// 只处理来自服务的轻量投影，不联网、不读照片、不改编辑状态。

/** 就绪状态的中文文案；系统未披露的信息明确标注，不臆造。 */
export const READINESS_TEXT = {
  ready: "已就绪",
  missing: "缺失",
  pending_verify: "待核验",
  incompatible: "当前设备不支持",
  update_available: "有可选更新",
};

/** 来源文案。 */
export const SOURCE_TEXT = {
  builtin: "应用内置",
  system: "系统管理",
  bundled: "应用随包",
  downloadable: "可选下载",
};

/** 是否由系统管理（应用不提供同版下载/移除）。 */
export function isSystemManaged(cap) {
  return cap?.source === "system";
}

/** 占用文案：未披露显示原因，不显示 0 冒充。 */
export function sizeText(cap) {
  const n = cap?.bytesOnDisk ?? cap?.bytes_on_disk;
  if (n == null) return cap?.source === "system" ? "由系统管理，未披露" : "未统计";
  if (n === 0) return "随程序提供";
  return formatModelBytes(n);
}

export function formatModelBytes(n) {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

/** 版本文案：None 明确写未披露，不臆造。 */
export function versionText(cap) {
  return cap?.version ?? "未披露";
}

/**
 * 按用途文本与就绪筛选投影。query 匹配 purpose 与 id，大小写不敏感。
 * only 为就绪码字符串或 null。
 */
export function filterCapabilities(caps, query, only) {
  const list = Array.isArray(caps) ? caps : [];
  const q = String(query ?? "").trim().toLocaleLowerCase();
  return list.filter((c) => {
    if (only === "missing" && !["missing", "pending_verify", "incompatible"].includes(c.readiness)) return false;
    if (only && only !== "missing" && c.readiness !== only) return false;
    if (!q) return true;
    return String(c.purpose ?? "").toLocaleLowerCase().includes(q)
      || String(c.id ?? "").toLocaleLowerCase().includes(q);
  });
}

/**
 * 离线结论汇总：就绪数、缺失数、受限数。只有实际就绪才算可用；
 * 待核验/不支持/有更新未装都单列，不冒充通过。
 */
export function offlineSummary(caps) {
  const list = Array.isArray(caps) ? caps : [];
  const count = (r) => list.filter((c) => c.readiness === r).length;
  return {
    ready: count("ready"),
    missing: count("missing") + count("pending_verify"),
    limited: count("incompatible"),
    update: count("update_available"),
    allReady: list.length > 0 && list.every((c) => c.readiness === "ready"),
  };
}
