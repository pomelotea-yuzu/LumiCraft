// V4-19 任务1 · 排版工作区控制器：从桌面壳抽出的接线与状态（严格 TS）。
//
// 职责：持有排版工作区的 DOM 接线、画布渲染、待放栏/任务/列表渲染、
// 组图交接与键盘作用域。桌面壳只调用 open/close/wire 与入口动作。
// 命令仍走 layout_panel.js 的 prod_layout_* 编排；像素不上传。
//
// 释放口径：所有监听、定时器与对象 URL 登记在 ListenerRegistry，
// dispose 一次全部移除；关闭工作区同时移除键盘监听，
// ⌘Z/⇧⌘Z 只在排版激活时由本控制器接走。

import {
  clearHandoff,
  createHandoffState,
  createListenerRegistry,
  hasHandoff,
  layoutKeyAction,
  setHandoff,
  takeHandoff,
  type LayoutHandoff,
  type LayoutTarget,
} from "./layout_scope.js";
import { serializeView } from "./layout_workspace.js";
import { reorderFrames as reorderLayoutFrames } from "./layout_canvas_gesture.js";
import { renderCanvasStage, type CanvasStage } from "./layout_canvas_stage.js";
import { createViewport, fitViewport, type ViewportState } from "./layout_viewport.js";
import { createLayoutPanel } from "./layout_panel.js";
import { hexToLinear, linearToHex } from "../develop/portrait_features_controller.js";
import { photoDialogFilter } from "../shared/open_formats.js";

/** 舞台接受的文档形状（控制器口径的别名）。 */
type StageDocumentParam = LayoutDocumentLike & {
  root?: { children?: Array<Record<string, unknown>> };
};

/** 排版文档对前端的最小形状（Core serde 的 snake_case 与历史 camelCase 并存）。 */
interface LayoutDocumentLike {
  canvasWidth?: number;
  canvas_width?: number;
  canvasHeight?: number;
  canvas_height?: number;
  background?: Record<string, unknown>;
  pending?: unknown[];
  root?: { children?: LayoutNodeLike[] };
}

/** 排版面板（layout_panel.js）对控制器暴露的最小接口：命令边界保持稳定 ID 与意图。 */
interface LayoutPanelApi {
  state: {
    assetId: string;
    displayName: string;
    revision: number;
    document: LayoutDocumentLike | null;
    viewState: string;
    intent: number;
    pending: unknown;
    dirty: boolean;
    batchDraft?: Record<string, unknown> | null;
  };
  listCache(): { work: unknown[]; template: unknown[] };
  /** 最近一次面板失败的真实原因（诊断透传）。 */
  lastFail(): string;
  refreshList(kind: "work" | "template"): Promise<unknown[]>;
  createBlank(width: number, height: number, name: string): Promise<unknown>;
  createBuiltin(templateId: string, name: string): Promise<unknown>;
  createFromTemplate(templateId: string, name: string, expectedRevision?: number): Promise<unknown>;
  open(assetId: string): Promise<unknown>;
  addFrame(): Promise<boolean>;
  editFrame(nodeId: number | null, edit: Record<string, unknown>, name?: string): Promise<boolean>;
  replaceBinding(nodeId: number | null, binding: unknown, name?: string): Promise<boolean>;
  placePendingByContent(pendingIndex: number, nodeId: number | null, name?: string): Promise<boolean>;
  bringFromCuration(name?: string): Promise<boolean>;
  pendingResolution(): Promise<Array<Record<string, unknown>>>;
  frameResolution(): Promise<Array<Record<string, unknown>>>;
  relinkSource(pendingIndex: number | null, nodeId: number | null, candidatePath: string): Promise<boolean>;
  replacePending(pendingIndex: number, binding: unknown): Promise<boolean>;
  placeAuto(pendingIndex: number | null, preferredNodeId: number | null): Promise<{ frameId: number; createdFrame: boolean } | null>;
  replaceFrameFromPending(pendingIndex: number, nodeId: number): Promise<boolean>;
  addShape(kind: string): Promise<number | null>;
  editText(nodeId: number, edit: Record<string, unknown>): Promise<boolean>;
  editShape(nodeId: number, edit: Record<string, unknown>): Promise<boolean>;
  addCaption(sourceFrameId: number, transform: Record<string, unknown>): Promise<number | null>;
  editCaption(nodeId: number, edit: Record<string, unknown>): Promise<boolean>;
  captionResolve(nodeId: number, generation: number): Promise<Record<string, unknown> | null>;
  importBadge(sourcePath: string, transform: Record<string, unknown>): Promise<number | null>;
  editBadge(nodeId: number, edit: Record<string, unknown>): Promise<boolean>;
  badgeResolution(): Promise<Array<Record<string, unknown>>>;
  restoreBadge(nodeId: number, candidatePath: string): Promise<boolean>;
  renameTemplate(templateId: string, expectedRevision: number, name: string): Promise<Record<string, unknown> | null>;
  templateThumbnail(templateId: string, longEdge: number): Promise<unknown>;
  createBatchDraft(templateId: string, expectedTemplateRevision: number, options?: Record<string, unknown>): Promise<Record<string, unknown> | null>;
  openBatchDraft(draftId: string): Promise<Record<string, unknown> | null>;
  listBatchDrafts(): Promise<Array<Record<string, unknown>>>;
  saveBatchDraft(draft: Record<string, unknown>, expectedRevision: number): Promise<Record<string, unknown> | null>;
  deleteBatchDraft(draftId: string, expectedRevision: number): Promise<boolean>;
  batchRowPreview(draftId: string, rowId: string, longEdge: number): Promise<unknown>;
  editBatchRow(draftId: string, expectedRevision: number, rowId: string, edit: Record<string, unknown>): Promise<Record<string, unknown> | null>;
  retryBatchRow(draftId: string, expectedRevision: number, rowId: string): Promise<Record<string, unknown> | null>;
  relinkBatchRow(draftId: string, expectedRevision: number, rowId: string, candidatePath: string): Promise<Record<string, unknown> | null>;
  confirmBatchDraft(draftId: string, expectedRevision: number, rowIds: string[], namePrefix?: string): Promise<Record<string, unknown> | null>;
  withdrawBatch(draftId: string, expectedRevision: number, creationId: string): Promise<Record<string, unknown> | null>;
  buildGrid(spec: { rows: number; columns: number; margin: number; gutter: number }, name?: string): Promise<Record<string, unknown> | null>;
  rearrange(nodeIds: number[], slotTransforms: unknown[], name?: string): Promise<boolean>;
  moveLayer(sourceId: number, orderedIds: number[], name?: string): Promise<boolean>;
  navigate(direction: "undo" | "redo", name?: string): Promise<boolean>;
  touchView(viewState: string): Promise<void>;
  addTextLayer(input: Record<string, unknown>): Promise<{ ok?: boolean; layout?: Record<string, unknown> } | null>;
  previewTemplate(options?: Record<string, unknown>, workId?: string): Promise<Record<string, unknown> | null>;
  saveTemplate(name: string, options?: Record<string, unknown>, workId?: string): Promise<unknown>;
  foregroundCandidates(frameId: number): Promise<Record<string, unknown> | null>;
  foregroundDiagnostics(): Promise<Array<Record<string, unknown>>>;
  adoptForeground(sourceFrameId: number, binding: unknown, mask: unknown, shadow: unknown, name?: string, expectedRevision?: number): Promise<unknown>;
  editForeground(nodeId: number, edit: Record<string, unknown>, name?: string): Promise<boolean>;
  setSlices(rows: number, columns: number, gutter: number, name?: string): Promise<boolean>;
  setSliceSettings(settings: Record<string, unknown>, renumber: boolean, name?: string): Promise<boolean>;
  setSliceOrder(order: number[], name?: string): Promise<boolean>;
  slicePlan(longEdge: number, baseName: string): Promise<Record<string, unknown> | null>;
  slicePreflight(longEdge: number, baseName: string): Promise<Record<string, unknown> | null>;
  foregroundOverlays(): Promise<Array<Record<string, unknown>>>;
  inspectFrame(nodeId: number | null, longEdge: number): Promise<unknown>;
  exportWhole(targetDir: string, longEdge: number, format: string, baseName: string, preflight?: Record<string, unknown> | null): Promise<Record<string, unknown> | null>;
  exportPrecheck(targetDir: string, longEdge: number, format: string, baseName: string, mode?: string): Promise<Record<string, unknown> | null>;
  batchExportPreflight(draftId: string, targetDir: string, longEdge: number, format: string, baseName: string): Promise<Record<string, unknown> | null>;
  exportBatch(draftId: string, targetDir: string, longEdge: number, format: string, baseName: string, preflight: Record<string, unknown>): Promise<Record<string, unknown> | null>;
  exportContinue(batchId: string): Promise<Record<string, unknown> | null>;
  exportStop(batchId: string): Promise<Record<string, unknown> | null>;
  exportStatus(batchId: string): Promise<Record<string, unknown> | null>;
  exportReconcile(batchId: string): Promise<Record<string, unknown> | null>;
  exportResume(batchId: string): Promise<Record<string, unknown> | null>;
  tickets(): Promise<Array<Record<string, unknown>>>;
  advanceTicket(batchId: string, action: string, rowId?: string | null, extra?: Record<string, unknown>): Promise<unknown>;
}


/** 控制器依赖：由桌面壳注入，便于隔离构建与测试。 */
export interface LayoutControllerDeps {
  document: Document;
  window: Window;
  /** 服务命令通道（production.js 的 invoke 投影）。 */
  invoke: (cmd: string, args?: unknown) => Promise<unknown>;
  /** 全局状态栏短提示。 */
  status: (text: string) => void;
  /** 全局错误提示。 */
  fail: (error: unknown) => void;
  /** 生成带内容身份的「放入排版」候选；无工作区时返回空列表。 */
  readCuration: () => Promise<{ entries: unknown[] } | null>;
  /** 键盘作用域守卫：对话框打开时不接走快捷键。 */
  dialogActive: () => boolean;
}

interface FrameKindPayload {
  Frame?: {
    border?: Record<string, unknown>;
    binding?: unknown;
  } | null;
}

interface LayoutNodeLike {
  node_id?: number;
  nodeId?: number;
  name?: string;
  kind?: string | FrameKindPayload | Record<string, unknown>;
  transform?: Record<string, number | boolean>;
  visible?: boolean;
  locked?: boolean;
  children?: LayoutNodeLike[];
}

/** 对象列表行：树内任一节点（含文字、形状、题签、前景与组）。 */
interface ObjectRow {
  id: number;
  name: string;
  kindLabel: string;
  kind: string;
  visible: boolean;
  locked: boolean;
  depth: number;
}

function kindLabelOf(node: LayoutNodeLike): { key: string; label: string } {
  const kind = node.kind;
  if (typeof kind === "string") return { key: kind, label: kind };
  if (kind && typeof kind === "object") {
    if ("Frame" in kind) return { key: "frame", label: "画框" };
    if ("Text" in kind) return { key: "text", label: "文字" };
    if ("Shape" in kind) return { key: "shape", label: "形状" };
    if ("Caption" in kind) return { key: "caption", label: "题签" };
    if ("Badge" in kind) return { key: "badge", label: "标识" };
    if ("Foreground" in kind) return { key: "foreground", label: "前景" };
    if ("Root" in kind) return { key: "root", label: "画布" };
    if ("Group" in kind) return { key: "group", label: "组" };
  }
  return { key: "unknown", label: "对象" };
}

/** 收集对象列表：按层序（根优先，界面反向展示由列表自身处理）。 */
function collectObjects(node: LayoutNodeLike | null, depth = 0, out: ObjectRow[] = []): ObjectRow[] {
  if (!node) return out;
  const id = nodeIdOf(node);
  if (id !== null && depth > 0) {
    const kind = kindLabelOf(node);
    out.push({
      id,
      name: node.name || `${kind.label} ${id}`,
      kindLabel: kind.label,
      kind: kind.key,
      visible: node.visible !== false,
      locked: node.locked === true,
      depth,
    });
  }
  for (const child of node.children ?? []) collectObjects(child, depth + 1, out);
  return out;
}

function nodeKindFrame(node: LayoutNodeLike | null): FrameKindPayload | null {
  const kind = node?.kind;
  if (kind && typeof kind === "object" && "Frame" in kind) return kind as FrameKindPayload;
  return null;
}

function nodeIdOf(node: LayoutNodeLike | null): number | null {
  if (!node) return null;
  const id = node.node_id ?? node.nodeId;
  return typeof id === "number" ? id : null;
}

/** 数字输入读取：空白或非数字回落默认值，不把合法 0 当缺省。 */
function readIntInput(el: HTMLInputElement | null, min: number, max: number, fallback: number): number {
  const raw = String(el?.value ?? "").trim();
  if (raw === "") return fallback;
  const value = Number(raw);
  if (!Number.isFinite(value)) return fallback;
  return Math.max(min, Math.min(max, Math.round(value)));
}

/** 取景中心端点：零是有效输入；仅空白或非数字回落默认。 */
function readCenterEndpoint(el: HTMLInputElement | null): number {
  const raw = String(el?.value ?? "").trim();
  if (raw === "") return 500;
  const value = Number(raw);
  if (!Number.isFinite(value)) return 500;
  return Math.max(0, Math.min(1000, Math.round(value)));
}

