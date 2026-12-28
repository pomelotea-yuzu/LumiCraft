// FIX10 · 任务25：备份/完整备份对话框装配，持有其销毁。
import { bindBackupDialogs } from "./backup_dialog_controller.js";
import { bindBundleDialogs } from "./bundle_dialog_controller.js";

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
  return {
    bundleDialogs,
    backupDialogs,
    dispose() {
      backupDialogs?.dispose?.();
      bundleDialogs?.dispose?.();
    },
  };
}
