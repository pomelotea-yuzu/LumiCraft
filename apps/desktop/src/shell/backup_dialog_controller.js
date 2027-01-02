import { createBackupController, IMPACT_NOTICE } from "./backup_controller.js";

/** V4-02：正式备份与恢复入口展示启动受阻阶段、原因与涉及位置。 */
export function formatBackupBootStatus(st) {
  if (!st?.blocked) return "";
  const stageText = st.stage === "restore" ? "恢复裁决" : st.stage === "upgrade" ? "档库升级" : "数据目录";
  const reason = st.reason ? `，原因：${st.reason}` : "";
  const locations = Array.isArray(st.locations) && st.locations.length
    ? `；涉及位置：${st.locations.join("、")}`
    : "";
  return `启动检查未通过（${stageText}：${st.code}${reason}）${locations}。旧档库与恢复记录保持原样，本次未接库；可重试，或从已验证完整备份恢复。`;
}

export function bindBackupDialogs({ document, invoke, openTopLayer, closeTopLayer, status, adoptVariantReceipt, restoreBundleFromPath, reconcileBundleCreations }) {
  // ---- C29 备份与恢复对话框接线 ---------------------------------------------------
  const backupEls = {
    menu: document.getElementById("backup-dialog"),
    confirm: document.getElementById("backup-confirm-dialog"),
    note: document.getElementById("backup-note"),
    create: document.getElementById("backup-create"),
    restore: document.getElementById("backup-restore"),
    close: document.getElementById("backup-dialog-close"),
    meta: document.getElementById("backup-confirm-meta"),
    impact: document.getElementById("backup-confirm-impact"),
    confirmNote: document.getElementById("backup-confirm-note"),
    confirmCancel: document.getElementById("backup-confirm-cancel"),
    confirmApply: document.getElementById("backup-confirm-apply"),
    boot: document.getElementById("backup-boot"),
    bootStatus: document.getElementById("backup-boot-status"),
    bootRetry: document.getElementById("backup-boot-retry"),
    autoStatus: document.getElementById("auto-backup-status"),
    autoRetry: document.getElementById("auto-backup-retry"),
    autoList: document.getElementById("auto-backup-list"),
    autoNote: document.getElementById("auto-backup-note"),
  };

  const domAbort = new AbortController();
  const domSignal = domAbort.signal;
  const on = (target, event, fn, opts) => target?.addEventListener?.(event, fn, opts === undefined ? { signal: domSignal } : typeof opts === "boolean" ? { capture: opts, signal: domSignal } : { ...opts, signal: domSignal });

  async function restartAfterRestore() {
    // 恢复成功后档库位已切换、写入线程已停；必须退出应用，下次从新档库继续。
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

  const backupController = createBackupController({
    pickSavePath: async () => {
      // T11 真 GUI：预置路径绕过自动化不可达的原生面板；仍走同一 prod_backup_create。
      const hint = await invoke("prod_boot_hint").catch(() => ({}));
      if (hint?.c29BackupSave) return hint.c29BackupSave;
      const defaultName = await invoke("prod_backup_default_name").catch(() => ({}));
      const chosen = await invoke("plugin:dialog|save", {
        options: {
          title: "创建备份",
          defaultPath: defaultName?.name || "lumicraft-backup.lcbackup",
          filters: [{ name: "LumiCraft 备份", extensions: ["lcbackup"] }],
        },
      }).catch(() => null);
      return typeof chosen === "string" ? chosen : null;
    },
    pickBackupPath: async () => {
      const hint = await invoke("prod_boot_hint").catch(() => ({}));
      if (hint?.c29BackupOpen) return hint.c29BackupOpen;
      const chosen = await invoke("plugin:dialog|open", {
        options: {
          title: "选择备份文件",
          multiple: false,
          filters: [{ name: "LumiCraft 备份", extensions: ["lcbackup"] }],
        },
      }).catch(() => null);
      if (!chosen) return null;
      return Array.isArray(chosen) ? chosen[0] : chosen;
    },
    create: (path) => invoke("prod_backup_create", { path }),
    precheck: (path) => invoke("prod_backup_precheck", { path }),
    confirm: (ticket, digest) => invoke("prod_backup_confirm", { ticket, digest }),
    cancel: () => void invoke("prod_backup_cancel").catch(() => {}),
    onRestartRequired: () => void restartAfterRestore(),
  });

  async function refreshBackupBoot() {
    if (!backupEls.boot || !backupEls.bootStatus) return null;
    const st = await invoke("prod_boot_status").catch(() => null);
    const text = formatBackupBootStatus(st);
    backupEls.boot.hidden = !text;
    backupEls.bootStatus.textContent = text;
    return st;
  }
  on(backupEls.bootRetry, "click", async () => {
    const result = await invoke("prod_boot_retry").catch((error) => ({ blocked: true, code: String(error) }));
    await refreshBackupBoot();
    status(result?.blocked ? `启动检查仍未通过：${result.code}` : "启动检查已通过，可以重新打开照片或继续操作");
  });
  function backupMenuOpen() {
    backupEls.note.textContent = "";
    backupEls.menu.hidden = false;
    openTopLayer(backupEls.menu, backupEls.create, backupMenuClose);
    // V4-02：启动门槛受阻时在备份恢复入口显示原因与涉及位置，并可重新检查。
    void refreshBackupBoot();
    void refreshAutoBackup();
    Promise.resolve()
      .then(() => reconcileBundleCreations?.())
      .catch((error) => {
        backupEls.note.textContent = `发布回执核对失败：${error?.message || String(error)}；可稍后重新打开重试`;
      });
  }
  function formatTime(sec) {
    if (!Number.isFinite(sec)) return "时间未知";
    const date = new Date(sec * 1000);
    return Number.isNaN(date.getTime()) ? "时间未知" : date.toLocaleString();
  }
  async function refreshAutoBackup() {
    if (!backupEls.autoStatus) return;
    let st;
    try {
      st = await invoke("prod_auto_backup_status");
    } catch (error) {
      backupEls.autoStatus.textContent = `自动副本状态读取失败：${error?.message || String(error)}`;
      return;
    }
    const success = st?.lastSuccess;
    const failure = st?.lastFailure;
    const successLine = success
      ? `最近成功 ${formatTime(success.createdAt)} · ${success.kind === "bundle" ? "含受管素材的目录包" : "旧封装"} · ${success.path || success.fileName}`
      : "尚无已验证的自动副本";
    const failLine = failure ? `；最近尝试失败（${failure.stage || "未知阶段"}）：${failure.message || failure.code}` : "";
    const busyLine = st?.busy ? "；正在创建中" : "";
    backupEls.autoStatus.textContent = `${successLine}${failLine}${busyLine}`;
    if (backupEls.autoRetry) backupEls.autoRetry.disabled = Boolean(st?.busy);
    if (!backupEls.autoList) return;
    backupEls.autoList.replaceChildren();
    for (const entry of st?.entries || []) {
      const row = document.createElement("div");
      row.setAttribute("role", "listitem");
      const label = document.createElement("span");
      label.textContent = `${formatTime(entry.createdAt)} · ${entry.kind === "bundle" ? "目录包" : "旧备份"} · ${entry.path || entry.fileName} · ${entry.sizeBytes ?? "?"} 字节`;
      row.appendChild(label);
      const pick = document.createElement("button");
      pick.type = "button";
      pick.textContent = "选中恢复预检";
      on(pick, "click", async () => {
        if (backupEls.autoNote) backupEls.autoNote.textContent = "";
        backupMenuClose();
        try {
          if (entry.kind === "bundle") {
            await restoreBundleFromPath?.(entry.path || entry.fileName);
          } else {
            await openLegacyRestore(entry.path || entry.fileName);
          }
        } catch (error) {
          if (backupEls.autoNote) {
            backupEls.autoNote.textContent = `预检失败：${error?.message || String(error)}`;
          }
        }
      });
      row.appendChild(pick);
      backupEls.autoList.appendChild(row);
    }
  }
  on(backupEls.autoRetry, "click", async () => {
    if (backupEls.autoNote) backupEls.autoNote.textContent = "";
    try {
      const created = await invoke("prod_auto_backup_now");
      if (backupEls.autoNote) {
        backupEls.autoNote.textContent = created
          ? `自动副本已创建：${created.path || created.fileName}`
          : "当天已有验证通过的自动副本，或稍后重试";
      }
    } catch (error) {
      if (backupEls.autoNote) {
        backupEls.autoNote.textContent = `自动副本未成功：${error?.message || String(error)}；已保存编辑保持不变`;
      }
    }
    await refreshAutoBackup();
  });
  function backupMenuClose() {
    backupEls.menu.hidden = true;
    closeTopLayer(backupEls.menu);
  }
  function backupConfirmOpen(summary) {
    const date = new Date(summary.createdAt * 1000);
    backupEls.meta.textContent = `备份时间：${Number.isNaN(date.getTime()) ? "未知" : date.toLocaleString()} · 项目 ${summary.projectCount} 个 · 方案 ${summary.variantCount} 个`;
    backupEls.impact.textContent = summary.notice || IMPACT_NOTICE;
    backupEls.confirmNote.textContent = "";
    backupEls.confirm.hidden = false;
    openTopLayer(backupEls.confirm, backupEls.confirmCancel, () => backupEls.confirmCancel.click());
  }
  function backupConfirmClose() {
    backupEls.confirm.hidden = true;
    closeTopLayer(backupEls.confirm);
  }

  on(document.getElementById("backup-open"), "click", () => backupMenuOpen());
  // V4-21/任务1：存储页的备份入口走同一对话框。
  on(document.getElementById("storage-backup-open"), "click", () => backupMenuOpen());
  on(backupEls.close, "click", () => backupMenuClose());
  on(backupEls.create, "click", async () => {
    try {
      const r = await backupController.createBackup();
      if (r.ok) backupEls.note.textContent = `备份已创建：${r.summary?.path || "已保存"}`;
    } catch (error) {
      backupEls.note.textContent = error?.message || String(error);
    }
  });
  async function openLegacyRestore(pathOverride) {
    try {
      const r = await backupController.beginRestore(pathOverride);
      if (r.ok) {
        backupMenuClose();
        backupConfirmOpen(r.summary);
      }
    } catch (error) {
      backupEls.note.textContent = error?.message || String(error);
    }
  }
  on(backupEls.restore, "click", () => void openLegacyRestore());
  on(document.getElementById("backup-import-copy"), "click", () => void importEditCopy());
  async function importEditCopy() {
    try {
      const hint = await invoke("prod_boot_hint").catch(() => ({}));
      let chosen = hint?.lceditOpen;
      if (!chosen) {
        chosen = await invoke("plugin:dialog|open", {
          options: {
            title: "选择编辑副本",
            filters: [{ name: "LumiCraft 编辑副本", extensions: ["lcedit"] }],
          },
        }).catch(() => null);
      }
      if (!chosen) return;
      const path = Array.isArray(chosen) ? chosen[0] : chosen;
      const summary = await invoke("prod_edit_copy_inspect", { path });
      // 自动化走预置名称，普通用户用输入框；两者都进同一 prod_edit_copy_import。
      const presetName = hint?.lceditName;
      const name = presetName || document.defaultView.prompt("导入为新版本的名称", `副本 ${summary.sourceFileName}`);
      if (!name || !name.trim()) return;
      const result = await invoke("prod_edit_copy_import", { path, name: name.trim() });
      backupMenuClose();
      await adoptVariantReceipt();
      status(`已导入为新版本：${result.variant?.name || name}`);
    } catch (error) {
      backupEls.note.textContent = `${error?.message || error}：导入失败，来源保留`;
    }
  }
  on(backupEls.confirmCancel, "click", () => {
    backupController.cancel();
    backupConfirmClose();
  });
  on(backupEls.confirmApply, "click", async () => {
    backupEls.confirmApply.disabled = true;
    try {
      const r = await backupController.confirmRestore();
      if (!r.ok) backupEls.confirmNote.textContent = `无法恢复：${r.reason}`;
    } catch (error) {
      backupEls.confirmNote.textContent = error?.message || String(error);
      backupEls.confirmApply.disabled = false;
    }
  });
  return { dispose() { domAbort.abort(); backupConfirmClose(); backupMenuClose(); } };
}
