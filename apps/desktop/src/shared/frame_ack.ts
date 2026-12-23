// C31/T08 · 帧 IPC 租约的消费回执接缝（D3/R02）。V4-05 迁为严格 TS。
//
// 后端在把帧字节交给 Tauri 之前按请求身份登记了 IpcCopy 租约；命令返回不等于
// 前端已消费。这里在**原始 invoke Promise 收全包时**立即发 ack，不等外层超时、
// 不等解码、不等归属判定或绘制。外层 `Promise.race` 超时后原始响应迟到成功时，
// 原始 Promise 的 then 仍会执行，所以晚包也会被确认并释放对应租约。
//
// 约束：
// - 只按调用方给出的 key 归还，错身份不释放别人的包；
// - ack 发送失败不阻断画布主流程，但通过可选的 onError 暴露，便于幂等补发；
// - 完全不应答（原始 Promise 永不 settle）时不发 ack、不提前释放——该实例由
//   后端治理隔离，租约在旧进程退出时由系统回收。

// 尚未收包的帧请求身份。外层超时据此区分「迟到成功」与「真实封包从未到达」：
// 迟到 then 仍会清掉 pending 并 ack；超时只检查本轮自己的 key。
const pendingFrames = new Set<string>();

export interface PreviewDeadlineGuard {
  readonly expired: boolean;
  trackFrame(key: string): void;
}

/** 为一轮从准备到绘制的预览设置截止点；不取消原始 IPC Promise，不提前归还租约。 */
export async function withPreviewDeadline<T>(
  run: (guard: PreviewDeadlineGuard) => Promise<T>,
  onUnanswered: () => void,
  timeoutMs = 15000,
): Promise<T> {
  let expired = false;
  let frameKey: string | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const guard: PreviewDeadlineGuard = {
    get expired(): boolean {
      return expired;
    },
    trackFrame(key: string): void {
      frameKey = key;
    },
  };
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(() => {
      expired = true;
      const unanswered = frameKey !== undefined && pendingFrames.has(frameKey);
      if (unanswered) onUnanswered();
      reject(new Error(unanswered
        ? "帧传输未应答，本实例已隔离；请退出并重启应用"
        : "预览请求超时：可重试或换一张视图"));
    }, timeoutMs);
  });
  try {
    return await Promise.race([run(guard), timeout]);
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

/**
 * 在原始帧 Promise 上挂收包即确认的回执，返回原 Promise（帧格式与交付顺序不变）。
 */
export function withFrameAck<T>(
  framePromise: Promise<T>,
  ackInvoke: (key: string) => Promise<unknown>,
  key: string,
  onError?: (error: unknown) => void,
): Promise<T> {
  pendingFrames.add(key);
  const settle = (): void => {
    pendingFrames.delete(key);
    ackInvoke(key).catch((error) => onError?.(error));
  };
  // then 的第二个参数也确认：请求被拒、根本没有封包时也要归还可能已登记的租约，
  // 避免拒绝路径泄漏（后端只有登记成功才会留租约，重复 ack 幂等无害）。
  framePromise.then(settle, settle);
  return framePromise;
}
