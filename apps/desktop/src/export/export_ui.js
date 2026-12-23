// C11 导出面板的纯逻辑：范围、数量、迟到选址与结果汇总。
// 不碰 DOM、不缓存像素，可被 node:test 直接复跑。

/** 面板打开时固定一份上下文；换组、切图或令牌变化后旧面板不得提交。 */
export function openExportContext(state) {
  const entries = (state.workspaceState?.entries ?? []).map((e) => ({
    photoId: e.photoId,
    name: e.name,
    failed: Boolean(e.failed),
  }));
  // 单图不进照片栏，回执只带组编号与当前图编号；导出面板仍按一项冻结。
  if (!entries.length && state.currentPhotoId) {
    entries.push({
      photoId: state.currentPhotoId,
      name: state.currentPhotoId,
      failed: false,
    });
  }
  return {
    session: String(state.activationId ?? ""),
    sourceSha256: state.sourceSha256 ?? null,
    editContext: state.editContext ?? 0,
    workspaceId: state.workspaceState?.workspaceId ?? state.workspaceExportId ?? null,
    currentId: state.workspaceState?.currentId ?? state.currentPhotoId ?? null,
    selected: [...(state.workspaceState?.selected ?? [])],
    // C22：星标是独立范围；面板打开时固定代次，改星即旧面板过期。
    stars: [...(state.workspaceState?.stars ?? [])],
    starGeneration: state.workspaceState?.starGeneration ?? 0,
    sourceDir: state.sourceDir ?? null,
    baseRevision: state.revision ?? 0,
    variant: state.variant ?? null,
    entries,
  };
}

/** 范围对应的 ID 列表：与显示同序、去重、空选不可提交。 */
export function scopeIds(context, scope) {
  const order = context.entries.map((e) => e.photoId);
  let ids;
  if (scope === "current") {
    ids = context.currentId ? [context.currentId] : [];
  } else if (scope === "selected") {
    ids = [...context.selected];
  } else if (scope === "all") {
    ids = [...order];
  } else if (scope === "stars") {
    ids = [...context.stars];
  } else {
    return [];
  }
  const set = new Set(ids.filter((id) => order.includes(id)));
  return order.filter((id) => set.has(id));
}

/** 捕获后若会话／组／当前图或勾选变了，旧面板就必须重开。 */
export function exportContextStale(captured, state) {
  if (!captured) return true;
  const now = openExportContext(state);
  return (
    now.session !== captured.session ||
    now.workspaceId !== captured.workspaceId ||
    now.currentId !== captured.currentId ||
    now.baseRevision !== captured.baseRevision ||
    (now.variant?.variantId ?? null) !== (captured.variant?.variantId ?? null) ||
    (now.variant?.revisionToken ?? null) !== (captured.variant?.revisionToken ?? null) ||
    now.selected.join("\u0000") !== captured.selected.join("\u0000") ||
    now.stars.join("\u0000") !== captured.stars.join("\u0000") ||
    now.starGeneration !== captured.starGeneration
  );
}

/** 迟到／取消的原生选址不得入队。 */
export function canSubmitExport(captured, state, chosen) {
  if (exportContextStale(captured, state)) return false;
  if (!chosen) return false;
  return typeof chosen === "string" && chosen.length > 0;
}

/**
 * V3-10：从导出面板的可选控件构造命名与隐私规格。纯函数，便于单测。
 * `read` 提供 `radio(name)` / `value(id)` / `checked(id)` 三种读取。
 * 尺寸可由长边输入覆盖 `fit2048`；非法长边交服务端在提交前说明。
 */
export function buildExportOptions(read) {
  const keep = [];
  for (const [id, tag] of [
    ["export-privacy-shutter", "shutter"],
    ["export-privacy-aperture", "aperture"],
    ["export-privacy-iso", "iso"],
    ["export-privacy-focal", "focalLength"],
  ]) {
    if (read.checked?.(id)) keep.push(tag);
  }
  const namingMode = read.radio?.("export-naming") ?? "original";
  const prefix = read.value?.("export-naming-prefix") ?? "";
  const naming = namingMode === "sequence"
    ? { mode: "sequence", prefix, suffix: "", start: 1, digits: 3 }
    : { mode: "original", prefix, suffix: "" };
  return { naming, privacy: { keep } };
}

/** V3-18：按格式构造成片预览规格。色彩本轮固定 sRGB（面板无色彩选择前）。 */
export function buildEncodeSpec(format) {
  const keepAlpha = ["png", "tiff", "webp"].includes(format);
  return {
    format,
    depth: "eight",
    color: "srgb",
    background: keepAlpha ? "keepAlpha" : "linearWhite",
    quality: 92,
    compression: 6,
  };
}

/** V3-10：长边输入优先于固定档位；空值保留原 size。 */
export function resolveExportSize(size, maxEdgeInput) {
  const text = String(maxEdgeInput ?? "").trim();
  if (!text) return size;
  const edge = Number(text);
  if (!Number.isInteger(edge) || edge <= 0) return size;
  return { maxLongEdge: edge };
}