/** 建排版工作区控制器。 */
export function createLayoutController(deps: LayoutControllerDeps) {
  const { document, window: win, invoke, status, fail, readCuration, dialogActive } = deps;
  const registry = createListenerRegistry();

  // layout_panel.js 是 JS 模块，推断参数过窄：这里以显式接口收窄命令边界。
  const panel = (createLayoutPanel as unknown as (deps: Record<string, unknown>) => unknown)({
    invoke,
    status,
    fail,
    readCuration,
  }) as LayoutPanelApi;

  const handoff = createHandoffState();
  const el = (id: string): HTMLElement | null => document.getElementById(id);
  const input = (id: string): HTMLInputElement | null => el(id) as HTMLInputElement | null;
  const select = (id: string): HTMLSelectElement | null => el(id) as HTMLSelectElement | null;

  let selectedFrame: number | null = null;
  let selectionAsset = "";
  let stage: CanvasStage | null = null;
  let viewport: ViewportState = createViewport();
  let viewportAsset = "";
  let framingNodeId: number | null = null;
  let viewSaveTimer: number | null = null;
  // 任务13 · 整幅预检状态：按作品与修订隔离；换作品或修订变化后失效。
  let precheck: {
    assetId: string;
    revision: number;
    dir: string;
    format: string;
    edge: number;
    mode: string;
    plan: Record<string, unknown>;
  } | null = null;
  // 任务10 · 场景实像：序号防串帧；URL 随新帧替换并释放旧帧。
  let sceneSeq = 0;
  let sceneTimer: number | null = null;
  let sceneUrl: string | null = null;
  let sceneKey = "";
  let inspectUrl: string | null = null;
  let builtinCards: BuiltinCard[] | null = null;

  // V4-20 任务1 · 题签属性草稿：选中题签后在本机编辑，整表一次提交（一步历史）；
  // 选择其他对象或取消选择即丢弃草稿（取消语义）。
  const CAPTION_KIND_LABELS = new Map<string, string>([
    ["Camera", "机身"], ["Lens", "镜头"], ["FocalLength", "焦距"], ["Aperture", "光圈"],
    ["Shutter", "快门"], ["Iso", "感光度"], ["Date", "日期"],
  ]);
  const CAPTION_KINDS: ReadonlyArray<readonly [string, string]> = [
    ["Camera", "机身"],
    ["Lens", "镜头"],
    ["FocalLength", "焦距"],
    ["Aperture", "光圈"],
    ["Shutter", "快门"],
    ["Iso", "感光度"],
    ["Date", "日期"],
  ];
  interface CaptionFieldDraft {
    kind: string;
    format: string;
    value: string | Record<string, unknown>;
  }
  interface CaptionDraft {
    nodeId: number;
    sourceFrameId: number;
    fields: CaptionFieldDraft[];
    style: Record<string, unknown>;
    missing: string | { Placeholder: string };
    transform: { x: number; y: number; width: number; height: number };
  }
  let captionDraft: CaptionDraft | null = null;
  // V4-20 任务2 · 题签解析回执序号：只接纳最新请求且作用域与当前作品/修订/来源框一致的回执。
  let captionResolveSeq = 0;
  // V4-20 任务8 · 跨格主体蒙版候选：请求序号与候选快照（作品/修订/画框/绑定身份）。
  let fgCandidateSeq = 0;
  let fgPicker: {
    assetId: string;
    revision: number;
    frameId: number;
    bindingKey: string;
    note: string;
    candidates: Array<Record<string, unknown>>;
  } | null = null;
  // V4-20 任务10 · 切片：预检缓存、所选片、主体覆盖检查开关、改行列确认与同步键。
  let slicePlanCache: {
    assetId: string;
    revision: number;
    longEdge: number;
    report: Record<string, unknown>;
  } | null = null;
  let sliceSelectedIndex: number | null = null;
  let sliceShowForeground = false;
  let slicePendingShape: {
    settings: Record<string, unknown>;
    rows: number;
    columns: number;
  } | null = null;
  let sliceOverlaySeq = 0;
  let sliceForegrounds: Array<Record<string, unknown>> = [];
  let sliceSyncKey = "";
  let sliceInputsKey = "";
  // V4-20 任务15 · 另存模板隐私清单（应用内确认，替代原生 window.prompt/confirm）。
  let templateDialog: {
    assetId: string;
    revision: number;
    preview: Record<string, unknown>;
    textNodes: number[];
    badgeNodes: number[];
    captionOverrides: Array<{ nodeId: number; index: number; label: string }>;
    keepNodes: Set<number>;
    keepBadgeNodes: Set<number>;
    keepOverrides: Set<string>;
  } | null = null;
  // V4-20 任务12 · 套版逐行导出待接纳的预检上下文。
  let batchExportPending: {
    draftId: string;
    dir: string;
    edge: number;
    format: string;
    baseName: string;
    report: Record<string, unknown>;
  } | null = null;
  // V4-20 任务4 · 个人模板清理后小图缓存：按模板身份+修订键存对象 URL，列表刷新即释放。
  const templateThumbs = new Map<string, string>();
  // 进行中的小图请求键：列表多次刷新不重复请求；完成后按缓存重绘卡片。
  const templateThumbPending = new Set<string>();
  // V4-20 任务6 · 套版草稿行视图：选中行、预览序号防串帧、行缩略图与主预览对象 URL。
  let selectedBatchRowId: string | null = null;
  let batchPreviewSeq = 0;
  let batchPreviewUrl: string | null = null;
  const batchThumbUrls = new Map<string, string>();
  const batchThumbPending = new Set<string>();

  /** 题签节点内容载荷（Core serde 的 `{ Caption: {...} }`）。 */
  function captionPayload(node: LayoutNodeLike | null): Record<string, unknown> | null {
    const kind = node?.kind;
    if (!kind || typeof kind !== "object" || !("Caption" in kind)) return null;
    const caption = (kind as { Caption?: unknown }).Caption;
    return caption && typeof caption === "object" ? caption as Record<string, unknown> : null;
  }

  function defaultCaptionStyle(): Record<string, unknown> {
    return {
      font_family: "system",
      font_weight: 400,
      font_size: 24,
      letter_spacing_permille: 0,
      line_height_permille: 1200,
      color: { r: 1, g: 1, b: 1 },
      align: "Left",
      wrap: true,
    };
  }

  /** 当前选中题签的草稿：同节点保留未提交修改，换节点或首次进入按文档重建。 */
  function ensureCaptionDraft(nodeId: number, node: LayoutNodeLike): CaptionDraft {
    if (captionDraft && captionDraft.nodeId === nodeId) return captionDraft;
    const caption = captionPayload(node) ?? {};
    const rawStyle = caption.style && typeof caption.style === "object"
      ? caption.style as Record<string, unknown> : {};
    const rawMissing = caption.missing;
    const missing: string | { Placeholder: string } =
      rawMissing && typeof rawMissing === "object" && "Placeholder" in (rawMissing as Record<string, unknown>)
        ? { Placeholder: String((rawMissing as { Placeholder?: unknown }).Placeholder ?? "") }
        : "Omit";
    const fields: CaptionFieldDraft[] = Array.isArray(caption.fields)
      ? (caption.fields as Array<Record<string, unknown>>).map((field) => ({
          kind: String(field.kind ?? "Camera"),
          format: String(field.format ?? ""),
          value: field.value && typeof field.value === "object"
            ? { ...(field.value as Record<string, unknown>) }
            : String(field.value ?? "Auto"),
        }))
      : [];
    const t = node.transform ?? {};
    captionDraft = {
      nodeId,
      sourceFrameId: Number(caption.source_frame_id ?? 0),
      fields,
      style: { ...defaultCaptionStyle(), ...rawStyle },
      missing,
      transform: {
        x: Number(t.x ?? 0),
        y: Number(t.y ?? 0),
        width: Number(t.width ?? 360),
        height: Number(t.height ?? 64),
      },
    };
    return captionDraft;
  }

  /** 树内全部画框（题签来源框下拉）。 */
  function collectFrameOptions(
    node: LayoutNodeLike | null,
    out: Array<{ id: number; name: string }> = [],
  ): Array<{ id: number; name: string }> {
    if (!node) return out;
    if (nodeKindFrame(node)) {
      const id = nodeIdOf(node);
      if (id !== null) out.push({ id, name: node.name || `框 ${id}` });
    }
    for (const child of node.children ?? []) collectFrameOptions(child, out);
    return out;
  }

  function firstFrameNodeId(node: LayoutNodeLike | null): number | null {
    if (!node) return null;
    if (nodeKindFrame(node)) {
      const id = nodeIdOf(node);
      if (id !== null) return id;
    }
    for (const child of node.children ?? []) {
      const found = firstFrameNodeId(child);
      if (found !== null) return found;
    }
    return null;
  }

  /** 题签字段取值方式显示文本。 */
  function captionValueMode(value: string | Record<string, unknown>): "Auto" | "Manual" | "Hidden" {
    if (typeof value === "string") return value === "Hidden" ? "Hidden" : "Auto";
    return "Manual" in value ? "Manual" : "Auto";
  }

  /** V4-20 任务2 · 请求并渲染题签字段状态、缺失与字体回退（迟到/换片/换框回执作废）。 */
  function scheduleCaptionResolve(
    props: HTMLElement,
    nodeId: number,
    caption: Record<string, unknown>,
  ): void {
    const assetId = panel.state.assetId;
    const revision = panel.state.revision;
    const sourceFrameId = Number(caption.source_frame_id ?? 0);
    const seq = ++captionResolveSeq;
    const host = document.createElement("div");
    host.className = "layout-caption-status";
    props.appendChild(host);
    if (!assetId) return;
    void panel.captionResolve(nodeId, seq).then((resolution) => {
      if (seq !== captionResolveSeq) return;
      if (panel.state.assetId !== assetId || panel.state.revision !== revision) return;
      if (selectedFrame !== nodeId) return;
      if (!resolution || typeof resolution !== "object") return;
      const scope = resolution.scope as Record<string, unknown> | undefined;
      if (
        !scope
        || scope.targetId !== assetId
        || Number(scope.revision) !== revision
        || Number(scope.captionNodeId) !== nodeId
        || Number(scope.sourceFrameId) !== sourceFrameId
        || Number(scope.requestGeneration) !== seq
      ) {
        return; // 换片、换框、切作品或迟到回执：作废
      }
      renderCaptionResolution(host, resolution);
    }).catch(() => {});
  }

  function renderCaptionResolution(host: HTMLElement, resolution: Record<string, unknown>): void {
    host.replaceChildren();
    const kindLabel = new Map(CAPTION_KINDS);
    const modeText: Record<string, string> = { auto: "自动", manual: "手动", hidden: "隐藏" };
    const fieldStatusText = (field: Record<string, unknown>): string => {
      const status = String(field.status ?? "");
      const text = field.text === null || field.text === undefined ? "" : String(field.text);
      switch (status) {
        case "verified": return `已核验「${text}」`;
        case "confirmedMissing": return "确认缺失";
        case "manual": return text === "" ? "手动（留空）" : `手动「${text}」`;
        case "hidden": return "隐藏";
        case "pending": return "读取中（等待核验）";
        case "readFailed": return "读取失败";
        default: return status;
      }
    };
    const row = (text: string, cls = "layout-prop-row", tone = ""): HTMLElement => {
      const div = document.createElement("div");
      div.className = cls;
      if (tone) div.dataset.tone = tone;
      div.textContent = text;
      host.appendChild(div);
      return div;
    };
    const sourceState = String(resolution.sourceState ?? "");
    if (sourceState.startsWith("failed:")) {
      const code = sourceState.slice("failed:".length).replace(/^service\.fault\./, "");
      row(`来源读取失败：${reasonText(code)}`, "layout-prop-row layout-caption-warn", "warn");
    }
    const fields = Array.isArray(resolution.fields) ? resolution.fields as Array<Record<string, unknown>> : [];
    for (const field of fields) {
      const kind = String(field.kind ?? "");
      const mode = modeText[String(field.mode ?? "auto")] ?? "自动";
      const status = String(field.status ?? "");
      const tone = status === "pending" || status === "readFailed" ? "warn" : "";
      row(`${kindLabel.get(kind) ?? kind}（${mode}）：${fieldStatusText(field)}`, "layout-prop-row layout-caption-field-status", tone);
    }
    if (resolution.canAccept !== true) {
      const reasons = Array.isArray(resolution.reasons) ? (resolution.reasons as string[]).join("、") : "";
      row(
        `预检前需处理：${reasons || "字段未核实"}（可手动覆盖或隐藏字段，或重试）`,
        "layout-prop-row layout-caption-warn",
        "warn",
      );
    }
    const glyphs = resolution.glyphs as Record<string, unknown> | null | undefined;
    if (glyphs) {
      const fonts = Array.isArray(glyphs.fontsUsed) ? (glyphs.fontsUsed as string[]).join("、") : "";
      const missing = Number(glyphs.missingGlyphs ?? 0);
      let text = `排版字体：${fonts || "（无）"}${missing > 0 ? ` · 缺字 ${missing} 个` : ""}`;
      const tone = missing > 0 || glyphs.fontMissing === true ? "warn" : "";
      if (glyphs.fontMissing === true) {
        const fallback = Array.isArray(glyphs.fallbackFonts) && glyphs.fallbackFonts.length > 0
          ? (glyphs.fallbackFonts as string[]).join("、")
          : String(glyphs.primaryFont ?? "");
        text += ` · 字体「${glyphs.requestedFont}」不可用，按回退字体 ${fallback} 排版（可在上方填写替代字体后应用）`;
      }
      row(text, "layout-prop-row layout-caption-fonts", tone);
    } else if (resolution.glyphError) {
      row(`字形信息不可用（${String(resolution.glyphError)}）`);
    }
  }

  /** 随包内置模板卡（服务下发；示例小图为随包静态资源）。 */
  interface BuiltinCard {
    id: string;
    name: string;
    description: string;
    canvasWidth: number;
    canvasHeight: number;
    frameCount: number;
    examplePath: string;
  }

  /** 加载随包示例卡（一次；失败时首屏仍可用空白入口）。 */
  function ensureBuiltinCards(): Promise<BuiltinCard[]> {
    if (builtinCards) return Promise.resolve(builtinCards);
    return invoke("prod_layout_builtin_templates")
      .then((result) => {
        const cards = Array.isArray(result) ? (result as BuiltinCard[]) : [];
        builtinCards = cards;
        return cards;
      })
      .catch(() => {
        builtinCards = [];
        return builtinCards;
      });
  }

  /** 渲染首屏：三类实际成片示例 + 空白画布入口；选中即建独立作品。 */
  function renderWelcome(): void {
    const welcome = el("layout-welcome");
    const canvasEl = el("layout-canvas");
    const hasWork = Boolean(panel.state.assetId);
    if (welcome) welcome.hidden = hasWork;
    if (canvasEl) canvasEl.hidden = !hasWork || !panel.state.document;
    renderPersonalTemplates();
    if (!welcome || hasWork) return;
    const cards = el("layout-welcome-cards");
    if (!cards || cards.childElementCount > 0) return;
    void ensureBuiltinCards().then((list) => {
      if (!cards || cards.childElementCount > 0) return;
      cards.replaceChildren();
      for (const card of list) {
        cards.appendChild(exampleCardElement(card));
      }
      cards.appendChild(blankCardElement());
    });
  }

  /** V4-20 任务4 · 首屏「个人模板」列表：与内置示例并列，卡片清理由模板清理后场景生成。 */
  function renderPersonalTemplates(): void {
    const host = el("layout-personal-templates");
    if (!host) return;
    const templates = panel.listCache().template as Array<Record<string, unknown>>;
    const wanted = new Set(
      templates.map((entry) => `${String(entry.assetId ?? "")}:${Number(entry.revision ?? 0)}`),
    );
    for (const [key, url] of templateThumbs) {
      if (!wanted.has(key)) {
        if (typeof URL.revokeObjectURL === "function") URL.revokeObjectURL(url);
        templateThumbs.delete(key);
      }
    }
    host.replaceChildren();
    if (templates.length === 0) {
      const empty = document.createElement("div");
      empty.className = "layout-template-empty";
      empty.textContent = "还没有个人模板：打开作品后点「另存模板」，确认留用清单即可在此新建作品";
      host.appendChild(empty);
      return;
    }
    const nameCounts = new Map<string, number>();
    for (const entry of templates) {
      const key = String(entry.displayName ?? "");
      nameCounts.set(key, (nameCounts.get(key) ?? 0) + 1);
    }
    for (const entry of templates) {
      host.appendChild(personalTemplateCard(entry, nameCounts));
    }
  }

  function personalTemplateCard(
    entry: Record<string, unknown>,
    nameCounts: Map<string, number>,
  ): HTMLElement {
    const assetId = String(entry.assetId ?? "");
    const revision = Number(entry.revision ?? 0);
    const displayName = String(entry.displayName ?? assetId);
    const key = `${assetId}:${revision}`;
    const card = document.createElement("div");
    card.className = "layout-personal-card";
    card.setAttribute("role", "listitem");
    card.dataset.assetId = assetId;
    card.dataset.revision = String(revision);
    const img = document.createElement("img");
    img.className = "layout-personal-thumb";
    img.alt = `${displayName} 清理后小图`;
    const cached = templateThumbs.get(key);
    if (cached) img.src = cached;
    const name = document.createElement("span");
    name.className = "layout-example-name";
    name.textContent = displayName;
    const meta = document.createElement("span");
    meta.className = "layout-example-size";
    const size = Number(entry.canvasWidth ?? 0) > 0
      ? ` · ${entry.canvasWidth} × ${entry.canvasHeight}` : "";
    const dup = (nameCounts.get(displayName) ?? 0) > 1 ? ` #${assetId.slice(-4)}` : "";
    meta.textContent = `个人模板 · r${revision}${size}${dup}`;
    const create = document.createElement("button");
    create.type = "button";
    create.className = "layout-personal-create";
    create.textContent = "新建作品";
    create.title = `按已确认修订 r${revision} 复制为独立作品`;
    registry.add(create, "click", () => {
      const workName = `套用 ${displayName}`;
      void panel.createFromTemplate(assetId, workName, revision).then((doc: unknown) => {
        if (doc) {
          layoutStatus(`已从模板新建「${workName}」`);
          renderCurrent();
          void panel.refreshList("work").then(renderLists);
        } else {
          layoutStatus("模板已更新或不可用，已刷新模板列表，请重新确认");
          void panel.refreshList("template").then(renderLists);
        }
      });
    });
    const rename = document.createElement("button");
    rename.type = "button";
    rename.className = "layout-personal-rename";
    rename.textContent = "重命名";
    rename.title = "按期望修订重命名模板（身份不变）";
    let renameOpen = false;
    registry.add(rename, "click", () => {
      if (renameOpen) return;
      renameOpen = true;
      const wrap = document.createElement("div");
      wrap.className = "layout-prop-field";
      const label = document.createElement("span");
      label.textContent = "新名称";
      const input = document.createElement("input");
      input.type = "text";
      input.value = displayName;
      input.setAttribute("aria-label", "新模板名称");
      const ok = document.createElement("button");
      ok.type = "button";
      ok.textContent = "保存名称";
      const cancel = document.createElement("button");
      cancel.type = "button";
      cancel.textContent = "取消";
      registry.add(cancel, "click", () => {
        renameOpen = false;
        wrap.remove();
      });
      registry.add(ok, "click", () => {
        const next = input.value.trim();
        if (!next || next === displayName) {
          renameOpen = false;
          wrap.remove();
          return;
        }
        void panel.renameTemplate(assetId, revision, next).then((receipt) => {
          renameOpen = false;
          wrap.remove();
          if (!receipt) {
            layoutStatus("重命名失败：模板已由别处更新，已刷新列表");
          } else {
            layoutStatus(`模板已重命名为「${next}」`);
            renderLists();
          }
        });
      });
      wrap.append(label, input, ok, cancel);
      card.appendChild(wrap);
    });
    card.append(img, name, meta, create, rename);
    if (!cached && !templateThumbPending.has(key)) {
      templateThumbPending.add(key);
      void panel.templateThumbnail(assetId, 320).then((bytes: unknown) => {
        templateThumbPending.delete(key);
        if (!bytes) return;
        if (typeof Blob === "undefined" || typeof URL.createObjectURL !== "function") return;
        try {
          const blob = new Blob([bytes as BlobPart], { type: "image/png" });
          templateThumbs.set(key, URL.createObjectURL(blob));
          renderPersonalTemplates();
        } catch {
          /* 无对象 URL 环境：仅保留文字卡 */
        }
      }).catch(() => {
        templateThumbPending.delete(key);
      });
    }
    return card;
  }

  function exampleCardElement(card: BuiltinCard): HTMLElement {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "layout-example-card";
    button.setAttribute("role", "listitem");
    button.dataset.templateId = card.id;
    const img = document.createElement("img");
    img.src = card.examplePath;
    img.alt = `${card.name} 成片示例`;
    img.loading = "lazy";
    const name = document.createElement("span");
    name.className = "layout-example-name";
    name.textContent = card.name;
    const desc = document.createElement("span");
    desc.className = "layout-example-desc";
    desc.textContent = card.description;
    const size = document.createElement("span");
    size.className = "layout-example-size";
    size.textContent = `${card.canvasWidth} × ${card.canvasHeight} · ${card.frameCount} 个空框`;
    button.append(img, name, desc, size);
    registry.add(button, "click", () => {
      const name2 = `${card.name} ${new Date().toLocaleDateString()}`;
      void panel.createBuiltin(card.id, name2).then((doc: unknown) => {
        if (doc) {
          layoutStatus(`已从「${card.name}」新建作品`);
          renderCurrent();
          void panel.refreshList("work").then(renderLists);
        }
      });
    });
    return button;
  }

  function blankCardElement(): HTMLElement {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "layout-example-card";
    button.setAttribute("role", "listitem");
    button.dataset.templateId = "blank";
    const title = document.createElement("span");
    title.className = "layout-example-name";
    title.textContent = "空白画布";
    const desc = document.createElement("span");
    desc.className = "layout-example-desc";
    desc.textContent = "确认尺寸后从零开始排";
    const size = document.createElement("span");
    size.className = "layout-example-size";
    size.textContent = "使用上方宽高输入";
    button.append(title, desc, size);
    registry.add(button, "click", () => {
      const width = readIntInput(input("layout-width"), 1, 16_384, 1920);
      const height = readIntInput(input("layout-height"), 1, 16_384, 1080);
      void panel.createBlank(width, height, `排版 ${new Date().toLocaleDateString()}`).then((doc: unknown) => {
        if (doc) {
          layoutStatus(`已新建 ${width}×${height} 画布`);
          renderCurrent();
          void panel.refreshList("work").then(renderLists);
        } else {
          layoutStatus("新建空白失败");
        }
      });
    });
    return button;
  }

  function layoutStatus(text: string): void {
    const elStatus = el("layout-status");
    if (elStatus) elStatus.textContent = text;
    status(text);
  }

  function findFrame(node: LayoutNodeLike | null, id: number): LayoutNodeLike | null {
    if (!node) return null;
    if (nodeIdOf(node) === id) return node;
    for (const child of node.children ?? []) {
      const found = findFrame(child, id);
      if (found) return found;
    }
    return null;
  }

  /** 鸭子类型识别 img 元素（隔离构建无 DOM 类可引用）。 */
  function isImageEl(target: HTMLElement | null): target is HTMLImageElement {
    return target !== null && typeof (target as HTMLImageElement).src === "string";
  }

  function clearInspectImage(): void {
    if (inspectUrl) {
      URL.revokeObjectURL(inspectUrl);
      inspectUrl = null;
    }
    const img = el("layout-inspect-image");
    if (isImageEl(img)) {
      img.hidden = true;
      img.removeAttribute("src");
    }
  }

  function syncBorderInputs(id: number | null): void {
    const frame = findFrame((panel.state.document?.root ?? null) as LayoutNodeLike | null, id ?? -1);
    const border = nodeKindFrame(frame)?.Frame?.border;
    if (!border) return;
    const radius = input("layout-radius");
    const stroke = input("layout-stroke");
    const color = input("layout-stroke-color");
    if (radius) radius.value = String(border.radius_permille ?? 0);
    if (stroke) stroke.value = String(border.stroke_permille ?? 0);
    const strokeColor = border.stroke_color as { r?: number; g?: number; b?: number } | undefined;
    if (color && strokeColor) {
      color.value = linearToHex([strokeColor.r ?? 0, strokeColor.g ?? 0, strokeColor.b ?? 0]);
    }
  }

  /** 键盘作用域：⌘Z/⇧⌘Z 只在排版激活时接走（打开时登记，关闭时移除）。 */
  function handleKeydown(event: Event): void {
    const keyEvent = event as KeyboardEvent;
    const action = layoutKeyAction(isActive(), dialogActive(), {
      metaKey: keyEvent.metaKey,
      ctrlKey: keyEvent.ctrlKey,
      shiftKey: keyEvent.shiftKey,
      key: keyEvent.key,
    });
    if (action === "none") return;
    keyEvent.preventDefault();
    void panel.navigate(action === "layout-redo" ? "redo" : "undo").then((ok) => {
      layoutStatus(ok
        ? (action === "layout-redo" ? "已重做一步" : "已撤销一步")
        : "没有可" + (action === "layout-redo" ? "重做" : "撤销") + "的历史");
      if (ok) renderCurrent();
    });
  }

  /** 排版工作区是否激活。 */
  function isActive(): boolean {
    return document.body.dataset.layout === "1";
  }

  function syncBringSet(): void {
    const btn = el("layout-bring-set");
    if (!btn) return;
    btn.hidden = !hasHandoff(handoff);
    (btn as HTMLButtonElement).disabled = !hasHandoff(handoff);
  }

  /** 渲染当前作品状态、画布与待放栏。 */
  function renderCurrent(): void {
    const s = panel.state;
    renderWelcome();
    clearInspectImage();
    renderBatchView();
    const stillSameAsset = selectionAsset === s.assetId;
    // 选择可落在任一对象（画框/文字/形状/题签）；题签属性编辑期间保持当前对象。
    const selectedExists = stillSameAsset && selectedFrame !== null
      && findNodeById((s.document?.root ?? null) as LayoutNodeLike | null, selectedFrame) !== null;
    if (!stillSameAsset || !selectedExists) {
      selectedFrame = null;
      captionDraft = null;
    }
    selectionAsset = s.assetId;
    renderHeader();
    renderObjectList();
    renderTickets();
    renderPrecheck();
    const currentEl = el("layout-current");
    if (currentEl) {
      currentEl.textContent = s.assetId
        ? `${s.displayName || "未命名"} · 修订 ${s.revision}${s.dirty ? " · 有未提交改动" : ""}`
        : "尚未新建或打开作品";
    }
    const canvasEl = el("layout-canvas");
    if (canvasEl) {
      stage?.dispose();
      stage = renderCanvasStage(canvasEl, s.document as StageDocumentParam, {
        selectedId: selectedFrame,
        framingNodeId,
        onSelect: (id: number | null) => {
          selectedFrame = id;
          if (captionDraft && captionDraft.nodeId !== id) captionDraft = null;
          if (id !== null) syncBorderInputs(id);
          renderObjectList();
          renderObjectProps();
          const note = el("layout-frame-note");
          if (note) note.textContent = id === null ? "已取消选择" : `已选画框 ${id}`;
        },
        onCommit: (id: number, transform: Record<string, unknown>) =>
          panel.editFrame(id, transform).then((ok: boolean) => {
            layoutStatus(ok ? `画框 ${id} 已更新` : "变换提交失败");
            if (ok) renderCurrent();
            return ok;
          }),
        onFramingCommit: (id: number, framing) =>
          panel.editFrame(id, { framing }).then((ok: boolean) => {
            layoutStatus(ok ? "取景已应用（一次确认）" : "取景提交失败");
            framingNodeId = null;
            syncFramingButtons();
            if (ok) renderCurrent();
            return ok;
          }),
        onEscape: () => {
          if (framingNodeId !== null) {
            framingNodeId = null;
            syncFramingButtons();
            layoutStatus("已取消框内取景，恢复确认画面");
            renderCurrent();
          }
        },
        onViewChange: (next) => {
          viewport = next;
          const label = el("layout-zoom-label");
          if (label && stage) label.textContent = stage.zoomLabel();
          scheduleViewSave();
        },
      });
      // 切作品或首次打开：从已存视图恢复；无记录则适窗。
      if (viewportAsset !== s.assetId) {
        viewportAsset = s.assetId;
        const saved = parseViewState(s.viewState);
        viewport = saved ?? (stage ? (stage.fit(), stage.viewport()) : viewport);
      }
      stage.setViewport(viewport);
      const label = el("layout-zoom-label");
      if (label) label.textContent = stage.zoomLabel();
      // 任务10：确认修订变化（或新开作品）后刷新整幅实像；
      // 同修订重渲染（如选择变化）直接复用当前实像帧。
      const key = `${s.assetId}:${s.revision}`;
      if (sceneKey !== key) {
        stage.setSceneImage(null);
        scheduleScenePreview();
      } else if (sceneUrl) {
        stage.setSceneImage(sceneUrl);
      }
    }
    // V4-20 任务10 · 换作品/换修订后同步切片输入、清单/叠加与所选片。
    const sliceKey = `${s.assetId ?? ""}:${s.revision}`;
    if (sliceKey !== sliceSyncKey) {
      const assetChanged = sliceSyncKey.split(":")[0] !== String(s.assetId ?? "");
      sliceSyncKey = sliceKey;
      if (assetChanged) {
        sliceSelectedIndex = null;
        slicePendingShape = null;
        sliceShowForeground = false;
        sliceForegrounds = [];
        const check = input("layout-slice-check-fg");
        if (check) check.checked = false;
        renderSliceConfirm();
      }
      if (sliceInputsKey.split(":")[0] !== String(s.assetId ?? "") || sliceInputsKey !== "manual") {
        syncSliceInputs();
      }
      sliceInputsKey = sliceKey;
      refreshSlicePreflight();
    }
    renderObjectProps();
    const list = el("layout-pending-list");
    if (!list) return;
    list.replaceChildren();
    const pending = (s.document?.pending ?? []) as Array<Record<string, unknown>>;
    if (!pending.length) {
      const empty = document.createElement("div");
      empty.textContent = "（空）从选片带入照片后显示";
      list.appendChild(empty);
      return;
    }
    // 待放栏逐条显示解析状态与失联原因；未解析项可重连原片或显式换片，
    // 其余项继续可放入（任务5：单项失联不阻塞其他条目）。
    void panel.pendingResolution().then((resolution) => {
      if (!list.isConnected || (s.assetId !== panel.state.assetId) || resolution.length !== pending.length) return;
      pending.forEach((p: Record<string, unknown>, idx: number) => {
        const row = document.createElement("div");
        row.className = "layout-pending-row";
        row.setAttribute("role", "listitem");
        const name = (p.display_name as string | undefined) ?? (p.content_id as string | undefined)?.slice(0, 8) ?? "未命名";
        const entry = resolution[idx] ?? {};
        const resolvable = entry.resolvable === true;
        const head = document.createElement("button");
        head.type = "button";
        head.className = "layout-pending-place";
        head.textContent = `${idx + 1}. ${name} · r${p.revision ?? 0}`;
        head.title = "按内容身份解析确切确认文档后放入画框";
        registry.add(head, "click", () => {
          void placeNext(idx);
        });
        row.appendChild(head);
        if (!resolvable) {
          const note = document.createElement("div");
          note.className = "layout-pending-reason";
          note.textContent = reasonText(String(entry.reason ?? "pending.unverified"));
          row.appendChild(note);
          const ops = document.createElement("div");
          ops.className = "layout-pending-ops";
          const relink = document.createElement("button");
          relink.type = "button";
          relink.textContent = "重连原片…";
          relink.title = "选择移位后的同一份文件，字节一致才接回";
          registry.add(relink, "click", () => {
            void pickSourceFile().then((path) => {
              if (!path) return;
              void panel.relinkSource(idx, null, path).then((ok) => {
                layoutStatus(ok ? "已重连原片（修法不变）" : "重连失败：字节身份不符或档案拒绝");
                renderCurrent();
              });
            });
          });
          const swap = document.createElement("button");
          swap.type = "button";
          swap.textContent = "换片…";
          swap.title = "改绑当前修图确认的照片（显式动作，一步确认）";
          registry.add(swap, "click", () => {
            void invoke("prod_layout_freeze_current").then((binding) => {
              if (!binding) {
                layoutStatus("先在修图页确认一张照片再换片");
                return;
              }
              void panel.replacePending(idx, binding).then((ok) => {
                layoutStatus(ok ? `第 ${idx + 1} 条已换片` : "换片未成功");
                if (ok) renderCurrent();
              });
            });
          });
          ops.append(relink, swap);
          row.appendChild(ops);
        }
        list.appendChild(row);
      });
    });
  }

  /**
   * 任务10 · 主画布实像：按当前确认修订与可见范围请求整幅场景 PNG
   * （prod_layout_inspect_frame 与整幅出片共用同一求值），序号与
   * 作品/修订键防串帧；缺件失败保留上一帧并提示「画面更新中」。
   */
  function scheduleScenePreview(): void {
    if (sceneTimer !== null) win.clearTimeout(sceneTimer);
    sceneTimer = win.setTimeout(() => {
      sceneTimer = null;
      const s = panel.state;
      if (!s.assetId || !s.document) return;
      const seq = ++sceneSeq;
      const key = `${s.assetId}:${s.revision}`;
      const stageNow = stage;
      const extent = stageNow?.visibleCanvasExtent() ?? { width: 0, height: 0 };
      const longEdge = Math.min(1600, Math.max(64, Math.max(extent.width, extent.height, 320)));
      void invoke("prod_layout_inspect_frame", {
        req: { assetId: s.assetId, nodeId: null, longEdge },
      }).then((bytes: unknown) => {
        if (seq !== sceneSeq || key !== `${panel.state.assetId}:${panel.state.revision}`) {
          return; // 过期请求：丢弃（不占用末值）。
        }
        if (!bytes) {
          layoutStatus("画面更新中：来源或字形暂不可用，已保留上一帧");
          return;
        }
        const blob = new Blob([bytes as BlobPart], { type: "image/png" });
        const url = URL.createObjectURL(blob);
        if (sceneUrl) URL.revokeObjectURL(sceneUrl);
        sceneUrl = url;
        sceneKey = key;
        stage?.setSceneImage(url);
      }).catch(() => {
        if (seq !== sceneSeq) return;
        layoutStatus("画面更新中：来源或字形暂不可用，已保留上一帧");
      });
    }, 250) as unknown as number;
  }

  /** 解析已存视图状态（无效或空返回 null，由调用方适窗）。 */
  function parseViewState(raw: string): ViewportState | null {
    if (!raw) return null;
    try {
      const parsed = JSON.parse(raw) as { zoom?: number; panX?: number; panY?: number };
      if (typeof parsed.zoom !== "number" || parsed.zoom <= 0) return null;
      return {
        zoom: parsed.zoom,
        panX: Number(parsed.panX ?? 0),
        panY: Number(parsed.panY ?? 0),
      };
    } catch {
      return null;
    }
  }

  /** 视口变化防抖保存（视图状态不进修订）。 */
  function scheduleViewSave(): void {
    if (viewSaveTimer !== null) win.clearTimeout(viewSaveTimer);
    viewSaveTimer = win.setTimeout(() => {
      viewSaveTimer = null;
      if (!panel.state.assetId) return;
      const serialize = serializeView as (
        state: unknown,
        view: { selection: number[]; zoom: number; panX: number; panY: number },
      ) => string;
      void panel.touchView(serialize(panel.state, {
        selection: selectedFrame === null ? [] : [selectedFrame],
        zoom: viewport.zoom,
        panX: viewport.panX,
        panY: viewport.panY,
      }));
    }, 400) as unknown as number;
  }

  /** 取景按钮显隐：进入后显示完成/取消，退出显示入口。 */
  function syncFramingButtons(): void {
    const enter = el("layout-enter-framing");
    const done = el("layout-exit-framing");
    const cancel = el("layout-cancel-framing");
    const inFraming = framingNodeId !== null;
    if (enter) enter.hidden = inFraming;
    if (done) done.hidden = !inFraming;
    if (cancel) cancel.hidden = !inFraming;
  }

  /** 进入框内取景：进入后拖动改中心，完成一次确认，Esc 取消。 */
  function enterFraming(): void {
    if (selectedFrame === null) {
      layoutStatus("先选中一个画框再进入框内取景");
      return;
    }
    framingNodeId = selectedFrame;
    syncFramingButtons();
    layoutStatus("框内取景：在框内拖动改中心；完成前外框保持原样");
    renderCurrent();
  }

  function exitFraming(commit: boolean): void {
    if (framingNodeId === null) return;
    const id = framingNodeId;
    framingNodeId = null;
    syncFramingButtons();
    if (!commit) {
      layoutStatus("已取消框内取景，恢复确认画面");
      renderCurrent();
      return;
    }
    // 完成取景：无拖动时无变化不写历史；有预览中心时按预览提交。
    layoutStatus("取景保持原样（无变化）");
    void id;
    renderCurrent();
  }

  /**
   * 任务13 · 渲染整幅预检区：目标尺寸、格式与透明/铺底、目录、文件名、
   * 有效依赖状态（缺件对象与未支持节点）。接纳前复核作品修订与依赖。
   */
  function renderPrecheck(): void {
    const body = el("layout-precheck-body");
    const accept = el("layout-precheck-accept");
    if (!body) return;
    body.replaceChildren();
    const s = panel.state;
    if (!s.assetId) {
      if (accept) accept.hidden = true;
      const empty = document.createElement("div");
      empty.className = "layout-prop-row";
      empty.textContent = "先打开作品再预检";
      body.appendChild(empty);
      return;
    }
    if (precheck && (precheck.assetId !== s.assetId || precheck.revision !== s.revision)) {
      precheck = null; // 换作品或修订变化：旧预检失效。
    }
    const row = (text: string): void => {
      const div = document.createElement("div");
      div.className = "layout-prop-row";
      div.textContent = text;
      body.appendChild(div);
    };
    if (!precheck) {
      if (accept) accept.hidden = true;
      row("点「导出整幅…」选择目录后预检当前确认修订");
      return;
    }
    const png = precheck.format === "png";
    const mode = precheck.mode === "slice" ? "slice" : "whole";
    const planRows = Array.isArray(precheck.plan.rows)
      ? precheck.plan.rows as Array<Record<string, unknown>>
      : [];
    row(`目标尺寸：${precheck.plan.width as number} × ${precheck.plan.height as number}`);
    row(`导出范围：${mode === "slice" ? `切片（共 ${planRows.length} 片）` : "整幅"}`);
    row(`格式：${png ? "PNG（保留透明）" : "JPEG（按线性白铺底）"}`);
    row(`目录：${precheck.dir}`);
    if (mode === "slice") {
      const conflict = precheck.plan.conflict as Record<string, unknown> | undefined;
      if (conflict) {
        const warn = document.createElement("div");
        warn.className = "layout-prop-row layout-slice-conflict";
        warn.dataset.tone = "warn";
        warn.textContent = `切片预检未通过：${String(conflict.message ?? conflict.code ?? "几何冲突")}（可继续调整切片；整幅导出仍可用）`;
        body.appendChild(warn);
      } else {
        row("切片目标与命名（按保存的出片顺序）：");
        for (const line of planRows) {
          const item = document.createElement("div");
          item.className = "layout-prop-row layout-preflight-row";
          item.dataset.ordinal = String(line.ordinal ?? 0);
          item.dataset.sliceIndex = String(line.index ?? 0);
          item.textContent = `  ${Number(line.ordinal ?? 0)}. [${Number(line.row ?? 0)},${Number(line.column ?? 0)}] (${Number(line.x ?? 0)},${Number(line.y ?? 0)}) ${Number(line.width ?? 0)}×${Number(line.height ?? 0)} → ${String(line.fileName ?? "")}`;
          body.appendChild(item);
        }
        row("切片预检已锁定内容、目录身份与文件名；核对后可接纳出片");
      }
    } else if (precheck.plan.preflightKey) {
      row(`文件名：${precheck.plan.fileName as string}`);
      row("预检已锁定作品内容、目录身份与文件名；改内容、换目录或出现同名文件需重新预检");
    } else {
      row(`文件名：${precheck.plan.fileName as string}`);
    }
    // 有效依赖状态：已放框与可见跨格前景逐个核验；隐藏前景退出有效依赖。
    void Promise.all([panel.frameResolution(), panel.foregroundDiagnostics()]).then(([rows, fgRows]) => {
      if (precheck === null || body.isConnected === false) return;
      const missingFrames = rows.filter((r) => r.resolvable !== true);
      // 隐藏的跨格前景退出有效依赖：只按当前可见层阻止接纳。
      const activeFg = fgRows.filter((r) => {
        const node = findNodeById(
          (panel.state.document?.root ?? null) as LayoutNodeLike | null,
          Number(r.nodeId ?? 0),
        );
        return node === null || node.visible !== false;
      });
      const missingFg = activeFg.filter((r) => r.resolvable !== true);
      const missingCount = missingFrames.length + missingFg.length;
      const deps = document.createElement("div");
      deps.className = "layout-prop-row";
      if (missingCount === 0) {
        deps.dataset.tone = "ok";
        deps.textContent = `有效依赖齐全（${rows.length} 个来源框${activeFg.length ? `、${activeFg.length} 个跨格前景` : ""}）`;
      } else {
        deps.dataset.tone = "warn";
        deps.textContent = `有效依赖缺失 ${missingCount} 项：`;
        for (const m of missingFrames) {
          const item = document.createElement("div");
          item.className = "layout-prop-row layout-frame-missing";
          item.dataset.tone = "warn";
          item.textContent = `框 ${m.nodeId}：${reasonText(String(m.reason ?? ""))}`;
          deps.appendChild(item);
        }
        for (const m of missingFg) {
          const item = document.createElement("div");
          item.className = "layout-prop-row layout-fg-missing";
          item.dataset.tone = "warn";
          item.textContent = `跨格前景 ${m.nodeId}：${reasonText(String(m.reason ?? ""))}（恢复同一覆盖后重试，或隐藏该层）`;
          deps.appendChild(item);
        }
      }
      body.appendChild(deps);
      const sliceConflict = mode === "slice" && Boolean(precheck?.plan?.conflict);
      if (accept) accept.hidden = sliceConflict || missingCount > 0;
    });
    if (accept) accept.hidden = true;
  }

  /** 失联原因稳定码 → 界面文案（兼容带 service.fault. 前缀的稳定码）。 */
  function reasonText(code: string): string {
    const key = code.startsWith("service.fault.") ? code.slice("service.fault.".length) : code;
    const table: Record<string, string> = {
      "layout.source_missing": "原片失联：文件不存在或不可读",
      "layout.source_replaced": "原片已被同名文件替换",
      "layout.source_changed": "原片尺寸或解释已变化",
      "layout.source_unverified": "来源未核验",
      "layout.source_unavailable": "档案缺少该来源记录",
      "layout.no_confirmed_document": "没有带入时的确认修法",
      "layout.revision_missing": "带入时的修订已不可读",
      "layout.freeze_failed": "带入时未能冻结确认修法",
      "source.missing": "组图成员文件失联",
      "source.mismatch": "组图成员文件已变化",
      "source.temporary": "来源暂时不可读，可稍后重试",
      "pending.unverified": "来源未核验：放入前需重连或换片",
      "layout.mask_missing": "覆盖对象失联：原覆盖对象已不可读",
      "layout.mask_mismatch": "覆盖身份与所存引用不符",
      "layout.mask_grid": "覆盖与当前来源照片网格或构图不一致",
      "layout.mask_unverified": "来源修订或覆盖暂无法核验",
      "layout.frame_binding_changed": "画框绑定的照片修法已变化",
      "layout.stale_revision": "作品已有新修订，请刷新后重新确认",
      "layout_export.foreground_binding_missing": "跨格前景缺少照片绑定",
      "layout_export.foreground_mask_missing": "跨格前景覆盖失联：原覆盖对象已不可读",
      "layout_export.foreground_mask_mismatch": "跨格前景覆盖与确认修法不符",
      "layout_export.foreground_mask_grid": "跨格前景覆盖与照片网格或显影不一致",
      "layout_export.foreground_mask_unverified": "跨格前景覆盖无法核验",
      "layout_export.foreground_grid": "跨格前景覆盖网格与裁后照片不一致",
      "layout_export.content_changed": "作品内容已变化：请重新预检后确认",
      "layout_export.file_conflict": "预检后出现同名文件：已保留原文件，请重新预检获取新文件名",
      "layout_export.preflight_stale": "预检已过期：请重新预检后确认",
      "layout_export.work_missing": "生成的作品已不在档库",
      "layout_export.target": "目标尺寸非法",
      "layout_export.format": "导出格式不受支持",
      "layout_export.mode": "导出范围非法",
      "layout_batch.excluded": "已排除（保留编号空位）",
      "layout_batch.not_generated": "尚未生成作品",
      "layout_slice_plan.no_slices": "尚未设置切片",
      "layout_slice_plan.target": "整幅目标尺寸非法",
      "layout_export.no_rows": "没有可导出的行",
      "layout_export.glyph_frozen_missing": "缺少冻结的文字字形",
      "layout_export.glyph_changed": "冻结的字形与场景不一致",
      "layout_export.slice_cache": "切片整幅缓冲不可用",
      "layout_export.slice_bounds": "切片矩形越出整幅目标",
      "layout_export.dir_changed": "确认后输出目录身份已变化：未写入新目录，请重新预检确认目标",
      "layout_export.target_exists": "目标文件名已被占用（即使字节相同也保留原文件）：请核对成片或重新预检换名",
      "layout_export.temp_missing": "成片已写出但发布意图暂存证据缺失：保留原文件，请核对后重新预检",
      "layout_export.file_changed": "已发布成片内容变化或缺失：请核对原文件并重新预检",
      "layout_export.file_mismatch": "已存在文件与本次成片摘要不符：保留原文件，请核对",
      "layout_export.render_changed": "冻结行重算摘要与预期不一致：未发布，请核对依赖",
      "layout_ticket.stopped": "已停止（可续）：未派工行保留行号，继续后只补剩余行",
      "layout_ticket.attempt_stale": "旧尝试的领取或回执已过期，未推进较新结算",
    };
    return table[key] ?? `来源不可用（${key}）`;
  }

  /**
   * 任务6 · 放入一条待放照片：优先当前选中的空框，其次对象顺序第一个空框；
   * 无空框时错开新建框。指定的框已有内容 → 预览确认后换片
   * （保留外框、样式与层序），取消保持原画面。
   */
  function placeNext(pendingIndex: number): Promise<boolean> {
    const preferred = selectedFrame;
    return panel
      .placeAuto(pendingIndex, preferred)
      .then((report) => {
        if (report) {
          const where = report.createdFrame ? "错开新框" : `框 ${report.frameId}`;
          layoutStatus(`已放入${where}`);
          if (report.createdFrame) selectedFrame = report.frameId;
          renderCurrent();
          return true;
        }
        return false;
      })
      .catch((error: unknown) => {
        const code = typeof error === "string" ? error : (error instanceof Error ? error.message : "");
        if (!code.includes("layout.frame_occupied") || preferred === null) {
          layoutStatus("放入失败：来源未验或无确认文档");
          return false;
        }
        // 指定已占框：预览换片——说明保留内容并确认。
        const confirmed = win.confirm(
          `框 ${preferred} 已有照片。替换后保留该框的位置、外框、样式与层序，只换照片。确认换片？`,
        );
        if (!confirmed) {
          layoutStatus("已取消换片，原画面保持");
          return false;
        }
        return panel.replaceFrameFromPending(pendingIndex, preferred).then((ok) => {
          layoutStatus(ok ? `框 ${preferred} 已换片（保留外框与样式）` : "换片未成功");
          if (ok) renderCurrent();
          return ok;
        });
      });
  }

  /** 选择一个照片文件（重连原片用）。 */
  async function pickSourceFile(): Promise<string | null> {
    const chosen = await invoke("plugin:dialog|open", {
      options: {
        title: "选择移位后的原片",
        directory: false,
        multiple: false,
        filters: photoDialogFilter(),
      },
    }).catch(() => null) as string | string[] | null;
    if (!chosen) return null;
    return Array.isArray(chosen) ? chosen[0] : chosen;
  }

  /** V4-20 任务4：选择一个静态图片作为本机标识（导入为受管素材）。 */
  async function pickBadgeFile(): Promise<string | null> {
    const chosen = await invoke("plugin:dialog|open", {
      options: {
        title: "选择标识图片",
        directory: false,
        multiple: false,
        filters: [{ name: "图片", extensions: ["png", "jpg", "jpeg", "webp", "tif", "tiff"] }],
      },
    }).catch(() => null) as string | string[] | null;
    if (!chosen) return null;
    return Array.isArray(chosen) ? chosen[0] : chosen;
  }

  /** 顶栏：作品名与保存状态。 */
  function renderHeader(): void {
    const s = panel.state;
    const titleEl = el("layout-title");
    if (titleEl) titleEl.textContent = s.assetId ? (s.displayName || "未命名作品") : "";
    const saveEl = el("layout-save-state");
    if (saveEl) {
      saveEl.textContent = !s.assetId ? "" : (s.dirty ? "有未保存更改" : "已保存");
      saveEl.dataset.tone = s.dirty ? "warn" : "";
    }
  }

  /** 对象列表：树内全部对象，与画布选中同步；被遮挡对象可由此定位。 */
  function renderObjectList(): void {
    const list = el("layout-object-list");
    if (!list) return;
    list.replaceChildren();
    const s = panel.state;
    if (!s.assetId || !s.document) {
      const empty = document.createElement("div");
      empty.textContent = "（无）";
      list.appendChild(empty);
      return;
    }
    const rows = collectObjects(s.document.root as LayoutNodeLike);
    for (const row of rows) {
      const item = document.createElement("button");
      item.type = "button";
      item.setAttribute("role", "listitem");
      item.dataset.nodeId = String(row.id);
      item.dataset.kind = row.kind;
      item.className = "layout-object-row";
      if (row.id === selectedFrame) item.classList.add("selected");
      const badge = row.locked ? " 🔒" : (row.visible ? "" : " (隐藏)");
      item.textContent = `${"·".repeat(row.depth - 1)}${row.kindLabel}：${row.name}${badge}`;
      item.title = `${row.kindLabel} · ${row.id}${row.locked ? " · 已锁定" : ""}${row.visible ? "" : " · 已隐藏"}`;
      registry.add(item, "click", () => {
        selectedFrame = row.id;
        if (captionDraft && captionDraft.nodeId !== row.id) captionDraft = null;
        if (row.kind === "frame") syncBorderInputs(row.id);
        renderObjectList();
        renderObjectProps();
        const note = el("layout-frame-note");
        if (note) note.textContent = `已定位 ${row.kindLabel}「${row.name}」`;
      });
      list.appendChild(item);
    }
  }

  /** 所选对象属性：未选显示当前尺寸与背景；选中按类型显示内容与外观。 */
  function renderObjectProps(): void {
    const props = el("layout-object-props");
    if (!props) return;
    props.replaceChildren();
    const s = panel.state;
    const doc = s.document;
    // V4-20 任务8：换对象、换作品或修订变化后旧候选作废并收起候选区。
    if (fgPicker && (
      s.assetId !== fgPicker.assetId
      || s.revision !== fgPicker.revision
      || selectedFrame !== fgPicker.frameId
    )) {
      clearForegroundPicker();
    }
    renderForegroundPicker();
    if (!s.assetId || !doc) return;
    const propRow = (label: string, value: string): void => {
      const row = document.createElement("div");
      row.className = "layout-prop-row";
      row.textContent = `${label}：${value}`;
      props.appendChild(row);
    };
    if (selectedFrame === null) {
      const cw = doc.canvasWidth ?? doc.canvas_width ?? 0;
      const ch = doc.canvasHeight ?? doc.canvas_height ?? 0;
      propRow("当前尺寸", `${cw} × ${ch}`);
      const bg = doc.background as string | Record<string, unknown> | undefined;
      // serde 单元变体（Transparent）反序列化为字符串，其余为 { 变体: 参数 } 对象。
      propRow("背景", bg === undefined || bg === "Transparent" ? "透明"
        : typeof bg !== "object" ? "透明" : "Solid" in bg ? "纯色" : "LinearGradient" in bg ? "线性渐变" : "Extend" in bg ? "延展照片" : "透明");
      propRow("提示", "在画布或对象列表选择对象查看属性");
      return;
    }
    const node = findNodeById(doc.root as LayoutNodeLike, selectedFrame);
    if (!node) {
      propRow("对象", "已不存在");
      return;
    }
    const t = node.transform ?? {};
    propRow("名称", `${node.name ?? ""}（#${selectedFrame}）`);
    propRow("位置", `${t.x ?? 0}, ${t.y ?? 0} · ${t.width ?? 0} × ${t.height ?? 0}`);
    if (t.angle_millideg) propRow("旋转", `${(t.angle_millideg as number) / 1000}°`);
    const kind = kindLabelOf(node);
    if (kind.key === "frame") {
      const frame = nodeKindFrame(node)?.Frame;
      if (frame) {
        const border = (frame.border ?? {}) as Record<string, number | undefined>;
        propRow("留白", `外 ${(border.outer_pad_permille ?? 0) / 10}% · 内 ${(border.inner_pad_permille ?? 0) / 10}%`);
        propRow("圆角 / 描边", `${(border.radius_permille ?? 0) / 10}% / ${(border.stroke_permille ?? 0) / 10}%`);
        const binding = frame.binding as Record<string, unknown> | null;
        propRow("来源", binding
          ? `${(binding.content_id as string ?? "").slice(0, 10)} · r${binding.revision ?? 0}`
          : "未绑定（空框）");
        // 已绑定框的来源核验状态：缺件时给出原因与重连入口（任务5）。
        if (binding) {
          const frameIdAtRender = selectedFrame;
          void panel.frameResolution().then((rows) => {
            if (selectedFrame !== frameIdAtRender) return;
            const row = rows.find((r) => r.nodeId === frameIdAtRender);
            if (!row) return;
            const missing = document.createElement("div");
            missing.className = "layout-prop-row layout-frame-missing";
            if (row.resolvable === true) {
              missing.dataset.tone = "ok";
              missing.textContent = "来源已核验";
            } else {
              missing.dataset.tone = "warn";
              missing.textContent = reasonText(String(row.reason ?? ""));
              const relink = document.createElement("button");
              relink.type = "button";
              relink.textContent = "重连原片…";
              registry.add(relink, "click", () => {
                void pickSourceFile().then((path) => {
                  if (!path) return;
                  void panel.relinkSource(null, frameIdAtRender, path).then((ok) => {
                    layoutStatus(ok ? "已重连原片（修法不变）" : "重连失败：字节身份不符或档案拒绝");
                    renderCurrent();
                  });
                });
              });
              missing.appendChild(relink);
            }
            props.appendChild(missing);
          });
        }
      }
    } else if (kind.key === "text") {
      const text = node.kind as { Text?: Record<string, unknown> };
      const content = text.Text;
      if (content) {
        const lines = (content.lines ?? []) as string[];
        propRow("内容", lines.join(" / ").slice(0, 40) || "（空）");
        propRow("字体", `${content.font_family ?? ""} · ${content.font_size ?? 0}px`);
        propRow("对齐", content.align === "Center" ? "居中" : content.align === "Right" ? "右对齐" : "左对齐");
      }
    } else if (kind.key === "shape") {
      const shape = (node.kind as { Shape?: Record<string, unknown> }).Shape;
      if (shape) {
        propRow("形状", shape.kind === "Ellipse" ? "椭圆" : shape.kind === "Line" ? "线条" : "矩形");
        propRow("填充", shape.fill ? "有" : "无");
        propRow("描边", shape.stroke ? `${shape.stroke_permille ?? 0}‰` : "无");
      }
    } else if (kind.key === "badge") {
      const badge = (node.kind as { Badge?: { asset?: Record<string, unknown> } }).Badge;
      const asset = badge?.asset;
      if (asset) {
        propRow(
          "受管素材",
          `${String(asset.content_id ?? "").slice(0, 10)} · ${asset.width ?? 0} × ${asset.height ?? 0}`,
        );
      }
      // 核验受管素材是否在位且内容身份一致；失联可定位节点并从原文件恢复同一对象。
      const badgeIdAtRender = selectedFrame;
      void panel.badgeResolution().then((rows) => {
        if (selectedFrame !== badgeIdAtRender) return;
        const row = rows.find((r) => Number(r.nodeId) === badgeIdAtRender);
        if (!row) return;
        const wrap = document.createElement("div");
        wrap.className = "layout-prop-row layout-badge-status";
        const text = document.createElement("span");
        if (row.resolvable === true) {
          wrap.dataset.tone = "ok";
          text.textContent = "标识素材已核验";
          wrap.appendChild(text);
        } else {
          wrap.dataset.tone = "warn";
          text.textContent = `标识素材失联：${reasonText(String(row.reason ?? "layout.badge_missing"))}`;
          const restore = document.createElement("button");
          restore.type = "button";
          restore.textContent = "从原文件恢复…";
          restore.title = "选择同一标识文件，内容身份一致才恢复同一对象";
          registry.add(restore, "click", () => {
            void pickSourceFile().then((path) => {
              if (!path) return;
              void panel.restoreBadge(badgeIdAtRender ?? 0, path).then((ok) => {
                layoutStatus(ok ? "已恢复同一标识对象" : "恢复失败：文件内容与标识不一致");
                renderCurrent();
              });
            });
          });
          wrap.append(text, restore);
        }
        props.appendChild(wrap);
      });
    } else if (kind.key === "foreground") {
      const fg = (node.kind as { Foreground?: Record<string, unknown> }).Foreground;
      if (fg) {
        const mask = (fg.mask ?? {}) as Record<string, unknown>;
        const objectId = String(mask.object_id ?? "");
        const isBrush = objectId.startsWith("brush:");
        propRow("来源框", `框 ${Number(fg.source_frame_id ?? 0)}（仅溯源，换片不改已采用前景）`);
        propRow("覆盖", isBrush ? `离线手绘蒙版 · ${objectId}` : `主体覆盖 · ${objectId.slice(0, 10)}`);
        const fgNodeId = selectedFrame;
        const fgAssetId = panel.state.assetId;
        void panel.foregroundDiagnostics().then((rows) => {
          if (selectedFrame !== fgNodeId || panel.state.assetId !== fgAssetId) return;
          const row = rows.find((r) => Number(r.nodeId) === fgNodeId);
          if (!row) return;
          const wrap = document.createElement("div");
          wrap.className = "layout-prop-row layout-fg-status";
          const text = document.createElement("span");
          if (row.resolvable === true) {
            wrap.dataset.tone = "ok";
            text.textContent = "覆盖已核验：按确认修法的网格与内容身份可映射";
            wrap.appendChild(text);
          } else {
            wrap.dataset.tone = "warn";
            text.textContent = `覆盖无法核验：${reasonText(String(row.reason ?? "layout.mask_unverified"))}`;
            const retry = document.createElement("button");
            retry.type = "button";
            retry.className = "layout-fg-reselect";
            retry.textContent = "重新选择覆盖";
            retry.title = "回到来源框重新查看蒙版候选并确认采用";
            registry.add(retry, "click", () => {
              const sourceFrame = Number(fg.source_frame_id ?? 0);
              if (sourceFrame > 0) {
                selectedFrame = sourceFrame;
                renderObjectList();
                renderObjectProps();
                openForegroundPicker();
              }
            });
            wrap.append(text, retry);
          }
          props.appendChild(wrap);
        });
      }
    } else if (kind.key === "caption") {
      const caption = captionPayload(node);
      if (caption) {
        const fields = Array.isArray(caption.fields) ? caption.fields as Array<Record<string, unknown>> : [];
        const autoCount = fields.filter((f) => captionValueMode(f.value as string | Record<string, unknown>) === "Auto").length;
        const manualCount = fields.filter((f) => captionValueMode(f.value as string | Record<string, unknown>) === "Manual").length;
        const hiddenCount = fields.length - autoCount - manualCount;
        propRow("来源框", `框 ${caption.source_frame_id ?? "（未选）"}`);
        propRow("拍摄字段", `${fields.length} 项 · 自动 ${autoCount} / 手动 ${manualCount} / 隐藏 ${hiddenCount}`);
        const style = (caption.style ?? defaultCaptionStyle()) as Record<string, unknown>;
        const alignText = style.align === "Center" ? "居中" : style.align === "Right" ? "右对齐" : "左对齐";
        propRow("文字样式", `${style.font_family ?? "system"} · ${style.font_weight ?? 400} · ${style.font_size ?? 24}px · ${alignText}`);
        const missing = caption.missing;
        const placeholder = missing && typeof missing === "object" && "Placeholder" in (missing as Record<string, unknown>)
          ? String((missing as { Placeholder?: unknown }).Placeholder ?? "") : null;
        propRow("缺失时", placeholder === null ? "省略该项不留分隔符" : `显示占位「${placeholder}」`);
        if (selectedFrame !== null) scheduleCaptionResolve(props, selectedFrame, caption);
      }
    } else {
      propRow(kind.label, "按当前版本解释显示");
    }
    appendEditForm(props, node, kind.key);
    if (kind.key !== "frame") {
      const visibility = document.createElement("button");
      visibility.type = "button";
      visibility.className = "layout-prop-apply";
      visibility.textContent = node.visible === false ? "显示对象" : "隐藏对象";
      registry.add(visibility, "click", () => {
        const nextVisible = node.visible === false;
        void (kind.key === "text"
          ? panel.editText(nodeIdOf(node) ?? 0, { visible: nextVisible })
          : kind.key === "shape"
            ? panel.editShape(nodeIdOf(node) ?? 0, { visible: nextVisible })
            : kind.key === "caption"
              ? panel.editCaption(nodeIdOf(node) ?? 0, { visible: nextVisible })
              : kind.key === "badge"
                ? panel.editBadge(nodeIdOf(node) ?? 0, { visible: nextVisible })
                : kind.key === "foreground"
                  ? panel.editForeground(nodeIdOf(node) ?? 0, { visible: nextVisible })
                  : panel.editFrame(nodeIdOf(node) ?? 0, { visible: nextVisible })
        ).then((ok: boolean) => {
          layoutStatus(ok ? (nextVisible ? "已显示对象" : "已隐藏对象") : "显隐提交失败");
          if (ok) renderCurrent();
        });
      });
      props.appendChild(visibility);
    }
  }

  /**
   * 任务9 · 所选对象的编辑表单：画框样式（内外留白/圆角/描边/投影）、
   * 文字（内容/字号/对齐）、形状（填充/描边）与通用位置，各自一步确认。
   */
  function appendEditForm(props: HTMLElement, node: LayoutNodeLike, key: string): void {
    const id = nodeIdOf(node) ?? 0;
    const field = (label: string, value: string, cls: string): HTMLInputElement => {
      const wrap = document.createElement("label");
      wrap.className = "layout-prop-field";
      const span = document.createElement("span");
      span.textContent = label;
      const input = document.createElement("input");
      input.className = cls;
      input.value = value;
      wrap.append(span, input);
      props.appendChild(wrap);
      return input;
    };
    const applyButton = (title: string): HTMLButtonElement => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "layout-prop-apply";
      button.textContent = title;
      props.appendChild(button);
      return button;
    };
    if (key === "frame") {
      const frame = nodeKindFrame(node)?.Frame;
      if (!frame) return;
      const border = (frame.border ?? {}) as Record<string, unknown>;
      const shadow = border.shadow as Record<string, unknown> | null;
      const outerPad = field("外留白‰", String(border.outer_pad_permille ?? 0), "layout-prop-num");
      const innerPad = field("内留白‰", String(border.inner_pad_permille ?? 0), "layout-prop-num");
      const radius = field("圆角‰", String(border.radius_permille ?? 0), "layout-prop-num");
      const stroke = field("描边‰", String(border.stroke_permille ?? 0), "layout-prop-num");
      const strokeColor = field("描边色", linearToHex(colorParts(border.stroke_color)), "layout-prop-color");
      const shadowBlur = field("投影模糊‰", String(shadow?.blur_permille ?? 0), "layout-prop-num");
      const apply = applyButton("应用画框样式");
      registry.add(apply, "click", () => {
        const edit: Record<string, unknown> = {
          border: {
            outer_pad_permille: readIntInput(outerPad, 0, 1000, 0),
            inner_pad_permille: readIntInput(innerPad, 0, 500, 0),
            radius_permille: readIntInput(radius, 0, 500, 0),
            stroke_permille: readIntInput(stroke, 0, 200, 0),
            stroke_color: hexToLinear(strokeColor.value || "#000000"),
          },
        };
        const blur = readIntInput(shadowBlur, 0, 1000, 0);
        if (blur > 0) {
          edit.border = {
            ...(edit.border as Record<string, unknown>),
            shadow: {
              offset_x_permille: 0,
              offset_y_permille: 20,
              blur_permille: blur,
              color: { r: 0, g: 0, b: 0 },
              density_percent: 40,
            },
          };
        }
        void panel.editFrame(id, edit).then((ok: boolean) => {
          layoutStatus(ok ? "画框样式已应用（一步确认）" : "样式提交失败");
          if (ok) renderCurrent();
        });
      });
      return;
    }
    if (key === "text") {
      const text = (node.kind as { Text?: Record<string, unknown> }).Text;
      if (!text) return;
      const lines = (text.lines ?? []) as string[];
      const content = field("内容", lines.join("\n"), "layout-prop-text");
      const fontSize = field("字号", String(text.font_size ?? 24), "layout-prop-num");
      const align = field("对齐", String(text.align ?? "Left"), "layout-prop-align");
      const apply = applyButton("应用文字");
      registry.add(apply, "click", () => {
        void panel.editText(id, {
          lines: content.value.split("\n").filter((line) => line.length > 0),
          font_size: readIntInput(fontSize, 1, 4_096, 24),
          align: ["Left", "Center", "Right"].includes(align.value) ? align.value : "Left",
        }).then((ok: boolean) => {
          layoutStatus(ok ? "文字已应用（字形按 Core Text 重排）" : "文字提交失败");
          if (ok) renderCurrent();
        });
      });
      return;
    }
    if (key === "shape") {
      const shape = (node.kind as { Shape?: Record<string, unknown> }).Shape;
      if (!shape) return;
      const fill = field("填充色", shape.fill ? linearToHex(colorParts(shape.fill)) : "", "layout-prop-color");
      const stroke = field("描边色", shape.stroke ? linearToHex(colorParts(shape.stroke)) : "", "layout-prop-color");
      const strokeW = field("描边‰", String(shape.stroke_permille ?? 0), "layout-prop-num");
      const apply = applyButton("应用装饰外观");
      registry.add(apply, "click", () => {
        const edit: Record<string, unknown> = {
          stroke_permille: readIntInput(strokeW, 0, 200, 0),
        };
        if (fill.value) edit.fill = hexToLinear(fill.value);
        if (edit.fill) edit.clear_fill = false;
        if (stroke.value) edit.stroke = hexToLinear(stroke.value);
        void panel.editShape(id, edit).then((ok: boolean) => {
          layoutStatus(ok ? "装饰外观已应用" : "外观提交失败");
          if (ok) renderCurrent();
        });
      });
      return;
    }
    if (key === "badge") {
      const t = node.transform ?? {};
      const tx = field("X", String(t.x ?? 0), "layout-prop-num");
      const ty = field("Y", String(t.y ?? 0), "layout-prop-num");
      const tw = field("宽", String(t.width ?? 240), "layout-prop-num");
      const th = field("高", String(t.height ?? 80), "layout-prop-num");
      const angle = field("旋转°", String(Number(t.angle_millideg ?? 0) / 1000), "layout-prop-num");
      const apply = applyButton("应用标识位置");
      registry.add(apply, "click", () => {
        const degrees = Number(angle.value);
        const millideg = Number.isFinite(degrees) ? Math.round(degrees * 1000) : 0;
        void panel.editBadge(id, {
          transform: {
            x: readIntInput(tx, -16_384, 16_384, 0),
            y: readIntInput(ty, -16_384, 16_384, 0),
            width: Math.max(1, readIntInput(tw, 1, 16_384, 240)),
            height: Math.max(1, readIntInput(th, 1, 16_384, 80)),
            angle_millideg: Math.max(-360_000, Math.min(360_000, millideg)),
          },
        }).then((ok: boolean) => {
          layoutStatus(ok ? "标识位置已应用（一步确认）" : "标识提交失败");
          if (ok) renderCurrent();
        });
      });
      return;
    }
    if (key === "foreground") {
      const fg = (node.kind as { Foreground?: Record<string, unknown> }).Foreground;
      if (!fg) return;
      const t = node.transform ?? {};
      const tx = field("X", String(t.x ?? 0), "layout-prop-num");
      const ty = field("Y", String(t.y ?? 0), "layout-prop-num");
      const tw = field("宽", String(t.width ?? 100), "layout-prop-num");
      const th = field("高", String(t.height ?? 100), "layout-prop-num");
      const angle = field("旋转°", String(Number(t.angle_millideg ?? 0) / 1000), "layout-prop-num");
      const flip = (label: string, checked: boolean): HTMLInputElement => {
        const wrap = document.createElement("label");
        wrap.className = "layout-prop-field";
        const span = document.createElement("span");
        span.textContent = label;
        const box = document.createElement("input");
        box.type = "checkbox";
        box.checked = checked;
        wrap.append(span, box);
        props.appendChild(wrap);
        return box;
      };
      const flipH = flip("水平翻转", t.flip_h === true);
      const flipV = flip("垂直翻转", t.flip_v === true);
      const shadow = (fg.shadow ?? null) as Record<string, unknown> | null;
      const shX = field("投影 X‰", String(shadow?.offset_x_permille ?? 0), "layout-prop-num");
      const shY = field("投影 Y‰", String(shadow?.offset_y_permille ?? 0), "layout-prop-num");
      const shBlur = field("投影柔化‰", String(shadow?.blur_permille ?? 0), "layout-prop-num");
      const shDensity = field("投影浓度%", String(shadow?.density_percent ?? 0), "layout-prop-num");
      const shColor = field(
        "投影色",
        linearToHex(colorParts(shadow?.color)),
        "layout-prop-color",
      );
      const apply = applyButton("应用前景变换与投影");
      registry.add(apply, "click", () => {
        const degrees = Number(angle.value);
        const millideg = Number.isFinite(degrees) ? Math.round(degrees * 1000) : 0;
        const shadowRgb = hexToLinear(shColor.value || "#000000");
        void panel.editForeground(id, {
          transform: {
            x: readIntInput(tx, -16_384, 16_384, 0),
            y: readIntInput(ty, -16_384, 16_384, 0),
            width: Math.max(1, readIntInput(tw, 1, 16_384, 100)),
            height: Math.max(1, readIntInput(th, 1, 16_384, 100)),
            angle_millideg: Math.max(-360_000, Math.min(360_000, millideg)),
            flip_h: flipH.checked === true,
            flip_v: flipV.checked === true,
          },
          shadow: {
            offset_x_permille: readIntInput(shX, -1000, 1000, 0),
            offset_y_permille: readIntInput(shY, -1000, 1000, 0),
            blur_permille: readIntInput(shBlur, 0, 1000, 0),
            // 核心 LinearRgb 为具名通道对象。
            color: { r: shadowRgb[0], g: shadowRgb[1], b: shadowRgb[2] },
            density_percent: readIntInput(shDensity, 0, 100, 0),
          },
          clear_shadow: false,
        }).then((ok: boolean) => {
          layoutStatus(ok ? "前景变换与投影已应用（一步确认）" : "前景提交失败");
          if (ok) renderCurrent();
        });
      });
      const clear = applyButton("清除投影");
      registry.add(clear, "click", () => {
        void panel.editForeground(id, { clear_shadow: true }).then((ok: boolean) => {
          layoutStatus(ok ? "已清除前景投影" : "清除投影失败");
          if (ok) renderCurrent();
        });
      });
      return;
    }
    if (key === "caption") {
      appendCaptionForm(props, id, node, field, applyButton);
    }
  }

  /**
   * V4-20 任务1 · 题签属性表：来源框、字段增删/排序/格式化与自动/手动（含留空）/隐藏、
   * 文字样式、缺失策略与位置。"应用题签"整表一次提交（一步历史）；换选或取消丢弃草稿。
   */
  function appendCaptionForm(
    props: HTMLElement,
    id: number,
    node: LayoutNodeLike,
    field: (label: string, value: string, cls: string) => HTMLInputElement,
    applyButton: (title: string) => HTMLButtonElement,
  ): void {
    const draft = ensureCaptionDraft(id, node);
    const root = (panel.state.document?.root ?? null) as LayoutNodeLike | null;
    const actionButton = (parent: HTMLElement, label: string, onAct: () => void, cls = "layout-caption-op"): HTMLButtonElement => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = cls;
      button.textContent = label;
      registry.add(button, "click", onAct);
      parent.appendChild(button);
      return button;
    };
    const selectEl = (
      parent: HTMLElement,
      labelText: string,
      options: ReadonlyArray<readonly [string, string]>,
      value: string,
      cls: string,
    ): HTMLSelectElement => {
      const wrap = document.createElement("label");
      wrap.className = "layout-prop-field";
      const span = document.createElement("span");
      span.textContent = labelText;
      const sel = document.createElement("select");
      sel.className = cls;
      for (const [optValue, optLabel] of options) {
        const option = document.createElement("option");
        option.value = optValue;
        option.textContent = optLabel;
        sel.appendChild(option);
      }
      sel.value = value;
      wrap.append(span, sel);
      parent.appendChild(wrap);
      return sel;
    };
    const kindOptions: ReadonlyArray<readonly [string, string]> = CAPTION_KINDS;
    const modeOptions: ReadonlyArray<readonly [string, string]> = [
      ["Auto", "自动"],
      ["Manual", "手动"],
      ["Hidden", "隐藏"],
    ];
    // 来源框：可改选任一画框（含隐藏框）。
    const frameOptions = collectFrameOptions(root).map(
      (frame) => [String(frame.id), `${frame.name}（框 ${frame.id}）`] as const,
    );
    const sourceSelect = selectEl(
      props,
      "来源框",
      frameOptions.length > 0
        ? frameOptions
        : [[String(draft.sourceFrameId), `框 ${draft.sourceFrameId}`] as const],
      String(draft.sourceFrameId),
      "layout-caption-source",
    );
    registry.add(sourceSelect, "change", () => {
      draft.sourceFrameId = Number(sourceSelect.value) || draft.sourceFrameId;
    });
    // 字段表：每行类别 / 格式 / 取值方式 / 手动输入（可为空）。
    interface FieldRowControls {
      kind: HTMLSelectElement;
      format: HTMLInputElement;
      mode: HTMLSelectElement;
      manual: HTMLInputElement;
    }
    const rowControls: FieldRowControls[] = [];
    const readFieldRows = (): void => {
      rowControls.forEach((controls, index) => {
        const current = draft.fields[index];
        if (!current) return;
        current.kind = controls.kind.value || current.kind;
        current.format = controls.format.value;
        const mode = controls.mode.value;
        if (mode === "Manual") {
          current.value = { Manual: controls.manual.value };
        } else if (mode === "Hidden") {
          current.value = "Hidden";
        } else {
          current.value = "Auto";
        }
      });
    };
    const fieldsTitle = document.createElement("div");
    fieldsTitle.className = "layout-prop-row";
    fieldsTitle.textContent = `拍摄字段（${draft.fields.length}）`;
    props.appendChild(fieldsTitle);
    draft.fields.forEach((entry, index) => {
      const row = document.createElement("div");
      row.className = "layout-caption-field";
      row.dataset.index = String(index);
      const kindSel = selectEl(row, "字段", kindOptions, entry.kind, "layout-caption-kind");
      const formatInput = fieldInto(row, "格式", entry.format, "layout-caption-format");
      const mode = captionValueMode(entry.value);
      const modeSel = selectEl(row, "取值", modeOptions, mode, "layout-caption-mode");
      const manualValue = mode === "Manual" && typeof entry.value === "object"
        ? String((entry.value as { Manual?: unknown }).Manual ?? "")
        : "";
      const manualInput = fieldInto(row, "手动值", manualValue, "layout-caption-manual");
      manualInput.disabled = mode !== "Manual";
      registry.add(modeSel, "change", () => {
        manualInput.disabled = modeSel.value !== "Manual";
      });
      rowControls.push({ kind: kindSel, format: formatInput, mode: modeSel, manual: manualInput });
      if (index > 0) {
        actionButton(row, "上移", () => {
          readFieldRows();
          const [moved] = draft.fields.splice(index, 1);
          draft.fields.splice(index - 1, 0, moved);
          renderObjectProps();
        });
      }
      if (index < draft.fields.length - 1) {
        actionButton(row, "下移", () => {
          readFieldRows();
          const [moved] = draft.fields.splice(index, 1);
          draft.fields.splice(index + 1, 0, moved);
          renderObjectProps();
        });
      }
      if (draft.fields.length > 1) {
        actionButton(row, "删除", () => {
          readFieldRows();
          draft.fields.splice(index, 1);
          renderObjectProps();
        });
      }
      props.appendChild(row);
    });
    // 行内控件工厂（不经过顶层 field 包装，直接挂到字段行）。
    function fieldInto(parent: HTMLElement, labelText: string, value: string, cls: string): HTMLInputElement {
      const wrap = document.createElement("label");
      wrap.className = "layout-prop-field";
      const span = document.createElement("span");
      span.textContent = labelText;
      const input = document.createElement("input");
      input.className = cls;
      input.value = value;
      wrap.append(span, input);
      parent.appendChild(wrap);
      return input;
    }
    actionButton(props, "＋ 添加字段", () => {
      readFieldRows();
      const used = new Set(draft.fields.map((f) => f.kind));
      const nextKind = CAPTION_KINDS.find(([kind]) => !used.has(kind))?.[0] ?? "Camera";
      draft.fields.push({ kind: nextKind, format: "", value: "Auto" });
      renderObjectProps();
    }, "layout-prop-apply");
    // 文字样式：与普通文字同参数（字体/字重/字号/字距/行距/颜色/对齐/换行）。
    const fontFamily = field("字体", String(draft.style.font_family ?? "system"), "layout-prop-text");
    const fontWeight = field("字重", String(draft.style.font_weight ?? 400), "layout-prop-num");
    const fontSize = field("字号", String(draft.style.font_size ?? 24), "layout-prop-num");
    const letterSpacing = field("字距‰", String(draft.style.letter_spacing_permille ?? 0), "layout-prop-num");
    const lineHeight = field("行距‰", String(draft.style.line_height_permille ?? 1200), "layout-prop-num");
    const textColor = field("文字颜色", linearToHex(colorParts(draft.style.color)), "layout-prop-color");
    const alignSel = selectEl(
      props,
      "对齐",
      [["Left", "左对齐"], ["Center", "居中"], ["Right", "右对齐"]],
      String(draft.style.align ?? "Left"),
      "layout-prop-align",
    );
    const wrapSel = selectEl(
      props,
      "换行",
      [["true", "自动换行"], ["false", "不换行"]],
      draft.style.wrap === false ? "false" : "true",
      "layout-prop-wrap",
    );
    // 缺失策略：省略或占位文字。
    const missingSel = selectEl(
      props,
      "缺失时",
      [["Omit", "省略"], ["Placeholder", "显示占位文字"]],
      typeof draft.missing === "string" ? "Omit" : "Placeholder",
      "layout-caption-missing",
    );
    const missingValue = typeof draft.missing === "object"
      ? String(draft.missing.Placeholder ?? "")
      : "";
    const missingText = field("占位文字", missingValue, "layout-prop-text");
    missingText.disabled = typeof draft.missing === "string";
    registry.add(missingSel, "change", () => {
      missingText.disabled = missingSel.value !== "Placeholder";
    });
    // 位置与尺寸（设计像素，独立于画布缩放）。
    const tx = field("X", String(draft.transform.x), "layout-prop-num");
    const ty = field("Y", String(draft.transform.y), "layout-prop-num");
    const tw = field("宽", String(draft.transform.width), "layout-prop-num");
    const th = field("高", String(draft.transform.height), "layout-prop-num");
    const apply = applyButton("应用题签");
    registry.add(apply, "click", () => {
      readFieldRows();
      const [r, g, b] = hexToLinear(textColor.value || "#ffffff");
      const edit: Record<string, unknown> = {
        source_frame_id: Number(sourceSelect.value) || draft.sourceFrameId,
        fields: draft.fields.map((f) => ({ kind: f.kind, format: f.format, value: f.value })),
        font_family: fontFamily.value || "system",
        font_weight: readIntInput(fontWeight, 100, 900, 400),
        font_size: readIntInput(fontSize, 1, 16_384, 24),
        letter_spacing_permille: readIntInput(letterSpacing, -1000, 1000, 0),
        line_height_permille: readIntInput(lineHeight, 500, 3000, 1200),
        color: { r, g, b },
        align: ["Left", "Center", "Right"].includes(alignSel.value) ? alignSel.value : "Left",
        wrap: wrapSel.value !== "false",
        missing: missingSel.value === "Placeholder" ? { Placeholder: missingText.value } : "Omit",
        transform: {
          x: readIntInput(tx, -16_384, 16_384, 0),
          y: readIntInput(ty, -16_384, 16_384, 0),
          width: Math.max(1, readIntInput(tw, 1, 16_384, 360)),
          height: Math.max(1, readIntInput(th, 1, 16_384, 64)),
        },
      };
      void panel.editCaption(id, edit).then((ok: boolean) => {
        layoutStatus(ok ? "题签已应用（一步确认）" : "题签提交失败");
        if (ok) {
          captionDraft = null;
          renderCurrent();
        }
      });
    });
  }

  /** 颜色对象 → 十六进制（非法回落黑色）。 */
  function colorParts(color: unknown): [number, number, number] {
    const c = color as { r?: number; g?: number; b?: number } | undefined;
    return [c?.r ?? 0, c?.g ?? 0, c?.b ?? 0];
  }

  function findNodeById(root: LayoutNodeLike | null, id: number): LayoutNodeLike | null {
    const walk = (node: LayoutNodeLike | null): LayoutNodeLike | null => {
      if (!node) return null;
      if (nodeIdOf(node) === id) return node;
      for (const child of node.children ?? []) {
        const found = walk(child);
        if (found) return found;
      }
      return null;
    };
    return walk(root);
  }

  function closeTemplateDialog(): void {
    templateDialog = null;
    const box = el("layout-tpl-dialog");
    if (box) box.hidden = true;
  }

  /** 渲染隐私清单：明确列出清除项、默认留用项与可逐项勾选的私人内容。 */
  function renderTemplateDialog(): void {
    const box = el("layout-tpl-dialog");
    const summary = el("layout-tpl-summary");
    const optional = el("layout-tpl-optional");
    const nameInput = el("layout-tpl-name") as HTMLInputElement | null;
    const note = el("layout-tpl-note");
    if (!box || !summary || !optional) return;
    const state = templateDialog;
    if (!state) {
      box.hidden = true;
      return;
    }
    box.hidden = false;
    if (nameInput && !nameInput.value) nameInput.value = `${panel.state.displayName || "作品"} 模板`;
    if (note) note.textContent = "默认不携带原片、路径、自动拍摄值与私人文字/标识；确认后写入个人模板。";
    const preview = state.preview;
    const lines = [
      `将清除 ${(preview.emptiedFrames as unknown[] | undefined)?.length ?? 0} 个照片绑定、${Number(preview.clearedPending ?? 0)} 条待放项、${Number(preview.clearedAutoFields ?? 0)} 项自动字段、${Number(preview.clearedForegrounds ?? 0)} 个照片专属前景`,
      "默认保留：画布尺寸、画框几何/边框/取景规则、题签槽与格式、切片几何与手动顺序、装饰形状",
    ];
    const doc = preview.document as Record<string, unknown> | undefined;
    if (doc?.slices) lines.push("切片设置：保留行数、列数、裁切、切线、留隙与出片顺序");
    summary.replaceChildren();
    for (const line of lines) {
      const row = document.createElement("div");
      row.className = "layout-prop-row";
      row.textContent = line;
      summary.appendChild(row);
    }
    optional.replaceChildren();
    const addCheck = (label: string, checked: boolean, onChange: (value: boolean) => void): void => {
      const wrap = document.createElement("label");
      wrap.className = "layout-prop-field";
      const span = document.createElement("span");
      span.textContent = label;
      const input = document.createElement("input");
      input.type = "checkbox";
      input.checked = checked;
      registry.add(input, "change", () => onChange(input.checked === true));
      wrap.append(span, input);
      optional.appendChild(wrap);
    };
    for (const nodeId of state.textNodes) {
      addCheck(`留用文字节点 ${nodeId}`, false, (checked) => {
        if (checked) state.keepNodes.add(nodeId);
        else state.keepNodes.delete(nodeId);
      });
    }
    for (const nodeId of state.badgeNodes) {
      addCheck(`留用本机标识 ${nodeId}`, false, (checked) => {
        if (checked) state.keepBadgeNodes.add(nodeId);
        else state.keepBadgeNodes.delete(nodeId);
      });
    }
    for (const item of state.captionOverrides) {
      addCheck(`留用题签 ${item.nodeId} 的手动字段「${item.label}」`, false, (checked) => {
        const key = `${item.nodeId}:${item.index}`;
        if (checked) state.keepOverrides.add(key);
        else state.keepOverrides.delete(key);
      });
    }
    if (state.textNodes.length === 0 && state.badgeNodes.length === 0 && state.captionOverrides.length === 0) {
      const row = document.createElement("div");
      row.className = "layout-prop-row";
      row.textContent = "当前作品没有可选留用的文字、标识或题签手动覆盖";
      optional.appendChild(row);
    }
  }

  // V4-20 任务10 · 切片设置、切线与裁切/留隙编辑、清单与画布叠加。
  function currentSlices(): Record<string, unknown> | null {
    const doc = panel.state.document as Record<string, unknown> | null;
    const slices = doc?.slices;
    return slices && typeof slices === "object" ? slices as Record<string, unknown> : null;
  }

  function defaultSliceCuts(count: number, divisions: number): number[] {
    const list: number[] = [];
    for (let i = 1; i < divisions; i += 1) list.push(Math.floor((i * 1000) / divisions));
    return list.slice(0, Math.max(0, count));
  }

  /** 从当前作品切片设置回填输入框（切换作品/修订/重开时执行，避免覆盖正在编辑的字段）。 */
  function syncSliceInputs(): void {
    const slices = currentSlices();
    const setValue = (id: string, value: string): void => {
      const field = input(id);
      if (field) field.value = value;
    };
    if (!slices) {
      setValue("layout-slice-rows", "3");
      setValue("layout-slice-cols", "3");
      setValue("layout-slice-gutter", "0");
      setValue("layout-slice-crop-left", "0");
      setValue("layout-slice-crop-top", "0");
      setValue("layout-slice-crop-right", "1000");
      setValue("layout-slice-crop-bottom", "1000");
      setValue("layout-slice-vcuts", "");
      setValue("layout-slice-hcuts", "");
      setValue("layout-slice-vgutters", "");
      setValue("layout-slice-hgutters", "");
      return;
    }
    const crop = (slices.crop ?? {}) as Record<string, unknown>;
    const listText = (value: unknown): string => (
      Array.isArray(value) ? (value as number[]).join(",") : ""
    );
    setValue("layout-slice-rows", String(Number(slices.rows ?? 3)));
    setValue("layout-slice-cols", String(Number(slices.columns ?? 3)));
    const vg = Array.isArray(slices.v_gutters) ? slices.v_gutters as number[] : [];
    setValue("layout-slice-gutter", String(vg.length > 0 ? vg[0] : 0));
    setValue("layout-slice-crop-left", String(Number(crop.left_permille ?? 0)));
    setValue("layout-slice-crop-top", String(Number(crop.top_permille ?? 0)));
    setValue("layout-slice-crop-right", String(Number(crop.right_permille ?? 1000)));
    setValue("layout-slice-crop-bottom", String(Number(crop.bottom_permille ?? 1000)));
    setValue("layout-slice-vcuts", listText(slices.v_cuts_permille));
    setValue("layout-slice-hcuts", listText(slices.h_cuts_permille));
    setValue("layout-slice-vgutters", listText(slices.v_gutters));
    setValue("layout-slice-hgutters", listText(slices.h_gutters));
  }

  function parseSliceList(
    text: string,
    expected: number,
  ): { ok: true; values: number[] | null } | { ok: false } {
    const trimmed = text.trim();
    if (!trimmed) return { ok: true, values: null };
    const parts = trimmed.split(/[,，\s]+/).filter(Boolean);
    const numbers = parts.map((part) => Number(part));
    if (
      numbers.length !== expected
      || numbers.some((value) => !Number.isInteger(value) || value < 0 || value > 1000)
    ) {
      return { ok: false };
    }
    return { ok: true, values: numbers };
  }

  /** 从输入框组装完整切片设置；空白列表按当前设置或等分默认补齐。 */
  function readSliceSettingsFromInputs():
    | { ok: true; settings: Record<string, unknown>; rows: number; columns: number }
    | { ok: false; message: string } {
    const rows = readIntInput(input("layout-slice-rows"), 1, 64, 3);
    const columns = readIntInput(input("layout-slice-cols"), 1, 64, 3);
    const uniform = readIntInput(input("layout-slice-gutter"), 0, 4_096, 0);
    const current = currentSlices();
    const sameShape = Boolean(
      current
      && Number(current.rows) === rows
      && Number(current.columns) === columns,
    );
    const curCrop = (current?.crop ?? {}) as Record<string, unknown>;
    const crop = {
      left_permille: readIntInput(input("layout-slice-crop-left"), 0, 1000, Number(curCrop.left_permille ?? 0)),
      top_permille: readIntInput(input("layout-slice-crop-top"), 0, 1000, Number(curCrop.top_permille ?? 0)),
      right_permille: readIntInput(input("layout-slice-crop-right"), 0, 1000, Number(curCrop.right_permille ?? 1000)),
      bottom_permille: readIntInput(input("layout-slice-crop-bottom"), 0, 1000, Number(curCrop.bottom_permille ?? 1000)),
    };
    const vCount = Math.max(0, columns - 1);
    const hCount = Math.max(0, rows - 1);
    const vParsed = parseSliceList(input("layout-slice-vcuts")?.value ?? "", vCount);
    if (!vParsed.ok) return { ok: false, message: `竖切线需 ${vCount} 个 0–1000 的整数（逗号分隔）` };
    const hParsed = parseSliceList(input("layout-slice-hcuts")?.value ?? "", hCount);
    if (!hParsed.ok) return { ok: false, message: `横切线需 ${hCount} 个 0–1000 的整数（逗号分隔）` };
    const vgParsed = parseSliceList(input("layout-slice-vgutters")?.value ?? "", vCount);
    if (!vgParsed.ok) return { ok: false, message: `竖留隙需 ${vCount} 个整数（逗号分隔）` };
    const hgParsed = parseSliceList(input("layout-slice-hgutters")?.value ?? "", hCount);
    if (!hgParsed.ok) return { ok: false, message: `横留隙需 ${hCount} 个整数（逗号分隔）` };
    const fallbackCuts = (axis: "v" | "h", count: number, divisions: number): number[] => {
      if (sameShape) {
        const stored = axis === "v" ? current?.v_cuts_permille : current?.h_cuts_permille;
        if (Array.isArray(stored) && stored.length === count) return [...(stored as number[])];
      }
      return defaultSliceCuts(count, divisions);
    };
    const fallbackGutters = (axis: "v" | "h", count: number): number[] => {
      if (sameShape) {
        const stored = axis === "v" ? current?.v_gutters : current?.h_gutters;
        if (Array.isArray(stored) && stored.length === count) return [...(stored as number[])];
      }
      return Array.from({ length: count }, () => uniform);
    };
    const vCuts = vParsed.values ?? fallbackCuts("v", vCount, columns);
    const hCuts = hParsed.values ?? fallbackCuts("h", hCount, rows);
    const vGutters = vgParsed.values ?? fallbackGutters("v", vCount);
    const hGutters = hgParsed.values ?? fallbackGutters("h", hCount);
    const order = sameShape && Array.isArray(current?.order)
      ? [...(current?.order as number[])]
      : Array.from({ length: rows * columns }, (_, index) => index);
    return {
      ok: true,
      rows,
      columns,
      settings: {
        rows,
        columns,
        crop,
        v_cuts_permille: vCuts,
        h_cuts_permille: hCuts,
        v_gutters: vGutters,
        h_gutters: hGutters,
        order,
      },
    };
  }

  function renderSliceConfirm(): void {
    const box = el("layout-slice-confirm");
    const text = el("layout-slice-confirm-text");
    if (!box) return;
    if (!slicePendingShape) {
      box.hidden = true;
      if (text) text.textContent = "";
      return;
    }
    box.hidden = false;
    if (text) {
      const cells = slicePendingShape.rows * slicePendingShape.columns;
      text.textContent = `新网格 ${slicePendingShape.rows}×${slicePendingShape.columns}（共 ${cells} 片）· 确认按行重新编号 1…${cells}（现有手动顺序不保留）`;
    }
  }

  /** 切片清单（折叠区按需展开）：冲突位置、逐片尺寸与出片顺序/所选片。 */
  function renderSlicePlanList(report: Record<string, unknown> | null): void {
    const fold = el("layout-slice-fold");
    const host = el("layout-slice-plan-list");
    const selectedEl = el("layout-slice-selected");
    if (!host) return;
    host.replaceChildren();
    const conflict = report?.conflict as Record<string, unknown> | undefined;
    const plan = report?.plan as Record<string, unknown> | undefined;
    if (selectedEl) selectedEl.textContent = "所选片：未选（点清单中的「选」定位）";
    if (!report || (!plan && !conflict)) {
      if (fold) fold.hidden = true;
      return;
    }
    if (fold) fold.hidden = false;
    if (conflict) {
      const row = document.createElement("div");
      row.className = "layout-slice-conflict";
      row.dataset.tone = "warn";
      row.textContent = `切片冲突：${String(conflict.message ?? conflict.code ?? "几何冲突")}`;
      host.appendChild(row);
      return;
    }
    const lines = (plan?.lines ?? []) as Array<Record<string, unknown>>;
    const order = lines.map((line) => Number(line.index ?? 0));
    const move = (pos: number, delta: number): void => {
      const to = pos + delta;
      if (to < 0 || to >= order.length) return;
      [order[pos], order[to]] = [order[to], order[pos]];
      void panel.setSliceOrder(order.slice() as number[]).then((ok: boolean) => {
        if (ok) {
          layoutStatus("出片顺序已更新");
          refreshSlicePreflight();
        }
      });
    };
    lines.forEach((line, pos) => {
      const index = Number(line.index ?? 0);
      const selected = sliceSelectedIndex !== null && index === sliceSelectedIndex;
      const row = document.createElement("div");
      row.className = "layout-slice-row" + (selected ? " selected" : "");
      row.setAttribute("role", "listitem");
      row.dataset.sliceIndex = String(index);
      const pick = document.createElement("button");
      pick.type = "button";
      pick.textContent = "选";
      pick.title = "选中该片在画布叠加中突出显示";
      registry.add(pick, "click", () => {
        sliceSelectedIndex = index;
        renderSlicePlanList(slicePlanCache?.report ?? report);
        updateSliceOverlay();
        const selectedLine = lines.find((l) => Number(l.index ?? 0) === index);
        if (selectedEl && selectedLine) {
          selectedEl.textContent = `所选片 ${Number(selectedLine.ordinal ?? 0)}：[${Number(selectedLine.row ?? 0)},${Number(selectedLine.column ?? 0)}] ${Number(selectedLine.width ?? 0)}×${Number(selectedLine.height ?? 0)}px → ${String(selectedLine.fileName ?? "")}`;
        }
      });
      const up = document.createElement("button");
      up.type = "button";
      up.textContent = "↑";
      up.title = "上移出片顺序";
      registry.add(up, "click", () => move(pos, -1));
      const down = document.createElement("button");
      down.type = "button";
      down.textContent = "↓";
      down.title = "下移出片顺序";
      registry.add(down, "click", () => move(pos, 1));
      row.append(
        pick,
        up,
        down,
        document.createTextNode(
          ` ${line.ordinal}. [${line.row},${line.column}] ${line.width}×${line.height}px · ${line.fileName}`,
        ),
      );
      host.appendChild(row);
    });
    const selectedLine = lines.find((line) => Number(line.index ?? 0) === sliceSelectedIndex);
    if (selectedEl && selectedLine) {
      selectedEl.textContent = `所选片 ${Number(selectedLine.ordinal ?? 0)}：[${Number(selectedLine.row ?? 0)},${Number(selectedLine.column ?? 0)}] ${Number(selectedLine.width ?? 0)}×${Number(selectedLine.height ?? 0)}px → ${String(selectedLine.fileName ?? "")}`;
    }
  }

  /** 把画布叠加数据推给舞台：实际切片区域、序号、所选片与主体覆盖检查。 */
  function updateSliceOverlay(): void {
    if (!stage) return;
    const s = panel.state;
    const cache = slicePlanCache;
    if (!cache || cache.assetId !== s.assetId || cache.revision !== s.revision) {
      stage.setSliceOverlay(null);
      return;
    }
    const plan = cache.report.plan as Record<string, unknown> | undefined;
    if (!plan) {
      stage.setSliceOverlay(null);
      return;
    }
    const doc = s.document as Record<string, unknown> | null;
    const cw = Number(doc?.canvasWidth ?? doc?.canvas_width ?? 0);
    const ch = Number(doc?.canvasHeight ?? doc?.canvas_height ?? 0);
    const lines = ((plan.lines ?? []) as Array<Record<string, unknown>>).map((line) => ({
      ordinal: Number(line.ordinal ?? 0),
      index: Number(line.index ?? 0),
      row: Number(line.row ?? 0),
      column: Number(line.column ?? 0),
      x: Number(line.x ?? 0),
      y: Number(line.y ?? 0),
      width: Number(line.width ?? 0),
      height: Number(line.height ?? 0),
    }));
    stage.setSliceOverlay({
      canvasWidth: cw || Number(plan.targetWidth ?? 1),
      canvasHeight: ch || Number(plan.targetHeight ?? 1),
      targetWidth: Number(plan.targetWidth ?? 1),
      targetHeight: Number(plan.targetHeight ?? 1),
      rows: Number(plan.rows ?? 0),
      columns: Number(plan.columns ?? 0),
      selectedIndex: sliceSelectedIndex,
      lines,
      showForeground: sliceShowForeground,
      foregrounds: sliceShowForeground
        ? (sliceForegrounds as unknown as Array<{
            nodeId: number; x: number; y: number; width: number; height: number;
            angleMillideg: number; flipH: boolean; flipV: boolean;
            previewWidth: number; previewHeight: number; preview: number[];
            coveragePermille: number;
          }>)
        : [],
    });
  }

  function applySliceReport(report: Record<string, unknown>, longEdge: number): void {
    const note = el("layout-slice-note");
    const s = panel.state;
    if (!s.assetId) return;
    slicePlanCache = {
      assetId: s.assetId,
      revision: s.revision,
      longEdge,
      report,
    };
    const conflict = report.conflict as Record<string, unknown> | undefined;
    if (conflict) {
      sliceSelectedIndex = null;
      renderSlicePlanList(report);
      updateSliceOverlay();
      if (note) {
        note.textContent = `切片预检未通过：${String(conflict.message ?? conflict.code ?? "几何冲突")}（可继续调整，整幅导出仍可用）`;
      }
      return;
    }
    const plan = report.plan as Record<string, unknown> | undefined;
    if (!plan) {
      if (note) note.textContent = "切片预检未返回计划";
      return;
    }
    const lines = (plan.lines ?? []) as Array<Record<string, unknown>>;
    if (sliceSelectedIndex !== null && !lines.some((l) => Number(l.index ?? 0) === sliceSelectedIndex)) {
      sliceSelectedIndex = null;
    }
    renderSlicePlanList(report);
    updateSliceOverlay();
    const first = lines[0];
    if (note) {
      note.textContent = `整幅 ${plan.targetWidth}×${plan.targetHeight}，${lines.length} 片；首片 ${first?.width}×${first?.height} → ${first?.fileName}`;
    }
  }

  /** 预检当前切片并刷新清单/叠加（缓存绑定作品与修订，过期回执丢弃）。 */
  function refreshSlicePreflight(): void {
    const s = panel.state;
    const assetId = s.assetId;
    const revision = s.revision;
    const seq = ++sliceOverlaySeq;
    if (!assetId || !currentSlices()) {
      slicePlanCache = null;
      sliceSelectedIndex = null;
      slicePendingShape = null;
      renderSliceConfirm();
      renderSlicePlanList(null);
      updateSliceOverlay();
      return;
    }
    const edge = readIntInput(input("layout-slice-edge"), 1, 16_384, 1600);
    void panel.slicePreflight(edge, s.displayName || "拼图").then((report) => {
      if (seq !== sliceOverlaySeq) return;
      if (panel.state.assetId !== assetId || panel.state.revision !== revision) return;
      if (!report) {
        slicePlanCache = null;
        renderSlicePlanList(null);
        updateSliceOverlay();
        return;
      }
      applySliceReport(report, edge);
    });
  }

  /** 展示未结算排版工作票：逐行状态与取消/续跑入口。 */
  /** V4-20 任务13 · 任务面板：可续停止、状态、核对、核对并续跑与取消。 */
  const ticketStateText: Record<string, string> = {
    pending: "待派工",
    running: "在途",
    published: "已发布",
    failed: "失败",
    cancelled: "已取消",
    notRun: "未派工（已停止）",
    needsReconcile: "待核对",
  };

  function renderTickets(): void {
    const list = el("layout-ticket-list");
    if (!list) return;
    void panel.tickets().then((tickets: Array<Record<string, unknown>>) => {
      list.replaceChildren();
      if (!tickets.length) {
        const empty = document.createElement("div");
        empty.textContent = "（无未结算任务）";
        list.appendChild(empty);
        return;
      }
      for (const t of tickets) {
        const box = document.createElement("div");
        box.setAttribute("role", "listitem");
        box.className = "layout-ticket-box";
        box.dataset.batchId = String(t.batchId ?? "");
        const rows = (t.rows ?? []) as Array<Record<string, unknown>>;
        const published = rows.filter((row) => row.state === "published").length;
        const blocked = rows.filter((row) => row.state === "needsReconcile").length;
        const modeText = t.mode === "slice" ? "切片" : t.mode === "batch" ? "套版" : "整幅";
        const head = document.createElement("div");
        head.className = "layout-ticket-head";
        head.textContent = `${modeText} ${t.batchId} · 修订 ${t.frozenRevision} · 已发布 ${published}/${rows.length}${blocked ? ` · 待核对 ${blocked}` : ""}${t.stopped ? " · 已停止（可续）" : ""}`;
        box.appendChild(head);
        for (const row of rows) {
          const line = document.createElement("div");
          line.className = "layout-ticket-row";
          line.dataset.ordinal = String(row.ordinal ?? 0);
          line.dataset.state = String(row.state ?? "");
          const reason = row.reason ? `（${reasonText(String(row.reason))}）` : "";
          line.textContent = `  ${row.ordinal}. ${row.fileName} · ${ticketStateText[String(row.state ?? "")] ?? row.state}${Number(row.attempt ?? 0) > 1 ? ` · 尝试 ${row.attempt}` : ""}${reason}`;
          if (row.state === "needsReconcile" || row.state === "failed") line.dataset.tone = "warn";
          if (row.state === "published") line.dataset.tone = "ok";
          box.appendChild(line);
        }
        const ops = document.createElement("div");
        ops.className = "layout-ticket-ops";
        const batchId = String(t.batchId ?? "");
        const addButton = (label: string, title: string, run: () => Promise<unknown>, id?: string): void => {
          const button = document.createElement("button");
          button.type = "button";
          if (id) button.id = id;
          button.textContent = label;
          button.title = title;
          registry.add(button, "click", () => {
            void run().then((raw: unknown) => {
              const latest = raw && typeof raw === "object" ? raw as Record<string, unknown> : null;
              renderTickets();
              const note = el("layout-export-note");
              if (note && latest) {
                const all = (latest.rows ?? []) as Array<Record<string, unknown>>;
                const done = all.filter((row) => row.state === "published").length;
                const pending = all.filter((row) => row.state !== "published" && row.state !== "cancelled");
                note.textContent = pending.length === 0
                  ? `任务已完成：${done}/${all.length} → ${String(latest.targetDir ?? "")}`
                  : `任务未结算：${done}/${all.length} 已发布；${pending.length} 行待处理${pending[0]?.reason ? `（${reasonText(String(pending[0].reason))}）` : ""}`;
                layoutStatus(note.textContent);
              }
            });
          });
          ops.appendChild(button);
        };
        if (t.stopped !== true) {
          addButton("停止（可续）", "先持久化暂停领取，未派工行保留行号，继续后只补剩余行", () => panel.exportStop(batchId), "layout-ticket-stop");
        }
        addButton("核对", "只读核对成片与发布意图，补结算丢失回执，不渲染不写文件", () => panel.exportReconcile(batchId), "layout-ticket-reconcile");
        addButton("核对并续跑", "核对已发布行后只补未完成行，不覆盖既有成片", () => panel.exportContinue(batchId), "layout-ticket-continue");
        if (t.stopped === true) {
          addButton("继续", "解除停止并续跑剩余行", () => panel.exportResume(batchId), "layout-ticket-resume");
        }
        addButton("取消", "取消未发布行，已发布文件不动", () => panel.advanceTicket(batchId, "cancel"), "layout-ticket-cancel");
        box.appendChild(ops);
        list.appendChild(box);
      }
    });
  }

  /** 渲染最近作品与模板列表。 */
  // V4-20 任务6 · 套版草稿行视图与单行设置。
  function batchDraftOf(): Record<string, unknown> | null {
    const draft = panel.state.batchDraft;
    return draft && typeof draft === "object" ? draft : null;
  }

  function batchRowsOf(draft: Record<string, unknown>): Array<Record<string, unknown>> {
    return Array.isArray(draft.rows) ? draft.rows as Array<Record<string, unknown>> : [];
  }

  function clearBatchMedia(): void {
    batchPreviewSeq += 1;
    if (batchPreviewUrl && typeof URL.revokeObjectURL === "function") URL.revokeObjectURL(batchPreviewUrl);
    batchPreviewUrl = null;
    for (const url of batchThumbUrls.values()) {
      if (typeof URL.revokeObjectURL === "function") URL.revokeObjectURL(url);
    }
    batchThumbUrls.clear();
    batchThumbPending.clear();
  }

  function framingSummary(row: Record<string, unknown>): string {
    const framing = row.framing as Record<string, unknown> | null | undefined;
    if (!framing) return "模板默认取景";
    const fit = framing.fit === "Adapt" ? "适应" : "填充";
    return `${fit} · ${Number(framing.scale_percent ?? 100)}% · 中心 ${Number(framing.center_x_permille ?? 500)}/${Number(framing.center_y_permille ?? 500)}`;
  }

  function renderBatchView(): void {
    const view = el("layout-batch-view");
    const draft = batchDraftOf();
    if (!view) return;
    if (!draft) {
      view.hidden = true;
      const reportEl = el("layout-batch-export-report");
      if (reportEl) reportEl.replaceChildren();
      batchExportPending = null;
      return;
    }
    view.hidden = false;
    const canvasEl = el("layout-canvas");
    const welcome = el("layout-welcome");
    if (canvasEl) canvasEl.hidden = true;
    if (welcome) welcome.hidden = true;
    const rows = batchRowsOf(draft);
    if (selectedBatchRowId === null || !rows.some((r) => String(r.rowId ?? "") === selectedBatchRowId)) {
      selectedBatchRowId = rows.length > 0 ? String(rows[0]?.rowId ?? "") : null;
    }
    const title = el("layout-batch-title");
    if (title) {
      const unusable = rows.filter((r) => r.usable === false).length;
      title.textContent = `套版草稿 r${Number(draft.revision ?? 0)} · 模板修订 r${Number(draft.templateRevision ?? 0)} · ${rows.length} 行${unusable ? `（${unusable} 行不可用）` : ""}`;
    }
    renderBatchCreationControls(draft, rows);
    const host = el("layout-batch-rows");
    if (host) {
      host.replaceChildren();
      rows.forEach((row, index) => {
        const rowId = String(row.rowId ?? "");
        const excluded = Array.isArray(draft.excluded) && (draft.excluded as unknown[]).includes(rowId);
        const item = document.createElement("button");
        item.type = "button";
        item.setAttribute("role", "listitem");
        item.className = "layout-batch-row" + (rowId === selectedBatchRowId ? " selected" : "");
        item.dataset.rowId = rowId;
        const thumb = document.createElement("img");
        thumb.className = "layout-batch-thumb";
        thumb.alt = `${String(row.displayName ?? "照片")} 缩略图`;
        thumb.dataset.thumbKey = `${String(draft.draftId ?? "")}:${Number(draft.revision ?? 0)}:${rowId}`;
        const name = document.createElement("span");
        name.className = "layout-batch-name";
        name.textContent = `${index + 1}. ${String(row.displayName ?? "未命名")}`;
        const meta = document.createElement("span");
        meta.className = "layout-batch-meta";
        const variant = String(row.variantId ?? "").slice(-6) || "原片";
        const workId = String(row.workAssetId ?? "");
        const stateText = excluded
          ? "已排除"
          : row.usable === false
            ? `不可用：${reasonText(String(row.reason ?? ""))}`
            : workId ? `已生成作品 ${workId.slice(-6)}` : "可用";
        meta.textContent = `修法 ${variant} · r${Number(row.revision ?? 0)} · ${framingSummary(row)} · ${stateText}`;
        if (excluded || row.usable === false) meta.dataset.tone = "warn";
        item.append(thumb, name, meta);
        registry.add(item, "click", () => {
          if (selectedBatchRowId === rowId) return;
          selectedBatchRowId = rowId;
          renderBatchView();
        });
        host.appendChild(item);
        scheduleBatchThumb(thumb, draft, row, index);
      });
    }
    renderBatchRowProps(draft, rows);
    scheduleBatchPreview(draft, rows);
  }

  /** 行缩略图按可见行请求（IntersectionObserver；无环境回退首屏可见窗口），当前行优先。 */
  function scheduleBatchThumb(
    img: HTMLImageElement,
    draft: Record<string, unknown>,
    row: Record<string, unknown>,
    index: number,
  ): void {
    const key = img.dataset.thumbKey ?? "";
    const cached = batchThumbUrls.get(key);
    if (cached) {
      img.src = cached;
      return;
    }
    const rowId = String(row.rowId ?? "");
    const load = (): void => {
      if (batchThumbUrls.has(key) || batchThumbPending.has(key)) return;
      if (row.usable === false) return;
      batchThumbPending.add(key);
      void panel.batchRowPreview(String(draft.draftId ?? ""), rowId, 160).then((bytes) => {
        batchThumbPending.delete(key);
        if (!bytes || typeof Blob === "undefined" || typeof URL.createObjectURL !== "function") return;
        try {
          const url = URL.createObjectURL(new Blob([bytes as BlobPart], { type: "image/png" }));
          batchThumbUrls.set(key, url);
          img.src = url;
        } catch {
          /* 无对象 URL 环境：仅保留状态文本 */
        }
      }).catch(() => {
        batchThumbPending.delete(key);
      });
    };
    if (rowId === selectedBatchRowId) {
      load();
      return;
    }
    if (typeof IntersectionObserver === "function") {
      const observer = new IntersectionObserver((entries) => {
        if (entries.some((entry) => entry.isIntersecting)) {
          observer.disconnect();
          load();
        }
      });
      observer.observe(img);
    } else if (index < 8) {
      load();
    }
  }

  /** 所选行实际版式预览：序号与草稿修订/选中行双重校验，迟到回执不覆盖当前画面。 */
  function scheduleBatchPreview(
    draft: Record<string, unknown>,
    rows: Array<Record<string, unknown>>,
  ): void {
    const img = el("layout-batch-preview") as HTMLImageElement | null;
    if (!img) return;
    const draftId = String(draft.draftId ?? "");
    const revision = Number(draft.revision ?? 0);
    const selected = rows.find((r) => String(r.rowId ?? "") === selectedBatchRowId);
    const rowId = selected ? String(selected.rowId ?? "") : "";
    const seq = ++batchPreviewSeq;
    if (!selected || selected.usable === false) {
      img.hidden = true;
      img.removeAttribute("src");
      return;
    }
    void panel.batchRowPreview(draftId, rowId, 800).then((bytes) => {
      if (seq !== batchPreviewSeq) return;
      const current = batchDraftOf();
      if (!current || String(current.draftId ?? "") !== draftId || Number(current.revision ?? 0) !== revision) return;
      if (selectedBatchRowId !== rowId) return;
      if (!bytes || typeof Blob === "undefined" || typeof URL.createObjectURL !== "function") {
        img.hidden = true;
        return;
      }
      try {
        const url = URL.createObjectURL(new Blob([bytes as BlobPart], { type: "image/png" }));
        if (batchPreviewUrl && typeof URL.revokeObjectURL === "function") URL.revokeObjectURL(batchPreviewUrl);
        batchPreviewUrl = url;
        img.src = url;
        img.hidden = false;
      } catch {
        /* 无对象 URL 环境 */
      }
    }).catch(() => {});
  }

  /** V4-20 任务7 · 生成作品与整批撤回入口：显示实际创建/暂缓行，创建记录可逐次撤回。 */
  function renderBatchCreationControls(
    draft: Record<string, unknown>,
    rows: Array<Record<string, unknown>>,
  ): void {
    const actions = el("layout-batch-actions");
    const draftId = String(draft.draftId ?? "");
    const revision = Number(draft.revision ?? 0);
    const applyConfirmReport = (report: Record<string, unknown> | null, fallback: string): void => {
      if (!report) {
        layoutStatus(panel.lastFail() || fallback);
        renderBatchView();
        return;
      }
      const created = Array.isArray(report.created) ? report.created as Array<Record<string, unknown>> : [];
      const skipped = Array.isArray(report.skipped) ? report.skipped as Array<Record<string, unknown>> : [];
      const skipText = skipped
        .map((item) => `${String(item.rowId ?? "").split(":")?.at(-1) ?? ""}：${reasonText(String(item.reason ?? ""))}`)
        .join("；");
      layoutStatus(
        `已创建 ${created.length} 件作品${report.duplicate === true ? "（丢回执重试已查回原作品）" : ""}${skipped.length ? `；暂缓 ${skipped.length} 行（${skipText}）` : ""}`,
      );
      renderBatchView();
    };
    if (actions) {
      actions.replaceChildren();
      const usable = rows.filter((row) => row.usable !== false && !row.workAssetId
        && !(Array.isArray(draft.excluded) && (draft.excluded as unknown[]).includes(String(row.rowId ?? ""))));
      const generate = document.createElement("button");
      generate.type = "button";
      generate.id = "layout-batch-confirm";
      generate.textContent = "生成作品";
      generate.title = "事务化生成所有可用且纳入的行；无效行暂缓并保留原因";
      registry.add(generate, "click", () => {
        const rowIds = usable.map((row) => String(row.rowId ?? ""));
        void panel.confirmBatchDraft(draftId, revision, rowIds, "套版").then((report) => {
          applyConfirmReport(report, "生成作品失败：草稿已更新，请重新打开后确认");
        });
      });
      actions.appendChild(generate);
      const exportPrecheck = document.createElement("button");
      exportPrecheck.type = "button";
      exportPrecheck.id = "layout-batch-export-precheck";
      exportPrecheck.textContent = "导出整幅…";
      exportPrecheck.title = "预检套版逐行整幅导出：核对实际导出行、编号空位、受阻原因与命名";
      registry.add(exportPrecheck, "click", () => {
        void (async (): Promise<void> => {
          const dir = await pickExportDir();
          if (!dir) {
            const reportEl = el("layout-batch-export-report");
            if (reportEl) reportEl.textContent = "已取消：未选择输出目录";
            return;
          }
          const edge = readIntInput(input("layout-slice-edge"), 1, 16_384, 1600);
          const format = select("layout-export-format")?.value || "png";
          const report = await panel.batchExportPreflight(draftId, dir as string, edge, format, "套版");
          if (!report) {
            const reportEl = el("layout-batch-export-report");
            if (reportEl) reportEl.textContent = panel.lastFail() || "套版预检失败";
            return;
          }
          renderBatchExportReport(report, dir as string, edge, format);
        })();
      });
      actions.appendChild(exportPrecheck);
      const excludedCount = Array.isArray(draft.excluded) ? (draft.excluded as unknown[]).length : 0;
      const hint = document.createElement("span");
      hint.className = "layout-batch-hint";
      hint.textContent = `待生成 ${usable.length} 行${excludedCount ? ` · 排除 ${excludedCount} 行` : ""}`;
      actions.appendChild(hint);
    }
    const host = el("layout-batch-creations");
    if (host) {
      host.replaceChildren();
      const creations = Array.isArray(draft.creations)
        ? draft.creations as Array<Record<string, unknown>> : [];
      for (const creation of creations) {
        const creationId = String(creation.creationId ?? "");
        const mapped = Array.isArray(creation.rows) ? creation.rows as Array<Record<string, unknown>> : [];
        const row = document.createElement("div");
        row.className = "layout-batch-creation";
        row.dataset.creationId = creationId;
        const label = document.createElement("span");
        label.textContent = `创建 ${creationId.slice(-6)} · ${mapped.length} 件`;
        const withdraw = document.createElement("button");
        withdraw.type = "button";
        withdraw.textContent = "撤回本次创建";
        withdraw.title = "只处理排版创建记录，移回可再确认的草稿状态";
        registry.add(withdraw, "click", () => {
          void panel.withdrawBatch(draftId, revision, creationId).then((report) => {
            if (!report) {
              layoutStatus(panel.lastFail() || "撤回失败：草稿已更新，请重新打开");
              return;
            }
            if (report.withdrawn === true) {
              layoutStatus(`已撤回创建 ${creationId.slice(-6)}：已移回可再确认的草稿状态`);
              renderBatchView();
              return;
            }
            const edited = Array.isArray(report.edited) ? report.edited as Array<Record<string, unknown>> : [];
            const names = edited
              .map((work) => `${String(work.displayName ?? "")}（r${Number(work.revision ?? 0)}）`)
              .join("、");
            layoutStatus(`未撤回：${edited.length} 件作品已有独立编辑（${names}），保留整次创建结果，可继续逐件管理`);
            renderBatchView();
          });
        });
        row.append(label, withdraw);
        host.appendChild(row);
      }
    }
  }

  /** V4-20 任务11 · 套版逐行出片预检报告：实际导出行、编号空位与受阻原因。 */
  function renderBatchExportReport(
    report: Record<string, unknown>,
    dir: string,
    edge: number,
    format: string,
  ): void {
    const host = el("layout-batch-export-report");
    if (!host) return;
    host.replaceChildren();
    const title = document.createElement("div");
    title.className = "layout-prop-row";
    title.textContent = `套版整幅导出预检 · ${format === "png" ? "PNG" : "JPEG"} · 长边 ${edge} · 目录 ${dir} · 预检凭证已锁定当前内容与目录身份`;
    host.appendChild(title);
    const rows = Array.isArray(report.rows) ? report.rows as Array<Record<string, unknown>> : [];
    if (rows.length === 0) {
      const empty = document.createElement("div");
      empty.className = "layout-prop-row";
      empty.textContent = "（无行）";
      host.appendChild(empty);
      return;
    }
    for (const row of rows) {
      const line = document.createElement("div");
      line.className = "layout-prop-row layout-preflight-row";
      line.dataset.ordinal = String(row.ordinal ?? 0);
      line.dataset.state = String(row.state ?? "");
      line.dataset.fileName = String(row.fileName ?? "");
      if (row.state === "ready") {
        line.textContent = `  ${Number(row.ordinal ?? 0)}. 就绪 ${Number(row.width ?? 0)}×${Number(row.height ?? 0)} → ${String(row.fileName ?? "")}`;
      } else {
        line.dataset.tone = "warn";
        line.textContent = `  ${Number(row.ordinal ?? 0)}. 受阻（保留编号空位）：${reasonText(String(row.reason ?? ""))}`;
      }
      host.appendChild(line);
    }
    const draftId = String(report.draftId ?? panel.state.batchDraft?.draftId ?? "");
    batchExportPending = { draftId, dir, edge, format, baseName: "套版", report };
    const start = document.createElement("button");
    start.type = "button";
    start.id = "layout-batch-export-start";
    start.textContent = "接纳并出片";
    start.title = "按预检凭证冻结各就绪行的场景并逐行写出整幅成片";
    registry.add(start, "click", () => {
      const pending = batchExportPending;
      if (!pending) return;
      void panel.exportBatch(
        pending.draftId,
        pending.dir,
        pending.edge,
        pending.format,
        pending.baseName,
        pending.report,
      ).then((ticket: Record<string, unknown> | null) => {
        const result = document.createElement("div");
        result.className = "layout-prop-row";
        if (!ticket) {
          const code = panel.lastFail() || "";
          let message = "套版出片失败：依赖或目标在冻结时不可用，请重新预检";
          if (code.includes("content_changed")) message = "作品内容已变化：请重新预检后确认";
          else if (code.includes("dir_changed")) message = "输出目录身份已变化：请重新预检后确认";
          else if (code.includes("file_conflict")) message = "预检后出现同名文件：已保留原文件，请重新预检获取新文件名后确认";
          else if (code.includes("preflight_stale")) message = "预检已过期：请重新预检后确认";
          result.dataset.tone = "warn";
          result.textContent = message;
          layoutStatus(message);
        } else {
          const createdRows = Array.isArray(ticket.rows) ? ticket.rows as Array<Record<string, unknown>> : [];
          const published = createdRows.filter((item) => item.state === "published").length;
          const failed = createdRows.filter((item) => item.state !== "published");
          result.textContent = failed.length === 0
            ? `套版成片已写出：${published}/${createdRows.length} 行 → ${String(ticket.targetDir ?? pending.dir)}`
            : `套版出片部分完成：${published}/${createdRows.length} 行已写出；${failed.length} 行受阻（${String(failed[0]?.reason ?? failed[0]?.state ?? "")}），可在“排版出片任务”中核对并续跑`;
          result.dataset.tone = failed.length === 0 ? "ok" : "warn";
          layoutStatus(result.textContent);
        }
        host.appendChild(result);
        renderTickets();
      });
    });
    host.appendChild(start);
  }

  function renderBatchRowProps(
    draft: Record<string, unknown>,
    rows: Array<Record<string, unknown>>,
  ): void {
    const host = el("layout-batch-row-props");
    if (!host) return;
    host.replaceChildren();
    const row = rows.find((r) => String(r.rowId ?? "") === selectedBatchRowId);
    if (!row) {
      const empty = document.createElement("div");
      empty.className = "layout-prop-row";
      empty.textContent = "（无行）";
      host.appendChild(empty);
      return;
    }
    const draftId = String(draft.draftId ?? "");
    const revision = Number(draft.revision ?? 0);
    const rowId = String(row.rowId ?? "");
    const excluded = Array.isArray(draft.excluded) && (draft.excluded as unknown[]).includes(rowId);
    const propRow = (text: string, tone = ""): void => {
      const div = document.createElement("div");
      div.className = "layout-prop-row";
      if (tone) div.dataset.tone = tone;
      div.textContent = text;
      host.appendChild(div);
    };
    propRow(`文件：${String(row.displayName ?? "未命名")}`);
    propRow(`修法：${String(row.variantId ?? "").slice(-8) || "原片"} · r${Number(row.revision ?? 0)}`);
    propRow(
      `状态：${excluded ? "已排除（可恢复）" : row.usable === false ? `不可用：${reasonText(String(row.reason ?? ""))}` : "可用"}`,
      excluded || row.usable === false ? "warn" : "ok",
    );
    propRow(`取景：${framingSummary(row)}`);
    const workId = String(row.workAssetId ?? "");
    if (workId) {
      propRow(`已生成作品：${workId}`);
    }
    const overrides = Array.isArray(row.captionOverrides)
      ? row.captionOverrides as Array<[string, string]> : [];
    if (overrides.length > 0) {
      propRow(`题签覆盖：${overrides.map(([kind, text]) => `${kind}=${text || "（留空）"}`).join("、")}`);
    }
    const applyEdit = (edit: Record<string, unknown>, okText: string): void => {
      void panel.editBatchRow(draftId, revision, rowId, edit).then((saved) => {
        if (!saved) {
          layoutStatus("单行设置未保存：草稿已更新，请重新打开");
          return;
        }
        layoutStatus(okText);
        renderBatchView();
      });
    };
    const fieldInput = (label: string, value: string, cls = "layout-prop-num"): HTMLInputElement => {
      const wrap = document.createElement("label");
      wrap.className = "layout-prop-field";
      const span = document.createElement("span");
      span.textContent = label;
      const input = document.createElement("input");
      input.className = cls;
      input.value = value;
      wrap.append(span, input);
      host.appendChild(wrap);
      return input;
    };
    const selectInput = (
      label: string,
      options: ReadonlyArray<readonly [string, string]>,
      value: string,
    ): HTMLSelectElement => {
      const wrap = document.createElement("label");
      wrap.className = "layout-prop-field";
      const span = document.createElement("span");
      span.textContent = label;
      const sel = document.createElement("select");
      for (const [optValue, optText] of options) {
        const option = document.createElement("option");
        option.value = optValue;
        option.textContent = optText;
        sel.appendChild(option);
      }
      sel.value = value;
      wrap.append(span, sel);
      host.appendChild(wrap);
      return sel;
    };
    const actionButton = (text: string, onClick: () => void): void => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "layout-prop-apply";
      button.textContent = text;
      registry.add(button, "click", onClick);
      host.appendChild(button);
    };
    if (workId) {
      actionButton("打开作品", () => {
        void panel.open(workId).then((opened: unknown) => {
          if (opened) {
            selectedBatchRowId = null;
            clearBatchMedia();
    closeTemplateDialog();
            renderCurrent();
            layoutStatus("已打开该行生成的独立作品");
          }
        });
      });
    } else if (row.usable !== false && !excluded) {
      actionButton("仅生成该行", () => {
        void panel.confirmBatchDraft(draftId, revision, [rowId], "套版").then((report) => {
          if (!report) {
            layoutStatus(panel.lastFail() || "生成作品失败：草稿已更新或无可用行");
            return;
          }
          const created = Array.isArray(report.created) ? report.created as Array<Record<string, unknown>> : [];
          const skipped = Array.isArray(report.skipped) ? report.skipped as Array<Record<string, unknown>> : [];
          layoutStatus(
            created.length > 0
              ? `已生成 ${created.length} 件作品${report.duplicate === true ? "（查回原作品）" : ""}${skipped.length ? `，暂缓 ${skipped.length} 行` : ""}`
              : `该行暂缓：${skipped[0]?.reason ? reasonText(String(skipped[0].reason)) : "不可生成"}`,
          );
          renderBatchView();
        });
      });
    }
    // 单行取景微调（默认沿用模板取景数值）。
    const currentFraming = (row.framing ?? {
      fit: "Fill", scale_percent: 100, center_x_permille: 500, center_y_permille: 500,
    }) as Record<string, unknown>;
    const fitSel = selectInput("取景方式", [["Fill", "填充"], ["Adapt", "适应"]], String(currentFraming.fit ?? "Fill"));
    const scaleIn = fieldInput("缩放%", String(currentFraming.scale_percent ?? 100));
    const cxIn = fieldInput("中心 X", String(currentFraming.center_x_permille ?? 500));
    const cyIn = fieldInput("中心 Y", String(currentFraming.center_y_permille ?? 500));
    actionButton("应用该行取景", () => {
      applyEdit({
        framing: {
          fit: ["Fill", "Adapt"].includes(fitSel.value) ? fitSel.value : "Fill",
          scale_percent: readIntInput(scaleIn, 1, 800, 100),
          center_x_permille: readCenterEndpoint(cxIn),
          center_y_permille: readCenterEndpoint(cyIn),
        },
      }, "该行取景已保存（其他行不受影响）");
    });
    if (row.framing) {
      actionButton("恢复模板取景", () => applyEdit({ clearFraming: true }, "已恢复模板默认取景"));
    }
    // 单行题签调整：字段覆盖（含留空）与清除。
    const kindOptions: ReadonlyArray<readonly [string, string]> = [
      ["camera", "机身"], ["lens", "镜头"], ["focal", "焦距"], ["aperture", "光圈"],
      ["shutter", "快门"], ["iso", "感光度"], ["date", "日期"],
    ];
    const kindSel = selectInput("题签字段", kindOptions, "iso");
    const textIn = fieldInput("覆盖文本", "", "layout-prop-text");
    actionButton("应用题签覆盖", () => applyEdit(
      { captionOverride: { kind: kindSel.value, text: textIn.value } },
      "该行题签覆盖已保存",
    ));
    actionButton("清除该字段覆盖", () => applyEdit(
      { clearCaptionKind: kindSel.value },
      "已清除该字段的手动覆盖",
    ));
    // 排除 / 恢复（保留当行原有设置）。
    actionButton(excluded ? "恢复该行" : "排除该行", () => applyEdit(
      { excluded: !excluded },
      excluded ? "已恢复该行（保留原设置）" : "已排除该行（保留原设置）",
    ));
    // 来源处理：重试 / 重连原片。
    actionButton("重试来源", () => {
      void panel.retryBatchRow(draftId, revision, rowId).then((saved) => {
        if (!saved) {
          layoutStatus("重试失败：草稿已更新，请重新打开");
          return;
        }
        const updated = batchRowsOf(saved).find((r) => String(r.rowId ?? "") === rowId);
        layoutStatus(
          updated?.usable === false
            ? `来源仍不可用：${reasonText(String(updated.reason ?? ""))}`
            : "来源已核验，可继续预览或确认",
        );
        renderBatchView();
      });
    });
    if (row.usable === false) {
      actionButton("重连原片…", () => {
        void pickSourceFile().then((path) => {
          if (!path) return;
          void panel.relinkBatchRow(draftId, revision, rowId, path).then((saved) => {
            if (!saved) {
              layoutStatus("重连失败：文件字节与行内容身份不一致");
              return;
            }
            layoutStatus("已重连原片并重新解析该行");
            renderBatchView();
          });
        });
      });
    }
  }

  // V4-20 任务8 · 跨格主体蒙版候选与显式采用。
  function clearForegroundPicker(): void {
    fgCandidateSeq += 1;
    fgPicker = null;
  }

  function currentFrameNode(frameId: number): LayoutNodeLike | null {
    const doc = panel.state.document;
    if (!doc) return null;
    return findNodeById(doc.root as LayoutNodeLike, frameId);
  }

  /** 选中框仍绑定同一照片修法、作品未换且修订未变；否则旧候选与迟到回执作废。 */
  function foregroundStillCurrent(
    assetId: string,
    revision: number,
    frameId: number,
    bindingKey: string,
  ): boolean {
    if (panel.state.assetId !== assetId || panel.state.revision !== revision) return false;
    if (selectedFrame !== frameId) return false;
    const binding = nodeKindFrame(currentFrameNode(frameId))?.Frame?.binding ?? null;
    return binding !== null && JSON.stringify(binding) === bindingKey;
  }

  /** 打开蒙版候选：按选中框绑定的确切照片修法列出并回显覆盖与初始位置。 */
  function openForegroundPicker(): void {
    const note = el("layout-grid-note");
    if (selectedFrame === null) {
      if (note) note.textContent = "先在画布选中一个已绑定照片的画框";
      return;
    }
    const assetBefore = panel.state.assetId;
    const revisionBefore = panel.state.revision;
    const frameBefore = selectedFrame;
    const frame = currentFrameNode(frameBefore);
    const binding = nodeKindFrame(frame)?.Frame?.binding ?? null;
    if (!assetBefore || !binding) {
      if (note) note.textContent = "选中画框还没有绑定照片";
      return;
    }
    const bindingKey = JSON.stringify(binding);
    const seq = ++fgCandidateSeq;
    fgPicker = null;
    renderForegroundPicker();
    void panel.foregroundCandidates(frameBefore).then((response) => {
      if (seq !== fgCandidateSeq) return;
      const stale = !foregroundStillCurrent(assetBefore, revisionBefore, frameBefore, bindingKey);
      if (stale) {
        if (note) note.textContent = "画框或作品已变化，请重新选择蒙版";
        return;
      }
      if (!response || typeof response !== "object") {
        if (note) note.textContent = "读取蒙版候选失败，请稍后重试";
        return;
      }
      if (
        String(response.assetId ?? "") !== assetBefore
        || Number(response.revision ?? -1) !== revisionBefore
        || Number(response.frameId ?? -1) !== frameBefore
      ) {
        if (note) note.textContent = "候选已过期（作品或画框已更新），请重新选择蒙版";
        return;
      }
      const candidates = Array.isArray(response.candidates)
        ? response.candidates as Array<Record<string, unknown>>
        : [];
      fgPicker = {
        assetId: assetBefore,
        revision: revisionBefore,
        frameId: frameBefore,
        bindingKey,
        note: String(response.note ?? ""),
        candidates,
      };
      renderForegroundPicker();
      if (note) {
        note.textContent = candidates.length === 0
          ? (String(response.note || "") || "来源照片暂无可用主体覆盖或手绘蒙版：请回「局部」画选区后再添加")
          : `可选蒙版 ${candidates.length} 个：查看覆盖预览与初始位置后点「采用」`;
      }
    }).catch(() => {
      if (seq !== fgCandidateSeq) return;
      if (note) note.textContent = "读取蒙版候选失败，请稍后重试";
    });
  }

  /** 渲染候选清单：覆盖预览、裁后包围盒与初始位置；只有点「采用」才写作品。 */
  function renderForegroundPicker(): void {
    const picker = el("layout-fg-picker");
    const host = el("layout-fg-candidates");
    const noteEl = el("layout-fg-note");
    if (!picker || !host) return;
    if (!fgPicker) {
      picker.hidden = true;
      host.replaceChildren();
      return;
    }
    picker.hidden = false;
    if (noteEl) noteEl.textContent = fgPicker.note || "确认覆盖与初始位置后再采用；取消不改动作品";
    host.replaceChildren();
    fgPicker.candidates.forEach((candidate, index) => {
      const objectId = String(candidate.objectId ?? "");
      const kind = String(candidate.kind ?? "subject");
      const card = document.createElement("div");
      card.className = "layout-fg-candidate";
      card.setAttribute("role", "listitem");
      card.dataset.index = String(index);
      card.dataset.objectId = objectId;
      const title = document.createElement("strong");
      title.className = "layout-fg-candidate-name";
      title.textContent = String(candidate.name ?? (kind === "brush" ? "手绘蒙版" : "主体覆盖"));
      const preview = document.createElement("canvas");
      preview.className = "layout-fg-coverage";
      preview.width = Number(candidate.previewWidth ?? 1);
      preview.height = Number(candidate.previewHeight ?? 1);
      drawCoveragePreview(preview, candidate);
      const bbox = candidate.coverageBbox as Record<string, unknown> | null | undefined;
      const placement = (candidate.initialPlacement ?? {}) as Record<string, unknown>;
      const meta = document.createElement("div");
      meta.className = "layout-fg-candidate-meta";
      meta.textContent = [
        `裁后坐标 ${Number(candidate.gridWidth ?? 0)} × ${Number(candidate.gridHeight ?? 0)}`,
        `覆盖 ${(Number(candidate.coveragePermille ?? 0) / 10).toFixed(1)}%`,
        bbox
          ? `范围 (${Number(bbox.x ?? 0)}, ${Number(bbox.y ?? 0)}) ${Number(bbox.width ?? 0)} × ${Number(bbox.height ?? 0)}`
          : "无有效覆盖像素",
      ].join(" · ");
      const placementEl = document.createElement("div");
      placementEl.className = "layout-fg-candidate-placement";
      placementEl.textContent = `初始位置 (${Number(placement.x ?? 0)}, ${Number(placement.y ?? 0)}) ${Number(placement.width ?? 0)} × ${Number(placement.height ?? 0)} · 跟随来源框取景与内留白`;
      const noteLine = document.createElement("div");
      noteLine.className = "layout-fg-candidate-note";
      noteLine.textContent = String(candidate.note ?? "");
      const adopt = document.createElement("button");
      adopt.type = "button";
      adopt.className = "layout-fg-adopt";
      adopt.textContent = "采用";
      adopt.title = "按当前来源修法与确认覆盖新增独立跨格主体（一步确认）";
      registry.add(adopt, "click", () => {
        adoptForegroundCandidate(index);
      });
      card.append(title, preview, meta, placementEl, noteLine, adopt);
      host.appendChild(card);
    });
  }

  /** 有 2D 上下文时画覆盖预览；无真实画布环境只保留文字信息。 */
  function drawCoveragePreview(canvas: HTMLElement, candidate: Record<string, unknown>): void {
    const preview = Array.isArray(candidate.preview) ? candidate.preview as number[] : [];
    if (preview.length === 0) return;
    const ctx = (canvas as HTMLCanvasElement).getContext?.("2d");
    if (!ctx || typeof ctx.createImageData !== "function") return;
    const w = Number(candidate.previewWidth ?? 1);
    const h = Number(candidate.previewHeight ?? 1);
    if (w <= 0 || h <= 0 || preview.length < w * h) return;
    try {
      const image = ctx.createImageData(w, h);
      for (let i = 0; i < w * h; i += 1) {
        const alpha = Math.max(0, Math.min(255, Number(preview[i] ?? 0)));
        image.data[i * 4] = 255;
        image.data[i * 4 + 1] = 255;
        image.data[i * 4 + 2] = 255;
        image.data[i * 4 + 3] = alpha;
      }
      ctx.putImageData(image, 0, 0);
    } catch {
      /* 桩环境：仅保留文字信息 */
    }
  }

  /** 采用所选候选：再核对作品/画框/绑定未变，带候选取得时的修订提交。 */
  function adoptForegroundCandidate(index: number): void {
    const note = el("layout-grid-note");
    const picker = fgPicker;
    if (!picker) return;
    if (!foregroundStillCurrent(picker.assetId, picker.revision, picker.frameId, picker.bindingKey)) {
      clearForegroundPicker();
      renderForegroundPicker();
      if (note) note.textContent = "画框或作品已变化，请重新选择蒙版";
      return;
    }
    const candidate = picker.candidates[index];
    const binding = nodeKindFrame(currentFrameNode(picker.frameId))?.Frame?.binding ?? null;
    if (!candidate || !binding) {
      clearForegroundPicker();
      renderForegroundPicker();
      if (note) note.textContent = "候选或来源绑定已失效，请重新选择蒙版";
      return;
    }
    const mask = {
      object_id: String(candidate.objectId ?? ""),
      content_id: String(candidate.contentId ?? ""),
      enabled: true,
      inset: Number(candidate.inset ?? 0),
      feather: Number(candidate.feather ?? 0),
    };
    const { assetId, revision, frameId } = picker;
    clearForegroundPicker();
    renderForegroundPicker();
    void panel.adoptForeground(frameId, binding, mask, null, undefined, revision).then((receipt: unknown) => {
      if (!receipt) {
        const message = panel.lastFail() || "添加失败：来源、蒙版或修订已变化，请重新选择覆盖";
        if (note) note.textContent = message;
        layoutStatus(message);
        if (panel.state.assetId === assetId && panel.state.revision !== revision) renderCurrent();
        return;
      }
      if (note) note.textContent = "已添加跨格主体";
      layoutStatus("已添加跨格主体");
      renderCurrent();
    });
  }

  function renderLists(): void {
    const works = panel.listCache().work as Array<Record<string, unknown>>;
    // 同名同时间的作品补可区分标识：短资产 ID 尾号。
    const duplicateKeys = new Map<string, number>();
    for (const entry of works) {
      const key = `${entry.displayName ?? ""}|${entry.updatedAt ?? 0}`;
      duplicateKeys.set(key, (duplicateKeys.get(key) ?? 0) + 1);
    }
    const build = (list: HTMLElement | null, kind: "work" | "template"): void => {
      if (!list) return;
      list.replaceChildren();
      for (const entry of panel.listCache()[kind] as Array<Record<string, unknown>>) {
        const btn = document.createElement("button");
        btn.type = "button";
        btn.setAttribute("role", "listitem");
        btn.className = "layout-work-row";
        btn.dataset.assetId = String(entry.assetId ?? "");
        const head = document.createElement("span");
        head.className = "layout-work-name";
        head.textContent = (entry.displayName as string | undefined) || (entry.assetId as string);
        const meta = document.createElement("span");
        meta.className = "layout-work-meta";
        const size = (entry.canvasWidth as number ?? 0) > 0
          ? `${entry.canvasWidth} × ${entry.canvasHeight}`
          : null;
        const time = (entry.updatedAt as number ?? 0) > 0
          ? formatTime(entry.updatedAt as number)
          : null;
        const dupKey = `${entry.displayName ?? ""}|${entry.updatedAt ?? 0}`;
        const dupMark = (duplicateKeys.get(dupKey) ?? 0) > 1
          ? ` #${String(entry.assetId).slice(-4)}`
          : "";
        meta.textContent = [size, time ? `r${entry.revision ?? 0} · ${time}` : null].filter(Boolean).join(" · ") + dupMark;
        btn.append(head, meta);
        registry.add(btn, "click", () => {
          if (kind === "template") {
            const name = `套用 ${entry.displayName || "模板"}`;
            const revision = Number(entry.revision ?? 0);
            void panel.createFromTemplate(entry.assetId as string, name, revision).then((doc: unknown) => {
              if (doc) {
                layoutStatus(`已从模板新建「${name}」`);
                renderCurrent();
              } else {
                layoutStatus("模板已更新或不可用，已刷新列表，请重新确认");
                void panel.refreshList("template").then(renderLists);
              }
            });
          } else {
            void panel.open(entry.assetId as string).then((doc: unknown) => {
              if (doc) renderCurrent();
            });
          }
        });
        list.appendChild(btn);
      }
    };
    build(el("layout-work-list"), "work");
    build(el("layout-template-list"), "template");
    renderPersonalTemplates();
    renderBatchControls();
  }

  /** V4-20 任务5 · 套版模板选择与已保存草稿列表（单框模板逐张套版入口）。 */
  function renderBatchControls(): void {
    const sel = el("layout-batch-template") as HTMLSelectElement | null;
    if (sel) {
      const templates = panel.listCache().template as Array<Record<string, unknown>>;
      const previous = sel.value;
      sel.replaceChildren();
      for (const entry of templates) {
        const option = document.createElement("option");
        option.value = String(entry.assetId ?? "");
        option.textContent = `${String(entry.displayName ?? "模板")} · r${Number(entry.revision ?? 0)}`;
        sel.appendChild(option);
      }
      if (templates.some((t) => String(t.assetId ?? "") === previous)) sel.value = previous;
    }
    const host = el("layout-batch-list");
    if (!host) return;
    host.replaceChildren();
    void panel.listBatchDrafts().then((drafts) => {
      if (!host.isConnected) return;
      host.replaceChildren();
      if (drafts.length === 0) {
        const empty = document.createElement("div");
        empty.textContent = "（无）选好单框模板后从选片范围或组图交接逐张套版";
        host.appendChild(empty);
        return;
      }
      for (const draft of drafts) {
        const rows = Array.isArray(draft.rows) ? draft.rows as Array<Record<string, unknown>> : [];
        const unusable = rows.filter((r) => r.usable === false).length;
        const excluded = Array.isArray(draft.excluded) ? (draft.excluded as unknown[]).length : 0;
        const btn = document.createElement("button");
        btn.type = "button";
        btn.setAttribute("role", "listitem");
        btn.className = "layout-work-row";
        btn.dataset.draftId = String(draft.draftId ?? "");
        const name = document.createElement("span");
        name.className = "layout-work-name";
        name.textContent = `套版草稿 ${String(draft.draftId ?? "").slice(-6)}`;
        const meta = document.createElement("span");
        meta.className = "layout-work-meta";
        meta.textContent = `${rows.length} 行${unusable ? ` · ${unusable} 行不可用` : ""}${excluded ? ` · 排除 ${excluded}` : ""} · r${Number(draft.revision ?? 0)}`;
        btn.append(name, meta);
        registry.add(btn, "click", () => {
          void panel.openBatchDraft(String(draft.draftId ?? "")).then((opened) => {
            if (!opened) {
              layoutStatus("打开套版草稿失败");
              return;
            }
            layoutStatus(`已打开套版草稿：${rows.length} 行（${String(opened.scope ?? "")}）`);
            selectedBatchRowId = null;
            clearBatchMedia();
            renderCurrent();
            renderBatchControls();
          });
        });
        host.appendChild(btn);
      }
    });
  }

  function formatTime(seconds: number): string {
    try {
      return new Date(seconds * 1000).toLocaleString([], {
        month: "numeric",
        day: "numeric",
        hour: "2-digit",
        minute: "2-digit",
      });
    } catch {
      return "";
    }
  }

  /** 刷新列表并渲染（打开工作区与新建后调用）。 */
  function refreshLists(): void {
    void panel.refreshList("work").then(renderLists);
    void panel.refreshList("template").then(renderLists);
  }

  /** 打开排版工作区：登记键盘作用域并刷新列表（重复打开不叠加键盘监听）。 */
  function open(): void {
    const panelEl = el("layout-panel");
    if (!panelEl) return;
    if (!isActive()) registry.add(win, "keydown", handleKeydown);
    panelEl.hidden = false;
    document.body.dataset.layout = "1";
    el("ws-layout")?.setAttribute("aria-pressed", "true");
    renderCurrent();
    syncBringSet();
    refreshLists();
  }

  /** 关闭排版工作区：移除键盘监听，交接按取消归还，焦点回到修图。 */
  function close(): void {
    const panelEl = el("layout-panel");
    if (!panelEl || !isActive()) return;
    clearHandoff(handoff);
    syncBringSet();
    clearInspectImage();
    stage?.dispose();
    stage = null;
    if (sceneTimer !== null) {
      win.clearTimeout(sceneTimer);
      sceneTimer = null;
    }
    sceneSeq += 1;
    panelEl.hidden = true;
    delete document.body.dataset.layout;
    el("ws-layout")?.setAttribute("aria-pressed", "false");
    registry.remove(win, "keydown");
    el("ws-edit")?.focus();
  }

  /** 全量释放：监听、画布、对象 URL 与交接（实例销毁时）。 */
  function dispose(): void {
    clearHandoff(handoff);
    syncBringSet();
    clearInspectImage();
    stage?.dispose();
    stage = null;
    if (viewSaveTimer !== null) {
      win.clearTimeout(viewSaveTimer);
      viewSaveTimer = null;
    }
    if (sceneTimer !== null) {
      win.clearTimeout(sceneTimer);
      sceneTimer = null;
    }
    sceneSeq += 1;
    if (sceneUrl) {
      URL.revokeObjectURL(sceneUrl);
      sceneUrl = null;
    }
    for (const url of templateThumbs.values()) {
      if (typeof URL.revokeObjectURL === "function") URL.revokeObjectURL(url);
    }
    templateThumbs.clear();
    templateThumbPending.clear();
    clearBatchMedia();
    sceneKey = "";
    registry.dispose();
  }

  /** 组图→排版交接：登记待带入组图并打开工作区。 */
  function openForSet(context: LayoutHandoff): void {
    setHandoff(handoff, context);
    open();
    layoutStatus("新建或打开目标作品后，点击「带入组图…」核对全组清单");
  }

  /** 组图交接目标（无作品返回 null）。 */
  function currentTarget(): LayoutTarget | null {
    const s = panel.state;
    return s.assetId && s.revision
      ? { assetId: s.assetId, revision: s.revision, name: s.displayName }
      : null;
  }

  /** 组图侧清理交接：只丢弃登记，不触发取消归还（归还由组图自身管理）。 */
  function dropHandoff(): void {
    takeHandoff(handoff);
    syncBringSet();
  }

  /** 首页「新建排版」：打开工作区并新建空白作品。 */
  function createBlankFromHome(width: number, height: number, name: string): void {
    open();
    void panel.createBlank(width, height, name).then((doc: unknown) => {
      if (doc) {
        renderCurrent();
        void panel.refreshList("work").then(renderLists);
      }
    });
  }

  /** 最近作品入口：按作品 ID 打开、渲染并返回用于最近工作记录的摘要。 */
  function openWork(assetId: string): Promise<{ name?: string } | null> {
    return panel.open(assetId).then((doc: unknown) => {
      if (!doc) return null;
      open();
      renderCurrent();
      void panel.refreshList("work").then(renderLists);
      return { name: panel.state.displayName, assetId: panel.state.assetId };
    });
  }

  /** 绑定全部按钮与画布手势（实例生命周期内只调一次）。 */
  function wire(): void {
    registry.add(el("layout-close"), "click", () => close());
    // 窄窗侧区开关：收起后画布独占中央；附属列表在自身区域内滚动。
    for (const [toggleId, asideId] of [["layout-works-toggle", "layout-works"], ["layout-props-toggle", "layout-props"]] as const) {
      registry.add(el(toggleId), "click", () => {
        const toggle = el(toggleId);
        const aside = el(asideId);
        if (!toggle || !aside) return;
        const hide = aside.hidden !== true;
        aside.hidden = hide;
        toggle.setAttribute("aria-pressed", hide ? "false" : "true");
      });
    }
    registry.add(el("layout-new"), "click", () => {
      const width = readIntInput(input("layout-width"), 1, 16_384, 1920);
      const height = readIntInput(input("layout-height"), 1, 16_384, 1080);
      void panel.createBlank(width, height, `排版 ${new Date().toLocaleDateString()}`).then((doc: unknown) => {
        if (doc) {
          renderCurrent();
          layoutStatus(`已新建 ${width}×${height} 画布`);
          void panel.refreshList("work").then(renderLists);
        }
      });
    });
    registry.add(el("layout-open"), "click", () => {
      const first = (panel.listCache().work as Array<Record<string, unknown>>)[0];
      if (first) void panel.open(first.assetId as string).then((doc: unknown) => { if (doc) renderCurrent(); });
      else layoutStatus("还没有排版作品，请先新建空白");
    });
    registry.add(el("layout-add-frame"), "click", () => {
      void panel.addFrame().then((ok: boolean) => {
        if (ok) {
          const nodes = (panel.state.document?.root?.children ?? []) as LayoutNodeLike[];
          selectionAsset = panel.state.assetId;
          selectedFrame = nodeIdOf(nodes[nodes.length - 1] ?? null);
          renderCurrent();
        } else layoutStatus("先新建或打开一件作品");
      });
    });
    registry.add(el("layout-bring"), "click", () => {
      void panel.bringFromCuration().then((ok: boolean) => {
        if (ok) renderCurrent();
        // V4-19 走查诊断：优先透传面板记录的真实原因，不再被泛化文案覆盖。
        else layoutStatus(panel.lastFail() || "带入失败：确认已打开选片范围且照片已验源");
      });
    });
    const bringSet = el("layout-bring-set");
    if (bringSet) {
      registry.add(bringSet, "click", () => {
        const pending = takeHandoff(handoff);
        if (!pending) return;
        const target = currentTarget();
        if (!target) {
          setHandoff(handoff, pending);
          syncBringSet();
          layoutStatus("先在排版中新建或打开一件作品，再带入组图");
          return;
        }
        syncBringSet();
        // 核对清单在组图对话框内完成：先收起排版工作区，避免双层模态遮挡与焦点竞争。
        close();
        pending.onReady?.(target);
      });
    }
    registry.add(el("layout-add-text"), "click", () => {
      const text = input("layout-text-input")?.value || "文字";
      const fontFamily = input("layout-text-font")?.value || "system";
      const fontSize = readIntInput(input("layout-text-size"), 1, 4_096, 24);
      const note = el("layout-font-note");
      void panel.addTextLayer({
        text,
        fontFamily,
        fontSize,
        x: 40,
        y: 40,
        width: 640,
        height: 80,
      }).then((result: { ok?: boolean; layout?: Record<string, unknown> } | null) => {
        if (!result) {
          if (note) note.textContent = "字形装配器未就绪：请先运行 npm run glyphs";
          return;
        }
        if (result.ok === false) {
          if (note) note.textContent = `缺字 ${result.layout?.missingGlyphs ?? 0} 个，请更换字体或检查回退`;
          return;
        }
        const fontsUsed = result.layout?.fontsUsed as string[] | undefined;
        if (note) {
          note.textContent = fontsUsed?.length ? `使用字体：${fontsUsed.join("、")}` : "文字已加入";
        }
        renderCurrent();
      });
    });
    registry.add(el("layout-add-caption"), "click", () => {
      const s = panel.state;
      const doc = s.document;
      if (!s.assetId || !doc) {
        layoutStatus("先新建或打开作品，再加入画框");
        return;
      }
      const root = (doc.root ?? null) as LayoutNodeLike | null;
      const selectedNode = selectedFrame !== null ? findNodeById(root, selectedFrame) : null;
      const fromSelected = nodeKindFrame(selectedNode) !== null;
      const frameId = fromSelected ? selectedFrame : firstFrameNodeId(root);
      if (frameId === null) {
        layoutStatus("先加入或选中一个画框，再添加题签");
        return;
      }
      const cw = doc.canvasWidth ?? doc.canvas_width ?? 1920;
      const ch = doc.canvasHeight ?? doc.canvas_height ?? 1080;
      const width = Math.min(480, Math.max(160, Math.round(cw * 0.4)));
      const height = 72;
      const transform = { x: 40, y: Math.max(20, ch - height - 40), width, height };
      void panel.addCaption(frameId, transform).then((nodeId: number | null) => {
        if (nodeId !== null) {
          selectedFrame = nodeId;
          layoutStatus(`已从框 ${frameId} 添加题签 ${nodeId}（可改字段与样式）`);
          renderCurrent();
        } else {
          layoutStatus("添加题签失败：先选中一个画框");
        }
      });
    });
    registry.add(el("layout-batch-close"), "click", () => {
      panel.state.batchDraft = null;
      selectedBatchRowId = null;
      clearBatchMedia();
      const reportEl = el("layout-batch-export-report");
      if (reportEl) reportEl.replaceChildren();
      batchExportPending = null;
      renderCurrent();
      layoutStatus("已关闭套版草稿视图");
    });
    registry.add(el("layout-batch-create"), "click", () => {
      const templates = panel.listCache().template as Array<Record<string, unknown>>;
      const templateId = select("layout-batch-template")?.value || "";
      const entry = templates.find((t) => String(t.assetId ?? "") === templateId);
      if (!entry) {
        layoutStatus("先另存一个单框个人模板，再逐张套版");
        return;
      }
      const revision = Number(entry.revision ?? 0);
      const pending = Array.isArray(panel.state.document?.pending)
        ? (panel.state.document?.pending as unknown[]) : [];
      const source = pending.length > 0 ? "pending" : "curation";
      void panel.createBatchDraft(templateId, revision, { source }).then((draft) => {
        if (!draft) {
          layoutStatus(panel.lastFail() || "套版草稿创建失败：模板须为单框且框架已清理照片引用");
          return;
        }
        const rows = Array.isArray(draft.rows) ? draft.rows as Array<Record<string, unknown>> : [];
        const unusable = rows.filter((r) => r.usable === false).length;
        layoutStatus(`已保存套版草稿：${rows.length} 行${unusable ? `（${unusable} 行不可用，原因已保留）` : ""}`);
        renderBatchControls();
      });
    });
    registry.add(el("layout-add-badge"), "click", () => {
      const s = panel.state;
      if (!s.assetId || !s.document) {
        layoutStatus("先新建或打开作品，再导入本机标识");
        return;
      }
      const assetId = s.assetId;
      const revision = s.revision;
      void pickBadgeFile().then((path) => {
        if (!path) return;
        if (panel.state.assetId !== assetId || panel.state.revision !== revision) {
          layoutStatus("作品已变化，请重新导入标识");
          return;
        }
        const doc = panel.state.document;
        const cw = doc?.canvasWidth ?? doc?.canvas_width ?? 1920;
        const ch = doc?.canvasHeight ?? doc?.canvas_height ?? 1080;
        const width = 240;
        const height = 80;
        const transform = {
          x: Math.round((cw - width) / 2),
          y: Math.round((ch - height) / 2),
          width,
          height,
        };
        void panel.importBadge(path, transform).then((nodeId: number | null) => {
          if (nodeId !== null) {
            selectedFrame = nodeId;
            layoutStatus(`已导入本机标识 ${nodeId}（受管素材，可调整位置与层序）`);
            renderCurrent();
          } else {
            layoutStatus("导入标识失败：文件不可读或不受支持的图片");
          }
        });
      });
    });
    registry.add(el("layout-save-template"), "click", () => {
      const s = panel.state;
      if (!s.assetId || !s.document) {
        layoutStatus("先打开作品再另存模板");
        return;
      }
      const assetId = s.assetId;
      const revision = s.revision;
      const doc = s.document as Record<string, unknown>;
      const textNodes: number[] = [];
      const badgeNodes: number[] = [];
      const captionOverrides: Array<{ nodeId: number; index: number; label: string }> = [];
      const walk = (node: LayoutNodeLike): void => {
        // serde 单元变体（如 "Root"）反序列化为字符串，判别前先排除非对象；
        // 根节点无 kind，仍须继续遍历子节点。
        const rawKind = node.kind;
        if (rawKind && typeof rawKind === "object") {
          const kind = rawKind as Record<string, unknown>;
          const nodeId = nodeIdOf(node);
          if ("Text" in kind && nodeId !== null) textNodes.push(nodeId);
          if ("Badge" in kind && nodeId !== null) badgeNodes.push(nodeId);
          if ("Caption" in kind && nodeId !== null) {
            const caption = (kind.Caption ?? {}) as Record<string, unknown>;
            (caption.fields as Array<Record<string, unknown>> | undefined)?.forEach((field, index) => {
              if (typeof field.value === "object" && field.value !== null && "Manual" in (field.value as Record<string, unknown>)) {
                captionOverrides.push({ nodeId, index, label: String(CAPTION_KIND_LABELS.get(String(field.kind ?? "")) ?? field.kind ?? "字段") });
              }
            });
          }
        }
        for (const child of node.children ?? []) walk(child);
      };
      walk(doc.root as LayoutNodeLike);
      void panel.previewTemplate().then((preview: Record<string, unknown> | null) => {
        if (panel.state.assetId !== assetId || panel.state.revision !== revision) return;
        if (!preview) {
          layoutStatus("模板清理预览失败：作品或目标模板已变化，请重试");
          return;
        }
        templateDialog = {
          assetId,
          revision,
          preview,
          textNodes,
          badgeNodes,
          captionOverrides,
          keepNodes: new Set<number>(),
          keepBadgeNodes: new Set<number>(),
          keepOverrides: new Set<string>(),
        };
        renderTemplateDialog();
      });
    });
    registry.add(el("layout-tpl-cancel"), "click", () => {
      closeTemplateDialog();
      layoutStatus("已取消另存模板：作品未改动");
    });
    registry.add(el("layout-tpl-confirm"), "click", () => {
      const state = templateDialog;
      if (!state) return;
      const nameInput = el("layout-tpl-name") as HTMLInputElement | null;
      const name = (nameInput?.value ?? "").trim();
      if (!name) {
        const note = el("layout-tpl-note");
        if (note) note.textContent = "请填写模板名称";
        return;
      }
      const keepManualOverrides: Array<[number, number]> = [];
      for (const key of state.keepOverrides) {
        const [node, index] = key.split(":").map(Number);
        if (Number.isInteger(node) && Number.isInteger(index)) keepManualOverrides.push([node, index]);
      }
      void panel.saveTemplate(name, {
        expectedWorkRevision: state.revision,
        keepNodes: [...state.keepNodes],
        keepBadgeNodes: [...state.keepBadgeNodes],
        keepManualOverrides,
      }).then(() => {
        closeTemplateDialog();
        layoutStatus(`已另存个人模板「${name}」：原片与私人内容已按清单清理`);
        renderCurrent();
      });
    });
    registry.add(el("layout-build-grid"), "click", () => {
      const note = el("layout-grid-note");
      const rows = readIntInput(input("layout-grid-rows"), 1, 64, 3);
      const columns = readIntInput(input("layout-grid-cols"), 1, 64, 3);
      const margin = readIntInput(input("layout-grid-margin"), 0, 4_096, 0);
      const gutter = readIntInput(input("layout-grid-gutter"), 0, 4_096, 0);
      void panel.buildGrid({ rows, columns, margin, gutter }).then((report: Record<string, unknown> | null) => {
        if (!report) {
          if (note) note.textContent = "先新建作品并从选片带入待放照片";
          return;
        }
        const empty = (report.emptySlots as unknown[] | undefined)?.length ?? 0;
        if (note) note.textContent = `已生成网格${empty ? `，${empty} 格留空待补` : ""}`;
        renderCurrent();
      });
    });
    registry.add(el("layout-rearrange"), "click", () => {
      const note = el("layout-grid-note");
      const doc = panel.state.document;
      if (!doc) { if (note) note.textContent = "先打开作品"; return; }
      const rows = readIntInput(input("layout-grid-rows"), 1, 64, 3);
      const columns = readIntInput(input("layout-grid-cols"), 1, 64, 3);
      const margin = readIntInput(input("layout-grid-margin"), 0, 4_096, 0);
      const gutter = readIntInput(input("layout-grid-gutter"), 0, 4_096, 0);
      const frames: number[] = [];
      const walk = (node: LayoutNodeLike | null): void => {
        if (!node) return;
        if (nodeKindFrame(node) && !node.locked) {
          const id = nodeIdOf(node);
          if (id !== null) frames.push(id);
        }
        for (const child of node.children ?? []) walk(child);
      };
      walk(doc.root as LayoutNodeLike);
      if (frames.length === 0) { if (note) note.textContent = "没有可重排的画框"; return; }
      const iw = Math.max(0, (doc.canvasWidth ?? doc.canvas_width ?? 1920) - 2 * margin);
      const ih = Math.max(0, (doc.canvasHeight ?? doc.canvas_height ?? 1080) - 2 * margin);
      const aw = Math.max(0, iw - gutter * (columns - 1));
      const ah = Math.max(0, ih - gutter * (rows - 1));
      const cw = Math.floor(aw / columns);
      const ch = Math.floor(ah / rows);
      const slots = frames.map((_, i) => ({
        x: margin + (i % columns) * (cw + gutter),
        y: margin + Math.floor(i / columns) * (ch + gutter),
        width: cw,
        height: ch,
        angle_millideg: 0,
        flip_h: false,
        flip_v: false,
      }));
      void panel.rearrange(frames, slots).then((ok: boolean) => {
        if (note) note.textContent = ok ? `已重排 ${frames.length} 个画框` : "重排未成功";
        if (ok) renderCurrent();
      });
    });
    const moveLayer = (targetOffset: number): void => {
      const note = el("layout-grid-note");
      if (!selectedFrame) { if (note) note.textContent = "先在画布上选中一个对象"; return; }
      const doc = panel.state.document;
      const ids = ((doc?.root?.children ?? []) as LayoutNodeLike[]).map((n) => nodeIdOf(n) ?? 0);
      const from = ids.indexOf(selectedFrame);
      const to = from + targetOffset;
      if (from < 0 || to < 0 || to >= ids.length) { if (note) note.textContent = "已到边界"; return; }
      const reordered = reorderLayoutFrames(doc, selectedFrame, ids[to], targetOffset > 0 ? "after" : "before");
      if (!reordered) { if (note) note.textContent = "锁定对象不能移动"; return; }
      void panel.moveLayer(selectedFrame, reordered).then((ok: boolean) => {
        if (note) note.textContent = ok ? "层序已更新" : "层序提交失败";
        if (ok) renderCurrent();
      });
    };
    registry.add(el("layout-layer-up"), "click", () => moveLayer(1));
    registry.add(el("layout-layer-down"), "click", () => moveLayer(-1));
    registry.add(el("layout-add-foreground"), "click", () => {
      openForegroundPicker();
    });
    registry.add(el("layout-fg-cancel"), "click", () => {
      clearForegroundPicker();
      const note = el("layout-grid-note");
      if (note) note.textContent = "已取消选择蒙版：作品未改动";
      layoutStatus("已取消选择蒙版：作品未改动");
      renderForegroundPicker();
    });
    registry.add(el("layout-slice-apply"), "click", () => {
      const note = el("layout-slice-note");
      const parsed = readSliceSettingsFromInputs();
      if (!parsed.ok) {
        if (note) note.textContent = parsed.message;
        layoutStatus(parsed.message);
        return;
      }
      const current = currentSlices();
      const shapeChanged = Boolean(
        current
        && (Number(current.rows) !== parsed.rows || Number(current.columns) !== parsed.columns),
      );
      if (shapeChanged) {
        slicePendingShape = {
          settings: parsed.settings,
          rows: parsed.rows,
          columns: parsed.columns,
        };
        renderSliceConfirm();
        if (note) {
          note.textContent = `将改为 ${parsed.rows}×${parsed.columns}：需确认按行重新编号（现有手动顺序不保留）`;
        }
        return;
      }
      sliceInputsKey = "manual";
      void panel.setSliceSettings(parsed.settings, false).then((ok: boolean) => {
        const message = ok
          ? (current
              ? `已应用 ${parsed.rows}×${parsed.columns} 切片（保留出片顺序）`
              : `已设置 ${parsed.rows}×${parsed.columns} 切片`)
          : (panel.lastFail() || "切片设置提交失败");
        if (note) note.textContent = message;
        layoutStatus(message);
        if (ok) {
          slicePendingShape = null;
          renderSliceConfirm();
          renderCurrent();
          refreshSlicePreflight();
        }
      });
    });
    registry.add(el("layout-slice-confirm-apply"), "click", () => {
      const pending = slicePendingShape;
      if (!pending) return;
      const note = el("layout-slice-note");
      sliceInputsKey = "manual";
      void panel.setSliceSettings(pending.settings, true).then((ok: boolean) => {
        const message = ok
          ? `已重新设置 ${pending.rows}×${pending.columns} 切片并按行重新编号`
          : (panel.lastFail() || "切片设置提交失败");
        if (note) note.textContent = message;
        layoutStatus(message);
        slicePendingShape = null;
        renderSliceConfirm();
        if (ok) {
          sliceSelectedIndex = null;
          renderCurrent();
          refreshSlicePreflight();
        }
      });
    });
    registry.add(el("layout-slice-confirm-cancel"), "click", () => {
      slicePendingShape = null;
      renderSliceConfirm();
      const note = el("layout-slice-note");
      if (note) note.textContent = "已取消修改行列：保留原切片设置";
      layoutStatus("已取消修改行列：保留原切片设置");
    });
    registry.add(el("layout-slice-plan"), "click", () => {
      const note = el("layout-slice-note");
      const edge = readIntInput(input("layout-slice-edge"), 1, 16_384, 1600);
      const assetId = panel.state.assetId;
      const revision = panel.state.revision;
      const seq = ++sliceOverlaySeq;
      void panel.slicePreflight(edge, "拼图").then((report) => {
        if (seq !== sliceOverlaySeq) return;
        if (panel.state.assetId !== assetId || panel.state.revision !== revision) return;
        if (!report) {
          if (note) note.textContent = panel.lastFail() || "预检失败：先设置切片";
          return;
        }
        applySliceReport(report, edge);
      });
    });
    registry.add(el("layout-slice-check-fg"), "change", () => {
      const box = input("layout-slice-check-fg");
      sliceShowForeground = box?.checked === true;
      if (!sliceShowForeground) {
        sliceForegrounds = [];
        updateSliceOverlay();
        return;
      }
      const assetId = panel.state.assetId;
      const revision = panel.state.revision;
      const note = el("layout-slice-note");
      void panel.foregroundOverlays().then((rows) => {
        if (panel.state.assetId !== assetId || panel.state.revision !== revision) return;
        sliceForegrounds = rows;
        if (rows.length === 0 && note) note.textContent = "当前作品没有可见跨格前景";
        updateSliceOverlay();
      });
    });
    // 任务13 · 「导出整幅」先预检（显示边界/透明铺底/目录/命名/依赖），
    // 用户核对后在预检区「接纳出片」。
    registry.add(el("layout-export-whole"), "click", () => {
      void (async (): Promise<void> => {
        const note = el("layout-export-note") ?? el("layout-slice-note");
        const s = panel.state;
        if (!s.assetId) {
          if (note) note.textContent = "先新建或打开作品";
          return;
        }
        const dir = await pickExportDir();
        if (!dir) {
          if (note) note.textContent = "已取消：未选择输出目录";
          return;
        }
        const edge = readIntInput(input("layout-slice-edge"), 1, 16_384, 1600);
        const format = select("layout-export-format")?.value || "png";
        const mode = select("layout-export-mode")?.value === "slice" ? "slice" : "whole";
        const baseName = s.displayName || "作品";
        const plan = await panel.exportPrecheck(dir as string, edge, format, baseName, mode) as Record<string, unknown> | null;
        if (!plan) {
          if (note) note.textContent = panel.lastFail() || "预检失败：不支持导出的节点或规格非法";
          precheck = null;
          renderPrecheck();
          return;
        }
        precheck = { assetId: s.assetId, revision: s.revision, dir: dir as string, format, edge, mode, plan };
        const conflict = plan.conflict as Record<string, unknown> | undefined;
        if (note) {
          if (mode === "slice") {
            note.textContent = conflict
              ? `切片预检未通过：${String(conflict.message ?? conflict.code ?? "几何冲突")}（整幅导出仍可用）`
              : "切片预检完成：请核对目标矩形、顺序与命名";
          } else {
            note.textContent = "预检完成：请核对边界、透明处理与目标后接纳出片";
          }
        }
        renderPrecheck();
      })();
    });
    registry.add(el("layout-precheck-accept"), "click", () => {
      void (async (): Promise<void> => {
        const note = el("layout-export-note") ?? el("layout-slice-note");
        const current = precheck;
        if (!current) return;
        // 接纳前复核：作品修订与预检时一致（修订变化则重新预检）。
        const s = panel.state;
        if (s.assetId !== current.assetId || s.revision !== current.revision) {
          layoutStatus("作品已变化：请重新预检后再接纳");
          precheck = null;
          renderPrecheck();
          return;
        }
        if (note) note.textContent = "正在冻结作品、素材与字形并出片…";
        const ticket = await panel.exportWhole(
          current.dir,
          current.edge,
          current.format,
          s.displayName || "作品",
          current.plan,
        ) as Record<string, unknown> | null;
        const rows = (ticket?.rows as Array<Record<string, unknown>> | undefined) ?? [];
        const row = rows[0];
        if (!ticket || !row) {
          const code = panel.lastFail() || "";
          let message = "接纳失败：依赖或目标在冻结时不可用，请重新预检";
          if (code.includes("content_changed")) message = "作品内容已变化：请重新预检后确认";
          else if (code.includes("dir_changed")) message = "输出目录身份已变化：请重新预检后确认";
          else if (code.includes("file_conflict")) message = "预检后出现同名文件：已保留原文件，请重新预检获取新文件名后确认";
          else if (code.includes("preflight_stale")) message = "预检已过期：请重新预检后确认";
          if (note) note.textContent = message;
          layoutStatus(message);
          if (
            code.includes("content_changed")
            || code.includes("dir_changed")
            || code.includes("file_conflict")
            || code.includes("preflight_stale")
          ) {
            precheck = null;
            renderPrecheck();
          }
        } else if (current.mode === "slice") {
          const published = rows.filter((item) => item.state === "published").length;
          const failed = rows.filter((item) => item.state !== "published");
          if (note) {
            note.textContent = failed.length === 0
              ? `切片成片已写出：${published}/${rows.length} 片 → ${String(ticket.targetDir ?? current.dir)}`
              : `切片出片部分完成：${published}/${rows.length} 片已写出；${failed.length} 片受阻（首因：${String(failed[0]?.reason ?? failed[0]?.state ?? "")}），可在“排版出片任务”中核对并续跑`;
          }
          layoutStatus(failed.length === 0 ? "切片成片已写出" : "切片出片部分完成");
        } else if (row.state === "published") {
          if (note) {
            note.textContent = `整幅成片已写出：${ticket.targetDir}/${row.fileName}（${row.width}×${row.height}，${row.bytes ?? 0} 字节）`;
          }
        } else if (note) {
          note.textContent = `整幅出片未完成：${row.state}${row.reason ? `（${row.reason}）` : ""}；可在“排版出片任务”中核对并续跑`;
        }
        renderTickets();
      })();
    });
    registry.add(el("layout-undo"), "click", () => {
      void panel.navigate("undo").then((ok: boolean) => {
        layoutStatus(ok ? "已撤销一步" : "没有可撤销的历史");
        if (ok) renderCurrent();
      });
    });
    registry.add(el("layout-redo"), "click", () => {
      void panel.navigate("redo").then((ok: boolean) => {
        layoutStatus(ok ? "已重做一步" : "没有可重做的历史");
        if (ok) renderCurrent();
      });
    });
    registry.add(el("layout-apply-framing"), "click", () => {
      const fit = select("layout-fit")?.value || "Fill";
      const cx = readCenterEndpoint(input("layout-center-x"));
      const cy = readCenterEndpoint(input("layout-center-y"));
      const note = el("layout-frame-note");
      void panel.editFrame(selectedFrame, {
        framing: { fit, center_x_permille: cx, center_y_permille: cy },
      }).then((ok: boolean) => {
        if (note) note.textContent = ok ? "取景已应用" : "先新建或打开作品并加入画框";
        if (ok) renderCurrent();
      });
    });
    registry.add(el("layout-apply-border"), "click", () => {
      const note = el("layout-frame-note");
      const radius = readIntInput(input("layout-radius"), 0, 500, 0);
      const stroke = readIntInput(input("layout-stroke"), 0, 200, 0);
      const [r, g, b] = hexToLinear(input("layout-stroke-color")?.value || "#000000");
      void panel.editFrame(selectedFrame, {
        border: { radius_permille: radius, stroke_permille: stroke, stroke_color: { r, g, b } },
      }).then((ok: boolean) => {
        if (note) note.textContent = ok ? "边框已应用" : "边框未应用：先选中画框并确认修订";
        if (ok) renderCurrent();
      });
    });
    registry.add(el("layout-inspect-frame"), "click", () => {
      const note = el("layout-frame-note");
      if (!panel.state.assetId) { if (note) note.textContent = "先新建或打开作品"; return; }
      const assetId = panel.state.assetId;
      const revision = panel.state.revision;
      const edge = Math.min(1600, Math.max(1, readIntInput(input("layout-slice-edge"), 1, 16_384, 800)));
      void panel.inspectFrame(selectedFrame, edge).then((bytes: unknown) => {
        if (assetId !== panel.state.assetId || revision !== panel.state.revision) return;
        if (!bytes) { if (note) note.textContent = "检查画面失败：来源、字形或作品不可用"; return; }
        const blob = new Blob([bytes as BlobPart], { type: "image/png" });
        const url = URL.createObjectURL(blob);
        const img = el("layout-inspect-image");
        if (!isImageEl(img)) { URL.revokeObjectURL(url); return; }
        if (inspectUrl) URL.revokeObjectURL(inspectUrl);
        inspectUrl = url;
        img.src = url;
        img.hidden = false;
        if (note) note.textContent = "已生成只读检查画面（不写作品、不改历史）";
      });
    });
    registry.add(el("layout-bind-current"), "click", () => {
      const note = el("layout-frame-note");
      const { assetId, revision } = panel.state;
      const frame = selectedFrame;
      void invoke("prod_layout_freeze_current").then((binding: unknown) => {
        if (!binding) {
          if (note) note.textContent = "当前没有已确认的照片可换片";
          return;
        }
        if (assetId !== panel.state.assetId || revision !== panel.state.revision) return;
        if (selectedFrame !== frame) {
          if (note) note.textContent = "选中画框已变化，请重新换片";
          return;
        }
        return panel.replaceBinding(frame, binding).then((ok: boolean) => {
          if (note) note.textContent = ok ? "已换片" : "换片未成功";
          if (ok) renderCurrent();
        });
      }).catch((error: unknown) => {
        if (note) note.textContent = "换片失败：请先在修图页确认一张照片";
        fail(error);
      });
    });
    registry.add(el("layout-clear-binding"), "click", () => {
      const note = el("layout-frame-note");
      void panel.replaceBinding(selectedFrame, null).then((ok: boolean) => {
        if (note) note.textContent = ok ? "已清空绑定（可撤销）" : "清空未成功";
        if (ok) renderCurrent();
      });
    });
    for (const [buttonId, shapeKind, stroke] of [
      ["layout-add-rect", "rect", 0],
      ["layout-add-ellipse", "ellipse", 0],
      ["layout-add-line", "line", 40],
    ] as const) {
      registry.add(el(buttonId), "click", () => {
        void panel.addShape(shapeKind).then((nodeId: number | null) => {
          if (nodeId !== null) {
            selectedFrame = nodeId;
            layoutStatus(`已加入装饰 ${nodeId}（可拖动与改外观）`);
            renderCurrent();
          } else {
            layoutStatus("先新建或打开作品");
          }
        });
      });
    }
    registry.add(el("layout-enter-framing"), "click", () => enterFraming());
    registry.add(el("layout-exit-framing"), "click", () => exitFraming(true));
    registry.add(el("layout-cancel-framing"), "click", () => exitFraming(false));
    registry.add(el("layout-fit-view"), "click", () => {
      stage?.fit();
      const label = el("layout-zoom-label");
      if (label && stage) label.textContent = stage.zoomLabel();
    });
  }

  async function pickExportDir(): Promise<string | null> {
    const hint = await invoke("prod_boot_hint").catch(() => ({})) as { layoutExportDir?: string } | undefined;
    if (hint?.layoutExportDir) return hint.layoutExportDir;
    const remembered = await invoke("prod_export_directory_default").catch(() => null) as { path?: string; available?: boolean } | null;
    let defaultPath: string | undefined;
    if (remembered?.path) {
      defaultPath = remembered.path;
      if (!remembered.available) {
        const note = el("layout-export-note") ?? el("layout-slice-note");
        if (note) note.textContent = "上次确认的输出目录当前不可用，请重新选择";
      }
    }
    const chosen = await invoke("plugin:dialog|open", {
      options: { title: "选择整幅成片输出目录", directory: true, multiple: false, defaultPath },
    }).catch(() => null) as string | string[] | null;
    if (!chosen) return null;
    return Array.isArray(chosen) ? chosen[0] : chosen;
  }

  return {
    panel,
    isActive,
    open,
    close,
    wire,
    dispose,
    renderCurrent,
    renderLists,
    refreshLists,
    syncBringSet,
    openForSet,
    currentTarget,
    dropHandoff,
    createBlankFromHome,
    openWork,
  };
}

export type LayoutController = ReturnType<typeof createLayoutController>;
