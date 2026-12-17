// V3-05/3.1：把服务返回的 RAW+JPEG 配对建议投影成浏览卡片的合并视图。
// 纯逻辑、无 DOM、无 Tauri，便于 node:test 钉住合并与来源选择规则。
// 配对是**浏览层**的合并显示：不改清单、不改勾选、不改编辑来源。

/**
 * 由配对建议构造合并视图。
 * @param {{pairs: Array<{rawId:string,jpegId:string}>}} pairsWire
 * @param {Array<{photoId:string}>} entries 当前清单条目（用于过滤已不在清单的配对）
 * @returns {{ groups: Array<{anchorId:string,rawId:string,jpegId:string}>, byAnchor: Map<string, object>, anchorOf: Map<string,string> }}
 */
export function createPairView(pairsWire, entries) {
  const known = new Set((entries ?? []).map((e) => e.photoId));
  const groups = [];
  const byAnchor = new Map();
  const anchorOf = new Map();
  for (const pair of pairsWire?.pairs ?? []) {
    if (!known.has(pair.rawId) || !known.has(pair.jpegId)) continue;
    // 锚点取 RAW：首次默认修 RAW（设计默认格式偏好）。
    const group = { anchorId: pair.rawId, rawId: pair.rawId, jpegId: pair.jpegId };
    groups.push(group);
    byAnchor.set(group.anchorId, group);
    anchorOf.set(pair.rawId, group.anchorId);
    anchorOf.set(pair.jpegId, group.anchorId);
  }
  return { groups, byAnchor, anchorOf };
}

/** 某成员是否已被合并进一张卡片（合并后不再单独显示它自己）。 */
export function isMergedMember(pairView, photoId) {
  return pairView?.anchorOf?.has(photoId) ?? false;
}

/** 合并卡片的成员数（用于"2 文件"标注）。 */
export function memberCount(pairView, anchorId) {
  return pairView?.byAnchor?.has(anchorId) ? 2 : 1;
}

/**
 * 点合并卡片「修图」时实际激活的文件：默认 RAW（anchor）；
 * 已有续修来源时用该来源；明确指定某成员时返回该成员。
 * @param {{editSource?:string, memberId?:string}} opts
 */
export function resolveEditTarget(group, opts = {}) {
  if (!group) return opts.memberId ?? null;
  if (opts.memberId === group.rawId || opts.memberId === group.jpegId) return opts.memberId;
  if (opts.editSource === "jpeg") return group.jpegId;
  return group.rawId;
}

/** 清单的可见条目：合并成员只保留锚点卡片（锚点本身仍来自 entries）。 */
export function visibleEntryIds(entries, pairView) {
  return (entries ?? [])
    .map((e) => e.photoId)
    .filter((id) => !isMergedMember(pairView, id) || pairView.byAnchor.get(id)?.anchorId === id);
}

/**
 * 当前编辑文件是否可「查看直出」，返回配对 JPEG 的 photoId。
 * 只有正在修 RAW（合并锚点）时才有配对 JPEG 可看；修 JPEG 或独立项返回 null。
 * 查看直出只临时换画面，不改编辑来源。
 */
export function directJpegFor(pairView, currentPhotoId) {
  if (!pairView || !currentPhotoId) return null;
  for (const group of pairView.groups ?? []) {
    if (group.rawId === currentPhotoId) return group.jpegId;
  }
  return null;
}
