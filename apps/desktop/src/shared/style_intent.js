// V3-09 · 两类风格试套（参数预设 / LUT）共用的单调意图序列。
// 审阅意见 2：两控制器各自递增意图却共用服务端水位，会出现较新操作被拒、
// 旧候选仍在成像但界面无法取消。这里把分配收敛到一个共享对象，先分配再派发。
// 纯逻辑、无 DOM/IPC 副作用，供 node:test 直接验证。

/** 创建一个共享意图序列；所有试套入口在发请求前调用 next() 取号。 */
export function createSharedIntent() {
  let high = 0;
  return {
    /** 下一个严格递增的意图号。 */
    next() {
      high = (Number(high) || 0) + 1;
      return high;
    },
    /** 当前已分配的水位（用于本地守卫，不回退）。 */
    get current() {
      return high;
    },
    /** 某意图是否仍是最新（迟到回执据此丢弃，不覆盖新候选）。 */
    isCurrent(intent) {
      return Number(intent) === high;
    },
  };
}

/**
 * 强度解析：0 是有效的显式值，不能被 `Number(v) || 100` 改写成 100。
 * 只有真正无法解析（空、非数字、NaN）才回退默认值。
 */
export function parseStrength(raw, fallback = 100) {
  if (raw === 0 || raw === "0" || raw === 0.0) return 0;
  if (raw === "" || raw === null || raw === undefined) return fallback;
  const value = Number(raw);
  if (!Number.isFinite(value)) return fallback;
  return Math.min(100, Math.max(0, Math.round(value)));
}

/**
 * 两类试套的回执归属守卫：激活、编辑上下文、修订必须全部匹配当前读取的上下文，
 * 且意图仍是共享序列的最新值，回执才被接纳。
 */
export function ownsSharedTrial(shared, ticket, readContext) {
  if (!ticket) return false;
  if (!shared.isCurrent(ticket.intent)) return false;
  const context = readContext();
  return (
    ticket.activation === context.activationId &&
    ticket.editContext === context.editContext &&
    ticket.baseRevision === context.revision
  );
}
