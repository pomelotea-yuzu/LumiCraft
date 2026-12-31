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
  };
  listCache(): { work: unknown[]; template: unknown[] };
  /** 最近一次面板失败的真实原因（诊断透传）。 */
  lastFail(): string;
  refreshList(kind: "work" | "template"): Promise<unknown[]>;
  createBlank(width: number, height: number, name: string): Promise<unknown>;
  createBuiltin(templateId: string, name: string): Promise<unknown>;
  createFromTemplate(templateId: string, name: string): Promise<unknown>;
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
  buildGrid(spec: { rows: number; columns: number; margin: number; gutter: number }, name?: string): Promise<Record<string, unknown> | null>;
  rearrange(nodeIds: number[], slotTransforms: unknown[], name?: string): Promise<boolean>;
  moveLayer(sourceId: number, orderedIds: number[], name?: string): Promise<boolean>;
  navigate(direction: "undo" | "redo", name?: string): Promise<boolean>;
  touchView(viewState: string): Promise<void>;
  addTextLayer(input: Record<string, unknown>): Promise<{ ok?: boolean; layout?: Record<string, unknown> } | null>;
  previewTemplate(options?: Record<string, unknown>, workId?: string): Promise<Record<string, unknown> | null>;
  saveTemplate(name: string, options?: Record<string, unknown>, workId?: string): Promise<unknown>;
  foregroundCandidates(frameId: number): Promise<Array<Record<string, unknown>>>;
  adoptForeground(sourceFrameId: number, binding: unknown, mask: unknown, shadow: unknown, name?: string): Promise<unknown>;
  setSlices(rows: number, columns: number, gutter: number, name?: string): Promise<boolean>;
  setSliceOrder(order: number[], name?: string): Promise<boolean>;
  slicePlan(longEdge: number, baseName: string): Promise<Record<string, unknown> | null>;
  inspectFrame(nodeId: number | null, longEdge: number): Promise<unknown>;
  exportWhole(targetDir: string, longEdge: number, format: string, baseName: string): Promise<Record<string, unknown> | null>;
  exportPrecheck(targetDir: string, longEdge: number, format: string, baseName: string): Promise<Record<string, unknown> | null>;
  exportContinue(batchId: string): Promise<Record<string, unknown> | null>;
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
    plan: Record<string, unknown>;
  } | null = null;
  // 任务10 · 场景实像：序号防串帧；URL 随新帧替换并释放旧帧。
  let sceneSeq = 0;
  let sceneTimer: number | null = null;
  let sceneUrl: string | null = null;
  let sceneKey = "";
  let inspectUrl: string | null = null;
  let builtinCards: BuiltinCard[] | null = null;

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
    const stillSameAsset = selectionAsset === s.assetId;
    const selectedExists = stillSameAsset && (s.document?.root?.children ?? []).some(
      (node: LayoutNodeLike) => nodeIdOf(node) === selectedFrame && nodeKindFrame(node) !== null,
    );
    if (!stillSameAsset || !selectedExists) selectedFrame = null;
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
    row(`目标尺寸：${precheck.plan.width as number} × ${precheck.plan.height as number}`);
    row(`格式：${png ? "PNG（保留透明）" : "JPEG（按线性白铺底）"}`);
    row(`目录：${precheck.dir}`);
    row(`文件名：${precheck.plan.fileName as string}`);
    // 有效依赖状态：已放框逐个核验 + 预检回执中的未支持提示。
    void panel.frameResolution().then((rows) => {
      if (precheck === null || body.isConnected === false) return;
      const missing = rows.filter((r) => r.resolvable !== true);
      const deps = document.createElement("div");
      deps.className = "layout-prop-row";
      if (missing.length === 0) {
        deps.dataset.tone = "ok";
        deps.textContent = `有效依赖齐全（${rows.length} 个来源框）`;
      } else {
        deps.dataset.tone = "warn";
        deps.textContent = `有效依赖缺失 ${missing.length} 项：`;
        for (const m of missing) {
          const item = document.createElement("div");
          item.className = "layout-prop-row layout-frame-missing";
          item.dataset.tone = "warn";
          item.textContent = `框 ${m.nodeId}：${reasonText(String(m.reason ?? ""))}`;
          deps.appendChild(item);
        }
      }
      body.appendChild(deps);
      if (accept) accept.hidden = missing.length > 0;
    });
    if (accept) accept.hidden = false;
  }

  /** 失联原因稳定码 → 界面文案。 */
  function reasonText(code: string): string {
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
    };
    return table[code] ?? `来源不可用（${code}）`;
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
    }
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

  /** 展示切片预检计划：逐行显示序号、网格位置、像素尺寸与文件名。 */
  function showSlicePlan(plan: Record<string, unknown>): void {
    let panelList = el("layout-slice-plan-list");
    if (!panelList) {
      panelList = document.createElement("div");
      panelList.id = "layout-slice-plan-list";
      panelList.setAttribute("role", "list");
      el("layout-slice-tools")?.after(panelList);
    }
    if (!panelList) return;
    panelList.replaceChildren();
    const title = document.createElement("div");
    title.textContent = `整幅 ${plan.targetWidth}×${plan.targetHeight} · 固定 JPEG 质量 ${plan.jpegQuality}`;
    panelList.appendChild(title);
    const order = ((plan.lines ?? []) as Array<Record<string, unknown>>).map((l) => l.index);
    const move = (pos: number, delta: number): void => {
      const to = pos + delta;
      if (to < 0 || to >= order.length) return;
      [order[pos], order[to]] = [order[to], order[pos]];
      void panel.setSliceOrder(order.slice() as number[]).then((ok: boolean) => {
        if (ok) {
          layoutStatus("出片顺序已更新");
          const edge = readIntInput(input("layout-slice-edge"), 1, 16_384, 1600);
          void panel.slicePlan(edge, "拼图").then((next: Record<string, unknown> | null) => {
            if (next) showSlicePlan(next);
          });
        }
      });
    };
    ((plan.lines ?? []) as Array<Record<string, unknown>>).forEach((line, pos) => {
      const row = document.createElement("div");
      row.setAttribute("role", "listitem");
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
      row.append(up, down, document.createTextNode(
        ` ${line.ordinal}. [${line.row},${line.column}] ${line.width}×${line.height}px · ${line.fileName}`,
      ));
      panelList.appendChild(row);
    });
  }

  /** 展示未结算排版工作票：逐行状态与取消/续跑入口。 */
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
        const head = document.createElement("div");
        head.textContent = `${t.batchId} · 修订 ${t.frozenRevision}${t.stopped ? " · 已停止" : ""}`;
        box.appendChild(head);
        for (const row of (t.rows ?? []) as Array<Record<string, unknown>>) {
          const line = document.createElement("div");
          line.textContent = `  ${row.ordinal}. ${row.fileName} · ${row.state}${row.reason ? ` (${row.reason})` : ""}`;
          box.appendChild(line);
        }
        const ops = document.createElement("div");
        const resume = document.createElement("button");
        resume.type = "button";
        resume.textContent = "核对并续跑";
        resume.title = "核对已写出文件（已发布行只补结算），其余按冻结行继续";
        registry.add(resume, "click", () => {
          void panel.exportContinue(t.batchId as string).then((latest: Record<string, unknown> | null) => {
            renderTickets();
            const note = el("layout-export-note");
            const row = (latest?.rows as Array<Record<string, unknown>> | undefined)?.[0];
            if (note && row) {
              note.textContent = row.state === "published"
                ? `整幅成片已写出：${latest?.targetDir}/${row.fileName}（${row.bytes ?? 0} 字节）`
                : `续跑未完成：${row.state}${row.reason ? `（${row.reason}）` : ""}`;
            }
          });
        });
        const cancel = document.createElement("button");
        cancel.type = "button";
        cancel.textContent = "取消";
        cancel.title = "取消未发布行，已发布文件不动";
        registry.add(cancel, "click", () => {
          void panel.advanceTicket(t.batchId as string, "cancel").then(() => renderTickets());
        });
        ops.append(resume, cancel);
        box.appendChild(ops);
        list.appendChild(box);
      }
    });
  }

  /** 渲染最近作品与模板列表。 */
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
            void panel.createFromTemplate(entry.assetId as string, name).then((doc: unknown) => {
              if (doc) {
                layoutStatus(`已从模板新建「${name}」`);
                renderCurrent();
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
    registry.add(el("layout-save-template"), "click", () => {
      const name = win.prompt("模板名称", "我的摄影边框");
      if (!name) return;
      void panel.previewTemplate().then((preview: Record<string, unknown> | null) => {
        if (!preview) { layoutStatus("模板清理预览失败"); return; }
        const clearedFrames = (preview.emptiedFrames as unknown[] | undefined)?.length ?? 0;
        const clearedPending = (preview.clearedPending as number | undefined) ?? 0;
        const keptSlices = preview.document && (preview.document as Record<string, unknown>).slices
          ? "保留切片几何与出片顺序" : "无切片设置";
        const summary = `将清除 ${clearedFrames} 个照片绑定、${clearedPending} 条待放项；${keptSlices}。确认另存？`;
        if (!win.confirm(summary)) return;
        void panel.saveTemplate(name).then(() => renderCurrent());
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
      if (!selectedFrame) { if (note) note.textContent = "先在画布上选中一个画框"; return; }
      const doc = panel.state.document;
      const ids = ((doc?.root?.children ?? []) as LayoutNodeLike[]).map((n) => nodeIdOf(n) ?? 0);
      const from = ids.indexOf(selectedFrame);
      const to = from + targetOffset;
      if (from < 0 || to < 0 || to >= ids.length) { if (note) note.textContent = "已到边界"; return; }
      const reordered = reorderLayoutFrames(doc, selectedFrame, ids[to], targetOffset > 0 ? "after" : "before");
      if (!reordered) { if (note) note.textContent = "锁定框不能移动"; return; }
      void panel.moveLayer(selectedFrame, reordered).then((ok: boolean) => {
        if (note) note.textContent = ok ? "层序已更新" : "层序提交失败";
        if (ok) renderCurrent();
      });
    };
    registry.add(el("layout-layer-up"), "click", () => moveLayer(1));
    registry.add(el("layout-layer-down"), "click", () => moveLayer(-1));
    registry.add(el("layout-add-foreground"), "click", () => {
      const note = el("layout-grid-note");
      if (!selectedFrame) { if (note) note.textContent = "先在画布选中一个已绑定照片的画框"; return; }
      const assetBefore = panel.state.assetId;
      const revisionBefore = panel.state.revision;
      const frameBefore = selectedFrame;
      const doc = panel.state.document;
      const frame = ((doc?.root?.children ?? []) as LayoutNodeLike[])
        .find((n) => nodeIdOf(n) === frameBefore) ?? null;
      const binding = nodeKindFrame(frame)?.Frame?.binding ?? null;
      if (!binding) { if (note) note.textContent = "选中画框还没有绑定照片"; return; }
      const bindingKey = JSON.stringify(binding);
      const stillCurrent = (): boolean => {
        if (selectedFrame !== frameBefore) return false;
        if (panel.state.assetId !== assetBefore || panel.state.revision !== revisionBefore) return false;
        const currentDoc = panel.state.document;
        const currentFrame = ((currentDoc?.root?.children ?? []) as LayoutNodeLike[])
          .find((n) => nodeIdOf(n) === frameBefore) ?? null;
        const currentBinding = nodeKindFrame(currentFrame)?.Frame?.binding ?? null;
        return JSON.stringify(currentBinding) === bindingKey;
      };
      void panel.foregroundCandidates(frameBefore).then((candidates: Array<Record<string, unknown>>) => {
        if (!stillCurrent()) { if (note) note.textContent = "画框或作品已变化，请重新选择蒙版"; return; }
        if (!Array.isArray(candidates) || candidates.length === 0) {
          if (note) note.textContent = "来源照片暂无可用命名蒙版：请回「局部」画选区后再添加";
          return;
        }
        const names = candidates.map((c, i) => `${i + 1}. ${c.name || c.id}`).join("\n");
        const pick = win.prompt(`选择要采用的蒙版（输入序号）：\n${names}`, "1");
        if (pick === null) { if (note) note.textContent = "已取消选择蒙版"; return; }
        const trimmed = String(pick).trim();
        if (!/^\d+$/.test(trimmed)) { if (note) note.textContent = "未选择有效蒙版"; return; }
        const idx = Number(trimmed) - 1;
        const chosen = candidates[idx];
        if (!Number.isInteger(idx) || !chosen) { if (note) note.textContent = "未选择有效蒙版"; return; }
        if (!stillCurrent()) { if (note) note.textContent = "画框或作品已变化，请重新选择蒙版"; return; }
        const mask = {
          object_id: chosen.objectId,
          content_id: chosen.contentId,
          enabled: true,
          inset: 0,
          feather: 0,
        };
        void panel.adoptForeground(frameBefore, binding, mask, null).then((receipt: unknown) => {
          if (note) note.textContent = receipt ? "已添加跨格主体" : "添加失败：来源或覆盖未核验";
          if (receipt) renderCurrent();
        });
      });
    });
    registry.add(el("layout-slice-apply"), "click", () => {
      const note = el("layout-slice-note");
      const rows = readIntInput(input("layout-slice-rows"), 1, 64, 3);
      const columns = readIntInput(input("layout-slice-cols"), 1, 64, 3);
      const gutter = readIntInput(input("layout-slice-gutter"), 0, 4_096, 0);
      void panel.setSlices(rows, columns, gutter).then((ok: boolean) => {
        if (note) note.textContent = ok ? `已设置 ${rows}×${columns} 切片` : "设置失败：先打开作品";
        if (ok) renderCurrent();
      });
    });
    registry.add(el("layout-slice-plan"), "click", () => {
      const note = el("layout-slice-note");
      const edge = readIntInput(input("layout-slice-edge"), 1, 16_384, 1600);
      void panel.slicePlan(edge, "拼图").then((plan: Record<string, unknown> | null) => {
        if (!plan) { if (note) note.textContent = "预检失败：先设置切片"; return; }
        const first = (plan.lines as Array<Record<string, unknown>> | undefined)?.[0];
        if (note) {
          note.textContent = `整幅 ${plan.targetWidth}×${plan.targetHeight}，${(plan.lines as unknown[] | undefined)?.length ?? 0} 片；首片 ${first?.width}×${first?.height} → ${first?.fileName}`;
        }
        showSlicePlan(plan);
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
        const baseName = s.displayName || "作品";
        const plan = await panel.exportPrecheck(dir as string, edge, format, baseName) as Record<string, unknown> | null;
        if (!plan) {
          if (note) note.textContent = "预检失败：不支持导出的节点或规格非法";
          precheck = null;
          renderPrecheck();
          return;
        }
        precheck = { assetId: s.assetId, revision: s.revision, dir: dir as string, format, edge, plan };
        if (note) note.textContent = "预检完成：请核对边界、透明处理与目标后接纳出片";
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
        const ticket = await panel.exportWhole(current.dir, current.edge, current.format, s.displayName || "作品") as Record<string, unknown> | null;
        const row = (ticket?.rows as Array<Record<string, unknown>> | undefined)?.[0];
        if (!ticket || !row) {
          if (note) note.textContent = "接纳失败：依赖或目标在冻结时不可用，请重新预检";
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