/** 构造服务请求：只传 ID 与目录，不传源路径。scope 用 serde 的内部标签形状。 */
export function buildExportRequest(captured, scope, format, size, directory, options) {
  const ids = scopeIds(captured, scope);
  if (!ids.length) return null;
  const req = {
    workspaceId: captured.workspaceId,
    currentPhotoId: captured.currentId,
    activationId: Number(captured.session),
    baseRevision: captured.baseRevision ?? 0,
    variantId: captured.variant?.variantId ?? null,
    baseRevisionToken: captured.variant?.revisionToken ?? null,
    // UI03 R05：Current 正式接纳固定来源身份，缺凭据不回读活态。
    currentConfirmation: {
      sourcePhotoId: ids[0] ?? captured.currentId,
      bindingSha256: captured.sourceSha256 ?? "",
      activationId: Number(captured.session),
      editContext: Number(captured.editContext ?? 0),
      baseRevision: captured.baseRevision ?? 0,
      noRecord: !captured.variant?.variantId || !captured.variant?.revisionToken,
      variantId: captured.variant?.variantId ?? null,
      revisionToken: captured.variant?.revisionToken ?? null,
    },
    targetVariants: ids.map((photoId) => ({ photoId })),
    format,
    size,
    targetDir: directory,
    ...(options?.naming ? { naming: options.naming } : {}),
    ...(options?.privacy ? { privacy: options.privacy } : {}),
  };
  // 服务端 ExportScope 是 #[serde(tag = "scope")] 内部标签枚举：字段本身必须是对象。
  if (scope === "selected") {
    // Selected 变体的字段是 selected_ids（serde 只改了变体名，未改字段名）。
    req.scope = { scope: "selected", selected_ids: ids };
  } else {
    // C22：Stars 只声明范围种类，不携带客户端星标 ID；服务从权威状态展开。
    req.scope = { scope };
  }
  return req;
}

/** FIX05：准备请求只带定位与意图；身份由服务从权威状态取。 */
export function buildManifestRequest(captured, scope, intent) {
  if (scope === "current") return null;
  return {
    workspaceId: captured.workspaceId,
    currentPhotoId: captured.currentId,
    activationId: Number(captured.session),
    scope: scope === "selected"
      ? { scope: "selected", selected_ids: scopeIds(captured, "selected") }
      : scope === "stars"
        ? { scope: "stars" }
        : { scope: "all" },
    intent,
  };
}

/** 清单必须与当前面板的上下文和展示顺序一致，过期不得提交。 */
export function manifestStale(manifest, captured, scope) {
  if (!manifest) return true;
  if (
    manifest.workspaceId !== captured.workspaceId ||
    manifest.currentPhotoId !== captured.currentId ||
    manifest.activationId !== Number(captured.session) ||
    manifest.baseRevision !== captured.baseRevision ||
    (manifest.variantId ?? null) !== (captured.variant?.variantId ?? null) ||
    (manifest.revisionToken ?? null) !== (captured.variant?.revisionToken ?? null)
  ) return true;
  // C22：Stars 清单钉住准备时的星标代次；改了又改回也必须重确认。
  if (scope === "stars" && manifest.starGeneration !== captured.starGeneration) return true;
  const expected = scopeIds(captured, scope === "stars" ? "stars" : (scope === "all" ? "all" : "selected"));
  const actual = (manifest.rows ?? []).map((row) => row.photoId);
  return expected.length !== actual.length || expected.some((id, i) => id !== actual[i]);
}

/** 正式接纳只补目录；其余字段全部来自已展示的清单。 */
export function buildManifestExportRequest(manifest, format, size, directory, options) {
  const rows = manifest?.rows ?? [];
  const selectedIds = rows.map((row) => row.photoId);
  const scope = manifest.scope.scope === "selected"
    ? { scope: "selected", selected_ids: selectedIds }
    : { scope: manifest.scope.scope };
  return {
    workspaceId: manifest.workspaceId,
    currentPhotoId: manifest.currentPhotoId,
    activationId: manifest.activationId,
    baseRevision: manifest.baseRevision,
    variantId: manifest.variantId ?? null,
    baseRevisionToken: manifest.revisionToken ?? null,
    manifestId: manifest.manifestId,
    targetVariants: rows.map((row) => ({
      photoId: row.photoId,
      variantId: row.variantId ?? null,
      revisionToken: row.revisionToken ?? null,
    })),
    format,
    size,
    targetDir: directory,
    scope,
    ...(options?.naming ? { naming: options.naming } : {}),
    ...(options?.privacy ? { privacy: options.privacy } : {}),
  };
}

/**
 * UI03 D3/R15：清单的范围/可处理/不可用三项计数与不可用原因。
 * 不把"可处理"提前算成"已发布"，也不把不可用行静默去掉。
 */
export function manifestSummary(manifest) {
  const rows = manifest?.rows ?? [];
  const unavailable = rows.filter((row) => row.kind === "unavailable" || !row.revisionToken && row.kind !== "noRecord" && row.kind !== "currentConfirmed");
  return {
    range: rows.length,
    processable: rows.length - unavailable.length,
    unavailable: unavailable.length,
    reasons: unavailable.map((row) => `${row.name}：${row.reason ?? "不可用"}`),
    mixed: unavailable.length > 0,
  };
}

/** UI03 D3：最终确认按钮文案；混合清单不承诺出片件数。 */
export function confirmButtonLabel(summary) {
  if (!summary || summary.processable === 0) return "无可导出项";
  return summary.mixed ? "确认导出" : `导出 ${summary.processable} 张`;
}

/** 结果的稳定摘要：状态计数、失败原因与重试按钮的可见性。 */
export function summarizeBatch(batch) {
  if (!batch) return { total: 0, published: 0, failed: 0, running: 0, done: false, reasons: [] };
  const counts = { total: 0, published: 0, failed: 0, running: 0, done: Boolean(batch.done), reasons: [] };
  for (const item of batch.items ?? []) {
    counts.total += 1;
    if (item.status === "published") counts.published += 1;
    if (item.status === "failed") {
      counts.failed += 1;
      if (item.reason) counts.reasons.push(item.reason);
    }
    if (item.status === "running") counts.running += 1;
  }
  return counts;
}
