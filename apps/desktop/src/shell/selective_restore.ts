// V4-22/任务1、3 · 选择性恢复：独立于整库替换的入口、近期副本选择与备份目录/按需预览。
// 只从备份取回选定的照片方案或排版作品；入口列近期副本（日常自动副本），也可改用
// 原生面板选择其他完整备份目录或旧单文件。候选打开后列出其中已保存的照片方案与排版
// 作品，支持按名称查找、分页与按需预览。所有在途回执（打开候选、目录、预览）都挂代次：
// 关闭、重开、换候选、换查找词或换选中项后到达的旧结果一律丢弃，不写入当前界面。

import { decodePreviewReply } from "../culling/photo_set_preview_loader.js";

export interface SelectiveRecentryEntry {
  fileName?: string;
  createdAt?: number;
  dbVersion?: number;
  sizeBytes?: number;
  kind?: string;
  path?: string;
}

export interface SelectiveCandidateView {
  candidateId: string;
  kind: string;
  createdAt?: number;
  photoCount?: number;
  workCount?: number;
  variantCount?: number;
  targetLibraryName?: string;
  targetLibraryPath?: string;
  [key: string]: unknown;
}

export interface SelectivePickResult {
  path: string;
  kind?: "bundle" | "legacy" | "auto";
}

/** 备份目录中的一条已保存照片方案或排版作品。 */
export interface SelectiveCatalogItem {
  itemId: string;
  itemKind: string;
  displayName: string;
  sourceName: string;
  variantId: string;
  revision: number;
  revisionToken: string;
  savedAt: number;
  sourceSha256: string;
}

/** 目录分页回执（含备份时间、照片总数与匹配总数）。 */
export interface SelectiveCatalogPage {
  candidateId: string;
  kind: string;
  createdAt: number;
  photoCount: number;
  workCount: number;
  variantCount: number;
  totalItems: number;
  matchedItems: number;
  offset: number;
  limit: number;
  hasMore: boolean;
  query: string;
  items: SelectiveCatalogItem[];
}

/** 按需预览回执元数据（与实际 PNG 字节同回）。 */
export interface SelectivePreviewMeta {
  itemId: string;
  itemKind: string;
  displayName: string;
  sourceName: string;
  revision: number;
  revisionToken: string;
  savedAt: number;
  previewSource: string;
  outputWidth: number;
  outputHeight: number;
}

export interface SelectiveCatalogState {
  query: string;
  items: SelectiveCatalogItem[];
  totalItems: number;
  matchedItems: number;
  hasMore: boolean;
  loading: boolean;
  error: string;
  selectedItemId: string | null;
}

export interface SelectivePreviewState {
  itemId: string | null;
  phase: "idle" | "loading" | "ready" | "failed";
  url: string | null;
  meta: SelectivePreviewMeta | null;
  message: string;
}

/** 目标库比较计划中的一条阻塞或警告。 */
export interface SelectivePlanBlocker {
  code: string;
  dependencyKind?: string;
  identity?: string;
  displayName?: string;
  availability?: string;
  verificationScope?: string;
  component: string;
  role?: string;
  required: boolean;
}

export interface SelectivePlanVerificationItem {
  itemId: string;
  itemKind: string;
  displayName: string;
  revision: number;
  ready: boolean;
  blockers: SelectivePlanBlocker[];
  warnings: SelectivePlanBlocker[];
}

export interface SelectiveEditComparison {
  basis: string;
  targetResource?: string;
  targetRevision?: number;
  changedGroups: string[];
}

export interface SelectivePlanItem {
  itemId: string;
  itemKind: string;
  displayName: string;
  revision: number;
  action: string;
  options: string[];
  targetName?: string;
  targetResource?: string;
  targetVariantId?: string;
  targetRevision?: number;
  reason?: string;
  editComparison?: SelectiveEditComparison;
}

export interface SelectivePlanPhotoInput {
  contentId: string;
  sourcePath: string;
  variantId: string;
  revision: number;
  documentOrigin: string;
  baseline: boolean;
  displayName?: string;
  action: string;
  options: string[];
  targetVariantId?: string;
  targetRevision?: number;
  targetName?: string;
  targetSourceId?: number;
  reason?: string;
  itemIds: string[];
}

export interface SelectivePlanResource {
  kind: string;
  identity: string;
  contentId?: string;
  interpretation?: string;
  displayName?: string;
  action: string;
  options: string[];
  targetIdentity?: string;
  targetName?: string;
  landingPath?: string;
  reason?: string;
  itemIds: string[];
}

export interface SelectivePlanDiagnostic {
  code: string;
  itemId?: string;
  component?: string;
  identity?: string;
  detail?: string;
}

export interface SelectivePlan {
  planId?: string;
  planDigest?: string;
  candidateId: string;
  targetLibraryName: string;
  targetLibraryPath: string;
  items: SelectivePlanItem[];
  photoInputs: SelectivePlanPhotoInput[];
  resources: SelectivePlanResource[];
  diagnostics: SelectivePlanDiagnostic[];
  possibleRemovals: string[];
  verification: {
    readyItemIds: string[];
    blockedItemIds: string[];
    items: SelectivePlanVerificationItem[];
  };
}

export interface SelectiveRestoreResultItem {
  itemId: string;
  itemKind: string;
  displayName: string;
  action: string;
  status: string;
  targetId: string;
  targetVariantId?: string;
  targetRevision?: number;
  reason?: string;
}

export interface SelectiveRestoreResult {
  opId: string;
  candidateId: string;
  targetGeneration: string;
  planDigest: string;
  createdAt: number;
  items: SelectiveRestoreResultItem[];
}

export interface SelectivePlanState {
  phase: "idle" | "loading" | "ready" | "failed";
  plan: SelectivePlan | null;
  message: string;
}

export interface SelectiveReconnectRequest {
  kind: string;
  identity: string;
  path?: string;
}

export interface SelectiveBlockerRequest {
  dependencyKind?: string;
  identity?: string;
  code: string;
  component: string;
}

export interface SelectiveRestoreDeps {
  document: Document;
  invoke?: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
  openTopLayer?: (el: HTMLElement, initial?: HTMLElement | null, dismiss?: () => void) => void;
  closeTopLayer?: (el: HTMLElement) => void;
  pickBackup?: () => Promise<SelectivePickResult | null>;
  /** 候选打开成功后通知外层（后续目录与选择面板挂接）。 */
  onCandidateOpened?: (candidate: SelectiveCandidateView) => void;
  /** 候选关闭后通知外层清理面板状态。 */
  onCandidateClosed?: () => void;
  onStatus?: (text: string) => void;
  /** 预览 PNG 对象 URL 的创建与释放（单测注入；默认使用 URL.createObjectURL）。 */
  createObjectUrl?: (bytes: Uint8Array) => string;
  revokeObjectUrl?: (url: string) => void;
  /** 预览请求的最大边（默认 320）。 */
  previewMaxEdge?: number;
  /** 单页目录条数（默认 80，服务端上限 200）。 */
  pageLimit?: number;
  /** 重连选择文件（单测可注入；默认走原生文件选择器）。 */
  pickReconnect?: (blocker: SelectiveBlockerRequest) => Promise<string | null>;
}

export interface SelectiveRestoreState {
  phase: "closed" | "recents" | "opening" | "catalog" | "confirm" | "error";
  recents: SelectiveRecentryEntry[];
  selectedIndex: number;
  busy: boolean;
  candidate: SelectiveCandidateView | null;
  catalog: SelectiveCatalogState;
  preview: SelectivePreviewState;
  selectedItemIds: string[];
  plan: SelectivePlanState;
  confirming: boolean;
  lastResult: SelectiveRestoreResult | null;
  reconnects: SelectiveReconnectRequest[];
  renames: Record<string, string>;
  skippedItemIds: string[];
  error: string;
  generation: number;
}

export interface SelectiveRestoreController {
  open: () => void;
  close: () => void;
  state: () => SelectiveRestoreState;
  openCandidateAt: (index: number) => Promise<void>;
  chooseOther: () => Promise<void>;
  search: (query: string) => Promise<void>;
  loadMore: () => Promise<void>;
  selectItem: (itemId: string) => Promise<void>;
  toggleSelection: (itemId: string, selected?: boolean) => Promise<void>;
  requestPlan: () => Promise<void>;
  backToCatalog: () => void;
  renameItem: (itemId: string, name: string) => Promise<void>;
  setSkipped: (itemId: string, skipped: boolean) => Promise<void>;
  reconnectOriginal: (identity: string, path: string) => Promise<void>;
  confirmPlan: () => Promise<void>;
  openResult: (item: SelectiveRestoreResultItem) => Promise<void>;
  handleKey: (event: KeyboardEvent) => void;
  dispose: () => void;
}

const STALE_CODES = [
  "service.backup.stale",
  "service.backup.bundle.stale",
  "selective_restore.stale",
  "selective.candidate_stale",
  "selective.no_candidate",
  "selective.preview_stale",
];

const DEFAULT_PAGE_LIMIT = 80;
const DEFAULT_PREVIEW_EDGE = 320;

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error ?? "");
}

function isStaleError(error: unknown): boolean {
  const text = errorText(error);
  return STALE_CODES.some((code) => text.includes(code)) || /stale|ticket_expired|plan_expired/i.test(text);
}

function formatTime(seconds: number | undefined): string {
  if (!Number.isFinite(seconds)) return "时间未知";
  const date = new Date(Number(seconds) * 1000);
  return Number.isNaN(date.getTime()) ? "时间未知" : date.toLocaleString();
}

