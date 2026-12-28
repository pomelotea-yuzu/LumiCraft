// FIX10 · 任务25：启动门槛（档库升级/恢复/数据目录受阻）的提示与重试。
import { ZH } from "./i18n_zh.js";

function stageText(stage) {
  if (stage === "restore") return ZH.errors.bootStageRestore;
  if (stage === "upgrade") return ZH.errors.bootStageUpgrade;
  return ZH.errors.bootStageData;
}

export function createBootGate({ document, invoke, status, lifecycle }) {
  const gate = document.getElementById("boot-gate");
  const text = document.getElementById("boot-gate-text");
  const retryButton = document.getElementById("boot-gate-retry");
  let disposed = false;

  function render(st) {
    if (!gate || !text) return;
    if (st?.blocked) {
      const reason = st.reason ? `，原因：${st.reason}` : "";
      const locations = Array.isArray(st.locations) && st.locations.length
        ? `；涉及位置：${st.locations.join("、")}`
        : "";
      gate.hidden = false;
      text.textContent = `${ZH.errors.bootReason}（${stageText(st.stage)}：${st.code}${reason}）${locations}。${ZH.errors.bootNext}`;
    } else {
      gate.hidden = true;
      text.textContent = "";
    }
  }

  async function refresh() {
    const st = await invoke("prod_boot_status").catch(() => ({}));
    if (!disposed) render(st);
    return st;
  }

  async function retry() {
    const st = await invoke("prod_boot_retry").catch((error) => ({
      blocked: true,
      stage: "data",
      code: String(error),
    }));
    const shown = await refresh();
    if (st?.blocked) status?.(`启动检查仍未通过：${st.code}`);
    else if (shown && !shown.blocked) status?.("启动检查已通过，可以重新打开照片或继续操作");
    return st;
  }

  const onRetry = () => {
    void retry();
  };
  const removeRetry = lifecycle
    ? lifecycle.on(retryButton, "click", onRetry)
    : (retryButton?.addEventListener?.("click", onRetry), () => retryButton?.removeEventListener?.("click", onRetry));

  function dispose() {
    if (disposed) return;
    disposed = true;
    removeRetry?.();
    if (gate) gate.hidden = true;
    if (text) text.textContent = "";
  }

  return { refresh, retry, dispose };
}
