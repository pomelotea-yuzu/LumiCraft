// FIX10 · 任务25：任务面板与迁移队列视图装配，持有其销毁。
import { createTaskController } from "./task_controller.js";
import { bindMigrationPanel } from "./migration_panel.js";

export function createTaskSession({
  document,
  invoke,
  openTopLayer,
  closeTopLayer,
  status,
  fail,
  lifecycle,
  openReconnect,
  readCurrentExportBatch,
  onNewExportRow,
  runReconcile,
  onSyncUndo,
}) {
  const migrationPanel = bindMigrationPanel({
    document,
    invoke,
    openTopLayer,
    closeTopLayer,
    status,
    openReconnect,
  });
  lifecycle?.add(() => migrationPanel.dispose?.());
  const taskController = createTaskController({
    document,
    invoke,
    status,
    fail,
    readCurrentExportBatch,
    onNewExportRow,
    runReconcile,
    onPanelOpen: () => { void migrationPanel.refresh?.(); },
    onSyncUndo,
  });
  lifecycle?.add(() => taskController.dispose?.());
  return {
    taskController,
    migrationPanel,
    dispose() {
      taskController.dispose?.();
      migrationPanel.dispose?.();
    },
  };
}
