// 编辑输入交错（UI01 D3 / review P1·P2）：最多一个在途补丁、一个可替换的待办目标。
// 确认意图一旦出现就保持到冲刷完成：即使 finish() 发生在补丁在途或预览等待期间，
// 也要先冲刷最新完整候选、再至多确认一次。取消（discard）使本轮确认意图作废：
// 迟到的 finish 不再触发确认，新输入（apply）重新武装确认意图。
export function createPatchQueue({ sendPatch, commit, requestPreview }) {
  let inFlight = null;
  let pending = null;
  let pendingCommit = false;
  let committing = false;
  // 本轮确认意图是否已被取消作废（review P2：先取消则不确认）
  let commitVoid = false;
  // FIX02：等中间帧的 drain 必须能被松手／取消唤醒，不能被一帧旧预览拖住收尾。
  let wakeWaiters = [];

  function wake() {
    const waiters = wakeWaiters;
    wakeWaiters = [];
    for (const resolve of waiters) resolve();
  }

  function waitForSettle() {
    return new Promise((resolve) => {
      if (pendingCommit || commitVoid) {
        resolve();
        return;
      }
      wakeWaiters.push(resolve);
    });
  }

  async function drain(first, wantCommit) {
    let next = first;
    for (;;) {
      if (pendingCommit && !committing) wantCommit = true;
      pendingCommit = false;
      if (!next) {
        next = pending;
        pending = null;
      }
      if (next) {
        const batch = next;
        next = pending;
        pending = null;
        await sendPatch(batch);
        continue;
      }
      if (wantCommit && !committing) {
        wantCommit = false;
        committing = true;
        try {
          await commit();
        } finally {
          committing = false;
          // commit 期间到达的 finish() 已由这次确认满足：同一手势只确认一次
          pendingCommit = false;
        }
        // 确认收尾自带预览；期间有新输入或新确认意图才继续轮次
        if (!pending && !pendingCommit) return;
        continue;
      }
      // 中间候选有一次真实出帧机会；松手／取消立刻打断等待，不等旧帧画完
      await Promise.race([requestPreview(), waitForSettle()]);
      // 预览等待期间的新输入或 finish()：回圈继续消费，直到完全静止
      if (!pending && !pendingCommit) return;
    }
  }

  function apply(patches, { commit: wantCommit = false } = {}) {
    if (!patches || patches.length === 0) return Promise.resolve();
    if (inFlight) {
      // 最新完整目标替换待办；确认意图一旦出现就保持到冲刷完成。
      // 新输入重新武装被取消作废的确认意图（属于新手势）。
      pending = patches;
      commitVoid = false;
      pendingCommit = pendingCommit || wantCommit;
      return inFlight;
    }
    commitVoid = false;
    inFlight = drain(patches, wantCommit).finally(() => {
      inFlight = null;
    });
    return inFlight;
  }

  function finish() {
    if (inFlight) {
      if (!commitVoid) pendingCommit = true;
      wake();
      return inFlight;
    }
    return commit();
  }

  function discard() {
    pending = null;
    pendingCommit = false;
    commitVoid = true;
    wake();
  }

  return { apply, finish, discard };
}
