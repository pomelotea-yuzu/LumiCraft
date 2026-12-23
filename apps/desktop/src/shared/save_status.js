// UI04 · 保存区只消费当前归属的权威状态；派单回执不证明落盘。
export function createSaveStatus({ invoke, onProjection, fail, matches = () => true, canRetry = () => true }) {
  let generation = 0;
  let sequence = 0;
  let projection = null;
  let retryPending = null;

  function invalidate(reason = "context") {
    generation += 1;
    sequence += 1;
    projection = null;
    if (reason === "activation") retryPending = null;
    onProjection?.({ save: null, retry: null, reason, detail: null });
  }

  async function refresh() {
    const ticket = ++sequence;
    const mine = generation;
    let status;
    try {
      status = await invoke("prod_edit_status");
    } catch (error) {
      if (ticket === sequence && mine === generation) fail?.(error?.message || String(error));
      return null;
    }
    if (ticket !== sequence || mine !== generation || !matches(status)) return null;
    projection = canRetry() ? status?.saveRetry ?? null : null;
    onProjection?.({
      save: status?.save ?? null,
      retry: retryPending ? null : projection,
      reason: "status",
      detail: {
        lastSavedAt: status?.lastSavedAt ?? null,
        archivePath: status?.archivePath ?? null,
        failureReason: status?.saveFailureReason ?? null,
      },
    });
    return status;
  }

  async function retry() {
    if (retryPending || !canRetry() || !projection?.available) return false;
    const request = { token: projection.token, activation: projection.activationId };
    const revision = projection.revision;
    retryPending = request;
    invalidate("retry-sent");
    const mine = generation;
    const ticket = sequence;
    try {
      await invoke("prod_save_retry_local", { req: request });
      if (ticket === sequence && mine === generation) {
        onProjection?.({ save: { state: "saving", revision }, retry: null, reason: "retry-accepted" });
      }
      return mine === generation;
    } catch (error) {
      if (ticket === sequence && mine === generation) fail?.(error?.message || String(error));
      return false;
    } finally {
      if (retryPending === request) {
        retryPending = null;
        void refresh();
      }
    }
  }

  return { refresh, invalidate, retry, isRetryPending: () => retryPending !== null };
}

// 离页意图或某轮轮询作废后，已发出的请求仍可能返回；只在其本意图消费。
export function createLeaveRequests(invoke) {
  let epoch = 0;
  const invalidate = () => { epoch += 1; };
  const current = (ticket) => ticket === epoch;
  async function request(ticket, command, accept, reject) {
    if (!current(ticket)) return false;
    let reply;
    try {
      reply = await invoke(command);
    } catch (error) {
      if (current(ticket)) reject?.(error);
      return false;
    }
    if (!current(ticket)) return false;
    await accept(reply);
    return true;
  }
  return { invalidate, current, ticket: () => epoch, request };
}
