// 帧接纳：服务状态机之外的最后一层协议判定（纯函数，供生产页与用例共用）。
// C06 T07 起多一条：帧必须属于前端规划这次取片时用的那份构图（compositionId）。
export function frameRejection(meta, expected, lastSeq) {
  if (!meta || meta.accepted !== true) return "not_accepted";
  if (meta.version !== 2) return "unsupported_version";
  if (!meta.composition) return "missing_composition";
  if (meta.sourceId !== expected.sourceId) return "wrong_source";
  if (meta.viewGeneration !== expected.viewGeneration) return "stale_view";
  if (meta.editGeneration !== expected.editGeneration) return "stale_edit";
  if (expected.compositionId && meta.composition.compositionId !== expected.compositionId) {
    return "stale_composition";
  }
  if (meta.seq <= lastSeq) return "stale_seq";
  return null;
}
