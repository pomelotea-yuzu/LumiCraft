// 帧接纳：服务状态机之外的最后一层协议判定（纯函数，供生产页与用例共用）。
// C06 T07 起多一条：帧必须属于前端规划这次取片时用的那份构图（compositionId）。
export function frameRejection(meta, expected, lastSeq) {
  if (!meta || meta.accepted !== true) return "not_accepted";
  // V3-08：帧版本 4（带直方图）；旧帧拒收。
  if (meta.version !== 4) return "unsupported_version";
  if (!meta.composition) return "missing_composition";
  if (meta.sourceId !== expected.sourceId) return "wrong_source";
  if (meta.viewGeneration !== expected.viewGeneration) return "stale_view";
  if (meta.editGeneration !== expected.editGeneration) return "stale_edit";
  if (expected.compositionId && meta.composition.compositionId !== expected.compositionId) {
    return "stale_composition";
  }
  // V3-03/3.4：换屏/色域变化会推进显示代次；旧环境迟到的帧即使其它身份都对也必须丢弃。
  // displayGeneration 在 meta 与期望里缺省时按 0 处理，兼容尚未打开的旧帧与诊断路径。
  if ((meta.displayGeneration ?? 0) !== (expected.displayGeneration ?? 0)) {
    return "stale_display";
  }
  // 帧声明的送显色域必须与发起时固定的显示目标一致；错标会把 P3 像素当 sRGB 画错色。
  if (expected.colorSpace && meta.colorSpace !== expected.colorSpace) {
    return "wrong_color_space";
  }
  if (meta.seq <= lastSeq) return "stale_seq";
  return null;
}
