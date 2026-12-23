/**
 * C29 · 备份与恢复对话框的纯状态控制器。
 *
 * 不持有 DOM，不调用原生：只仲裁「主菜单 → 候选摘要 → 确认」三步的状态与文案，
 * 并钉住两条判据：空白态也能进入恢复；确认必须展示固定影响文案，且票只能消费一次。
 */

/** 固定影响文案必须与服务端一致；界面逐字展示，不把内部回退说成一键撤销。 */
export const IMPACT_NOTICE =
  "替换全部本机已保存的编辑（含项目外编辑），不合并；备份之后的编辑不会出现在恢复结果中；不包含原片与私有素材本体；完成后应用退出，需重新打开。";

/**
 * 创建控制器。
 * @param {object} deps
 * @param {() => Promise<string|null>} deps.pickBackupPath 原生选择候选文件
 * @param {() => Promise<string|null>} deps.pickSavePath 原生选择备份保存位置
 * @param {(path:string)=>Promise<object>} deps.precheck 调用候选预检
 * @param {(path:string)=>Promise<object>} deps.create 调用创建备份（兼容注入）
 * @param {(ticket:string,digest:string)=>Promise<object>} deps.confirm 调用确认恢复
 * @param {()=>void} deps.onRestartRequired 恢复成功后触发退出
 */
export function createBackupController(deps) {
  let candidate = null;
  let phase = "menu"; // menu | summary | done

  function state() {
    return { phase, candidate: candidate ? { ...candidate } : null };
  }

  async function createBackup() {
    const path = await deps.pickSavePath();
    if (!path) return { ok: false, reason: "cancelled" };
    const summary = await deps.create(path);
    return { ok: true, summary };
  }

  async function beginRestore(pathOverride) {
    if (phase !== "menu") return { ok: false, reason: "phase" };
    const path = pathOverride || (await deps.pickBackupPath());
    if (!path) return { ok: false, reason: "cancelled" };
    const summary = await deps.precheck(path);
    if (!summary || !summary.ticket) return { ok: false, reason: "no_ticket" };
    candidate = {
      ticket: summary.ticket,
      digest: summary.digest,
      createdAt: summary.createdAt,
      projectCount: summary.projectCount,
      variantCount: summary.variantCount,
      notice: summary.impactNotice || IMPACT_NOTICE,
    };
    phase = "summary";
    return { ok: true, summary: candidate };
  }

  /** 确认只消费一次票：成功后立刻清票，重复调用被拒。 */
  async function confirmRestore() {
    if (phase !== "summary" || !candidate) return { ok: false, reason: "phase" };
    const ticket = candidate.ticket;
    const digest = candidate.digest;
    const result = await deps.confirm(ticket, digest);
    candidate = null;
    phase = "done";
    deps.onRestartRequired();
    return { ok: true, result };
  }

  function cancel() {
    candidate = null;
    phase = "menu";
    deps.cancel?.();
  }

  return { state, createBackup, beginRestore, confirmRestore, cancel };
}
