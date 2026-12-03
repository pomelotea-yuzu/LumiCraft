// 帧接纳：服务状态机之外的最后一层协议判定（纯函数，供生产页与用例共用）。
export function frameRejection(meta, expected, lastSeq) {
  if (!meta || meta.accepted !== true) return "not_accepted";
  if (meta.sourceId !== expected.sourceId) return "wrong_source";
  if (meta.viewGeneration !== expected.viewGeneration) return "stale_view";
  if (meta.editGeneration !== expected.editGeneration) return "stale_edit";
  if (meta.seq <= lastSeq) return "stale_seq";
  return null;
}
