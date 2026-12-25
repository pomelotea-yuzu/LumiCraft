// C11 导出面板的纯逻辑：范围、数量、迟到选址与结果汇总。
// 不碰 DOM、不缓存像素，可被 node:test 直接复跑。
// V4-11：本模块改用严格 TypeScript，作为导出范围投影与请求投影的单一入口。

export interface ExportVariantIdentity {
  variantId?: string | null;
  revisionToken?: string | null;
}

export interface ExportEntryView {
  photoId: string;
  name: string;
  failed?: boolean;
  reason?: string | null;
  /** V4-11：选片入口提供的合并卡取用侧标记。 */
  side?: string | null;
  hidden?: boolean;
}

export interface ExportWorkspaceStateView {
  workspaceId?: string | null;
  currentId?: string | null;
  selected?: string[];
  stars?: string[];
  starGeneration?: number;
  bindingGeneration?: number;
  entries?: ExportEntryView[];
}

export interface ExportObservationHandoff {
  photoId?: string | null;
  bindingSha256?: string | null;
  variantId?: string | null;
  revision?: number | null;
  compositionId?: string | null;
  crop?: number[] | null;
  anchor?: number[] | null;
  draftOpen?: boolean;
}

export interface ExportContextInput {
  sourceDir?: string | null;
  sourceSha256?: string | null;
  activationId?: number | string | null;
  editContext?: number | null;
  revision?: number | null;
  variant?: ExportVariantIdentity | null;
  workspaceExportId?: string | null;
  currentPhotoId?: string | null;
  workspaceState?: ExportWorkspaceStateView | null;
  sessionToken?: string | null;
  doc?: { hdr?: { blocked?: boolean } | null } | null;
  observation?: ExportObservationHandoff | null;
  [key: string]: unknown;
}

export interface ExportCapturedContext {
  session: string;
  sourceSha256: string | null;
  editContext: number;
  workspaceId: string | null;
  currentId: string | null;
  selected: string[];
  stars: string[];
  starGeneration: number;
  sourceDir: string | null;
  baseRevision: number;
  variant: ExportVariantIdentity | null;
  entries: ExportEntryView[];
}

export type ExportScopeName = "current" | "selected" | "all" | "stars";

export interface ExportManifestRowView {
  photoId: string;
  name?: string;
  kind?: string;
  variantId?: string | null;
  variantName?: string | null;
  revision?: number;
  revisionToken?: string | null;
  reason?: string | null;
  [key: string]: unknown;
}

export interface ExportManifestView {
  manifestId?: number;
  workspaceId?: string | null;
  currentPhotoId?: string | null;
  activationId?: number;
  baseRevision?: number;
  variantId?: string | null;
  revisionToken?: string | null;
  starGeneration?: number;
  scope?: { scope: string; selected_ids?: string[] };
  rows?: ExportManifestRowView[];
  [key: string]: unknown;
}

export interface ExportOptionsRead {
  radio?: (name: string) => string | null | undefined;
  value?: (id: string) => string | null | undefined;
  checked?: (id: string) => boolean;
}

export interface ExportNamingOptions {
  mode: string;
  prefix: string;
  suffix: string;
  start?: number;
  digits?: number;
}

export interface ExportPrivacyOptions {
  keep: string[];
}

export interface ExportOutputOptions {
  naming: ExportNamingOptions;
  privacy: ExportPrivacyOptions;
}

export interface EncodeSpec {
  format: string;
  depth: string;
  color: string;
  background: string;
  quality: number;
  compression: number;
}

export interface ExportBatchItemView {
  photoId?: string;
  rowId?: string | null;
  status?: string;
  reason?: string | null;
  fileName?: string | null;
  bytes?: number | null;
  attempt?: number | null;
  retryable?: boolean;
  [key: string]: unknown;
}

export interface ExportBatchView {
  batchId?: number;
  items?: ExportBatchItemView[];
  done?: boolean;
  stopped?: boolean;
  format?: string;
  size?: string;
  [key: string]: unknown;
}

