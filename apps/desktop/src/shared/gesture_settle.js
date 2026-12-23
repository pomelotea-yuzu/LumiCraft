// V3-01 / review R1 · 松手确认与上下文清理的先后守卫。
//
// 松手（pointerup/change/keyup）触发的确认是异步的：末值补丁可能还在途，
// 确认 commit 尚未落档。此时用户立刻切视图／切图／切方案／撤销，旧代码在
// invalidateContext 里直接 cancelGesture→patchQueue.discard()，把刚松手的
// 确认意图当取消作废，末值丢失。
//
// 本守卫只做一件事：记住"松手确认在途"的那一个 promise，让上下文切换在
// 清理之前先等它结算。拖动中被打断（没有松手）不登记，仍是即时取消。
// 纯逻辑、不依赖 DOM/tauri，便于单测。

export function createSettleGuard() {
  let settling = null;

  function track(promise) {
    settling = promise;
    // 不吞掉原始 promise 的结果：调用方仍可 await 拿到成功/失败。
    // 这里只挂一个观察用的 finally，清理自己那一份引用。
    promise.then(
      () => {
        if (settling === promise) settling = null;
      },
      () => {
        if (settling === promise) settling = null;
      },
    );
    return promise;
  }

  async function beforeContextChange() {
    if (!settling) return;
    // 确认失败不阻断上下文切换：末值写入失败由既有错误提示处理。
    try {
      await settling;
    } catch {
      // 交给出手处 fail()；这里只需保证不会挂在旧 promise 上。
    }
  }

  return {
    track,
    beforeContextChange,
    get active() {
      return settling !== null;
    },
  };
}
