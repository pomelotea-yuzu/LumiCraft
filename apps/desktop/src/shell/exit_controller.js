// C22 D4 · 退出确认的纯逻辑：按退出意图代次绑定选择，重复退出不重建确认。
// 不碰 DOM、不发命令，可被 node:test 直接复跑。

export function createExitState() {
  return { generation: null, kind: "none", status: "idle", activeTask: null };
}

/** 登记一次 prod-exit 事件；已在途的同一代不重复，换代才更新。 */
export function adoptExitIntent(current, verdict) {
  if (!verdict || verdict.status !== "need-choice") return current;
  if (current.generation === verdict.generation && current.status !== "idle") return current;
  return {
    generation: verdict.generation,
    kind: verdict.kind ?? "none",
    status: verdict.status,
    activeTask: verdict.activeTask ?? null,
  };
}

/** 选择只在代次匹配时有效；过期回执不得改变当前确认。 */
export function canChoose(current, generation) {
  return Boolean(current && current.status === "need-choice" && current.generation === generation);
}

/** 本轮终结类型文案：应用退出与关窗分开，不把 ⌘Q 变成关窗。 */
export function exitPrompt(kind, activeTask) {
  const what = kind === "app" ? "退出应用" : "关闭窗口";
  return activeTask
    ? `还有出片任务（批次 ${activeTask}）在进行，确定要${what}吗？`
    : `还有未完成的收尾，确定要${what}吗？`;
}