function formatBytes(bytes: number | undefined): string {
  if (!Number.isFinite(bytes) || Number(bytes) < 0) return "";
  const value = Number(bytes);
  if (value < 1024) return `${value} B`;
  const units = ["KiB", "MiB", "GiB"];
  let scaled = value / 1024;
  let unit = 0;
  while (scaled >= 1024 && unit < units.length - 1) {
    scaled /= 1024;
    unit += 1;
  }
  return `${scaled.toFixed(scaled >= 100 ? 0 : 1)} ${units[unit]}`;
}

export function recentEntryLabel(entry: SelectiveRecentryEntry): string {
  const when = formatTime(entry.createdAt);
  const kind = entry.kind === "legacy" ? "旧封装" : "目录包";
  const size = formatBytes(entry.sizeBytes);
  const name = entry.fileName || entry.path || "未命名副本";
  return size ? `${when} · ${kind} · ${name} · ${size}` : `${when} · ${kind} · ${name}`;
}

/** 解析近期副本的命令回执；坏项跳过，不因单个坏项拖垮列表。 */
export function parseRecents(payload: unknown): SelectiveRecentryEntry[] {
  const value = payload as { entries?: unknown } | null;
  const list = Array.isArray(value?.entries) ? value.entries : Array.isArray(payload) ? payload : [];
  const out: SelectiveRecentryEntry[] = [];
  for (const item of list) {
    if (!item || typeof item !== "object") continue;
    const entry = item as SelectiveRecentryEntry;
    const path = typeof entry.path === "string" ? entry.path : "";
    const fileName = typeof entry.fileName === "string" ? entry.fileName : "";
    if (!path && !fileName) continue;
    out.push({
      fileName,
      path,
      createdAt: typeof entry.createdAt === "number" ? entry.createdAt : undefined,
      sizeBytes: typeof entry.sizeBytes === "number" ? entry.sizeBytes : undefined,
      kind: entry.kind === "legacy" ? "legacy" : "bundle",
      dbVersion: typeof entry.dbVersion === "number" ? entry.dbVersion : undefined,
    });
  }
  return out;
}

/** 解析目录分页回执；结构不合法返回 null，坏条目跳过。 */
export function parseCatalogPage(payload: unknown): SelectiveCatalogPage | null {
  if (!payload || typeof payload !== "object") return null;
  const raw = payload as Record<string, unknown>;
  if (typeof raw.candidateId !== "string") return null;
  const items: SelectiveCatalogItem[] = [];
  if (Array.isArray(raw.items)) {
    for (const entry of raw.items) {
      if (!entry || typeof entry !== "object") continue;
      const item = entry as Record<string, unknown>;
      if (typeof item.itemId !== "string" || !item.itemId) continue;
      const revision = typeof item.revision === "number" ? item.revision : 0;
      items.push({
        itemId: item.itemId,
        itemKind: typeof item.itemKind === "string" ? item.itemKind : "",
        displayName: typeof item.displayName === "string" ? item.displayName : "",
        sourceName: typeof item.sourceName === "string" ? item.sourceName : "",
        variantId: typeof item.variantId === "string" ? item.variantId : "",
        revision: Number.isFinite(revision) ? revision : 0,
        revisionToken: typeof item.revisionToken === "string" ? item.revisionToken : "",
        savedAt: typeof item.savedAt === "number" && Number.isFinite(item.savedAt) ? item.savedAt : 0,
        sourceSha256: typeof item.sourceSha256 === "string" ? item.sourceSha256 : "",
      });
    }
  }
  const num = (key: string): number => {
    const value = raw[key];
    return typeof value === "number" && Number.isFinite(value) ? value : 0;
  };
  return {
    candidateId: raw.candidateId,
    kind: typeof raw.kind === "string" ? raw.kind : "",
    createdAt: num("createdAt"),
    photoCount: num("photoCount"),
    workCount: num("workCount"),
    variantCount: num("variantCount"),
    totalItems: num("totalItems"),
    matchedItems: num("matchedItems"),
    offset: num("offset"),
    limit: num("limit"),
    hasMore: raw.hasMore === true,
    query: typeof raw.query === "string" ? raw.query : "",
    items,
  };
}

/** 目录条目文字：类型、显示名、原片名（如有）与确切修订。 */
export function catalogItemLabel(item: SelectiveCatalogItem): string {
  const kind = item.itemKind === "layout" ? "排版作品" : "照片方案";
  const source = item.sourceName ? ` · 原片 ${item.sourceName}` : "";
  return `${kind} · ${item.displayName}${source} · 修订 ${item.revision}`;
}

/** 预览失败提示：区分过期、缺件与暂时不可用；文字目录始终保留。 */
export function previewFailureMessage(error: unknown): string {
  const text = errorText(error);
  if (/preview_source_missing|source_missing/i.test(text)) {
    return "预览不可用：备份内缺少原片且原片位置不可用；仍可查看文字列表与其他条目。";
  }
  if (/preview_missing|preview_item|preview_invalid/i.test(text)) {
    return "预览不可用：条目不存在或内容无法预览；仍可查看文字列表与其他条目。";
  }
  if (/stale|candidate_stale|no_candidate|preview_stale/i.test(text)) {
    return "条目或候选已变化，预览暂不可用；请重新选择条目或备份。";
  }
  if (/budget|busy/i.test(text)) {
    return "预览暂时不可用：资源紧张，稍后可重试；文字列表仍可用。";
  }
  return "预览不可用；仍可查看文字列表与其他条目。";
}

export const PLAN_ACTION_LABELS: Record<string, string> = {
  add_new: "新增",
  add_variant: "挂为新方案",
  add_copy: "另名副本",
  reuse: "复用已有",
  skip: "跳过",
  blocked: "受阻",
};

export function planActionLabel(action: string): string {
  return PLAN_ACTION_LABELS[action] ?? action;
}

export const PLAN_REASON_LABELS: Record<string, string> = {
  existing_revision: "目标已有相同修订",
  existing_source: "目标已有该原片来源",
  existing_work_revision: "目标已有相同作品修订",
  existing_lut: "目标已登记同一 LUT",
  existing_asset: "目标已有同一受管素材",
  existing_snapshot: "目标已有同一固定快照",
  existing_object: "目标已有同一档库对象",
  same_source_other_edit: "同一原片已有不同修法，将挂为新方案",
  same_name: "目标已有同名作品，将另名副本",
  same_work_other_revision: "目标已有该作品的其他修订，将另名副本",
  same_name_other_content: "目标已有同名内容，将另名或另存",
  different_interpretation: "同表不同 LUT 成像解释，不合并复用",
  new_source: "新增原片来源",
  independent_same_bytes_source: "同字节独立原片保留独立身份",
  new_work: "新增排版作品",
  new_photo: "新增照片方案",
  new_lut: "登记新的 LUT 内容",
  new_asset: "导入新的受管素材",
  new_snapshot: "发布新的固定快照",
  new_object: "写入新的档库对象",
  baseline_target_source: "按目标已有原片来源建立基线方案",
  baseline_new_source: "按新增原片来源建立基线方案",
  ambiguous_baseline_source: "目标库有多份同字节独立原片，无法只按摘要确定基线绑定",
  existing_source_new_variant: "已有原片来源，挂为新方案",
  original_offline: "原片离线或不可读",
  original_mismatch: "候选文件内容与来源身份不符",
  original_path_occupied: "原片位置被其他内容占用",
  user_skip: "已选择跳过",
  local_environment: "本机环境可用",
};

export function planReasonLabel(reason: string | undefined): string {
  if (!reason) return "";
  return PLAN_REASON_LABELS[reason] ?? reason;
}

export const PLAN_KIND_LABELS: Record<string, string> = {
  original: "原片",
  lut: "LUT",
  composition_asset: "合成素材/标识",
  version_snapshot: "固定版本快照",
  font: "字体",
  model: "模型",
  generative_object: "生成对象",
  auto_mask: "自动覆盖蒙版",
  person_mask: "人物覆盖",
  skin_mask: "皮肤蒙版",
  warp_object: "形变对象",
  makeup_mask: "美妆蒙版",
  depth_object: "深度对象",
  range_object: "范围对象",
};

export function planKindLabel(kind: string): string {
  return PLAN_KIND_LABELS[kind] ?? kind;
}

export const EDIT_GROUP_LABELS: Record<string, string> = {
  global: "全局参数",
  crop_framing: "裁剪与构图",
  local_regions: "局部选区",
  repair: "修补与蒙版",
  color: "曲线与颜色",
  lut: "LUT",
  portrait: "人像精修",
  composition: "合成与图层",
  lens_blur: "景深与虚化",
  generative: "生成式处理",
  input_raw_hdr: "输入/RAW/HDR",
  canvas: "画幅与背景",
  photos: "照片引用与修订",
  text: "文字与题签",
  objects: "对象与版式",
};

export function editGroupLabel(group: string): string {
  return EDIT_GROUP_LABELS[group] ?? group;
}

export function describeEditComparison(comparison: SelectiveEditComparison | undefined): string {
  if (!comparison) return "编辑差异：无法比较。";
  if (comparison.basis === "no_target") return "编辑差异：目标库暂无同源对象，将按备份内容新增。";
  if (comparison.basis === "unreadable") return "编辑差异：无法比较（正文不可读），仍显示可核实的范围。";
  if (comparison.changedGroups.length === 0) {
    return `编辑差异：与目标${comparison.targetRevision !== undefined ? `修订 ${comparison.targetRevision}` : "对象"}一致。`;
  }
  const groups = comparison.changedGroups.map(editGroupLabel).join("、");
  const target = comparison.targetResource ? `（对比目标 ${comparison.targetResource}）` : "";
  return `编辑差异：${groups}${target}`;
}

