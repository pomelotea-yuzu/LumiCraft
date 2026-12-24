// 编辑输入交错（UI01 D3 / review P1·P2；V4-05 迁为严格 TS）。
// 最多一个在途补丁、一个可替换的待办目标。确认意图一旦出现就保持到冲刷完成：
// 即使 finish() 发生在补丁在途或预览等待期间，也要先冲刷最新完整候选、再至多确认一次。
// 取消（discard）使本轮确认意图作废：迟到的 finish 不再触发确认，新输入（apply）重新武装。
// V4-05：收尾只等确认回调返回的结算结果，不再等待清晰帧；清晰帧由调用方独立请求。

export interface PatchQueueOptions<Batch, Result> {
  sendPatch: (batch: Batch) => Promise<unknown> | unknown;
  commit: () => Promise<Result>;
  requestPreview: () => Promise<unknown> | unknown;
}

export interface PatchQueue<Batch, Result> {
  apply: (batch: Batch | null | undefined, options?: { commit?: boolean }) => Promise<unknown>;
  finish: () => Promise<Result>;
  discard: () => void;
}

export function createPatchQueue<Batch = unknown, Result = unknown>({
  sendPatch, commit, requestPreview,
}: PatchQueueOptions<Batch, Result>): PatchQueue<Batch, Result> {
  let inFlight: Promise<unknown> | null = null;
  let pending: Batch | null = null;
  let pendingCommit = false;
  let committing = false;
  // 本轮确认意图是否已被取消作废（review P2：先取消则不确认）
  let commitVoid = false;
  // FIX02：等中间帧的 drain 必须能被松手／取消唤醒，不能被一帧旧预览拖住收尾。
  let wakeWaiters: Array<() => void> = [];

  function wake(): void {
    const waiters = wakeWaiters;
    wakeWaiters = [];
    for (const resolve of waiters) resolve();
  }

  function waitForSettle(): Promise<void> {
    return new Promise((resolve) => {
      if (pendingCommit || commitVoid) {
        resolve();
        return;
      }
      wakeWaiters.push(resolve);
    });
  }

  async function drain(first: Batch, wantCommit: boolean): Promise<Result | undefined> {
    let next: Batch | null = first;
    let want = wantCommit;
    let lastCommit: Result | undefined;
    for (;;) {
      if (pendingCommit && !committing) want = true;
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
      if (want && !committing) {
        want = false;
        committing = true;
        try {
          lastCommit = await commit();
        } finally {
          committing = false;
          // commit 期间到达的 finish() 已由这次确认满足：同一手势只确认一次
          pendingCommit = false;
        }
        // 确认收尾自带预览；期间有新输入或新确认意图才继续轮次
        if (!pending && !pendingCommit) return lastCommit;
        continue;
      }
      // V4-5.5/3.2-3.3：中间候选预览非阻塞发出，不在 drain 里等待整帧完成；
      // 新输入可立即送下一批补丁，预览由画布帧门与后端调度合并/替换。
      try {
        void Promise.resolve(requestPreview()).catch(() => {});
      } catch {
        // 同步抛错不阻断后续输入；错误由画布预览内部通道上报。
      }
      // 预览在途期间的新输入或 finish()：回圈继续消费，直到完全静止
      if (!pending && !pendingCommit) return lastCommit;
    }
  }

  function apply(batch: Batch | null | undefined, { commit: wantCommit = false }: { commit?: boolean } = {}): Promise<unknown> {
    if (batch == null || (Array.isArray(batch) && batch.length === 0)) return Promise.resolve();
    if (inFlight) {
      // 最新完整目标替换待办；确认意图一旦出现就保持到冲刷完成。
      // 新输入重新武装被取消作废的确认意图（属于新手势）。
      pending = batch;
      commitVoid = false;
      pendingCommit = pendingCommit || wantCommit;
      return inFlight;
    }
    commitVoid = false;
    inFlight = drain(batch, wantCommit).finally(() => {
      inFlight = null;
    });
    return inFlight;
  }

  function finish(): Promise<Result> {
    if (inFlight) {
      if (!commitVoid) pendingCommit = true;
      wake();
      return inFlight as Promise<Result>;
    }
    return commit();
  }

  function discard(): void {
    pending = null;
    pendingCommit = false;
    commitVoid = true;
    wake();
  }

  return { apply, finish, discard };
}
