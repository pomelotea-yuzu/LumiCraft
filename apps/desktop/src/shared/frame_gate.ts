// 帧接纳：服务状态机之外的最后一层协议判定（纯函数，供生产页与用例共用）。
// C06 T07 起多一条：帧必须属于前端规划这次取片时用的那份构图（compositionId）。
// V4-05：全局曝光等活跃手势候选额外带手势意图与已接纳补丁序号；同一活跃手势、同一取景
// 允许编辑代次前进，确认/取消/切版/换片后旧候选按 stale_edit 严格拒绝。

export interface FrameMetaWire {
  version?: number;
  accepted?: boolean;
  composition?: { compositionId?: string } | null;
  sourceId?: string;
  viewGeneration?: number;
  editGeneration?: number;
  displayGeneration?: number;
  colorSpace?: string;
  seq?: number;
  gestureIntent?: number | null;
  gesturePatchSeq?: number | null;
}

export interface FrameExpectation {
  sourceId?: string;
  viewGeneration?: number;
  editGeneration?: number;
  compositionId?: string | null;
  displayGeneration?: number;
  colorSpace?: string;
  /** 当前活跃手势意图（仅全局曝光等手势候选）；null/未提供表示不得接收任何手势候选帧。 */
  gestureIntent?: number | null;
}

export type FrameRejectionReason =
  | "not_accepted"
  | "unsupported_version"
  | "missing_composition"
  | "wrong_source"
  | "stale_view"
  | "stale_edit"
  | "stale_composition"
  | "stale_display"
  | "wrong_color_space"
  | "stale_seq";

export function frameRejection(
  meta: FrameMetaWire | null | undefined,
  expected: FrameExpectation,
  lastSeq: number,
): FrameRejectionReason | null {
  if (!meta || meta.accepted !== true) return "not_accepted";
  // V3-08：帧版本 4（带直方图）；旧帧拒收。
  if (meta.version !== 4) return "unsupported_version";
  if (!meta.composition) return "missing_composition";
  if (meta.sourceId !== expected.sourceId) return "wrong_source";
  if (meta.viewGeneration !== expected.viewGeneration) return "stale_view";
  const expectedGesture = typeof expected.gestureIntent === "number" ? expected.gestureIntent : null;
  const metaGesture = typeof meta.gestureIntent === "number" ? meta.gestureIntent : null;
  const metaPatchSeq = typeof meta.gesturePatchSeq === "number" ? meta.gesturePatchSeq : null;
  if (expectedGesture === null) {
    // 确认/取消/切版/换片后：任何旧手势候选一律作废；普通帧仍按编辑代次核对。
    if (metaGesture !== null) return "stale_edit";
    if (meta.editGeneration !== expected.editGeneration) return "stale_edit";
  } else if (metaGesture === expectedGesture && metaPatchSeq !== null && metaPatchSeq >= 1) {
    // 同一活跃手势、同一取景的已接纳候选：允许输入端已接纳后续补丁（编辑代次前进）。
  } else if (metaGesture === null && meta.editGeneration === expected.editGeneration) {
    // 手势开始前规划的确认帧与当前基础一致时仍可接纳。
  } else {
    return "stale_edit";
  }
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
  if ((meta.seq ?? 0) <= lastSeq) return "stale_seq";
  return null;
}