export function blockerFailureLabel(code: string): string {
  const labels: Record<string, string> = {
    original_offline: "原片离线或不可读，需要重连",
    original_mismatch: "所选文件与原片内容不符",
    original_unreadable: "原片无法读取",
    font_missing: "缺少所需字体，请安装后重试",
    font_unverifiable: "暂时无法核对字体，仅能按已保存字体族标识查验",
    payload_missing: "随包载荷缺失",
    payload_changed: "随包载荷内容与身份不符",
    payload_unreadable: "随包载荷不可读",
    foreground_mask_missing: "前景覆盖对象缺失",
    foreground_mask_mismatch: "前景覆盖与所选修法不一致",
    object_missing: "档库对象缺失",
    asset_external_unverified: "外部素材尚未核验",
    model_unverifiable: "模型标识无法核验",
    "selective.incompatible_document": "照片修订结构不兼容",
    "selective.incompatible_layout": "排版作品结构不兼容",
    "selective.revision_missing": "缺少所选照片修订",
    "selective.source_missing": "缺少照片来源记录",
    "selective.foreground_mask_mismatch": "前景覆盖与所选修法不一致",
    "selective.foreground_mask_missing": "前景覆盖缺失",
    "selective.foreground_mask_unverified": "前景覆盖未核验",
    "selective.foreground_binding_missing": "前景缺少照片绑定",
    "selective.layout_mask_unsupported": "画框布局蒙版当前不支持同源装配",
    "selective.caption_source_missing": "题签来源框不存在",
    "selective.caption_source_unbound": "题签来源框未绑定照片",
    "selective.extend_source_missing": "延展背景来源框不存在",
    "selective.extend_source_unbound": "延展背景来源框未绑定照片",
    "selective.pending_source_missing": "待放照片缺少来源",
    "selective.photo_reference_invalid": "照片引用无效",
  };
  return labels[code] ?? code;
}

export function parsePlan(payload: unknown): SelectivePlan | null {
  if (!payload || typeof payload !== "object") return null;
  const raw = payload as Record<string, unknown>;
  if (typeof raw.candidateId !== "string" || !raw.candidateId) return null;
  const str = (value: unknown): string => (typeof value === "string" ? value : "");
  const optStr = (value: unknown): string | undefined => (typeof value === "string" && value ? value : undefined);
  const num = (value: unknown): number | undefined => (typeof value === "number" && Number.isFinite(value) ? value : undefined);
  const arr = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);
  const parseAction = (value: unknown): string => (typeof value === "string" ? value : "blocked");
  const parseOptions = (value: unknown): string[] => arr(value).filter((entry): entry is string => typeof entry === "string");
  const parseBlocker = (entry: unknown): SelectivePlanBlocker | null => {
    if (!entry || typeof entry !== "object") return null;
    const item = entry as Record<string, unknown>;
    const code = str(item.code);
    if (!code) return null;
    return {
      code,
      dependencyKind: optStr(item.dependencyKind),
      identity: optStr(item.identity),
      displayName: optStr(item.displayName),
      availability: optStr(item.availability),
      verificationScope: optStr(item.verificationScope),
      component: str(item.component),
      role: optStr(item.role),
      required: item.required !== false,
    };
  };
  const parseBlockerList = (value: unknown): SelectivePlanBlocker[] =>
    arr(value).map(parseBlocker).filter((entry): entry is SelectivePlanBlocker => entry !== null);
  const verificationRaw = raw.verification && typeof raw.verification === "object" ? (raw.verification as Record<string, unknown>) : {};
  const verificationItems: SelectivePlanVerificationItem[] = [];
  for (const entry of arr(verificationRaw.items)) {
    if (!entry || typeof entry !== "object") continue;
    const item = entry as Record<string, unknown>;
    const itemId = str(item.itemId);
    if (!itemId) continue;
    verificationItems.push({
      itemId,
      itemKind: str(item.itemKind),
      displayName: str(item.displayName),
      revision: num(item.revision) ?? 0,
      ready: item.ready === true,
      blockers: parseBlockerList(item.blockers),
      warnings: parseBlockerList(item.warnings),
    });
  }
  const items: SelectivePlanItem[] = [];
  for (const entry of arr(raw.items)) {
    if (!entry || typeof entry !== "object") continue;
    const item = entry as Record<string, unknown>;
    const itemId = str(item.itemId);
    if (!itemId) continue;
    let editComparison: SelectiveEditComparison | undefined;
    if (item.editComparison && typeof item.editComparison === "object") {
      const comp = item.editComparison as Record<string, unknown>;
      editComparison = {
        basis: str(comp.basis) || "unreadable",
        targetResource: optStr(comp.targetResource),
        targetRevision: num(comp.targetRevision),
        changedGroups: arr(comp.changedGroups).filter((group): group is string => typeof group === "string"),
      };
    }
    items.push({
      itemId,
      itemKind: str(item.itemKind),
      displayName: str(item.displayName),
      revision: num(item.revision) ?? 0,
      action: parseAction(item.action),
      options: parseOptions(item.options),
      targetName: optStr(item.targetName),
      targetResource: optStr(item.targetResource),
      targetVariantId: optStr(item.targetVariantId),
      targetRevision: num(item.targetRevision),
      reason: optStr(item.reason),
      editComparison,
    });
  }
  const photoInputs: SelectivePlanPhotoInput[] = [];
  for (const entry of arr(raw.photoInputs)) {
    if (!entry || typeof entry !== "object") continue;
    const input = entry as Record<string, unknown>;
    const contentId = str(input.contentId);
    if (!contentId) continue;
    photoInputs.push({
      contentId,
      sourcePath: str(input.sourcePath),
      variantId: str(input.variantId),
      revision: num(input.revision) ?? 0,
      documentOrigin: str(input.documentOrigin),
      baseline: input.baseline === true,
      displayName: optStr(input.displayName),
      action: parseAction(input.action),
      options: parseOptions(input.options),
      targetVariantId: optStr(input.targetVariantId),
      targetRevision: num(input.targetRevision),
      targetName: optStr(input.targetName),
      targetSourceId: num(input.targetSourceId),
      reason: optStr(input.reason),
      itemIds: arr(input.itemIds).filter((id): id is string => typeof id === "string"),
    });
  }
  const resources: SelectivePlanResource[] = [];
  for (const entry of arr(raw.resources)) {
    if (!entry || typeof entry !== "object") continue;
    const resource = entry as Record<string, unknown>;
    const identity = str(resource.identity);
    if (!identity) continue;
    resources.push({
      kind: str(resource.kind),
      identity,
      contentId: optStr(resource.contentId),
      interpretation: optStr(resource.interpretation),
      displayName: optStr(resource.displayName),
      action: parseAction(resource.action),
      options: parseOptions(resource.options),
      targetIdentity: optStr(resource.targetIdentity),
      targetName: optStr(resource.targetName),
      landingPath: optStr(resource.landingPath),
      reason: optStr(resource.reason),
      itemIds: arr(resource.itemIds).filter((id): id is string => typeof id === "string"),
    });
  }
  const diagnostics: SelectivePlanDiagnostic[] = [];
  for (const entry of arr(raw.diagnostics)) {
    if (!entry || typeof entry !== "object") continue;
    const diagnostic = entry as Record<string, unknown>;
    const code = str(diagnostic.code);
    if (!code) continue;
    diagnostics.push({
      code,
      itemId: optStr(diagnostic.itemId),
      component: optStr(diagnostic.component),
      identity: optStr(diagnostic.identity),
      detail: optStr(diagnostic.detail),
    });
  }
  return {
    planId: optStr(raw.planId),
    planDigest: optStr(raw.planDigest),
    candidateId: raw.candidateId,
    targetLibraryName: str(raw.targetLibraryName),
    targetLibraryPath: str(raw.targetLibraryPath),
    items,
    photoInputs,
    resources,
    diagnostics,
    possibleRemovals: arr(raw.possibleRemovals).filter((item): item is string => typeof item === "string"),
    verification: {
      readyItemIds: arr(verificationRaw.readyItemIds).filter((id): id is string => typeof id === "string"),
      blockedItemIds: arr(verificationRaw.blockedItemIds).filter((id): id is string => typeof id === "string"),
      items: verificationItems,
    },
  };
}

export function planFailureMessage(error: unknown): string {
  const text = errorText(error);
  if (/stale|candidate_stale|no_candidate|plan_expired/i.test(text)) {
    return "候选、目标库或所涉修订已变化，请重新核对计划。";
  }
  if (/item_missing|item_invalid/i.test(text)) {
    return "所选条目已不存在或不合法，请重新勾选。";
  }
  return `核对计划失败：${text || "未知错误"}`;
}

export function parseRestoreResult(payload: unknown): SelectiveRestoreResult | null {
  if (!payload || typeof payload !== "object") return null;
  const raw = payload as Record<string, unknown>;
  if (typeof raw.opId !== "string" || !raw.opId) return null;
  const items: SelectiveRestoreResultItem[] = [];
  for (const entry of Array.isArray(raw.items) ? raw.items : []) {
    if (!entry || typeof entry !== "object") continue;
    const item = entry as Record<string, unknown>;
    if (typeof item.itemId !== "string") continue;
    items.push({
      itemId: item.itemId,
      itemKind: typeof item.itemKind === "string" ? item.itemKind : "",
      displayName: typeof item.displayName === "string" ? item.displayName : "",
      action: typeof item.action === "string" ? item.action : "",
      status: typeof item.status === "string" ? item.status : "",
      targetId: typeof item.targetId === "string" ? item.targetId : "",
      targetVariantId: typeof item.targetVariantId === "string" ? item.targetVariantId : undefined,
      targetRevision: typeof item.targetRevision === "number" ? item.targetRevision : undefined,
      reason: typeof item.reason === "string" ? item.reason : undefined,
    });
  }
  return {
    opId: raw.opId,
    candidateId: typeof raw.candidateId === "string" ? raw.candidateId : "",
    targetGeneration: typeof raw.targetGeneration === "string" ? raw.targetGeneration : "",
    planDigest: typeof raw.planDigest === "string" ? raw.planDigest : "",
    createdAt: typeof raw.createdAt === "number" ? raw.createdAt : 0,
    items,
  };
}

