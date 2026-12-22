// V3-26 · 完整备份对话框接线：把纯控制器接到 DOM 与原生面板。
import { createBundleController } from "./bundle_controller.js";

export function bindBundleDialogs({ document, invoke, openTopLayer, closeTopLayer, status }) {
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
    confirmImpact: document.getElementById("bundle-confirm-impact"),
    confirmChecks: document.getElementById("bundle-confirm-checks"),
    confirmNote: document.getElementById("bundle-confirm-note"),
    confirmCancel: document.getElementById("bundle-confirm-cancel"),
    confirmApply: document.getElementById("bundle-confirm-apply"),
  };
  if (!els.create || !els.restore) return;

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
    publish: (path, includeOriginals, preferences) =>
      invoke("prod_bundle_publish", { path, includeOriginals, preferences }),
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
    confirm: (ticket, digest) => invoke("prod_bundle_confirm", { ticket, digest }),
    cancel: () => void invoke("prod_bundle_cancel").catch(() => {}),
    onRestartRequired: () => void restartAfterRestore(),
  });

  els.inventory?.addEventListener("click", async () => {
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
  els.inventoryClose?.addEventListener("click", () => {
    els.inventoryDialog.hidden = true;
    closeTopLayer(els.inventoryDialog);
  });

  els.create?.addEventListener("click", async () => {
    els.note.textContent = "";
    const carry = document.defaultView?.confirm
      ? document.defaultView.confirm("是否把已关联的原片一并复制到备份？取消则只保留引用。")
      : false;
    const r = await controller.publish(carry, {});
    if (!r.ok) {
      els.note.textContent = r.reason === "cancelled" ? "已取消" : `创建失败：${r.reason}`;
      return;
    }
    els.note.textContent = `完整备份已创建：载荷 ${r.summary.payloadCount} 项，外部引用 ${r.summary.externalCount} 项，缺件 ${r.summary.missingCount} 项。`;
  });

  els.restore?.addEventListener("click", async () => {
    els.note.textContent = "";
    const r = await controller.beginRestore();
    if (!r.ok) {
      els.note.textContent = r.reason === "cancelled" ? "已取消" : `预检失败：${r.reason}`;
      return;
    }
    const date = new Date(r.summary.createdAt * 1000);
    els.confirmMeta.textContent = `备份时间：${Number.isNaN(date.getTime()) ? "未知" : date.toLocaleString()} · 方案 ${r.summary.variantCount} · 项目 ${r.summary.projectCount} · 来源 ${r.summary.sourceCount}`;
    els.confirmImpact.textContent = r.summary.notice;
    const attention = r.summary.checks.filter((c) => c.kind === "missing" || c.kind === "damaged");
    els.confirmChecks.textContent = attention.length
      ? `需留意 ${attention.length} 项缺件或损坏，恢复后仍可按身份重连。`
      : "依赖核验通过，缺件可在恢复后重连。";
    els.confirmNote.textContent = "";
    els.confirm.hidden = false;
    openTopLayer(els.confirm, els.confirmCancel, () => els.confirmCancel.click());
  });

  els.confirmCancel?.addEventListener("click", () => {
    controller.cancel();
    els.confirm.hidden = true;
    closeTopLayer(els.confirm);
  });
  els.confirmApply?.addEventListener("click", async () => {
    els.confirmApply.disabled = true;
    try {
      const r = await controller.confirmRestore();
      if (!r.ok) {
        els.confirmNote.textContent = `无法恢复：${r.reason}`;
        els.confirmApply.disabled = false;
      }
    } catch (error) {
      els.confirmNote.textContent = error?.message || String(error);
      els.confirmApply.disabled = false;
    }
  });
}
