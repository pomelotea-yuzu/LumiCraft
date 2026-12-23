// V3-25 · 生成式提交状态的纯展示逻辑（可单测）：阶段文案、可用动作与提示。
// 只消费服务返回的状态投影，不发起网络请求、不改编辑状态。

export const PHASE_LABELS = {
  prepared: "待确认",
  submitting: "等待服务返回",
  unknown: "接单状态未知",
  waiting: "服务处理中",
  failed: "生成失败",
  cancelled: "已取消本机等待",
  candidate: "候选已取回",
};

export function phaseLabel(phase) {
  return PHASE_LABELS[phase] ?? "状态未知";
}

export function statusActions(view) {
  const status = view?.status ?? {};
  return {
    phase: status.phase ?? "prepared",
    label: phaseLabel(status.phase),
    note: status.note ?? "",
    requestId: status.requestId ?? "",
    errorCode: status.errorCode ?? null,
    canConfirm: Boolean(status.canConfirm),
    canCancel: Boolean(status.canCancel),
    canQuery: Boolean(status.canQuery),
    canRetry: Boolean(status.canRetry),
    candidateReady: Boolean(status.candidateReady),
    candidateRevision: Number(status.candidateRevision ?? 0),
  };
}

export function retryNote(view) {
  const actions = statusActions(view);
  if (actions.phase === "unknown") {
    return "请求可能已受理并计费；重新确认后会再发送一次新请求，原请求仍可能计费。";
  }
  if (actions.phase === "cancelled") {
    return "本机已取消等待；重新确认会发送新请求，远端旧请求不保证已取消。";
  }
  if (actions.phase === "failed") {
    return "上次请求未产生可用结果；可重新确认后重试。";
  }
  return "";
}

export function shouldPollStatus(view) {
  const phase = view?.status?.phase;
  return phase === "submitting" || phase === "waiting";
}
