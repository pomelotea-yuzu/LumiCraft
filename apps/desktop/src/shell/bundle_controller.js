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

/** V4-02：当前本机库状态说明（未知不当作零）。 */
export function formatRestoreCurrentState(currentState) {
  if (!currentState) return "本机档库状态未知";
  if (currentState.kind === "absent") return "本机尚无档库：将首次恢复";
  if (currentState.kind === "present") {
    return `将替换本机档库（已保存位置：${currentState.position || "未知"}）`;
  }
  if (currentState.kind === "unreadable") {
    return `本机档库无法读取或比较（${currentState.reason || "原因未知"}）`;
  }
  return `本机档库状态：${currentState.kind}`;
}

function entryLabel(entry) {
  return entry?.variantName || entry?.variantId || entry?.contentSha256 || "未命名";
}

function tokenLabel(entry) {
  return entry?.revisionToken ? String(entry.revisionToken).slice(0, 8) : "无令牌";
}

/** V4-02：整库恢复编辑差异与替换影响摘要（逐项可见）。 */
export function formatRestoreImpact(impact) {
  const value = impact || {};
  const list = (name) => (Array.isArray(value[name]) ? value[name] : []);
  const backupOnly = list("backupOnly");
  const currentOnly = list("currentOnly");
  const changed = list("changed");
  const incomparable = list("incomparable");
  const sameCount = Number.isFinite(value.sameCount) ? value.sameCount : 0;
  const names = (entries) => entries.map(entryLabel).join("、");
  const lines = [];
  lines.push(`备份独有版本 ${backupOnly.length} 项${backupOnly.length ? `：${names(backupOnly)}` : ""}`);
  lines.push(`仅本机独有版本（恢复后移出）${currentOnly.length} 项${currentOnly.length ? `：${names(currentOnly)}` : ""}`);
  lines.push(`同内容已保存修订不同 ${changed.length} 项${changed.length
    ? `：${changed.map((item) => `${entryLabel(item.backup)}（备份修订 ${item.backup?.revision ?? "?"}·${tokenLabel(item.backup)} / 本机修订 ${item.current?.revision ?? "?"}·${tokenLabel(item.current)}）`).join("、")}`
    : ""}`);
  lines.push(`两边已保存修订一致 ${sameCount} 项`);
  if (incomparable.length) {
    const sideLabel = (side) => (side === "backup" ? "备份侧" : "本机侧");
    lines.push(`无法比较：${incomparable.map((range) => `${sideLabel(range.side)} ${range.count} 项（${range.reason}）`).join("；")}`);
  }
  return lines.join("\n");
}

/** V4-02：依赖核验汇总与缺件/损坏逐项明细（名称、来源提示、受影响项）。 */
export function formatRestoreDependencies(dependencies) {
  const list = Array.isArray(dependencies) ? dependencies : [];
  const count = (status) => list.filter((dep) => dep.status === status).length;
  const summary = `依赖核验：通过 ${count("verified")} 项 · 外部引用 ${count("external")} 项 · 缺件 ${count("missing")} 项 · 损坏 ${count("damaged")} 项`;
  const statusText = { missing: "缺件", damaged: "损坏", external: "外部引用", verified: "通过" };
  const lines = list
    .filter((dep) => dep.status === "missing" || dep.status === "damaged")
    .map((dep) => {
      const parts = [
        `${dep.name || dep.identity || "未命名依赖"}（${dep.kind || "依赖"}${dep.identity ? `：${dep.identity}` : ""}）`,
        statusText[dep.status] || dep.status,
      ];
      if (dep.sourceHint) parts.push(`来源提示：${dep.sourceHint}`);
      const affected = Array.isArray(dep.affected) ? dep.affected : [];
      if (affected.length) parts.push(`受影响：${affected.join("、")}`);
      return parts.join(" · ");
    });
  return { summary, lines };
}

/**
 * 创建控制器。
 * @param {object} deps
 * @param {() => Promise<object>} deps.inventory 生成依赖清单预览
 * @param {() => Promise<string|null>} deps.pickPublishDir 原生选择发布目录（尚不存在）
 * @param {(path:string, includeOriginals:boolean)=>Promise<object>} [deps.preflightCreate] 创建前单次预检
 * @param {(path:string, includeOriginals:boolean, prefs:object)=>Promise<object>} deps.publish 发布目录包
 * @param {() => Promise<string|null>} deps.pickBundleDir 原生选择候选目录包
 * @param {(path:string)=>Promise<object>} deps.precheck 目录包预检
 * @param {()=>Promise<void>} deps.cancel 取消候选
 * @param {(ticket:string,digest:string)=>Promise<object>} deps.confirm 确认整库恢复
 * @param {()=>void} deps.onRestartRequired 恢复成功后触发退出
 * @param {(prefs:object)=>Promise<object>} [deps.restorePreferences] 单独恢复偏好
 */
