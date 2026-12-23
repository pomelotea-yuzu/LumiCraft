/**
 * V3-26/3.2-3.3 · 资源分享包导出与导入的纯状态控制器。
 *
 * 导出：确认前列出将携带/仅引用/去除的项，预览与清单绑定同一派生结果。
 * 导入：预检区分新增/复用/同名异内容/缺依赖，确认后原子导入；取消不改目录。
 */

/** 导出确认的固定说明，界面逐字展示。 */
export const SHARE_EXPORT_NOTICE =
  "默认只保留版式、占位与可复用题签结构；普通文字、节点名称、署名、标识与素材仅在你勾选后携带。原片、路径、自动题签值与私人素材留包外，选入图像会去除元数据。";

/**
 * 创建分享控制器。
 * @param {object} deps
 * @param {()=>Promise<object>} deps.derive 生成派生结果（预览与清单同源）
 * @param {()=>Promise<string|null>} deps.pickExportDir 原生选择分享包目录
 * @param {(path:string, selection:object)=>Promise<object>} deps.export 发布分享包
 * @param {()=>Promise<string|null>} deps.pickImportDir 原生选择分享包
 * @param {(path:string)=>Promise<object>} deps.precheck 导入预检
 * @param {(key:string, accepted:string[])=>Promise<object>} deps.confirm 确认导入
 */
export function createShareController(deps) {
  let phase = "menu"; // menu | export-preview | import-preview | done
  let derivation = null;
  let preview = null;

  function state() {
    return {
      phase,
      derivation: derivation ? { ...derivation } : null,
      preview: preview ? { ...preview } : null,
    };
  }

  /** 导出前派生：预览与载荷绑定同一结果。 */
  async function previewExport(selection) {
    derivation = await deps.derive(selection ?? {});
    if (!derivation || !derivation.previewKey) return { ok: false, reason: "no_derivation" };
    phase = "export-preview";
    return { ok: true, derivation: { ...derivation } };
  }

  async function exportPackage() {
    if (phase !== "export-preview" || !derivation) return { ok: false, reason: "phase" };
    const path = await deps.pickExportDir();
    if (!path) return { ok: false, reason: "cancelled" };
    const result = await deps.export(path, derivation.previewKey);
    derivation = null;
    phase = "menu";
    return { ok: true, result };
  }

  /** 导入预检：拿到预览键与逐项决策。 */
  async function previewImport() {
    if (phase !== "menu") return { ok: false, reason: "phase" };
    const path = await deps.pickImportDir();
    if (!path) return { ok: false, reason: "cancelled" };
    preview = await deps.precheck(path);
    if (!preview || !preview.previewKey) return { ok: false, reason: "no_preview" };
    phase = "import-preview";
    return { ok: true, preview: { ...preview } };
  }

  /** 确认导入：预览键不符时拒绝（派生或决策已变）。 */
  async function confirmImport(accepted) {
    if (phase !== "import-preview" || !preview) return { ok: false, reason: "phase" };
    const result = await deps.confirm(preview.previewKey, accepted ?? []);
    preview = null;
    phase = "done";
    return { ok: true, result };
  }

  function cancel() {
    derivation = null;
    preview = null;
    phase = "menu";
  }

  return { state, previewExport, exportPackage, previewImport, confirmImport, cancel };
}
