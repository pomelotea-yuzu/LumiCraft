// UI04 · 保存状态投影与就地重试的单一入口。
// 只处理「当前归属的只读投影 + 一次性凭据」，不写保存终态、不触发导航或导出。

/**
 * @param {{
 *   invoke: (name: string, args?: object) => Promise<any>,
 *   onProjection?: (value: {save: any, retry: any, reason: string}) => void,
 *   fail?: (message: string) => void,
 * }} options
 */
export function createSaveStatus({ invoke, onProjection, fail }) {
  let generation = 0;
  let sequence = 0;
  let projection = null;
  let retryPending = null;

  function publish(save, retry, reason) {
    onProjection?.({ save, retry, reason });
  }

  /** 归属、激活或离页所有权变化：旧查询与旧凭据同时失效。 */
  function invalidate(reason = "context") {
    generation += 1;
    sequence += 1;
    projection = null;
    retryPending = null;
    publish(null, null, reason);
  }

  /** 拿一次权威状态。晚到、跨激活或已被更近终态覆盖的回应不落地。 */
  async function refresh(statusPromise) {
    const ticket = ++sequence;
    const mine = generation;
    let status;
    try {
      status = statusPromise ? await statusPromise : await invoke("prod_edit_status");
    } catch (error) {
      if (ticket === sequence && mine === generation) {
        fail?.(error?.message || String(error));
      }
      return null;
    }
    if (ticket !== sequence || mine !== generation) return null;
    projection = status?.saveRetry ?? null;
    publish(status?.save ?? null, projection, "status");
    return status;
  }

  /** 只接纳投影中可用的凭据；发出后本归属不再发第二条命令。 */
  async function retry() {
    if (retryPending || !projection?.available) return false;
    const request = { token: projection.token, activation: projection.activationId };
    retryPending = request;
    const ticket = ++sequence;
    const mine = generation;
    try {
      await invoke("prod_save_retry_local", { req: request });
    } catch (error) {
      if (ticket === sequence && mine === generation) {
        fail?.(error?.message || String(error));
      }
      invalidate("retry-failed");
      return false;
    }
    if (ticket !== sequence || mine !== generation) return false;
    // 接纳回包只证明派单，不写保存终态；等待下一次权威状态。
    retryPending = null;
    projection = null;
    publish({ state: "saving", revision: request.revision }, null, "retry-sent");
    return true;
  }

  function isRetryPending() {
    return retryPending !== null;
  }

  return { refresh, invalidate, retry, isRetryPending };
}
