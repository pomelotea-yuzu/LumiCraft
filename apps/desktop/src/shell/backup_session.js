// FIX10 · 任务25：备份/完整备份对话框装配，持有其销毁。
// V4-22/任务1：选择性恢复作为独立顶层入口随同一会话装配。
import { bindBackupDialogs } from "./backup_dialog_controller.js";
import { bindBundleDialogs } from "./bundle_dialog_controller.js";
import { createSelectiveRestore } from "./selective_restore.js";

export function createBackupSession({
  document,
  invoke,
  openTopLayer,
  closeTopLayer,
  status,
  lifecycle,
  openTaskMigration,
  adoptVariantReceipt,
}) {
  const bundleDialogs = bindBundleDialogs({
    document,
    invoke,
    openTopLayer,
    closeTopLayer,
    status,
    openTaskMigration,
  });
  lifecycle?.add(() => bundleDialogs?.dispose?.());
  const backupDialogs = bindBackupDialogs({
    document,
    invoke,
    openTopLayer,
    closeTopLayer,
    status,
    adoptVariantReceipt,
    restoreBundleFromPath: bundleDialogs?.restoreFromPath,
    reconcileBundleCreations: bundleDialogs?.reconcileCreations,
  });
  lifecycle?.add(() => backupDialogs?.dispose?.());
  const selectiveDialogs = createSelectiveRestore({
    document,
    invoke,
    openTopLayer,
    closeTopLayer,
    pickBackup: async () => {
      const hint = await invoke("prod_boot_hint").catch(() => ({}));
      if (hint?.v422SelectiveBackup) {
        return { path: hint.v422SelectiveBackup, kind: hint.v422SelectiveBackupKind || "auto" };
      }
      const chosen = await invoke("plugin:dialog|open", {
        options: { title: "选择完整备份目录或旧版备份文件", multiple: false },
      }).catch(() => null);
      if (!chosen) return null;
      const path = Array.isArray(chosen) ? chosen[0] : chosen;
      return typeof path === "string" && path ? { path, kind: "auto" } : null;
    },
  });
  lifecycle?.add(() => selectiveDialogs?.dispose?.());
  return {
    bundleDialogs,
    backupDialogs,
    selectiveDialogs,
    dispose() {
      selectiveDialogs?.dispose?.();
      backupDialogs?.dispose?.();
      bundleDialogs?.dispose?.();
    },
  };
}
