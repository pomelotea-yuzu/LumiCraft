// V4-01/3.1 · 右栏实例作用域与重建代次协调（纯逻辑，可单测）。
// 右栏的窗口监听、定时器、观察器和订阅由实例作用域持有；候选在接纳前只使用
// 本地状态与资源，确认激活、照片身份和代次后再整体切换，最后释放原实例。

/** 一个右栏实例拥有的全部可释放资源。dispose 幂等，逆序释放避免互相依赖。 */
export function createPanelScope() {
  const disposers = [];
  let disposed = false;
  return {
    add(fn) {
      if (typeof fn !== "function") return;
      if (disposed) {
        fn();
        return;
      }
      disposers.push(fn);
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      for (const fn of disposers.reverse()) {
        try {
          fn();
        } catch {
          // 单个资源释放失败不阻断其余资源
        }
      }
      disposers.length = 0;
    },
    get disposed() { return disposed; },
    get size() { return disposers.length; },
  };
}

function sameIdentity(a, b) {
  return Boolean(a) && Boolean(b) && a.activation === b.activation && a.sourceId === b.sourceId;
}

/** 协调多次右栏重建，保证过期候选只清理自身、失败按激活保留或停用旧栏。 */
export function createPanelRebuild() {
  let generation = 0;
  let active = null;

  return {
    begin(identity) {
      return { generation: ++generation, identity: { ...identity }, scope: createPanelScope() };
    },
    isCurrent(candidate, identity = candidate?.identity) {
      return Boolean(candidate)
        && !candidate.scope.disposed
        && candidate.generation === generation
        && sameIdentity(candidate.identity, identity);
    },
    /** 接纳前确认照片身份、激活与代次；先切换并挂载，再释放原实例。 */
    commit(candidate, { mount, identity = candidate?.identity } = {}) {
      if (!this.isCurrent(candidate, identity)) {
        candidate?.scope.dispose();
        return false;
      }
      const previous = active;
      active = candidate;
      try {
        mount?.();
      } catch (error) {
        active = previous;
        candidate.scope.dispose();
        throw error;
      }
      previous?.scope.dispose();
      return true;
    },
    /** 过期候选成功或失败都只释放自身。 */
    discard(candidate) {
      candidate?.scope.dispose();
    },
    /** 过期候选只释放自身；当前重建失败时同一激活保留仍有效面板，已换片则停用旧栏并隐藏。 */
    fail(candidate, { identity, hide } = {}) {
      const current = this.isCurrent(candidate, identity);
      candidate?.scope.dispose();
      if (!current) return "stale";
      if (active && sameIdentity(active.identity, identity)) return "keep";
      active?.scope.dispose();
      active = null;
      hide?.();
      return "hide";
    },
    /** 关闭照片或移除右栏的可重复清理路径。 */
    close() {
      const previous = active;
      active = null;
      previous?.scope.dispose();
    },
    get active() { return active; },
    get generation() { return generation; },
  };
}
