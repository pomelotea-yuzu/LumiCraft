/**
 * V3-26 · 完整备份目录包对话框的纯状态控制器。
 *
 * 不持有 DOM、不调用原生：仲裁「主菜单 → 清单预览 → 发布」与「恢复预检 → 一次性确认」，
 * 并钉住三条判据：确认必须展示固定影响文案；恢复票只消费一次；偏好恢复失败可单独重试，
 * 不影响其余恢复结果。
 */

/** 固定影响文案必须与服务端一致，界面逐字展示。 */
export const BUNDLE_IMPACT_NOTICE =
  "整库替换全部本机已保存的编辑（含项目外编辑），不合并；备份之后的编辑和仅存在于本机的作品与素材会从恢复结果中移出；完成后应用退出，需重新打开。携带的原片放到你指定的 Finder 目录，未携带的依赖按身份重连。";

/**
 * 创建控制器。
 * @param {object} deps
 * @param {() => Promise<object>} deps.inventory 生成依赖清单预览
 * @param {() => Promise<string|null>} deps.pickPublishDir 原生选择发布目录（尚不存在）
 * @param {(path:string, includeOriginals:boolean, prefs:object)=>Promise<object>} deps.publish 发布目录包
 * @param {() => Promise<string|null>} deps.pickBundleDir 原生选择候选目录包
 * @param {(path:string)=>Promise<object>} deps.precheck 目录包预检
 * @param {()=>Promise<void>} deps.cancel 取消候选
 * @param {(ticket:string,digest:string)=>Promise<object>} deps.confirm 确认整库恢复
 * @param {()=>void} deps.onRestartRequired 恢复成功后触发退出
 * @param {(prefs:object)=>Promise<object>} [deps.restorePreferences] 单独恢复偏好
 */
export function createBundleController(deps) {
  let phase = "menu"; // menu | creating | restore-summary | done
  let candidate = null;
  let inventory = null;

  function state() {
    return {
      phase,
      candidate: candidate ? { ...candidate } : null,
      inventory: inventory ? { ...inventory } : null,
    };
  }

  /** 创建前先看清单预览，确认携带哪些编辑与素材。 */
  async function previewInventory() {
    inventory = await deps.inventory();
    return { ok: true, inventory: { ...inventory } };
  }

  /** 发布完整备份：原生选目录，按需携带原片与偏好。 */
  async function publish(includeOriginals, preferences) {
    if (phase !== "menu") return { ok: false, reason: "phase" };
    phase = "creating";
    const path = await deps.pickPublishDir();
    if (!path) {
      phase = "menu";
      return { ok: false, reason: "cancelled" };
    }
    try {
      const summary = await deps.publish(path, Boolean(includeOriginals), preferences ?? {});
      phase = "menu";
      return { ok: true, summary };
    } catch (error) {
      phase = "menu";
      return { ok: false, reason: error?.stableCode || error?.message || "publish_failed" };
    }
  }

  /** 恢复预检：先展示覆盖范围与影响，拿到一次性票。 */
  async function beginRestore() {
    if (phase !== "menu") return { ok: false, reason: "phase" };
    const path = await deps.pickBundleDir();
    if (!path) return { ok: false, reason: "cancelled" };
    const summary = await deps.precheck(path);
    if (!summary || !summary.ticket) return { ok: false, reason: "no_ticket" };
    if (!summary.impactNotice) return { ok: false, reason: "no_notice" };
    const checks = Array.isArray(summary.checks) ? summary.checks : [];
    candidate = {
      ticket: summary.ticket,
      digest: summary.snapshotDigest,
      createdAt: summary.createdAt,
      dbVersion: summary.dbVersion,
      variantCount: summary.variantCount,
      projectCount: summary.projectCount,
      sourceCount: summary.sourceCount,
      checks,
      // 携带原片时确认前需选定恢复原片的 Finder 目录。
      hasOriginals: checks.some(
        (c) => c.kind === "verified" && typeof c.detail?.path === "string" && c.detail.path.startsWith("payload/original-"),
      ),
      hasPreferences: Boolean(summary.hasPreferences),
      notice: summary.impactNotice,
    };
    phase = "restore-summary";
    return { ok: true, summary: candidate };
  }

  /** 确认只消费一次票：成功后立刻清票。携带原片时先选定恢复原片的目标目录。 */
  async function confirmRestore() {
    if (phase !== "restore-summary" || !candidate) return { ok: false, reason: "phase" };
    const { ticket, digest, hasOriginals } = candidate;
    let originalsDir = null;
    if (hasOriginals) {
      originalsDir = await deps.pickOriginalsDir?.();
      if (!originalsDir) return { ok: false, reason: "cancelled_originals" };
    }
    const result = await deps.confirm(ticket, digest, originalsDir);
    candidate = null;
    phase = "done";
    deps.onRestartRequired();
    return { ok: true, result };
  }

  /** V3-27：读取恢复后的迁移暂停状态（逐批逐行核对结果）。 */
  async function migrationStatus() {
    if (!deps.migrationStatus) return { ok: false, reason: "unsupported" };
    try {
      return { ok: true, state: await deps.migrationStatus() };
    } catch (error) {
      return { ok: false, reason: error?.stableCode || error?.message || "migration_failed" };
    }
  }

  /** V3-27：确认迁移队列的新输出目标并续跑可续行。 */
  async function confirmMigration(queueKind, batchId, targetDir) {
    if (!deps.confirmMigration) return { ok: false, reason: "unsupported" };
    try {
      return { ok: true, result: await deps.confirmMigration(queueKind, batchId, targetDir) };
    } catch (error) {
      return { ok: false, reason: error?.stableCode || error?.message || "migration_confirm_failed" };
    }
  }

  /** 偏好恢复失败可单独重试，不影响整库恢复结果。 */
  async function restorePreferences(preferences) {
    if (!deps.restorePreferences) return { ok: false, reason: "unsupported" };
    try {
      const result = await deps.restorePreferences(preferences ?? {});
      return { ok: true, result };
    } catch (error) {
      return { ok: false, reason: error?.stableCode || error?.message || "prefs_failed" };
    }
  }

  function cancel() {
    candidate = null;
    phase = "menu";
    deps.cancel?.();
  }

  return {
    state,
    previewInventory,
    publish,
    beginRestore,
    confirmRestore,
    restorePreferences,
    migrationStatus,
    confirmMigration,
    cancel,
  };
}
