// V4-04/3.2 · 照片带换片在途队列（严格 TS，纯逻辑，可单测）。
// 切换在途时合并尚未开始的导航（保留最后一次目标）；离页处理与已开始的激活按原流程完成。
// 守门取消或目标打不开（"stay"）时停在当前编辑并丢弃尚未开始的排队目标；换来源时 clear()。

export type NavigationOutcome = "done" | "stay";

export interface NavigationQueue<T> {
  request(target: T): Promise<NavigationOutcome>;
  clear(): void;
  readonly pending: T | null;
  readonly running: boolean;
}

export function createNavigationQueue<T>(
  run: (target: T) => Promise<NavigationOutcome>,
): NavigationQueue<T> {
  let pending: T | null = null;
  let hasPending = false;
  let loop: Promise<NavigationOutcome> | null = null;
  let epoch = 0;

  const drain = async (): Promise<NavigationOutcome> => {
    while (hasPending) {
      const target = pending as T;
      pending = null;
      hasPending = false;
      const startedEpoch = epoch;
      let outcome: NavigationOutcome;
      try {
        outcome = await run(target);
      } catch {
        outcome = "stay";
      }
      if (startedEpoch !== epoch) {
        // 旧来源的操作已结束；不覆盖新来源，继续处理换源后的新请求。
        continue;
      }
      if (outcome === "stay") {
        pending = null;
        hasPending = false;
        return "stay";
      }
    }
    return "done";
  };

  return {
    request(target: T): Promise<NavigationOutcome> {
      pending = target;
      hasPending = true;
      if (!loop) {
        loop = drain().finally(() => {
          loop = null;
        });
      }
      return loop;
    },
    clear(): void {
      epoch += 1;
      pending = null;
      hasPending = false;
    },
    get pending() {
      return hasPending ? pending : null;
    },
    get running() {
      return loop !== null;
    },
  };
}
