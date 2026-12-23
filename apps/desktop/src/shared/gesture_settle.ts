// V3-01 / review R1 · 松手确认与上下文清理的先后守卫（V4-05 迁为严格 TS）。
//
// 松手触发的确认是异步的：末值补丁可能还在途，确认尚未落档。此时用户立刻切换
// 视图／切图／切方案／撤销／导出，上下文清理要先把已松手的确认结算完再说。
// 本守卫记住最后一次登记的结算 promise：上下文切换与导出先等它，并可读取
// 可判别的结算结果（confirmed/unchanged/cancelled/rejected/unsettled/unknown）。

export interface SettleGuard<T = unknown> {
  track<P extends Promise<T>>(promise: P): P;
  beforeContextChange(): Promise<void>;
  awaitResult(): Promise<T | null>;
  readonly active: boolean;
  readonly lastResult: T | null;
}

export function createSettleGuard<T = unknown>(): SettleGuard<T> {
  let settling: Promise<T> | null = null;
  let lastResult: T | null = null;

  function track<P extends Promise<T>>(promise: P): P {
    settling = promise;
    // 不吞掉原始 promise 的结果：调用方仍可 await 拿到成功/失败。
    // 这里只挂一个观察用的 then，清理自己那一份引用并记住最后一次结果。
    promise.then(
      (value) => {
        if (settling === promise) {
          settling = null;
          lastResult = value;
        }
      },
      () => {
        if (settling === promise) settling = null;
      },
    );
    return promise;
  }

  async function beforeContextChange(): Promise<void> {
    if (!settling) return;
    // 确认失败不阻断上下文切换：末值写入失败由既有错误提示处理。
    try {
      await settling;
    } catch {
      // 交给出手处 fail()；这里只需保证不会挂在旧 promise 上。
    }
  }

  async function awaitResult(): Promise<T | null> {
    // 只等最后登记的结算；期间若又登记了新的，继续等到最新一个落定。
    for (let guard = 0; guard < 8 && settling; guard += 1) {
      const current = settling;
      try {
        await current;
      } catch {
        // 失败按未决处理，由结算结果通道说明
      }
      if (settling === current) break;
    }
    return lastResult;
  }

  return {
    track,
    beforeContextChange,
    awaitResult,
    get active(): boolean {
      return settling !== null;
    },
    get lastResult(): T | null {
      return lastResult;
    },
  };
}
