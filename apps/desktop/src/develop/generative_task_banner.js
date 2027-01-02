// V4-24/2.4 · 已接纳任务横幅的纯投影：阶段文案、中断标注与按钮可见性。
// 只读投影不发起请求；取消与查询动作由 desktop_workspace 接命令完成。

/**
 * 阶段与中断状态合并成面向用户的说明文案。
 * 中断任务（应用重启后由尝试记录重建）必须说明候选未保存与可能计费。
 * @param {{ phase?: string, errorCode?: string, candidateReady?: boolean, interrupted?: boolean } | null | undefined} view
 * @returns {string}
 */
export function taskPhaseText(view) {
  if (!view) return "";
  const interruptedPrefix = view.interrupted ? "应用中断前发起；" : "";
  const base = (() => {
    switch (view.phase) {
      case "submitting":
        return "已提交，正在等待服务返回…";
      case "waiting":
        return "服务仍在处理同一请求…";
      case "unknown":
        return "接单状态未知：可能已受理并计费；可稍后查询同一请求。";
      case "failed":
        return `生成失败（${view.errorCode ?? "未知原因"}）；未采用任何像素。`;
      case "cancelled":
        return "已取消本机等待；远端可能已受理并计费。";
      case "candidate":
        return view.candidateReady
          ? "候选已到达，可回到来源核对并采用。"
          : "候选未随应用保存；重新生成需要重新准备并确认（旧请求可能已计费）。";
      default:
        return view.phase ?? "";
    }
  })();
  return `${interruptedPrefix}${base}`;
}

/**
 * 横幅按钮投影：取消等待与查询结果按服务端能力开关，回到来源按来源路径可用。
 * @param {{ canCancel?: boolean, canQuery?: boolean, sourceMatches?: boolean, sourcePath?: string } | null | undefined} view
 * @param {{ path?: string } | null | undefined} origin
 */
export function taskButtons(view, origin) {
  const sourcePath = origin?.path || view?.sourcePath || "";
  return {
    cancelHidden: !view?.canCancel,
    queryHidden: !view?.canQuery,
    returnHidden: Boolean(view?.sourceMatches),
    returnDisabled: !sourcePath,
  };
}