export function confirmFailureMessage(error: unknown): string {
  const text = errorText(error);
  if (/plan_stale|target_changed|plan_blocked|plan_missing|stale/i.test(text)) {
    return "目标库、所涉修订或依赖已变化，计划已失效；请重新核对计划。";
  }
  if (/space_insufficient/i.test(text)) return "目标卷空间不足，请换位置或清理空间后重试。";
  if (/target_not_writable/i.test(text)) return "目标位置不可写，请换位置或检查权限后重试。";
  if (/target_occupied/i.test(text)) return "目标位置已被其他内容占用，请换位置或重新核对落点。";
  if (/volume_offline/i.test(text)) return "目标卷已离线，请重新连接后重试。";
  if (/volume_unsupported/i.test(text)) return "目标卷不支持无覆盖发布，请改选位置。";
  if (/resource_retired/i.test(text)) return "所需资源已回收，请重新核对或重新导入后重试。";
  return `恢复失败：${text || "未知错误"}`;
}

export function createSelectiveRestore(deps: SelectiveRestoreDeps): SelectiveRestoreController {
  const doc = deps.document;
  const invoke = deps.invoke;
  const get = (id: string) => doc.getElementById(id);
  const dialog = get("selective-restore-dialog");
  const list = get("selective-restore-recents");
  const statusLine = get("selective-restore-status");
  const meta = get("selective-restore-meta");
  const chooseButton = get("selective-restore-choose") as HTMLButtonElement | null;
  const openButton = get("selective-restore-open") as HTMLButtonElement | null;
  const closeButton = get("selective-restore-close") as HTMLButtonElement | null;
  const catalogPanel = get("selective-restore-catalog");
  const searchInput = get("selective-restore-search") as HTMLInputElement | null;
  const catalogNote = get("selective-restore-catalog-note");
  const itemsList = get("selective-restore-items");
  const moreButton = get("selective-restore-more") as HTMLButtonElement | null;
  const previewBox = get("selective-restore-preview");
  const previewImg = get("selective-restore-preview-img") as HTMLImageElement | null;
  const previewNote = get("selective-restore-preview-note");
  const planButton = get("selective-restore-plan") as HTMLButtonElement | null;
  const confirmPanel = get("selective-restore-confirm");
  const targetLine = get("selective-restore-target");
  const missingLine = get("selective-restore-missing");
  const planItemsEl = get("selective-restore-plan-items");
  const planPhotosEl = get("selective-restore-plan-photos");
  const planResourcesEl = get("selective-restore-plan-resources");
  const removalsLine = get("selective-restore-removals");
  const planNote = get("selective-restore-plan-note");
  const confirmBackButton = get("selective-restore-confirm-back") as HTMLButtonElement | null;
  const refreshButton = get("selective-restore-refresh") as HTMLButtonElement | null;
  const submitButton = get("selective-restore-confirm-submit") as HTMLButtonElement | null;
  const resultPanel = get("selective-restore-result");
  const resultNote = get("selective-restore-result-note");
  const resultItems = get("selective-restore-result-items");

  const pageLimit = Math.min(200, Math.max(1, deps.pageLimit ?? DEFAULT_PAGE_LIMIT));
  const previewEdge = Math.max(96, Math.min(1024, deps.previewMaxEdge ?? DEFAULT_PREVIEW_EDGE));
  const createObjectUrl =
    deps.createObjectUrl ??
    ((bytes: Uint8Array) => URL.createObjectURL(new Blob([bytes as BlobPart], { type: "image/png" })));
  const revokeObjectUrl = deps.revokeObjectUrl ?? ((url: string) => URL.revokeObjectURL(url));
  const pickReconnect =
    deps.pickReconnect ??
    (async () => {
      if (!invoke) return null;
      const chosen = await invoke("plugin:dialog|open", {
        options: { title: "选择重连的原片", multiple: false },
      }).catch(() => null);
      const path = Array.isArray(chosen) ? chosen[0] : chosen;
      return typeof path === "string" && path ? path : null;
    });

  let phase: SelectiveRestoreState["phase"] = "closed";
  let recents: SelectiveRecentryEntry[] = [];
  let selectedIndex = -1;
  let busy = false;
  let candidate: SelectiveCandidateView | null = null;
  let error = "";
  let generation = 0;
  let catalogSeq = 0;
  let previewSeq = 0;
  let planSeq = 0;
  let disposed = false;
  const selectedItemIds = new Set<string>();
  const planRenames = new Map<string, string>();
  const planSkips = new Set<string>();
  const planReconnects: SelectiveReconnectRequest[] = [];
  let planState: SelectivePlanState = { phase: "idle", plan: null, message: "" };
  let confirming = false;
  let lastResult: SelectiveRestoreResult | null = null;

  let catalogQuery = "";
  let catalog: SelectiveCatalogState = {
    query: "",
    items: [],
    totalItems: 0,
    matchedItems: 0,
    hasMore: false,
    loading: false,
    error: "",
    selectedItemId: null,
  };
  let preview: SelectivePreviewState = { itemId: null, phase: "idle", url: null, meta: null, message: "" };
  let previewUrl: string | null = null;

  function setStatus(text: string): void {
    error = "";
    if (statusLine) statusLine.textContent = text;
    deps.onStatus?.(text);
  }

  function setError(text: string): void {
    error = text;
    if (statusLine) statusLine.textContent = text;
  }

  function renderMeta(): void {
    if (!meta) return;
    if (candidate) {
      const when = formatTime(candidate.createdAt);
      const parts = [`备份时间：${when}`];
      if (typeof candidate.photoCount === "number") parts.push(`照片 ${candidate.photoCount} 张`);
      if (typeof candidate.workCount === "number") parts.push(`排版作品 ${candidate.workCount} 个`);
      if (candidate.targetLibraryName) parts.push(`目标档库：${candidate.targetLibraryName}`);
      meta.textContent = parts.join(" · ");
      return;
    }
    meta.textContent = "从近期副本选择一份，查看其中已保存的照片方案和排版作品；整库恢复仍可在「备份与恢复」中使用。";
  }

  function renderList(): void {
    if (!list) return;
    list.replaceChildren();
    if (recents.length === 0) {
      const empty = doc.createElement("div");
      empty.setAttribute("role", "listitem");
      empty.className = "dlg-note";
      empty.textContent = "暂无近期副本；可点「选择其他备份…」挑选完整备份目录或旧单文件。";
      list.append(empty);
      if (openButton) openButton.disabled = true;
      return;
    }
    recents.forEach((entry, index) => {
      const row = doc.createElement("button");
      row.type = "button";
      row.setAttribute("role", "option");
      row.setAttribute("aria-selected", String(index === selectedIndex));
      row.className = "settings-key-row";
      row.dataset.index = String(index);
      row.textContent = recentEntryLabel(entry);
      row.addEventListener("click", () => {
        if (busy) return;
        select(index);
      });
      row.addEventListener("dblclick", () => {
        if (busy) return;
        void openCandidateAt(index);
      });
      list.append(row);
    });
    if (openButton) openButton.disabled = busy || selectedIndex < 0 || recents.length === 0;
  }

  function select(index: number): void {
    if (recents.length === 0) {
      selectedIndex = -1;
      renderList();
      return;
    }
    const clamped = Math.max(0, Math.min(recents.length - 1, index));
    selectedIndex = clamped;
    if (!list) return;
    const rows = Array.from(list.querySelectorAll<HTMLElement>("[role='option']"));
    rows.forEach((row, i) => {
      row.setAttribute("aria-selected", String(i === clamped));
      const maybeScroll = row as HTMLElement & { scrollIntoView?: (options?: { block?: string }) => void };
      if (i === clamped) maybeScroll.scrollIntoView?.({ block: "nearest" });
    });
  }

  function catalogNoteText(): string {
    if (catalog.error) return `读取备份目录失败：${catalog.error}`;
    if (catalog.loading && catalog.items.length === 0) return "正在读取备份目录…";
    if (catalog.totalItems === 0) return "此备份中没有已保存的照片方案或排版作品。";
    if (catalog.matchedItems === 0) return `没有匹配「${catalogQuery.trim()}」的条目。`;
    const shown = `已显示 ${catalog.items.length} 项`;
    if (catalogQuery.trim()) {
      return `匹配 ${catalog.matchedItems} 项 / 共 ${catalog.totalItems} 项 · ${shown}`;
    }
    return `共 ${catalog.totalItems} 项（照片方案与排版作品）· ${shown}`;
  }

  function renderPlanButtons(): void {
    if (planButton) {
      planButton.hidden = !(candidate && phase === "catalog");
      planButton.disabled = busy || selectedItemIds.size === 0;
      planButton.textContent =
        selectedItemIds.size > 0
          ? `核对所选（${selectedItemIds.size} 项）…`
          : "核对所选与目标库…";
    }
    const confirmVisible = Boolean(candidate && phase === "confirm" && planState.plan && planState.phase === "ready");
    if (confirmBackButton) confirmBackButton.hidden = !confirmVisible;
    if (refreshButton) refreshButton.hidden = !confirmVisible;
    if (submitButton) {
      submitButton.hidden = !confirmVisible;
      const plan = planState.plan;
      submitButton.disabled =
        !confirmVisible ||
        confirming ||
        !plan ||
        plan.verification.blockedItemIds.length > 0;
      submitButton.textContent = confirming ? "正在恢复…" : "确认恢复";
    }
    if (resultPanel) resultPanel.hidden = !lastResult;
  }

  function renderCatalog(): void {
    if (catalogPanel) catalogPanel.hidden = !(candidate && phase === "catalog");
    renderPlanButtons();
    if (catalogNote) catalogNote.textContent = candidate ? catalogNoteText() : "";
    if (moreButton) {
      const remaining = Math.max(0, catalog.matchedItems - catalog.items.length);
      moreButton.hidden = !catalog.hasMore;
      moreButton.disabled = catalog.loading;
      moreButton.textContent = remaining > 0 ? `加载更多（剩余 ${remaining} 项）` : "加载更多";
    }
    if (!itemsList) return;
    itemsList.replaceChildren();
    if (!candidate) return;
    if (catalog.items.length === 0) {
      const empty = doc.createElement("div");
      empty.setAttribute("role", "listitem");
      empty.className = "dlg-note";
      empty.textContent =
        catalog.totalItems === 0
          ? "此备份没有可恢复的已保存条目。"
          : catalog.matchedItems === 0
            ? "没有匹配的条目，可修改查找词。"
            : catalog.loading
              ? "正在读取…"
              : "";
      itemsList.append(empty);
      return;
    }
    catalog.items.forEach((item) => {
      const row = doc.createElement("div");
      row.setAttribute("role", "option");
      row.setAttribute("aria-selected", String(item.itemId === catalog.selectedItemId));
      row.className = "settings-key-row";
      row.dataset.itemId = item.itemId;
      row.dataset.itemKind = item.itemKind;
      row.dataset.revision = String(item.revision);
      const checkbox = doc.createElement("input") as HTMLInputElement;
      checkbox.type = "checkbox";
      checkbox.className = "selective-select";
      checkbox.dataset.selectItemId = item.itemId;
      checkbox.checked = selectedItemIds.has(item.itemId);
      checkbox.setAttribute("aria-label", `勾选 ${item.displayName}`);
      checkbox.addEventListener("click", (event) => {
        (event as Event).stopPropagation?.();
      });
      checkbox.addEventListener("change", () => {
        void toggleSelection(item.itemId, Boolean(checkbox.checked));
      });
      const label = doc.createElement("span");
      label.className = "selective-item-label";
      label.textContent = catalogItemLabel(item);
      row.append(checkbox, label);
      row.addEventListener("click", () => {
        void selectItem(item.itemId);
      });
      itemsList.append(row);
    });
  }

  function renderCatalogSelection(): void {
    if (!itemsList) return;
    const rows = Array.from(itemsList.querySelectorAll<HTMLElement>("[role='option']"));
    rows.forEach((row) => {
      const selected = row.dataset.itemId === catalog.selectedItemId;
      row.setAttribute("aria-selected", String(selected));
      if (selected) {
        const maybeScroll = row as HTMLElement & { scrollIntoView?: (options?: { block?: string }) => void };
        maybeScroll.scrollIntoView?.({ block: "nearest" });
      }
    });
  }

  function renderPreview(): void {
    if (previewBox) previewBox.dataset.state = preview.phase;
    if (previewImg) {
      if (preview.phase === "ready" && preview.url) {
        previewImg.src = preview.url;
        previewImg.hidden = false;
        previewImg.alt = preview.meta ? `${preview.meta.displayName} 预览` : "备份条目预览";
      } else {
        previewImg.hidden = true;
        previewImg.alt = "";
        if (typeof previewImg.removeAttribute === "function") previewImg.removeAttribute("src");
      }
    }
    if (previewNote) previewNote.textContent = preview.message;
  }

  function releasePreviewUrl(): void {
    if (previewUrl) {
      revokeObjectUrl(previewUrl);
      previewUrl = null;
    }
  }

  function resetCatalog(clearSearch: boolean): void {
    catalogSeq += 1;
    previewSeq += 1;
    releasePreviewUrl();
    if (clearSearch) {
      catalogQuery = "";
      if (searchInput) searchInput.value = "";
    }
    catalog = {
      query: catalogQuery,
      items: [],
      totalItems: 0,
      matchedItems: 0,
      hasMore: false,
      loading: false,
      error: "",
      selectedItemId: null,
    };
    preview = { itemId: null, phase: "idle", url: null, meta: null, message: "" };
    renderCatalog();
    renderPreview();
  }

  async function loadCatalog(reset: boolean, myGeneration: number): Promise<void> {
    if (!invoke || !candidate) return;
    const candidateId = candidate.candidateId;
    const offset = reset ? 0 : catalog.items.length;
    const query = catalogQuery;
    const requestSeq = ++catalogSeq;
    if (reset) {
      previewSeq += 1;
      releasePreviewUrl();
      preview = { itemId: null, phase: "idle", url: null, meta: null, message: "" };
      catalog = {
        query,
        items: [],
        totalItems: 0,
        matchedItems: 0,
        hasMore: false,
        loading: true,
        error: "",
        selectedItemId: null,
      };
      renderPreview();
    } else {
      catalog = { ...catalog, loading: true, error: "" };
    }
    if (previewBox) previewBox.dataset.state = preview.phase;
    renderCatalog();
    try {
      const payload = await invoke("prod_selective_restore_catalog", {
        candidateId,
        query,
        offset,
        limit: pageLimit,
      });
      if (requestSeq !== catalogSeq || myGeneration !== generation) return;
      const page = parseCatalogPage(payload);
      if (!page) throw new Error("selective_restore.catalog_invalid");
      if (page.candidateId && page.candidateId !== candidateId) return;
      const merged = reset ? page.items : [...catalog.items, ...page.items];
      catalog = {
        query,
        items: merged,
        totalItems: page.totalItems,
        matchedItems: page.matchedItems,
        hasMore: page.hasMore,
        loading: false,
        error: "",
        selectedItemId: catalog.selectedItemId && merged.some((item) => item.itemId === catalog.selectedItemId)
          ? catalog.selectedItemId
          : null,
      };
      renderCatalog();
      renderCatalogSelection();
    } catch (catalogError) {
      if (requestSeq !== catalogSeq || myGeneration !== generation) return;
      catalog = {
        ...catalog,
        loading: false,
        error: isStaleError(catalogError) ? "候选已过期，请重新选择副本" : errorText(catalogError),
      };
      renderCatalog();
    }
  }

  async function requestPreview(item: SelectiveCatalogItem, myGeneration: number): Promise<void> {
    if (!invoke || !candidate) return;
    const candidateId = candidate.candidateId;
    const seq = ++previewSeq;
    releasePreviewUrl();
    preview = { itemId: item.itemId, phase: "loading", url: null, meta: null, message: "正在生成预览…" };
    renderPreview();
    try {
      const reply = await invoke("prod_selective_restore_preview", {
        req: {
          candidateId,
          itemId: item.itemId,
          expectedRevision: item.revision,
          expectedRevisionToken: item.revisionToken,
          maxEdge: previewEdge,
        },
      });
      // 迟到帧：换选中项、换查找词、换候选或关闭后到达的结果直接丢弃，不创建对象 URL。
      if (seq !== previewSeq || myGeneration !== generation) return;
      const decoded = decodePreviewReply(reply as ArrayBuffer | Uint8Array);
      const meta = decoded.meta as unknown as SelectivePreviewMeta;
      if (meta.itemId && meta.itemId !== item.itemId) return;
      if (meta.revision !== item.revision || (meta.revisionToken && meta.revisionToken !== item.revisionToken)) {
        preview = {
          itemId: item.itemId,
          phase: "failed",
          url: null,
          meta: null,
          message: "条目修订已变化，预览未采用；请重新查找后再选择。",
        };
        renderPreview();
        return;
      }
      const url = createObjectUrl(decoded.bytes);
      previewUrl = url;
      const summary = `${meta.displayName || item.displayName} · 修订 ${meta.revision} · ${meta.outputWidth}×${meta.outputHeight}`;
      preview = { itemId: item.itemId, phase: "ready", url, meta, message: `预览：${summary}` };
      renderPreview();
    } catch (previewError) {
      if (seq !== previewSeq || myGeneration !== generation) return;
      preview = {
        itemId: item.itemId,
        phase: "failed",
        url: null,
        meta: null,
        message: previewFailureMessage(previewError),
      };
      renderPreview();
    }
  }

  async function selectItemAt(index: number): Promise<void> {
    if (!candidate || catalog.items.length === 0) return;
    const clamped = Math.max(0, Math.min(catalog.items.length - 1, index));
    const item = catalog.items[clamped];
    catalog.selectedItemId = item.itemId;
    renderCatalogSelection();
    await requestPreview(item, generation);
  }

  async function selectItem(itemId: string): Promise<void> {
    const index = catalog.items.findIndex((item) => item.itemId === itemId);
    if (index < 0) return;
    await selectItemAt(index);
  }

  async function search(query: string): Promise<void> {
    if (!candidate) return;
    catalogQuery = typeof query === "string" ? query : "";
    if (searchInput && searchInput.value !== catalogQuery) searchInput.value = catalogQuery;
    await loadCatalog(true, generation);
  }

  async function loadMore(): Promise<void> {
    if (!candidate || catalog.loading || !catalog.hasMore) return;
    await loadCatalog(false, generation);
  }

  function resetSelectionAndPlan(): void {
    planSeq += 1;
    selectedItemIds.clear();
    planRenames.clear();
    planSkips.clear();
    planReconnects.splice(0, planReconnects.length);
    planState = { phase: "idle", plan: null, message: "" };
    confirming = false;
    lastResult = null;
    renderResult();
    renderConfirm();
  }

  function blockerLine(prefix: string, blocker: SelectivePlanBlocker): string {
    const kind = blocker.dependencyKind ? ` · ${planKindLabel(blocker.dependencyKind)}` : "";
    const identity = blocker.identity ? `（${blocker.identity}）` : "";
    const scope = blocker.verificationScope ? ` · 验证范围 ${blocker.verificationScope}` : "";
    return `${prefix}：${blockerFailureLabel(blocker.code)}${kind}${identity} · 部件 ${blocker.component}${scope}`;
  }

  function missingText(plan: SelectivePlan): string {
    const lines: string[] = [];
    for (const item of plan.verification.items) {
      for (const blocker of item.blockers) {
        lines.push(`「${item.displayName}」${blockerLine("受阻", blocker)}`);
      }
      for (const blocker of item.warnings) {
        lines.push(`「${item.displayName}」${blockerLine("缺件提示（仅重新启用时需）", blocker)}`);
      }
    }
    return lines.length > 0 ? lines.join("；") : "缺失项：无；必要依赖均已核验。";
  }

  function verificationItem(plan: SelectivePlan, itemId: string): SelectivePlanVerificationItem | null {
    return plan.verification.items.find((item) => item.itemId === itemId) ?? null;
  }

  function buildPlanItemRow(item: SelectivePlanItem, plan: SelectivePlan): HTMLElement {
    const row = doc.createElement("div");
    row.setAttribute("role", "listitem");
    row.className = "selective-plan-row";
    row.dataset.itemId = item.itemId;
    row.dataset.action = item.action;
    const label = doc.createElement("span");
    label.className = "selective-plan-label";
    const kind = item.itemKind === "layout" ? "排版作品" : "照片方案";
    const name = item.targetName ? ` · 名称：${item.targetName}` : "";
    const target = item.targetResource ? ` · 目标：${item.targetResource}` : "";
    const reason = item.reason ? ` · ${planReasonLabel(item.reason)}` : "";
    label.textContent = `${kind} · ${item.displayName}（修订 ${item.revision}）→ ${planActionLabel(item.action)}${name}${target}${reason}`;
    row.append(label);
    if (item.editComparison) {
      const diff = doc.createElement("span");
      diff.className = "selective-plan-diff";
      diff.textContent = describeEditComparison(item.editComparison);
      row.append(diff);
    }
    const verification = verificationItem(plan, item.itemId);
    if (verification) {
      for (const blocker of verification.blockers) {
        const blockerEl = doc.createElement("span");
        blockerEl.className = "selective-plan-blocker";
        blockerEl.dataset.blockerCode = blocker.code;
        blockerEl.textContent = blockerLine("受阻", blocker);
        row.append(blockerEl);
        if (blocker.dependencyKind === "original" && blocker.identity) {
          const reconnect = doc.createElement("button");
          reconnect.type = "button";
          reconnect.className = "selective-plan-reconnect";
          reconnect.dataset.reconnectIdentity = blocker.identity;
          reconnect.textContent = "重连原片…";
          reconnect.addEventListener("click", () => {
            void pickReconnectFor(blocker);
          });
          row.append(reconnect);
        } else if (blocker.dependencyKind === "font") {
          const recheck = doc.createElement("button");
          recheck.type = "button";
          recheck.className = "selective-plan-refresh-font";
          recheck.addEventListener("click", () => {
            void requestPlan();
          });
          recheck.textContent = "安装后重新核对字体";
          row.append(recheck);
        }
      }
      for (const warning of verification.warnings) {
        const warningEl = doc.createElement("span");
        warningEl.className = "selective-plan-warning";
        warningEl.dataset.blockerCode = warning.code;
        warningEl.textContent = blockerLine("提示", warning);
        row.append(warningEl);
      }
    }
    if (["add_new", "add_variant", "add_copy"].includes(item.action)) {
      const rename = doc.createElement("input") as HTMLInputElement;
      rename.type = "text";
      rename.className = "selective-plan-rename";
      rename.dataset.renameItemId = item.itemId;
      rename.value = planRenames.get(item.itemId) ?? item.targetName ?? "";
      rename.setAttribute("aria-label", `名称：${item.displayName}`);
      rename.addEventListener("change", () => {
        void renameItem(item.itemId, rename.value);
      });
      row.append(rename);
    }
    const skipBox = doc.createElement("input") as HTMLInputElement;
    skipBox.type = "checkbox";
    skipBox.className = "selective-plan-skip";
    skipBox.dataset.skipItemId = item.itemId;
    skipBox.checked = planSkips.has(item.itemId);
    skipBox.addEventListener("change", () => {
      void setSkipped(item.itemId, Boolean(skipBox.checked));
    });
    const skipText = doc.createElement("span");
    skipText.textContent = "跳过本项目";
    row.append(skipBox, skipText);
    return row;
  }

  function buildPhotoPlanRow(input: SelectivePlanPhotoInput): HTMLElement {
    const row = doc.createElement("div");
    row.setAttribute("role", "listitem");
    row.className = "selective-plan-photo-row";
    row.dataset.contentId = input.contentId;
    row.dataset.revision = String(input.revision);
    row.dataset.action = input.action;
    const attached = input.itemIds.some((id) => id.startsWith("layout:")) && !input.itemIds.some((id) => id.startsWith("photo:"));
    row.dataset.attached = String(attached);
    const name = input.displayName || input.sourcePath || input.contentId;
    const variant = input.variantId ? `方案 ${input.variantId}` : "原片解释";
    const baseline = input.baseline || input.revision === 0 ? " · 原片基线" : "";
    const targetVariant = input.targetVariantId
      ? ` · 目标方案 ${input.targetVariantId}@${input.targetRevision ?? 0}`
      : input.targetRevision !== undefined
        ? ` · 目标修订 ${input.targetRevision}`
        : "";
    const targetName = input.targetName ? ` · 名称 ${input.targetName}` : "";
    const reason = input.reason ? ` · ${planReasonLabel(input.reason)}` : "";
    const linked = input.itemIds.length > 0 ? ` · 关联 ${input.itemIds.join("、")}` : "";
    row.textContent = `${attached ? "附带照片修订" : "照片修订"}：${name} · ${variant} · 修订 ${input.revision}${baseline} · ${input.documentOrigin} → ${planActionLabel(input.action)}${targetVariant}${targetName}${reason}${linked}`;
    return row;
  }

  function buildResourcePlanRow(resource: SelectivePlanResource): HTMLElement {
    const row = doc.createElement("div");
    row.setAttribute("role", "listitem");
    row.className = "selective-plan-resource-row";
    row.dataset.kind = resource.kind;
    row.dataset.identity = resource.identity;
    row.dataset.action = resource.action;
    const name = resource.displayName || resource.identity;
    const target = resource.targetIdentity ? ` · 复用 ${resource.targetIdentity}` : "";
    const targetName = resource.targetName ? ` · 名称 ${resource.targetName}` : "";
    const landing = resource.landingPath ? ` · 落点 ${resource.landingPath}` : "";
    const reason = resource.reason ? ` · ${planReasonLabel(resource.reason)}` : "";
    row.textContent = `资源 ${planKindLabel(resource.kind)} · ${name} → ${planActionLabel(resource.action)}${target}${targetName}${landing}${reason}`;
    return row;
  }

  function renderConfirm(): void {
    renderPlanButtons();
    const plan = planState.plan;
    const visible = Boolean(candidate && phase === "confirm" && plan && planState.phase === "ready");
    if (confirmPanel) confirmPanel.hidden = !visible;
    if (!visible || !plan) return;
    if (targetLine) {
      targetLine.textContent = `目标档库：${plan.targetLibraryName || "当前档库"}（${plan.targetLibraryPath || "路径未知"}） · 本次选择 ${plan.items.length} 项`;
    }
    if (missingLine) missingLine.textContent = missingText(plan);
    if (planItemsEl) {
      planItemsEl.replaceChildren();
      if (plan.items.length === 0) {
        const empty = doc.createElement("div");
        empty.className = "dlg-note";
        empty.textContent = "尚未选择要恢复的项目。";
        planItemsEl.append(empty);
      } else {
        for (const item of plan.items) planItemsEl.append(buildPlanItemRow(item, plan));
      }
    }
    if (planPhotosEl) {
      planPhotosEl.replaceChildren();
      for (const input of plan.photoInputs) planPhotosEl.append(buildPhotoPlanRow(input));
    }
    if (planResourcesEl) {
      planResourcesEl.replaceChildren();
      for (const resource of plan.resources) planResourcesEl.append(buildResourcePlanRow(resource));
    }
    if (removalsLine) {
      removalsLine.textContent =
        plan.possibleRemovals.length === 0
          ? "可能移出的现有内容：无（恢复只新增对象或连接已核验对象）。"
          : `可能移出的现有内容：${plan.possibleRemovals.join("；")}`;
    }
    if (planNote) {
      const ready = plan.verification.readyItemIds.length;
      const blocked = plan.verification.blockedItemIds.length;
      const diagnostics = plan.diagnostics.length;
      planNote.textContent = `可恢复 ${ready} 项${blocked > 0 ? `，受阻 ${blocked} 项` : ""}${diagnostics > 0 ? `，诊断 ${diagnostics} 条` : ""}。确认前可调整选择、改名或重连。`;
    }
  }

  function renderResult(): void {
    if (!resultPanel || !resultNote || !resultItems) return;
    resultPanel.hidden = !lastResult;
    if (!lastResult) {
      resultItems.replaceChildren();
      return;
    }
    const result = lastResult;
    const added = result.items.filter((item) => item.status === "added").length;
    const reused = result.items.filter((item) => item.status === "reused").length;
    const skipped = result.items.filter((item) => item.status === "skipped").length;
    resultNote.textContent = `恢复结果：新增 ${added} 项，复用 ${reused} 项，跳过 ${skipped} 项。`;
    resultItems.replaceChildren();
    for (const item of result.items) {
      const row = doc.createElement("div");
      row.setAttribute("role", "listitem");
      row.className = "selective-result-row";
      row.dataset.itemId = item.itemId;
      row.dataset.status = item.status;
      row.dataset.targetId = item.targetId;
      const label = doc.createElement("span");
      const statusText =
        item.status === "added" ? "新增" : item.status === "reused" ? "复用已有" : item.status === "skipped" ? "跳过" : item.status;
      label.textContent = `${item.itemKind === "layout" ? "排版作品" : "照片方案"} · ${item.displayName} → ${statusText}${item.targetRevision !== undefined ? ` · 修订 ${item.targetRevision}` : ""}${item.reason ? ` · ${planReasonLabel(item.reason)}` : ""}`;
      row.append(label);
      if (item.status !== "skipped" && item.targetId) {
        const openButton = doc.createElement("button");
        openButton.type = "button";
        openButton.className = "selective-result-open";
        openButton.dataset.openTargetId = item.targetId;
        openButton.textContent = "打开结果";
        openButton.addEventListener("click", () => {
          void openResult(item);
        });
        row.append(openButton);
      }
      resultItems.append(row);
    }
  }

  async function loadRecentResults(): Promise<void> {
    if (!invoke) return;
    try {
      const payload = await invoke("prod_selective_restore_results");
      const list = Array.isArray(payload) ? payload : [];
      const latest = list.length > 0 ? parseRestoreResult(list[0]) : null;
      if (latest && !lastResult) {
        lastResult = latest;
        renderResult();
      }
    } catch {
      // 恢复结果查询失败不阻断选择性恢复主流程。
    }
  }

  async function confirmPlan(): Promise<void> {
    if (!invoke || !candidate || !planState.plan) return;
    if (planState.plan.verification.blockedItemIds.length > 0) {
      setStatus("尚有受阻项目，请先移除受阻项、重连或补齐依赖后再确认。");
      return;
    }
    if (!planState.plan.planId) {
      setError("计划缺少确认标识，请重新核对计划。");
      return;
    }
    const myGeneration = generation;
    const planId = planState.plan.planId;
    confirming = true;
    renderPlanButtons();
    setStatus("正在执行恢复…");
    try {
      const payload = await invoke("prod_selective_restore_confirm", { req: { planId } });
      if (myGeneration !== generation) return;
      confirming = false;
      const result = parseRestoreResult(payload);
      if (!result) throw new Error("selective_restore.result_invalid");
      lastResult = result;
      renderResult();
      renderConfirm();
      const added = result.items.filter((item) => item.status === "added").length;
      const reused = result.items.filter((item) => item.status === "reused").length;
      setStatus(`恢复完成：新增 ${added} 项，复用 ${reused} 项。`);
    } catch (confirmError) {
      if (myGeneration !== generation) return;
      confirming = false;
      const message = confirmFailureMessage(confirmError);
      const text = errorText(confirmError);
      if (/plan_stale|target_changed|plan_blocked|plan_missing/i.test(text)) {
        planState = { phase: "failed", plan: null, message };
        phase = "catalog";
        renderCatalog();
        renderConfirm();
      } else {
        renderPlanButtons();
      }
      setError(message);
    }
  }

  async function openResult(item: SelectiveRestoreResultItem): Promise<void> {
    if (!invoke) return;
    try {
      const targetKind = item.itemKind === "layout" ? "layout" : "photo";
      const opened = (await invoke("prod_selective_restore_open_result", {
        req: {
          targetKind,
          targetId: item.targetId,
          targetVariantId: targetKind === "photo" ? item.targetVariantId ?? item.targetId : null,
          targetRevision: item.targetRevision ?? null,
          abandonUnsaved: false,
        },
      })) as { opened?: boolean; revision?: number } | null;
      if (opened?.opened) {
        setStatus(`已定位恢复结果：${item.displayName}${opened.revision !== undefined ? ` · 修订 ${opened.revision}` : ""}`);
      }
    } catch (openError) {
      const text = errorText(openError);
      if (/unsaved_edits/i.test(text)) {
        setError("当前有未保存编辑，请先保存或明确放弃后再打开恢复结果。");
      } else if (/result_changed|result_missing/i.test(text)) {
        setError("恢复结果对象已变化或不存在，请重新查看恢复结果。");
      } else {
        setError(`打开恢复结果失败：${text}`);
      }
    }
  }

  async function requestPlan(): Promise<void> {
    if (!invoke || !candidate) return;
    if (selectedItemIds.size === 0) {
      setStatus("请先勾选要恢复的照片方案或排版作品");
      return;
    }
    const myGeneration = generation;
    const candidateId = candidate.candidateId;
    const seq = ++planSeq;
    planState = { phase: "loading", plan: planState.plan, message: "正在核对目标库与依赖…" };
    renderPlanButtons();
    setStatus("正在核对目标库与依赖…");
    try {
      const payload = await invoke("prod_selective_restore_plan", {
        req: {
          candidateId,
          selectedItemIds: Array.from(selectedItemIds),
          reconnects: planReconnects.map((entry) => ({ ...entry })),
          skippedItemIds: Array.from(planSkips),
          renames: Array.from(planRenames, ([itemId, name]) => ({ itemId, name })),
        },
      });
      if (seq !== planSeq || myGeneration !== generation) return;
      const parsed = parsePlan(payload);
      if (!parsed) throw new Error("selective_restore.plan_invalid");
      if (parsed.candidateId && parsed.candidateId !== candidateId) return;
      planState = { phase: "ready", plan: parsed, message: "" };
      phase = "confirm";
      renderCatalog();
      renderConfirm();
      const blocked = parsed.verification.blockedItemIds.length;
      setStatus(`计划已生成：可恢复 ${parsed.verification.readyItemIds.length} 项${blocked > 0 ? `，受阻 ${blocked} 项` : ""}`);
    } catch (planError) {
      if (seq !== planSeq || myGeneration !== generation) return;
      const message = planFailureMessage(planError);
      planState = { phase: "failed", plan: null, message };
      phase = "catalog";
      renderCatalog();
      renderConfirm();
      setError(message);
    }
  }

  function backToCatalog(): void {
    if (!candidate) return;
    planSeq += 1;
    phase = "catalog";
    planState = { phase: "idle", plan: null, message: "" };
    renderCatalog();
    renderConfirm();
    setStatus("可调整勾选、改名或重连后重新核对计划");
  }

  async function toggleSelection(itemId: string, selected?: boolean): Promise<void> {
    if (!candidate) return;
    const next = selected ?? !selectedItemIds.has(itemId);
    if (next) selectedItemIds.add(itemId);
    else selectedItemIds.delete(itemId);
    if (selectedItemIds.size === 0 && phase === "confirm") {
      backToCatalog();
      return;
    }
    if (phase === "confirm" || planState.phase === "ready") {
      await requestPlan();
    } else {
      renderCatalog();
      renderConfirm();
    }
  }

  async function renameItem(itemId: string, name: string): Promise<void> {
    if (!candidate) return;
    const trimmed = name.trim();
    if (trimmed) planRenames.set(itemId, trimmed);
    else planRenames.delete(itemId);
    if (phase === "confirm" || planState.phase === "ready") {
      await requestPlan();
    } else {
      renderConfirm();
    }
  }

  async function setSkipped(itemId: string, skipped: boolean): Promise<void> {
    if (!candidate) return;
    if (skipped) planSkips.add(itemId);
    else planSkips.delete(itemId);
    if (phase === "confirm" || planState.phase === "ready") {
      await requestPlan();
    } else {
      renderConfirm();
    }
  }

  async function reconnectOriginal(identity: string, path: string): Promise<void> {
    if (!candidate) return;
    const trimmed = path.trim();
    if (!trimmed) return;
    const existing = planReconnects.find(
      (entry) => entry.kind === "original" && entry.identity.toLowerCase() === identity.toLowerCase(),
    );
    if (existing) existing.path = trimmed;
    else planReconnects.push({ kind: "original", identity, path: trimmed });
    if (phase === "confirm" || planState.phase === "ready") {
      await requestPlan();
    } else {
      renderConfirm();
    }
  }

  async function pickReconnectFor(blocker: SelectivePlanBlocker): Promise<void> {
    if (blocker.dependencyKind === "original" && blocker.identity) {
      let path: string | null = null;
      try {
        path = await pickReconnect({
          dependencyKind: blocker.dependencyKind,
          identity: blocker.identity,
          code: blocker.code,
          component: blocker.component,
        });
      } catch {
        path = null;
      }
      if (path) await reconnectOriginal(blocker.identity, path);
      return;
    }
    await requestPlan();
  }

  async function closeCandidate(): Promise<void> {
    if (!candidate) return;
    candidate = null;
    resetSelectionAndPlan();
    resetCatalog(true);
    renderMeta();
    renderList();
    deps.onCandidateClosed?.();
    if (!invoke) return;
    try {
      await invoke("prod_selective_restore_close");
    } catch {
      // 释放失败不阻断后续选择；下次打开候选会重新建立暂存。
    }
  }

  async function loadRecents(myGeneration: number): Promise<void> {
    if (!invoke) {
      setError("当前环境无法读取近期副本");
      return;
    }
    try {
      const payload = await invoke("prod_auto_backup_status");
      if (myGeneration !== generation) return;
      recents = parseRecents(payload);
      selectedIndex = recents.length > 0 ? 0 : -1;
      renderList();
      setStatus(recents.length > 0 ? "" : "暂无近期副本；请选择其他备份");
    } catch (loadError) {
      if (myGeneration !== generation) return;
      recents = [];
      selectedIndex = -1;
      renderList();
      setError(`读取近期副本失败：${loadError instanceof Error ? loadError.message : String(loadError)}`);
    }
  }

  async function openCandidate(path: string, kind: string): Promise<void> {
    if (!invoke) {
      setError("当前环境无法打开备份候选");
      return;
    }
    const myGeneration = generation;
    busy = true;
    phase = "opening";
    renderList();
    if (chooseButton) chooseButton.disabled = true;
    if (openButton) openButton.disabled = true;
    setStatus("正在核对备份候选…");
    try {
      const opened = (await invoke("prod_selective_restore_open", { path, kind })) as SelectiveCandidateView;
      if (myGeneration !== generation) {
        // 迟到回执：对话框已关闭或已换候选；只通知服务端释放刚建立的候选，不写入当前状态。
        if (opened && typeof opened.candidateId === "string") {
          void invoke("prod_selective_restore_close", { candidateId: opened.candidateId }).catch(() => {});
        }
        return;
      }
      if (!opened || typeof opened.candidateId !== "string") {
        throw new Error("selective_restore.open_invalid");
      }
      candidate = opened;
      phase = "catalog";
      busy = false;
      resetSelectionAndPlan();
      resetCatalog(true);
      renderMeta();
      renderList();
      if (chooseButton) chooseButton.disabled = false;
      setStatus("候选已核对，可查看其中的照片方案与排版作品");
      deps.onCandidateOpened?.(opened);
      void loadCatalog(true, myGeneration);
    } catch (openError) {
      if (myGeneration !== generation) return;
      busy = false;
      if (isStaleError(openError)) {
        phase = "recents";
        candidate = null;
        resetCatalog(true);
        await loadRecents(generation);
        if (myGeneration !== generation) return;
        setError("候选已过期或已失效，请重新选择副本");
      } else {
        phase = "error";
        setError(`打开候选失败：${openError instanceof Error ? openError.message : String(openError)}`);
      }
      renderMeta();
      renderList();
      if (chooseButton) chooseButton.disabled = false;
    }
  }

  async function openCandidateAt(index: number): Promise<void> {
    if (busy) return;
    const entry = recents[index];
    if (!entry) return;
    select(index);
    const path = entry.path || entry.fileName || "";
    if (!path) {
      setError("该副本缺少可读取的路径");
      return;
    }
    // 换候选：先使旧代与旧候选失效，再打开新副本。
    generation += 1;
    const myGeneration = generation;
    await closeCandidate();
    if (myGeneration !== generation) return;
    await openCandidate(path, entry.kind === "legacy" ? "legacy" : "bundle");
  }

  async function chooseOther(): Promise<void> {
    if (busy) return;
    let picked: SelectivePickResult | null = null;
    try {
      picked = deps.pickBackup ? await deps.pickBackup() : null;
    } catch (pickError) {
      if (isStaleError(pickError)) {
        setError("所选备份已变化，请重新选择");
      } else {
        setError(`选择备份失败：${pickError instanceof Error ? pickError.message : String(pickError)}`);
      }
      return;
    }
    if (!picked || !picked.path) return;
    generation += 1;
    const myGeneration = generation;
    await closeCandidate();
    if (myGeneration !== generation) return;
    await openCandidate(picked.path, picked.kind || "auto");
  }

  function open(): void {
    if (disposed || !dialog) return;
    generation += 1;
    const myGeneration = generation;
    phase = "recents";
    recents = [];
    selectedIndex = -1;
    busy = false;
    error = "";
    resetSelectionAndPlan();
    resetCatalog(true);
    renderMeta();
    renderList();
    if (statusLine) statusLine.textContent = "";
    dialog.hidden = false;
    deps.openTopLayer?.(dialog, list ?? closeButton, () => close());
    void loadRecents(myGeneration);
    void loadRecentResults();
  }

  function close(): void {
    if (!dialog) return;
    generation += 1;
    busy = false;
    phase = "closed";
    dialog.hidden = true;
    deps.closeTopLayer?.(dialog);
    void closeCandidate();
    if (chooseButton) chooseButton.disabled = false;
    if (list) list.replaceChildren();
    resetSelectionAndPlan();
    resetCatalog(true);
  }

  function handleItemsKey(event: KeyboardEvent): void {
    if (!candidate || catalog.items.length === 0) {
      if (event.key === "Escape") {
        event.preventDefault?.();
        close();
      }
      return;
    }
    const key = event.key;
    if (key === "Escape") {
      event.preventDefault?.();
      close();
      return;
    }
    const current = catalog.items.findIndex((item) => item.itemId === catalog.selectedItemId);
    if (key === "ArrowDown") {
      event.preventDefault?.();
      event.stopPropagation?.();
      void selectItemAt(current < 0 ? 0 : current + 1);
    } else if (key === "ArrowUp") {
      event.preventDefault?.();
      event.stopPropagation?.();
      void selectItemAt(current < 0 ? 0 : current - 1);
    } else if (key === "Home") {
      event.preventDefault?.();
      event.stopPropagation?.();
      void selectItemAt(0);
    } else if (key === "End") {
      event.preventDefault?.();
      event.stopPropagation?.();
      void selectItemAt(catalog.items.length - 1);
    } else if (key === "Enter") {
      event.preventDefault?.();
      event.stopPropagation?.();
      if (current >= 0) void selectItemAt(current);
    }
  }

  function handleKey(event: KeyboardEvent): void {
    if (dialog && dialog.hidden) return;
    const key = event.key;
    if (key === "Escape") {
      event.preventDefault?.();
      close();
      return;
    }
    // 查找框内的方向键/输入交给输入控件本身，不移动近期副本选择。
    const target = event.target as { id?: string } | null | undefined;
    if (searchInput && target === searchInput) return;
    if (itemsList && target === itemsList) return;
    if (candidate && (phase === "catalog" || phase === "confirm")) return;
    if (recents.length === 0) return;
    if (key === "ArrowDown") {
      event.preventDefault?.();
      select(selectedIndex + 1);
    } else if (key === "ArrowUp") {
      event.preventDefault?.();
      select(selectedIndex - 1);
    } else if (key === "Home") {
      event.preventDefault?.();
      select(0);
    } else if (key === "End") {
      event.preventDefault?.();
      select(recents.length - 1);
    } else if (key === "Enter") {
      event.preventDefault?.();
      if (selectedIndex >= 0) void openCandidateAt(selectedIndex);
    }
  }

  const abort = new AbortController();
  const on = (el: HTMLElement | null, type: string, fn: (event: Event) => void) => {
    el?.addEventListener(type, fn, { signal: abort.signal });
  };
  on(dialog, "keydown", (event) => handleKey(event as KeyboardEvent));
  on(list, "keydown", (event) => handleKey(event as KeyboardEvent));
  on(itemsList, "keydown", (event) => handleItemsKey(event as KeyboardEvent));
  on(searchInput, "input", () => {
    if (!candidate) return;
    void search(searchInput?.value ?? "");
  });
  on(searchInput, "keydown", (event) => {
    const key = (event as KeyboardEvent).key;
    if (key === "Enter") {
      event.preventDefault?.();
      if (candidate) void search(searchInput?.value ?? "");
    }
  });
  on(moreButton, "click", () => void loadMore());
  on(planButton, "click", () => void requestPlan());
  on(confirmBackButton, "click", () => backToCatalog());
  on(refreshButton, "click", () => void requestPlan());
  on(submitButton, "click", () => void confirmPlan());
  on(chooseButton, "click", () => void chooseOther());
  on(openButton, "click", () => {
    if (selectedIndex >= 0) void openCandidateAt(selectedIndex);
  });
  on(closeButton, "click", () => close());

  function dispose(): void {
    if (disposed) return;
    disposed = true;
    generation += 1;
    catalogSeq += 1;
    previewSeq += 1;
    planSeq += 1;
    abort.abort();
    releasePreviewUrl();
    void closeCandidate();
  }

  return {
    open,
    close,
    state: () => ({
      phase,
      recents: recents.map((entry) => ({ ...entry })),
      selectedIndex,
      busy,
      candidate: candidate ? { ...candidate } : null,
      catalog: {
        query: catalog.query,
        items: catalog.items.map((item) => ({ ...item })),
        totalItems: catalog.totalItems,
        matchedItems: catalog.matchedItems,
        hasMore: catalog.hasMore,
        loading: catalog.loading,
        error: catalog.error,
        selectedItemId: catalog.selectedItemId,
      },
      preview: { ...preview },
      selectedItemIds: Array.from(selectedItemIds),
      plan: { ...planState, plan: planState.plan ? parsePlan(planState.plan) : null },
      confirming,
      lastResult,
      reconnects: planReconnects.map((entry) => ({ ...entry })),
      renames: Object.fromEntries(planRenames),
      skippedItemIds: Array.from(planSkips),
      error,
      generation,
    }),
    openCandidateAt,
    chooseOther,
    search,
    loadMore,
    selectItem,
    toggleSelection,
    requestPlan,
    backToCatalog,
    renameItem,
    setSkipped,
    reconnectOriginal,
    confirmPlan,
    openResult,
    handleKey,
    dispose,
  };
}
