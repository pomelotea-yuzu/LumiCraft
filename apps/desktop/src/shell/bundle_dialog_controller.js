// V3-26 · 完整备份对话框接线：把纯控制器接到 DOM 与原生面板。
import {
  createBundleController,
  formatRestoreCurrentState,
  formatRestoreDependencies,
  formatRestoreImpact,
} from "./bundle_controller.js";

export function bindBundleDialogs({ document, invoke, openTopLayer, closeTopLayer, status, openTaskMigration }) {
  const els = {
    create: document.getElementById("bundle-create"),
    restore: document.getElementById("bundle-restore"),
    inventory: document.getElementById("bundle-inventory"),
    inventoryDialog: document.getElementById("bundle-inventory-dialog"),
    inventoryMeta: document.getElementById("bundle-inventory-meta"),
    inventoryClose: document.getElementById("bundle-inventory-close"),
    note: document.getElementById("bundle-note"),
    confirm: document.getElementById("bundle-confirm-dialog"),
    confirmMeta: document.getElementById("bundle-confirm-meta"),
    confirmState: document.getElementById("bundle-confirm-state"),
    confirmImpact: document.getElementById("bundle-confirm-impact"),
    confirmDiff: document.getElementById("bundle-confirm-diff"),
    confirmDependencies: document.getElementById("bundle-confirm-dependencies"),
    confirmChecks: document.getElementById("bundle-confirm-checks"),
    confirmNote: document.getElementById("bundle-confirm-note"),
    confirmPrefs: document.getElementById("bundle-confirm-prefs"),
    confirmPrefsGroups: document.getElementById("bundle-confirm-prefs-groups"),
    confirmPrefsApply: document.getElementById("bundle-confirm-prefs-apply"),
    confirmCancel: document.getElementById("bundle-confirm-cancel"),
    confirmApply: document.getElementById("bundle-confirm-apply"),
    migrationCheck: document.getElementById("bundle-migration-check"),
    migrationList: document.getElementById("bundle-migration-list"),
    migrationNote: document.getElementById("bundle-migration-note"),
    createPreflightDialog: document.getElementById("bundle-create-preflight-dialog"),
    createPreflightMeta: document.getElementById("bundle-create-preflight-meta"),
    createPreflightNote: document.getElementById("bundle-create-preflight-note"),
    createPreflightBack: document.getElementById("bundle-create-preflight-back"),
    createPreflightApply: document.getElementById("bundle-create-preflight-apply"),
  };
  const domAbort = new AbortController();
  const domSignal = domAbort.signal;
  const on = (target, event, fn, opts) => target?.addEventListener?.(event, fn, opts === undefined ? { signal: domSignal } : typeof opts === "boolean" ? { capture: opts, signal: domSignal } : { ...opts, signal: domSignal });
  if (!els.create || !els.restore) {
    return {
      restoreFromPath: async () => null,
      reconcileCreations: async () => [],
      dispose() { domAbort.abort(); },
    };
  }

  async function restartAfterRestore() {
    try {
      const begin = await invoke("prod_exit_begin", { kind: "app" });
      const generation = begin?.generation;
      if (!generation) return;
      const verdict = await invoke("prod_exit_final", { generation, finalClose: true });
      if (verdict?.status === "finalizing") await invoke("prod_exit_perform", { generation });
    } catch {
      status("恢复已完成，请手动退出并重新打开应用");
    }
  }

  const controller = createBundleController({
    inventory: () => invoke("prod_bundle_inventory"),
    pickPublishDir: async () => {
      const hint = await invoke("prod_boot_hint").catch(() => ({}));
      if (hint?.v326BundlePublish) return hint.v326BundlePublish;
      const defaultName = await invoke("prod_bundle_default_name").catch(() => ({}));
      const chosen = await invoke("plugin:dialog|save", {
        options: {
          title: "创建完整备份（目录包）",
          defaultPath: defaultName?.name || "lumicraft-full-backup",
        },
      }).catch(() => null);
      return typeof chosen === "string" ? chosen : null;
    },
    preflightCreate: (path, includeOriginals) =>
      invoke("prod_bundle_create_preflight", { path, includeOriginals }),
    publish: (path, includeOriginals, preferences) => {
      const groups = Array.isArray(preferences?.__groups) ? preferences.__groups : [];
      if (groups.length > 0) {
        return invoke("prod_bundle_publish_with_groups", { path, includeOriginals, groups });
      }
      return invoke("prod_bundle_publish", { path, includeOriginals, preferences });
    },
    pickBundleDir: async () => {
      const hint = await invoke("prod_boot_hint").catch(() => ({}));
      if (hint?.v326BundleOpen) return hint.v326BundleOpen;
      const chosen = await invoke("plugin:dialog|open", {
        options: { title: "选择完整备份目录包", directory: true, multiple: false },
      }).catch(() => null);
      if (!chosen) return null;
      return Array.isArray(chosen) ? chosen[0] : chosen;
    },
    precheck: (path) => invoke("prod_bundle_precheck", { path }),
    applyPreferences: (ticket, prefsDigest, groups) =>
      invoke("prod_bundle_preferences_apply", { ticket, prefsDigest, groups }),
    cancelPreferences: (ticket) => invoke("prod_bundle_preferences_cancel", { ticket }),
    pickOriginalsDir: async () => {
      const hint = await invoke("prod_boot_hint").catch(() => ({}));
      if (hint?.v326OriginalsDir) return hint.v326OriginalsDir;
      const chosen = await invoke("plugin:dialog|open", {
        options: { title: "选择恢复原片的目标目录", directory: true, multiple: false },
      }).catch(() => null);
      if (!chosen) return null;
      return Array.isArray(chosen) ? chosen[0] : chosen;
    },
    confirm: (ticket, digest, originalsDir) =>
      invoke("prod_bundle_confirm", { ticket, digest, originalsDir: originalsDir || null }),
    migrationStatus: () => invoke("prod_bundle_migration_status"),
    confirmMigration: (queueKind, batchId, targetDir) =>
      invoke("prod_bundle_migration_confirm", { queueKind, batchId, targetDir }),
    cancel: () => void invoke("prod_bundle_cancel").catch(() => {}),
    onRestartRequired: () => void restartAfterRestore(),
  });

  on(els.inventory, "click", async () => {
    els.note.textContent = "";
    els.inventoryMeta.textContent = "正在读取档库快照…";
    els.inventoryDialog.hidden = false;
    openTopLayer(els.inventoryDialog, els.inventoryClose, () => els.inventoryClose.click());
    try {
      const r = await controller.previewInventory();
      if (!r.ok) {
        els.inventoryMeta.textContent = "读取失败";
        return;
      }
      const kinds = Object.entries(r.inventory.byKind || {})
        .map(([kind, count]) => `${kind} ${count}`)
        .join(" · ");
      els.inventoryMeta.textContent = `共 ${r.inventory.dependencyCount} 项依赖${kinds ? `：${kinds}` : ""}。原片默认只保留引用，可在创建时勾选携带。`;
    } catch (error) {
      els.inventoryMeta.textContent = error?.message || String(error);
    }
  });
  on(els.inventoryClose, "click", () => {
    els.inventoryDialog.hidden = true;
    closeTopLayer(els.inventoryDialog);
  });

  function formatBytes(value) {
    if (!Number.isFinite(value)) return "未知";
    if (value < 1024 * 1024) return `${Math.round(value / 1024)} KB`;
    return `${(value / (1024 * 1024)).toFixed(1)} MB`;
  }
  function closeCreatePreflight() {
    if (!els.createPreflightDialog) return;
    els.createPreflightDialog.hidden = true;
    closeTopLayer(els.createPreflightDialog);
  }
  on(els.create, "click", async () => {
    els.note.textContent = "";
    // V3-27：用显式勾选代替原生 confirm，界面明确可选且可自动化核对。
    const carry = Boolean(document.getElementById("bundle-carry-originals")?.checked);
    let r;
    try {
      r = await controller.prepareCreate(carry);
    } catch (error) {
      els.note.textContent = `创建预检失败：${error?.message || String(error)}`;
      return;
    }
    if (!r.ok) {
      els.note.textContent = {
        cancelled: "已取消",
        target_occupied: "目标名称已被占用，请换位置或改名",
        target_not_writable: "目标目录不可写，请换可写卷或位置",
        space_insufficient: "目标卷空间不足，保留已有编辑与备份，可换位置",
      }[r.reason] || `创建预检失败：${r.reason}`;
      return;
    }
    const p = r.preflight.preflight || {};
    const vol = p.volume || {};
    if (els.createPreflightMeta) {
      els.createPreflightMeta.textContent = `目标：${p.finalName || r.preflight.path}（父目录 ${p.targetParent || vol.parent || "未知"}；卷 ${vol.dev ?? "未知"}） · 估算 ${formatBytes(p.estimatedBytes)} · 可用 ${formatBytes(vol.availableBytes)} · 空间 ${p.spaceVerdict === "ok" ? "充足" : p.spaceVerdict === "insufficient" ? "不足" : "无法可靠估算"}`;
    }
    if (els.createPreflightNote) {
      els.createPreflightNote.textContent = `将携带 ${p.carriedCount ?? 0} 项、仅引用 ${p.externalCount ?? 0} 项、缺件 ${p.missingCount ?? 0} 项；原片${p.includeOriginals ? "随包携带" : "仅保留引用"}。确认后在同一卷暂存、校验并无覆盖发布。`;
    }
    els.createPreflightDialog.hidden = false;
    openTopLayer(els.createPreflightDialog, els.createPreflightBack, () => els.createPreflightBack.click());
  });
  on(els.createPreflightBack, "click", () => {
    controller.cancelCreate();
    closeCreatePreflight();
  });
  on(els.createPreflightApply, "click", async () => {
    els.createPreflightApply.disabled = true;
    if (els.createPreflightNote) els.createPreflightNote.textContent = "正在写入并校验…";
    try {
      const selectedGroups = Array.from(
        document.querySelectorAll("#bundle-pref-groups input[data-pref-group]:checked") || [],
      ).map((input) => input.getAttribute("data-pref-group")).filter(Boolean);
      const r = await controller.confirmCreate({ __groups: selectedGroups });
      closeCreatePreflight();
      if (!r.ok) {
        els.note.textContent = r.reason === "cancelled" ? "已取消" : `创建失败：${r.reason}；可换位置或重试`;
        return;
      }
      els.note.textContent = `完整备份已创建：载荷 ${r.summary.payloadCount} 项，外部引用 ${r.summary.externalCount} 项，缺件 ${r.summary.missingCount} 项。`;
    } catch (error) {
      els.note.textContent = `创建失败：${error?.message || String(error)}`;
      closeCreatePreflight();
    } finally {
      els.createPreflightApply.disabled = false;
    }
  });

  async function openRestore(pathOverride) {
    els.note.textContent = "";
    let r;
    try {
      r = await controller.beginRestore(pathOverride);
    } catch (error) {
      els.note.textContent = `预检失败：${error?.message || String(error)}；可稍后重试`;
      return { ok: false, reason: error?.message || String(error) };
    }
    if (!r.ok) {
      els.note.textContent = r.reason === "cancelled" ? "已取消" : `预检失败：${r.reason}`;
      return;
    }
    const date = new Date(r.summary.createdAt * 1000);
    const unknown = "未知（摘要未提供）";
    const countText = (value) => (Number.isFinite(value) ? String(value) : unknown);
    els.confirmMeta.textContent = `备份时间：${Number.isNaN(date.getTime()) ? "未知" : date.toLocaleString()} · 来源 ${countText(r.summary.sourceCount)}（含无编辑来源） · 编辑版本 ${countText(r.summary.variantCount)} · 项目 ${countText(r.summary.projectCount)} · 档库版本 ${countText(r.summary.dbVersion)}`;
    if (els.confirmState) {
      els.confirmState.textContent = `替换影响：${formatRestoreCurrentState(r.summary.currentState)}`;
    }
    els.confirmImpact.textContent = r.summary.notice;
    if (els.confirmDiff) {
      els.confirmDiff.textContent = formatRestoreImpact(r.summary.impact);
    }
    const deps = formatRestoreDependencies(r.summary.dependencies);
    if (els.confirmDependencies) {
      els.confirmDependencies.textContent = [deps.summary, ...deps.lines].join("\n");
    }
    const attention = r.summary.checks.filter((c) => c.kind === "missing" || c.kind === "damaged");
    els.confirmChecks.textContent = attention.length
      ? `需留意 ${attention.length} 项缺件或损坏，恢复后仍可按身份重连。`
      : "依赖核验通过，缺件可在恢复后重连。";
    els.confirmNote.textContent = "";
    renderRestorePreferences(r.summary);
    els.confirm.hidden = false;
    openTopLayer(els.confirm, els.confirmCancel, () => els.confirmCancel.click());
  }
  function renderRestorePreferences(summary) {
    const prefs = summary.preferencesStatus;
    if (!els.confirmPrefs || !prefs) return;
    const labels = {
      unavailable: "此备份未携带可迁移偏好",
      ready: "偏好可独立应用",
      empty: "偏好文件为空集合（显式空值）",
      damaged: "偏好字节受损，整库仍可按档库结果恢复",
      unsupported_version: "偏好版本暂不支持，整库仍可按档库结果恢复",
    };
    const lines = [labels[prefs.status] || prefs.status];
    if (prefs.digest) lines.push(`摘要 ${prefs.digest.slice(0, 16)}…`);
    if (prefs.groups?.length) lines.push(`可应用组：${prefs.groups.join("、")}`);
    if (prefs.targetReset?.length) lines.push(`目标机待重设：${prefs.targetReset.join("、")}`);
    els.confirmPrefs.textContent = lines.join(" · ");
    if (els.confirmPrefsGroups) {
      els.confirmPrefsGroups.replaceChildren();
      for (const group of prefs.groups || []) {
        const label = document.createElement("label");
        label.className = "settings-check";
        const input = document.createElement("input");
        input.type = "checkbox";
        input.dataset.prefGroup = group;
        input.checked = true;
        label.append(input, document.createTextNode(group));
        els.confirmPrefsGroups.append(label);
      }
    }
    if (els.confirmPrefsApply) {
      els.confirmPrefsApply.disabled = prefs.status !== "ready";
    }
  }
  on(els.confirmPrefsApply, "click", async () => {
    const prefs = controller.lastSummary?.preferencesStatus;
    if (!prefs || !els.confirmPrefsApply) return;
    const groups = Array.from(
      els.confirmPrefsGroups?.querySelectorAll("input[data-pref-group]:checked") || [],
    ).map((input) => input.dataset.prefGroup).filter(Boolean);
    els.confirmPrefsApply.disabled = true;
    try {
      await controller.applyPreferences(prefs.digest, groups);
      if (els.confirmNote) els.confirmNote.textContent = "已应用所选偏好；原有编辑、队列与外部服务开关保持不变。";
    } catch (error) {
      if (els.confirmNote) els.confirmNote.textContent = `偏好应用失败，可重试：${error?.message || String(error)}`;
    } finally {
      els.confirmPrefsApply.disabled = false;
    }
  });
  on(els.restore, "click", () => void openRestore());

  on(els.confirmCancel, "click", () => {
    controller.cancel();
    els.confirm.hidden = true;
    closeTopLayer(els.confirm);
  });
  on(els.confirmApply, "click", async () => {
    els.confirmApply.disabled = true;
    try {
      const r = await controller.confirmRestore();
      if (!r.ok) {
        els.confirmNote.textContent =
          r.reason === "cancelled_originals" ? "已取消：未选择恢复原片目录" : `无法恢复：${r.reason}`;
        els.confirmApply.disabled = false;
      }
    } catch (error) {
      els.confirmNote.textContent = error?.message || String(error);
      els.confirmApply.disabled = false;
    }
  });

  // V3-27：恢复后的冻结队列迁移：显示持久暂停与逐行核对结果，确认新目标后续跑。
  const classText = {
    sourceCompleted: "已完成（源档）",
    verifiedPublished: "已核实发布（补结算为已完成）",
    needsReconcile: "待核对",
    resumable: "可续跑",
    missingDependency: "缺件",
  };
  async function pickMigrationDir() {
    const hint = await invoke("prod_boot_hint").catch(() => ({}));
    if (hint?.v326MigrationDir) return hint.v326MigrationDir;
    const chosen = await invoke("plugin:dialog|open", {
      options: { title: "选择续跑的新输出目录", directory: true, multiple: false },
    }).catch(() => null);
    if (!chosen) return null;
    return Array.isArray(chosen) ? chosen[0] : chosen;
  }
  async function renderMigration(status) {
    if (!els.migrationList) return;
    els.migrationList.replaceChildren();
    const state = status?.ok ? status.state : null;
    if (!state || !Array.isArray(state.batches) || state.batches.length === 0) {
      const empty = document.createElement("div");
      empty.textContent = "（没有待核对的恢复队列）";
      els.migrationList.appendChild(empty);
      return;
    }
    for (const batch of state.batches) {
      const box = document.createElement("div");
      box.setAttribute("role", "listitem");
      const head = document.createElement("div");
      head.textContent = `${batch.queueKind === "photo" ? "照片队列" : "排版出片"} ${batch.batchId} · ${batch.paused ? "已暂停" : "已确认"}${batch.targetDir ? ` → ${batch.targetDir}` : ""}`;
      box.appendChild(head);
      for (const row of batch.rows || []) {
        const line = document.createElement("div");
        line.textContent = `  ${row.ordinal}. ${row.rowId} · ${classText[row.class] || row.class}${row.reason ? `（${row.reason}）` : ""}`;
        box.appendChild(line);
      }
      if (batch.paused) {
        const ops = document.createElement("div");
        const confirm = document.createElement("button");
        confirm.type = "button";
        confirm.textContent = "确认新目标并继续…";
        confirm.title = "补结算已核实发布的行，按新尝试身份续跑可续行；待核对行保持不动";
        on(confirm, "click", async () => {
          const dir = await pickMigrationDir();
          if (!dir) {
            if (els.migrationNote) els.migrationNote.textContent = "已取消：未选择输出目录";
            return;
          }
          const result = await controller.confirmMigration(batch.queueKind, batch.batchId, dir);
          if (!result.ok) {
            if (els.migrationNote) els.migrationNote.textContent = `确认失败：${result.reason}`;
            return;
          }
          const r = result.result;
          if (els.migrationNote) {
            els.migrationNote.textContent = `目标 ${r.targetDir}：补结算 ${r.settled?.length ?? 0} 行，续跑 ${r.continued?.length ?? 0} 行，待核对 ${r.attention?.length ?? 0} 行${r.failed?.length ? `，失败 ${r.failed.length} 行（${r.failed[0][1]}）` : ""}`;
          }
          await loadMigration();
        });
        ops.appendChild(confirm);
        box.appendChild(ops);
      }
      els.migrationList.appendChild(box);
    }
  }
  async function loadMigration() {
    const status = await controller.migrationStatus();
    if (!status.ok) {
      if (els.migrationNote) els.migrationNote.textContent = `读取迁移队列失败：${status.reason}`;
      return;
    }
    await renderMigration(status);
  }
  on(els.migrationCheck, "click", async () => {
    if (openTaskMigration) {
      if (els.migrationNote) els.migrationNote.textContent = "恢复后的队列已在「任务」面板中展示。";
      openTaskMigration();
      return;
    }
    if (els.migrationNote) els.migrationNote.textContent = "";
    await loadMigration();
  });
  return {
    dispose() {
      domAbort.abort();
      closeCreatePreflight();
      if (els.confirm) els.confirm.hidden = true;
      if (els.inventoryDialog) els.inventoryDialog.hidden = true;
    },
    restoreFromPath: (path) => openRestore(path),
    reconcileCreations: async () => {
      const records = await invoke("prod_bundle_reconcile_creations");
      const published = (records || []).filter((r) => r.status === "published");
      const pending = (records || []).filter((r) => r.status === "pending");
      if (published.length && els.note) {
        els.note.textContent = `已补记 ${published.length} 份完整包发布回执；待核对 ${pending.length} 份${pending[0]?.reason ? `（${pending[0].reason}）` : ""}。`;
      }
      return records;
    },
  };
}
