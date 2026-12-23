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

export function bindBackupDialogs({ document, invoke, openTopLayer, closeTopLayer, status, adoptVariantReceipt }) {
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
  };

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
  backupEls.bootRetry?.addEventListener("click", async () => {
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
  }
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

  document.getElementById("backup-open")?.addEventListener("click", () => backupMenuOpen());
  document.getElementById("blank-backup-open")?.addEventListener("click", () => backupMenuOpen());
  backupEls.close?.addEventListener("click", () => backupMenuClose());
  backupEls.create?.addEventListener("click", async () => {
    try {
      const r = await backupController.createBackup();
      if (r.ok) backupEls.note.textContent = `备份已创建：${r.summary?.path || "已保存"}`;
    } catch (error) {
      backupEls.note.textContent = error?.message || String(error);
    }
  });
  backupEls.restore?.addEventListener("click", async () => {
    try {
      const r = await backupController.beginRestore();
      if (r.ok) {
        backupMenuClose();
        backupConfirmOpen(r.summary);
      }
    } catch (error) {
      backupEls.note.textContent = error?.message || String(error);
    }
  });
  document.getElementById("backup-import-copy")?.addEventListener("click", () => void importEditCopy());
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
  backupEls.confirmCancel?.addEventListener("click", () => {
    backupController.cancel();
    backupConfirmClose();
  });
  backupEls.confirmApply?.addEventListener("click", async () => {
    backupEls.confirmApply.disabled = true;
    try {
      const r = await backupController.confirmRestore();
      if (!r.ok) backupEls.confirmNote.textContent = `无法恢复：${r.reason}`;
    } catch (error) {
      backupEls.confirmNote.textContent = error?.message || String(error);
      backupEls.confirmApply.disabled = false;
    }
  });
}