export function createBundleController(deps) {
  let phase = "menu"; // menu | creating | create-preflight | restore-summary | done
  let candidate = null;
  let inventory = null;
  let createPreflight = null;
  let lastSummary = null;

  /** 独立应用恢复预检中可用的偏好组（不触碰档库与队列）。 */
  async function applyPreferences(prefsDigest, groups) {
    if (!candidate?.ticket) throw new Error("no_ticket");
    return deps.applyPreferences(candidate.ticket, prefsDigest, groups);
  }

  function state() {
    return {
      phase,
      candidate: candidate ? { ...candidate } : null,
      inventory: inventory ? { ...inventory } : null,
      createPreflight: createPreflight ? { ...createPreflight } : null,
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

  /** V4-03：创建前单次预检，绑定本次快照、目标卷、空间估算与携带／缺件情况。 */
  async function prepareCreate(includeOriginals) {
    if (phase !== "menu") return { ok: false, reason: "phase" };
    createPreflight = null;
    const path = await deps.pickPublishDir();
    if (!path) return { ok: false, reason: "cancelled" };
    try {
      const preflight = deps.preflightCreate
        ? await deps.preflightCreate(path, Boolean(includeOriginals))
        : { targetParent: path, volume: { writable: true, nameFree: true }, spaceVerdict: "unknown" };
      if (preflight?.volume && !preflight.volume.nameFree) {
        return { ok: false, reason: "target_occupied", preflight };
      }
      if (preflight?.volume && !preflight.volume.writable) {
        return { ok: false, reason: "target_not_writable", preflight };
      }
      if (preflight?.spaceVerdict === "insufficient") {
        return { ok: false, reason: "space_insufficient", preflight };
      }
      createPreflight = { path, includeOriginals: Boolean(includeOriginals), preflight };
      phase = "create-preflight";
      return { ok: true, preflight: createPreflight };
    } catch (error) {
      return { ok: false, reason: error?.stableCode || error?.message || "preflight_failed" };
    }
  }

  /** V4-03：确认预检后发布；失败保留预检，可换位置或重试。 */
  async function confirmCreate(preferences) {
    if (phase !== "create-preflight" || !createPreflight) return { ok: false, reason: "phase" };
    const { path, includeOriginals } = createPreflight;
    phase = "creating";
    try {
      const summary = await deps.publish(path, includeOriginals, preferences ?? {});
      createPreflight = null;
      phase = "menu";
      return { ok: true, summary };
    } catch (error) {
      phase = "create-preflight";
      return { ok: false, reason: error?.stableCode || error?.message || "publish_failed" };
    }
  }

  function cancelCreate() {
    createPreflight = null;
    if (phase === "create-preflight" || phase === "creating") phase = "menu";
    deps.cancel?.();
  }

  /** 恢复预检：先展示覆盖范围与影响，拿到一次性票。可指定已有副本路径。 */
  async function beginRestore(pathOverride) {
    if (phase !== "menu") return { ok: false, reason: "phase" };
    const path = pathOverride || (await deps.pickBundleDir());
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
      currentState: summary.currentState ?? null,
      impact: summary.impact ?? { backupOnly: [], currentOnly: [], changed: [], sameCount: 0, incomparable: [] },
      dependencies: Array.isArray(summary.dependencies) ? summary.dependencies : [],
      notice: summary.impactNotice,
      preferencesStatus: summary.preferencesStatus ?? null,
    };
    lastSummary = candidate;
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
    createPreflight = null;
    phase = "menu";
    deps.cancel?.();
  }

  return {
    state,
    previewInventory,
    publish,
    prepareCreate,
    confirmCreate,
    cancelCreate,
    applyPreferences,
    get lastSummary() { return lastSummary; },
    beginRestore,
    confirmRestore,
    restorePreferences,
    migrationStatus,
    confirmMigration,
    cancel,
  };
}
