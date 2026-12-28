// FIX10 · 任务25：桌面前端显式启动/销毁作用域。
// 统一登记 DOM 监听、窗口/原生事件订阅、定时器与子作用域；销毁逆序执行且幂等。

function safeDispose(fn) {
  try {
    fn?.();
  } catch {
    // 单个清理失败不得阻断其余资源释放。
  }
}

export function createDesktopLifecycle() {
  const disposers = [];
  let disposed = false;

  function add(fn) {
    if (typeof fn !== "function") return () => {};
    if (disposed) {
      safeDispose(fn);
      return () => {};
    }
    disposers.push(fn);
    let removed = false;
    return () => {
      if (removed) return;
      removed = true;
      const index = disposers.indexOf(fn);
      if (index >= 0) disposers.splice(index, 1);
      safeDispose(fn);
    };
  }

  function on(target, type, handler, options) {
    if (!target?.addEventListener) return () => {};
    target.addEventListener(type, handler, options);
    return add(() => target.removeEventListener?.(type, handler, options));
  }

  function subscribe(listen, event, handler) {
    let unlisten = null;
    let cancelled = false;
    const release = () => {
      if (!unlisten) return;
      const fn = unlisten;
      unlisten = null;
      safeDispose(fn);
    };
    const remove = add(() => {
      cancelled = true;
      release();
    });
    Promise.resolve()
      .then(() => listen(event, handler))
      .then((fn) => {
        if (cancelled || disposed) {
          safeDispose(fn);
          return;
        }
        unlisten = fn;
        if (cancelled || disposed) release();
      })
      .catch(() => {});
    return remove;
  }

  function interval(fn, ms) {
    const id = setInterval(fn, ms);
    return add(() => clearInterval(id));
  }

  function timeout(fn, ms) {
    const id = setTimeout(fn, ms);
    return add(() => clearTimeout(id));
  }

  function scope() {
    const child = createDesktopLifecycle();
    add(() => child.dispose());
    return child;
  }

  function dispose() {
    if (disposed) return;
    disposed = true;
    for (const fn of disposers.splice(0).reverse()) safeDispose(fn);
  }

  return {
    add,
    on,
    subscribe,
    interval,
    timeout,
    scope,
    dispose,
    get disposed() {
      return disposed;
    },
    get size() {
      return disposers.length;
    },
  };
}