/** 面板打开时固定一份上下文；换组、切图或令牌变化后旧面板不得提交。 */
export function openExportContext(state: ExportContextInput): ExportCapturedContext {
  const entries: ExportEntryView[] = (state.workspaceState?.entries ?? []).map((e) => ({
    photoId: e.photoId,
    name: e.name,
    failed: Boolean(e.failed),
    ...(e.reason != null ? { reason: e.reason } : {}),
  }));
  // 单图不进照片栏，回执只带组编号与当前图编号；导出面板仍按一项冻结。
  const currentId = state.workspaceState?.currentId ?? state.currentPhotoId ?? null;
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
    currentId,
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
export function scopeIds(context: ExportCapturedContext, scope: ExportScopeName | string): string[] {
  const order = context.entries.map((e) => e.photoId);
  let ids: string[];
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
export function exportContextStale(captured: ExportCapturedContext | null, state: ExportContextInput): boolean {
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
export function canSubmitExport(
  captured: ExportCapturedContext,
  state: ExportContextInput,
  chosen: string | null | undefined,
): boolean {
  if (exportContextStale(captured, state)) return false;
  if (!chosen) return false;
  return typeof chosen === "string" && chosen.length > 0;
}

/**
 * V3-10：从导出面板的可选控件构造命名与隐私规格。纯函数，便于单测。
 * `read` 提供 `radio(name)` / `value(id)` / `checked(id)` 三种读取。
 * 尺寸可由长边输入覆盖 `fit2048`；非法长边交服务端在提交前说明。
 */
export function buildExportOptions(read: ExportOptionsRead): ExportOutputOptions {
  const keep: string[] = [];
  for (const [id, tag] of [
    ["export-privacy-shutter", "shutter"],
    ["export-privacy-aperture", "aperture"],
    ["export-privacy-iso", "iso"],
    ["export-privacy-focal", "focalLength"],
  ] as const) {
    if (read.checked?.(id)) keep.push(tag);
  }
  const namingMode = read.radio?.("export-naming") ?? "original";
  const prefix = read.value?.("export-naming-prefix") ?? "";
  const naming: ExportNamingOptions = namingMode === "sequence"
    ? { mode: "sequence", prefix, suffix: "", start: 1, digits: 3 }
    : { mode: "original", prefix, suffix: "" };
  return { naming, privacy: { keep } };
}

/** V3-18：按格式构造成片预览规格。色彩本轮固定 sRGB（面板无色彩选择前）。 */
export function buildEncodeSpec(format: string): EncodeSpec {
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
export function resolveExportSize(size: unknown, maxEdgeInput: unknown): unknown {
  const text = String(maxEdgeInput ?? "").trim();
  if (!text) return size;
  const edge = Number(text);
  if (!Number.isInteger(edge) || edge <= 0) return size;
  return { maxLongEdge: edge };
}

/** 构造服务请求：只传 ID 与目录，不传源路径。scope 用 serde 的内部标签形状。 */
export function buildExportRequest(
  captured: ExportCapturedContext,
  scope: string,
  format: string,
  size: unknown,
  directory: string | null | undefined,
  options?: Partial<ExportOutputOptions> | null,
): Record<string, unknown> | null {
  const ids = scopeIds(captured, scope);
  if (!ids.length) return null;
  const req: Record<string, unknown> = {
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
export function buildManifestRequest(
  captured: ExportCapturedContext,
  scope: string,
  intent: number,
): Record<string, unknown> | null {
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
export function manifestStale(
  manifest: ExportManifestView | null,
  captured: ExportCapturedContext,
  scope: string,
): boolean {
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
export function buildManifestExportRequest(
  manifest: ExportManifestView,
  format: string,
  size: unknown,
  directory: string | null | undefined,
  options?: Partial<ExportOutputOptions> | null,
): Record<string, unknown> {
  const rows = manifest?.rows ?? [];
  const selectedIds = rows.map((row) => row.photoId);
  const scope = manifest.scope?.scope === "selected"
    ? { scope: "selected", selected_ids: selectedIds }
    : { scope: manifest.scope?.scope };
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

export interface ExportManifestSummary {
  range: number;
  processable: number;
  unavailable: number;
  reasons: string[];
  mixed: boolean;
}

/**
 * UI03 D3/R15：清单的范围/可处理/不可用三项计数与不可用原因。
 * 不把"可处理"提前算成"已发布"，也不把不可用行静默去掉。
 */
export function manifestSummary(manifest: ExportManifestView | null): ExportManifestSummary {
  const rows = manifest?.rows ?? [];
  const unavailable = rows.filter((row) => row.kind === "unavailable" || (!row.revisionToken && row.kind !== "noRecord" && row.kind !== "currentConfirmed"));
  return {
    range: rows.length,
    processable: rows.length - unavailable.length,
    unavailable: unavailable.length,
    reasons: unavailable.map((row) => `${row.name}：${row.reason ?? "不可用"}`),
    mixed: unavailable.length > 0,
  };
}

/** UI03 D3：最终确认按钮文案；混合清单不承诺出片件数。 */
export function confirmButtonLabel(summary: ExportManifestSummary | null): string {
  if (!summary || summary.processable === 0) return "无可导出项";
  return summary.mixed ? "确认导出" : `导出 ${summary.processable} 张`;
}

export interface ExportBatchSummary {
  total: number;
  published: number;
  failed: number;
  running: number;
  done: boolean;
  reasons: string[];
}

/** 结果的稳定摘要：状态计数、失败原因与重试按钮的可见性。 */
export function summarizeBatch(batch: ExportBatchView | null): ExportBatchSummary {
  if (!batch) return { total: 0, published: 0, failed: 0, running: 0, done: false, reasons: [] };
  const counts: ExportBatchSummary = { total: 0, published: 0, failed: 0, running: 0, done: Boolean(batch.done), reasons: [] };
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
