// 源码模块边界整理 · 桌面批：离页意图、轮询与一次性续接。
// 只持有离页专属代次/计时器；当前照片、保存投影与面板仍由页面拥有。
// 模块导入没有 DOM/IPC 副作用，装配与事件绑定全部由页面显式调用。

const LEAVE_POLL_MS = 250;
const LEAVE_POLL_TICKS = 40;

export function createLeaveController({
  document: doc,
  invoke,
  listen,
  leaveRequests,
  saveStatus,
  setServiceFrozen,
  keepCurrentSession,
  defaultResume,
  status,
  fail,
}) {
  const el = {
    root: doc.getElementById("leave"),
    text: doc.getElementById("leave-text"),
    giveUp: doc.getElementById("leave-giveup"),
    stay: doc.getElementById("leave-stay"),
    retry: doc.getElementById("leave-retry"),
  };
  let intent = "none";
  let nextResume = null;
  let nextStay = null;
  let timer = null;

  const idle = () => intent === "none";
  const reportError = (error) => fail(error?.message || String(error));

  function openDialog(text) {
    el.text.textContent = text;
    el.giveUp.textContent = intent === "close" ? "放弃并退出" : "放弃并继续";
    el.root.dataset.open = "1";
  }

  function stopPoll() {
    if (timer) {
      clearTimeout(timer);
      timer = null;
    }
  }

  function close() {
    leaveRequests.invalidate();
    saveStatus.invalidate("leave-ended");
    el.root.dataset.open = "0";
    stopPoll();
    intent = "none";
    nextResume = null;
    nextStay = null;
  }

  function begin(next, resumeFn = null) {
    close();
    intent = next;
    nextResume = resumeFn;
    return leaveRequests.ticket();
  }

  const actionOf = () => (intent === "close" ? "退出" : intent === "sync" ? "同步" : "换图");

  function intentCopy(verdict, action) {
    return verdict.status === "blocked"
      ? `第 ${verdict.revision} 版保存失败（${verdict.code}），可重试或放弃${action}`
      : `第 ${verdict.revision} 版正在保存，需等它落定才能${action}`;
  }

  /** 拦下原因决定文案：写失败可以重试；待办已放弃清空后只能重试或明确离开。 */
  function pollCopy(poll) {
    return poll.save.state === "failed"
      ? `第 ${poll.revision} 版保存失败（${poll.save.code}），可重试或放弃${actionOf()}`
      : `第 ${poll.revision} 版尚未保存，可重试或放弃${actionOf()}`;
  }

  /** 被拦下后等它自己落定：退出与同步直接续接，换图只提示“现在可以重选”。 */
  function startPoll() {
    if (timer) return;
    const ticket = leaveRequests.ticket();
    let ticks = 0;
    async function tick() {
      await leaveRequests.request(ticket, "prod_leave_poll", async (poll) => {
        void saveStatus.refresh();
        setServiceFrozen(poll.freeze);
        if (poll.status === "free") {
          if (intent === "close" || intent === "sync") {
            await resumeIntent(ticket);
          } else {
            // 换图等待成功不自动开面板；旧流程只提示可重新选择。
            await keepCurrentSession("已保存，可重新选择照片");
          }
        } else if (poll.status === "blocked"
          || (poll.save.state === "unsaved" && !poll.workPending && !poll.workInFlight)) {
          stopPoll();
          openDialog(pollCopy(poll));
        } else if (++ticks >= LEAVE_POLL_TICKS) {
          stopPoll();
          status("保存仍未落定：可留下继续等待，或明确放弃后离开");
        } else {
          timer = setTimeout(tick, LEAVE_POLL_MS);
        }
      }, reportError);
    }
    timer = setTimeout(tick, LEAVE_POLL_MS);
  }

  async function mayLeave(next, resume, onStay = null) {
    const ticket = begin(next, resume ?? (next === "close" ? null : defaultResume()));
    nextStay = onStay;
    const verdict = await invoke("prod_leave_request");
    if (!leaveRequests.current(ticket)) return false;
    if (verdict.status === "free" || verdict.status === "no-session") {
      close();
      return true;
    }
    openDialog(intentCopy(verdict, actionOf()));
    startPoll();
    return false;
  }

  /** 拦下的事解决了，按原意图继续：退出就真关窗，换图就重新选文件。 */
  async function resumeIntent(ticket) {
    if (!leaveRequests.current(ticket)) return;
    const original = intent;
    const resumeFn = nextResume;
    close();
    if (original === "close" && !resumeFn) {
      await invoke("prod_close_window").catch(reportError);
    } else if (original !== "none") {
      await (resumeFn ?? defaultResume())();
    }
  }

  el.stay.addEventListener("click", async () => {
    const cancel = nextStay;
    if (cancel) await cancel().catch(reportError);
    await keepCurrentSession();
  });

  el.retry.addEventListener("click", async () => {
    if (idle() || saveStatus.isRetryPending()) return;
    const ticket = leaveRequests.ticket();
    await leaveRequests.request(ticket, "prod_save_retry", async () => {
      const next = await saveStatus.refresh();
      if (next?.save?.state === "saved") await resumeIntent(ticket);
    }, reportError);
  });

  el.giveUp.addEventListener("click", async () => {
    if (idle()) return;
    const ticket = leaveRequests.ticket();
    await leaveRequests.request(ticket, "prod_leave_give_up", async (outcome) => {
      status(`已放弃 ${outcome.removed} 条未开始的保存${outcome.inFlight ? "（在途事务不回滚）" : ""}`);
      await resumeIntent(ticket);
    }, reportError);
  });

  listen("prod-leave", (event) => {
    const verdict = event.payload;
    if (verdict.status === "free" || verdict.status === "no-session") return;
    begin("close");
    openDialog(intentCopy(verdict, "退出"));
    startPoll();
  });

  return { idle, close, mayLeave, reportError };
}
