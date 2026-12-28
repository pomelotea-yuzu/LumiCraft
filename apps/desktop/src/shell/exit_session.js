// FIX10 · 任务25：退出确认会话（在办任务等待/停止/留下与最终收尾）。
import {
  adoptExitIntent,
  canChoose,
  createExitState,
  exitPrompt,
} from "./exit_controller.js";

export function createExitSession({
  document,
  invoke,
  listen,
  lifecycle,
  fail,
  status,
  mayLeaveWithSettle,
}) {
  const ui = {
    dialog: document.getElementById("exit-dialog"),
    text: document.getElementById("exit-text"),
    wait: document.getElementById("exit-wait"),
    stop: document.getElementById("exit-stop"),
    stay: document.getElementById("exit-stay"),
  };
  let exitState = createExitState();
  let disposed = false;

  function closeExitDialog() {
    if (ui.dialog?.dataset) ui.dialog.dataset.open = "0";
    if (ui.wait) ui.wait.hidden = false;
    if (ui.stop) ui.stop.hidden = false;
    exitState = createExitState();
  }

  async function finishExitSaveGate(generation) {
    let finalizing = false;
    const stay = async () => {
      await invoke("prod_exit_choose", { generation, choice: "stay" });
      closeExitDialog();
    };
    const finish = async () => {
      if (disposed || exitState.generation !== generation || finalizing) return;
      finalizing = true;
      try {
        const verdict = await invoke("prod_exit_final", { generation, finalClose: true });
        if (verdict?.generation === generation && verdict.status === "finalizing") {
          await invoke("prod_exit_perform", { generation });
        }
      } catch (error) {
        fail(error?.message || String(error));
        // 最终关闭已仲裁，不能回到编辑；保留同代收尾重试。
        if (ui.text) ui.text.textContent = "工作区尚未完成关闭，可重试收尾";
        if (ui.wait) {
          ui.wait.hidden = false;
          ui.wait.textContent = "重试收尾";
        }
        if (ui.stay) ui.stay.hidden = true;
        if (ui.dialog?.dataset) ui.dialog.dataset.open = "1";
      } finally {
        finalizing = false;
      }
    };
    exitState = { ...exitState, status: "saving", finish };
    if (ui.dialog?.dataset) ui.dialog.dataset.open = "0";
    if (await mayLeaveWithSettle("close", finish, stay)) await finish();
  }

  /** 选择与落定分开；只有服务的同代任务门允许时才进入保存流程。 */
  async function choose(choice) {
    const { generation } = exitState;
    if (exitState.status === "saving" && choice === "wait") {
      await exitState.finish?.();
      return;
    }
    if (!canChoose(exitState, generation) && !(choice === "stay" && exitState.status === "awaiting")) return;
    // 点击即封住两条执行路径的重复选择；等待期间仍可单独取消退出意图。
    exitState = { ...exitState, status: choice === "stay" ? "canceling" : "awaiting" };
    if (ui.wait) ui.wait.hidden = true;
    if (ui.stop) ui.stop.hidden = true;
    try {
      const verdict = await invoke("prod_exit_choose", { generation, choice });
      if (disposed || generation !== exitState.generation) return;
      if (choice === "stay") {
        closeExitDialog();
        status("已留下：不再退出；已经发出的停止不会撤回");
        return;
      }
      if (verdict?.status !== "awaiting") return;
      if (ui.text) ui.text.textContent = choice === "stop" ? "正在停止未发布任务…" : "等待在办任务落定…";
      while (exitState.generation === generation && exitState.status === "awaiting") {
        const settled = await invoke("prod_exit_tasks_settled", { generation });
        if (disposed || exitState.generation !== generation || exitState.status !== "awaiting") return;
        if (settled?.generation === generation && settled.status === "save-gate") {
          await finishExitSaveGate(generation);
          return;
        }
        if (settled?.status !== "awaiting") return;
        await new Promise((resolve) => setTimeout(resolve, 125));
      }
    } catch (error) {
      fail(error?.message || String(error));
    }
  }

  function handleVerdict(verdict) {
    if (disposed) return;
    if (exitState.generation === verdict?.generation) return;
    if (verdict?.status === "save-gate") {
      exitState = { generation: verdict.generation, kind: verdict.kind, status: "saving" };
      void finishExitSaveGate(verdict.generation).catch((e) => fail(e?.message || String(e)));
      return;
    }
    exitState = adoptExitIntent(exitState, verdict);
    if (exitState.status !== "need-choice") return;
    if (ui.text) ui.text.textContent = exitPrompt(exitState.kind, exitState.activeTask);
    if (ui.dialog?.dataset) ui.dialog.dataset.open = "1";
  }

  const removers = [
    lifecycle?.on(ui.wait, "click", () => void choose("wait")),
    lifecycle?.on(ui.stop, "click", () => void choose("stop")),
    lifecycle?.on(ui.stay, "click", () => void choose("stay")),
  ].filter(Boolean);
  lifecycle?.subscribe(listen, "prod-exit", (event) => handleVerdict(event.payload));
  if (!lifecycle) {
    ui.wait?.addEventListener?.("click", onWait);
    ui.stop?.addEventListener?.("click", onStop);
    ui.stay?.addEventListener?.("click", onStay);
  }
  function onWait() { void choose("wait"); }
  function onStop() { void choose("stop"); }
  function onStay() { void choose("stay"); }

  function dispose() {
    if (disposed) return;
    disposed = true;
    for (const remove of removers) remove?.();
    if (!lifecycle) {
      ui.wait?.removeEventListener?.("click", onWait);
      ui.stop?.removeEventListener?.("click", onStop);
      ui.stay?.removeEventListener?.("click", onStay);
    }
    closeExitDialog();
  }

  return {
    choose,
    handleVerdict,
    state: () => exitState,
    dispose,
  };
}
