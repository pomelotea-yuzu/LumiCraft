// V4-18 · 独立图层面板（严格 TypeScript）。
// 页面只保留「修图 → 图层」入口与工作区接线；列表、选择、属性、手势和错误显示在这里管理。
// 旧平铺合成栈放在同一面板的兼容入口内，与图层树互斥解释同一张照片。

import { createLayersController, stackFromWire, stackToWire, contentKind } from "./layers_controller.js";
import {
  allNodes,
  createLayerTreeController,
  displayRows,
  findNode,
  flatRows,
  isContent,
  isEffect,
  locateNode,
  messageOf,
  nodeKind,
  primaryPhoto,
  treeFromWire,
  treeToWire,
  ROOT_ID,
  type LayerBlend,
  type LayerNode,
  type LayerTarget,
  type LayerTree,
  type LayerTreeController,
} from "./layer_tree_controller.js";
import { maskWhite, maskBlack, maskFromObject, setEdge, setMaskDetachedTransform } from "./layer_tree_mask.js";
import { createLayerThumbLoader, thumbKeyOf, type LayerThumbEntry } from "./layer_tree_thumbs.js";
import {
  createLayerCanvasGesture, handlesOf, hitHandle,
  type LayerGestureBox, type LayerGestureIdentity, type LayerTransformValues, type Point,
} from "./layer_canvas_gesture.js";

export interface EditorContextLike {
  activationId: number;
  variant?: { variantId?: string; revisionToken?: string } | null;
  revision: number;
}

export interface LayerTreePanelHost {
  document: Document;
  invoke: (cmd: string, args?: Record<string, unknown>) => Promise<any>;
  readContext: () => EditorContextLike;
  getDocument: () => any;
  setDocument: (doc: any) => void;
  getActivationId: () => number;
  setRevision: (rev: number) => void;
  setEditGeneration: (gen: number) => void;
  refreshVariantIdentity: () => void | Promise<void>;
  requestPreview: () => Promise<void>;
  status: (text: string) => void;
  fail: (text: string) => void;
  onMaskPaint?: (nodeId: number) => void;
  candidateFrameInfo?: () => { gen: number; normalMode: boolean };
  setCandidatePreview?: (draft: unknown) => void;
  refreshStatus?: () => Promise<void> | void;
}

export interface LayerTreePanel {
  render: () => void;
  controller: LayerTreeController;
  invalidateLegacy: () => void;
  diagnoseLegacy: () => Promise<unknown>;
  pickFile: (intent: { kind: string; layerId?: number }) => Promise<void>;
  invalidateThumbs: () => void;
  dispose: () => void;
  contentGesture: () => ReturnType<typeof createLayerCanvasGesture>;
  contentGestureIdentity: () => LayerGestureIdentity;
  beginContentGesture: (pointer: Point, box: LayerGestureBox, kind: "move" | "scale") => boolean;
  setGestureBox: (box: LayerGestureBox | null) => void;
  activeGestureBox: () => LayerGestureBox | null;
  drawContentHandles: (ctx: CanvasRenderingContext2D) => void;
  cancelContentGesture: () => void;
  canvasMode: () => "content" | "mask" | null;
}

interface LayerDiagnosticWire {
  nodeId: number;
  name: string;
  status: string;
  reason: string;
  nextStep: string;
}

type El = HTMLElement;

function get<T extends El = El>(doc: Document, id: string): T | null {
  return doc.getElementById(id) as T | null;
}

function setHidden(el: El | null, hidden: boolean) {
  if (el) el.hidden = hidden;
}

function setText(el: El | null, text: string) {
  if (!el) return;
  el.textContent = text || "";
  el.hidden = !text;
}

const KIND_LABEL: Record<string, string> = {
  root: "整幅作品",
  group: "组",
  photo: "照片",
  solid: "纯色",
  adjustment: "调整",
  repair: "修复",
};

export function layerKindLabel(node: LayerNode | null | undefined): string {
  return KIND_LABEL[nodeKind(node)] ?? "图层";
}

function canHaveMask(node: LayerNode | null | undefined): boolean {
  const k = nodeKind(node);
  return k === "photo" || k === "solid" || k === "group";
}

/** 按设计 §2 在打开选择器前固定插入目标：组内最上、同组上一层或根最上。 */
export function insertionTargetFor(tree: LayerTree | null, selectedId: number | null): unknown {
  const sel = selectedId != null ? findNode(tree, selectedId) : null;
  if (!sel) return "RootTop";
  if (nodeKind(sel) === "group") return { InsideGroup: { group_id: sel.id } };
  const loc = sel && isEffect(sel) ? locateNode(tree, sel.id) : null;
  const anchor = loc?.parent && loc.parent.id !== ROOT_ID ? loc.parent : sel;
  if (nodeKind(anchor) === "group") return { InsideGroup: { group_id: anchor.id } };
  return { Above: { node_id: anchor.id } };
}

/** 颜色面板的 sRGB 十六进制 → 纯色层的线性 RGB（与 SolidColor 解释一致）。 */
export function srgbHexToLinear(hex: string): [number, number, number] {
  const m = /^#?([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(hex ?? "");
  if (!m) return [0.214, 0.214, 0.214];
  return [1, 2, 3].map((i) => {
    const c = parseInt(m[i], 16) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  }) as [number, number, number];
}

export function linearToSrgbHex(color: number[] | undefined): string {
  const list = color?.length === 3 ? color : [0, 0, 0];
  return `#${list.map((v) => {
    const c = Math.max(0, Math.min(1, v));
    const s = c <= 0.0031308 ? c * 12.92 : 1.055 * c ** (1 / 2.4) - 0.055;
    return Math.round(s * 255).toString(16).padStart(2, "0");
  }).join("")}`;
}

export function createLayerTreePanel(host: LayerTreePanelHost): LayerTreePanel {
  const { document: doc } = host;
  const legacyEl = {
    box: get(doc, "layers-box"),
    diagnose: get<HTMLButtonElement>(doc, "layers-diagnose"),
    templatePhotoCard: get<HTMLButtonElement>(doc, "layers-template-photo-card"),
    templateApply: get<HTMLButtonElement>(doc, "layers-template-apply"),
    templateCancel: get<HTMLButtonElement>(doc, "layers-template-cancel"),
    list: get(doc, "layers-list"),
    addImage: get<HTMLButtonElement>(doc, "layers-add-image"),
    importBtn: get<HTMLButtonElement>(doc, "layers-import"),
    status: get(doc, "layers-status"),
    enabled: get<HTMLInputElement>(doc, "layers-enabled"),
    convertTry: get<HTMLButtonElement>(doc, "layers-convert-try"),
    convertApply: get<HTMLButtonElement>(doc, "layers-convert-apply"),
    convertCancel: get<HTMLButtonElement>(doc, "layers-convert-cancel"),
    convertHint: get(doc, "layers-convert-hint"),
  };

  function legacyStatus(text: string) {
    setText(legacyEl.status, text);
  }

  const layerController = createLayersController({
    invoke: host.invoke,
    currentStack: () => {
      const raw = host.getDocument()?.composition ?? null;
      return raw ? stackFromWire(raw) : null;
    },
    applyStack: async (next: unknown) => {
      const ctx = host.readContext();
      const out = await host.invoke("prod_composition_set_stack", {
        req: { stack: stackToWire(next), activation: ctx.activationId },
      });
      if (ctx.activationId !== host.getActivationId()) return false;
      if (out.document) host.setDocument(out.document);
      if (out.revision != null) host.setRevision(out.revision);
      if (out.renderGeneration != null) host.setEditGeneration(out.renderGeneration);
      void host.refreshVariantIdentity();
      render();
      await host.requestPreview();
      void host.refreshStatus?.();
      return true;
    },
    status: (text: string) => legacyStatus(text),
    captureIntent: () => {
      const ctx = host.readContext();
      return {
        activationId: ctx.activationId,
        variantId: ctx.variant?.variantId ?? "",
        revision: ctx.revision,
        revisionToken: ctx.variant?.revisionToken ?? "",
      };
    },
  });

  const el = {
    box: get(doc, "layer-tree-box"),
    list: get(doc, "layer-tree-list"),
    empty: get(doc, "layer-tree-empty"),
    summary: get(doc, "layer-tree-summary"),
    summaryName: get(doc, "layer-tree-summary-name"),
    summaryTarget: get(doc, "layer-tree-summary-target"),
    summaryFocusContent: get<HTMLButtonElement>(doc, "layer-tree-summary-focus-content"),
    summaryFocusMask: get<HTMLButtonElement>(doc, "layer-tree-summary-focus-mask"),
    summaryOpacity: get<HTMLInputElement>(doc, "layer-tree-summary-opacity"),
    summaryBlend: get<HTMLSelectElement>(doc, "layer-tree-summary-blend"),
    details: get(doc, "layer-tree-details"),
    detailsToggle: get<HTMLButtonElement>(doc, "layer-tree-details-toggle"),
    props: get(doc, "layer-tree-props"),
    adjustment: get(doc, "layer-tree-adjustment"),
    adjustTarget: get<HTMLSelectElement>(doc, "layer-tree-adjust-target"),
    adjustExposure: get<HTMLInputElement>(doc, "layer-tree-adjust-exposure"),
    adjustHighlights: get<HTMLInputElement>(doc, "layer-tree-adjust-highlights"),
    adjustShadows: get<HTMLInputElement>(doc, "layer-tree-adjust-shadows"),
    adjustTemperature: get<HTMLInputElement>(doc, "layer-tree-adjust-temperature"),
    adjustTint: get<HTMLInputElement>(doc, "layer-tree-adjust-tint"),
    adjustSaturation: get<HTMLInputElement>(doc, "layer-tree-adjust-saturation"),
    adjustSoften: get<HTMLInputElement>(doc, "layer-tree-adjust-soften"),
    name: get<HTMLInputElement>(doc, "layer-tree-name"),
    opacity: get<HTMLInputElement>(doc, "layer-tree-opacity"),
    blend: get<HTMLSelectElement>(doc, "layer-tree-blend"),
    visible: get<HTMLInputElement>(doc, "layer-tree-visible"),
    locked: get<HTMLInputElement>(doc, "layer-tree-locked"),
    transform: get(doc, "layer-tree-transform"),
    cx: get<HTMLInputElement>(doc, "layer-tree-cx"),
    cy: get<HTMLInputElement>(doc, "layer-tree-cy"),
    scale: get<HTMLInputElement>(doc, "layer-tree-scale"),
    angle: get<HTMLInputElement>(doc, "layer-tree-angle"),
    flipH: get<HTMLInputElement>(doc, "layer-tree-fliph"),
    flipV: get<HTMLInputElement>(doc, "layer-tree-flipv"),
    maskBox: get(doc, "layer-tree-mask"),
    maskWhite: get<HTMLButtonElement>(doc, "layer-tree-mask-white"),
    maskBlack: get<HTMLButtonElement>(doc, "layer-tree-mask-black"),
    maskClear: get<HTMLButtonElement>(doc, "layer-tree-mask-clear"),
    maskCopyRange: get<HTMLButtonElement>(doc, "layer-tree-mask-copy-range"),
    maskPaint: get<HTMLButtonElement>(doc, "layer-tree-mask-paint"),
    maskLink: get<HTMLButtonElement>(doc, "layer-tree-mask-link"),
    maskInset: get<HTMLInputElement>(doc, "layer-tree-mask-inset"),
    maskFeather: get<HTMLInputElement>(doc, "layer-tree-mask-feather"),
    maskSmooth: get<HTMLInputElement>(doc, "layer-tree-mask-smooth"),
    defringe: get<HTMLInputElement>(doc, "layer-tree-defringe"),
    shadow: get<HTMLInputElement>(doc, "layer-tree-shadow"),
    shadowColor: get<HTMLInputElement>(doc, "layer-tree-shadow-color"),
    shadowDensity: get<HTMLInputElement>(doc, "layer-tree-shadow-density"),
    shadowX: get<HTMLInputElement>(doc, "layer-tree-shadow-x"),
    shadowY: get<HTMLInputElement>(doc, "layer-tree-shadow-y"),
    shadowBlur: get<HTMLInputElement>(doc, "layer-tree-shadow-blur"),
    stroke: get<HTMLInputElement>(doc, "layer-tree-stroke"),
    strokeColor: get<HTMLInputElement>(doc, "layer-tree-stroke-color"),
    strokeWidth: get<HTMLInputElement>(doc, "layer-tree-stroke-width"),
    strokeOpacity: get<HTMLInputElement>(doc, "layer-tree-stroke-opacity"),
    addPhoto: get<HTMLButtonElement>(doc, "layer-tree-add-photo"),
    addPhotoSources: get(doc, "layer-add-photo-sources"),
    addPhotoFile: get<HTMLButtonElement>(doc, "layer-add-photo-file"),
    addPhotoVersion: get<HTMLButtonElement>(doc, "layer-add-photo-version"),
    addPhotoCancel: get<HTMLButtonElement>(doc, "layer-add-photo-cancel"),
    addPhotoVersions: get(doc, "layer-add-photo-versions"),
    addPhotoVersionList: get<HTMLSelectElement>(doc, "layer-add-photo-version-list"),
    addPhotoVersionApply: get<HTMLButtonElement>(doc, "layer-add-photo-version-apply"),
    addPhotoVersionCancel: get<HTMLButtonElement>(doc, "layer-add-photo-version-cancel"),
    addPhotoHint: get(doc, "layer-add-photo-hint"),
    addSolid: get<HTMLButtonElement>(doc, "layer-tree-add-solid"),
    addSolidRow: get(doc, "layer-add-solid-row"),
    addSolidColor: get<HTMLInputElement>(doc, "layer-add-solid-color"),
    addSolidApply: get<HTMLButtonElement>(doc, "layer-add-solid-apply"),
    addSolidCancel: get<HTMLButtonElement>(doc, "layer-add-solid-cancel"),
    addGroup: get<HTMLButtonElement>(doc, "layer-tree-add-group"),
    addAdjust: get<HTMLButtonElement>(doc, "layer-tree-add-adjust"),
    addRepair: get<HTMLButtonElement>(doc, "layer-tree-add-repair"),
    bgTry: get<HTMLButtonElement>(doc, "layer-tree-bg-try"),
    bgCopyMask: get<HTMLButtonElement>(doc, "layer-tree-bg-copy-mask"),
    bgCheckDark: get<HTMLButtonElement>(doc, "layer-tree-bg-check-dark"),
    bgCheckLight: get<HTMLButtonElement>(doc, "layer-tree-bg-check-light"),
    bgCheckNormal: get<HTMLButtonElement>(doc, "layer-tree-bg-check-normal"),
    bgHint: get(doc, "layer-tree-bg-hint"),
    bgSources: get(doc, "layer-tree-bg-sources"),
    bgSolid: get<HTMLButtonElement>(doc, "layer-tree-bg-solid"),
    bgFile: get<HTMLButtonElement>(doc, "layer-tree-bg-file"),
    bgSaved: get<HTMLButtonElement>(doc, "layer-tree-bg-saved"),
    bgSourcesCancel: get<HTMLButtonElement>(doc, "layer-tree-bg-sources-cancel"),
    bgCommit: get<HTMLButtonElement>(doc, "layer-tree-bg-commit"),
    bgCancel: get<HTMLButtonElement>(doc, "layer-tree-bg-cancel"),
    matchEv: get<HTMLInputElement>(doc, "layer-tree-match-ev"),
    matchTemp: get<HTMLInputElement>(doc, "layer-tree-match-temp"),
    matchAdopt: get<HTMLButtonElement>(doc, "layer-tree-match-adopt"),
    duplicate: get<HTMLButtonElement>(doc, "layer-tree-duplicate"),
    clip: get<HTMLButtonElement>(doc, "layer-tree-clip"),
    background: get<HTMLButtonElement>(doc, "layer-tree-background"),
    remove: get<HTMLButtonElement>(doc, "layer-tree-remove"),
    group: get<HTMLButtonElement>(doc, "layer-tree-group"),
    ungroup: get<HTMLButtonElement>(doc, "layer-tree-ungroup"),
    moveUp: get<HTMLButtonElement>(doc, "layer-tree-move-up"),
    moveDown: get<HTMLButtonElement>(doc, "layer-tree-move-down"),
    moveInto: get<HTMLButtonElement>(doc, "layer-tree-move-into"),
    moveOut: get<HTMLButtonElement>(doc, "layer-tree-move-out"),
    clearLink: get<HTMLButtonElement>(doc, "layer-tree-clear-link"),
    status: get(doc, "layer-tree-status"),
    diagnostic: get(doc, "layer-tree-diagnostic"),
    diagnosticText: get(doc, "layer-tree-diagnostic-text"),
    relinkSource: get<HTMLButtonElement>(doc, "layer-tree-relink-source"),
    replaceSource: get<HTMLButtonElement>(doc, "layer-tree-replace-source"),
  };

  function panelStatus(text: string) {
    setText(el.status, text);
  }

  function showError(err: unknown) {
    const text = messageOf(err);
    panelStatus(text);
    if (text) host.fail(text);
  }

  function currentTree(): LayerTree | null {
    const raw = host.getDocument()?.layer_composition ?? null;
    return raw ? treeFromWire(raw) : null;
  }

  const controller = createLayerTreeController({
    currentTree,
    applyTree: async (next: LayerTree) => {
      const ctx = host.readContext();
      let out: any;
      try {
        out = await host.invoke("prod_layer_tree_set", {
          req: { tree: treeToWire(next), activation: ctx.activationId },
        });
      } catch (err) {
        showError(err);
        return false;
      }
      if (ctx.activationId !== host.getActivationId()) return false;
      if (out?.document) host.setDocument(out.document);
      if (out?.revision != null) host.setRevision(out.revision);
      if (out?.renderGeneration != null) host.setEditGeneration(out.renderGeneration);
      void host.refreshVariantIdentity();
      render();
      await host.requestPreview();
      void host.refreshStatus?.();
      return true;
    },
    status: (text: string) => {
      panelStatus(text);
      if (text && /^layer_composition\./.test(text)) host.fail(messageOf(text));
    },
  });

  function renderLegacy() {
    if (!legacyEl.list) return;
    const stack = host.getDocument()?.composition ? stackFromWire(host.getDocument().composition) : null;
    const layers = stack?.layers ?? [];
    if (legacyEl.enabled) legacyEl.enabled.checked = Boolean(stack?.enabled);
    if (legacyEl.addImage) legacyEl.addImage.disabled = false;
    legacyEl.list.replaceChildren();
    for (const layer of layers) {
      const row = doc.createElement("div");
      row.className = "layer-row";
      row.dataset.layerId = String(layer.id);
      const kind = contentKind(layer);
      const label = doc.createElement("span");
      label.textContent = `#${layer.id} ${kind}${layer.background ? " · 背景" : ""}`;
      const vis = doc.createElement("input");
      vis.type = "checkbox";
      vis.checked = Boolean(layer.visible);
      vis.title = "显隐";
      vis.addEventListener("change", () => void layerController.setVisible(layer.id, vis.checked));
      const opacity = doc.createElement("input");
      opacity.type = "range";
      opacity.min = "0";
      opacity.max = "100";
      opacity.value = String(layer.opacity ?? 100);
      opacity.title = "透明度";
      opacity.addEventListener("change", () => void layerController.setOpacity(layer.id, Number(opacity.value)));
      const bg = doc.createElement("button");
      bg.type = "button";
      bg.textContent = "设为背景";
      bg.disabled = Boolean(layer.background);
      bg.addEventListener("click", () => void layerController.setBackground(layer.id));
      row.append(label, vis, opacity, bg);
      if (kind !== "solid") {
        const posX = doc.createElement("input");
        posX.type = "number";
        posX.min = "0";
        posX.max = "1000";
        posX.step = "50";
        posX.value = String(layer.transform?.center_x_permille ?? 500);
        posX.title = "水平位置";
        posX.setAttribute("aria-label", `层${layer.id}水平位置`);
        posX.addEventListener("change", () =>
          void layerController.setTransform(layer.id, { center_x_permille: Number(posX.value) }));
        row.append(posX);
      }
      if (kind === "image") {
        const relink = doc.createElement("button");
        relink.type = "button";
        relink.textContent = "重新定位…";
        relink.addEventListener("click", () => void pickFile({ kind: "relink", layerId: layer.id }));
        const replace = doc.createElement("button");
        replace.type = "button";
        replace.textContent = "替换素材…";
        replace.addEventListener("click", () => void pickFile({ kind: "replace", layerId: layer.id }));
        row.append(relink, replace);
      }
      legacyEl.list.append(row);
    }
  }

  function applyThumb(
    btn: El | null | undefined,
    url: string | undefined,
    error: string | undefined,
    label: string,
  ) {
    if (!btn) return;
    btn.replaceChildren();
    if (url) {
      const img = doc.createElement("img");
      img.className = "layer-thumb-img";
      img.src = url;
      img.alt = label;
      btn.append(img);
    } else {
      const span = doc.createElement("span");
      span.className = "layer-thumb-fallback";
      span.textContent = error ? "!" : label.slice(0, 1);
      btn.append(span);
    }
    btn.dataset.thumbState = url ? "ready" : error ? "error" : "loading";
    btn.title = error ? `${label}：小图加载失败` : label;
  }

  const thumbs = createLayerThumbLoader({
    invoke: host.invoke,
    readContext: host.readContext,
    onUpdate: (id, entry: LayerThumbEntry) => {
      const line = Array.from(el.list?.children ?? []).find((c: any) => c.dataset?.nodeId === String(id)) as any;
      if (!line) return;
      const content = Array.from(line.children ?? []).find((c: any) => c.dataset?.focus === "content") as any;
      const mask = Array.from(line.children ?? []).find((c: any) => c.dataset?.focus === "mask") as any;
      if (content?.dataset.thumbKey === entry.key) applyThumb(content, entry.contentUrl, entry.error, "内容");
      if (mask?.dataset.thumbKey === entry.key) applyThumb(mask, entry.maskUrl, entry.error, "蒙版");
    },
  });

  let dragNodeId: number | null = null;
  let lastActivation: number | null = null;
  let diagnostics = new Map<number, LayerDiagnosticWire>();
  let diagGen = 0;

  function applyDiagnosticsToDom() {
    for (const line of Array.from(el.list?.children ?? [])) {
      const row = line as any;
      const d = diagnostics.get(Number(row.dataset?.nodeId));
      if (d && d.status !== "ok") {
        row.dataset.sourceError = d.status;
        row.title = `${d.reason}；${d.nextStep}`;
      } else {
        delete row.dataset.sourceError;
      }
    }
    const sel = controller.selectedNode();
    const d = sel ? diagnostics.get(sel.id) : undefined;
    const broken = Boolean(d && d.status !== "ok");
    setHidden(el.diagnostic, !broken);
    if (broken && d) {
      setText(el.diagnosticText, `${d.reason} · ${d.nextStep}`);
      if (el.relinkSource) el.relinkSource.disabled = d.status !== "missing";
      if (el.replaceSource) el.replaceSource.disabled = d.status !== "missing";
    }
  }

  async function refreshDiagnostics() {
    const gen = ++diagGen;
    const out = await host.invoke("prod_layer_source_diagnostics").catch(() => ({ nodes: [] }));
    if (gen !== diagGen) return;
    diagnostics = new Map<number, LayerDiagnosticWire>(
      (Array.isArray(out?.nodes) ? out.nodes : []).map((n: LayerDiagnosticWire) => [n.nodeId, n]),
    );
    applyDiagnosticsToDom();
  }
  const canvasGesture = createLayerCanvasGesture({
    onCommit: (nodeId, transform) => {
      const sel = findNode(currentTree(), nodeId);
      if (controller.state.target === "mask" && sel?.mask) {
        const base = sel.mask.detached_transform ?? sel.transform ?? {};
        return controller.setMask(nodeId, setMaskDetachedTransform(sel.mask, base, { ...transform }));
      }
      return controller.setTransform(nodeId, { ...transform });
    },
    onPreview: (_nodeId, transform) => {
      if (el.cx) el.cx.value = String(transform.center_x_permille);
      if (el.cy) el.cy.value = String(transform.center_y_permille);
      if (el.scale) el.scale.value = String(transform.scale_percent);
    },
  });

  let gestureBox: LayerGestureBox | null = null;
  function canTransformNode(node: LayerNode | null | undefined): boolean {
    if (!node || node.id === ROOT_ID || node.locked) return false;
    const k = nodeKind(node);
    return k === "photo" || k === "group" || k === "solid";
  }
  function contentGestureIdentity(): LayerGestureIdentity {
    const ctx = host.readContext();
    return {
      nodeId: controller.state.selected ?? 0,
      activation: ctx.activationId,
      revision: ctx.revision,
      generation: controller.state.generation,
    };
  }
  function beginContentGesture(pointer: Point, box: LayerGestureBox, kind: "move" | "scale"): boolean {
    const sel = controller.selectedNode();
    if (!canTransformNode(sel)) return false;
    const inMask = controller.state.target === "mask" && Boolean(sel!.mask);
    const t = inMask ? (sel!.mask!.detached_transform ?? sel!.transform ?? {}) : (sel!.transform ?? {});
    const base: LayerTransformValues = {
      center_x_permille: t.center_x_permille ?? 500,
      center_y_permille: t.center_y_permille ?? 500,
      scale_percent: t.scale_percent ?? 100,
      angle_millideg: t.angle_millideg ?? 0,
      flip_h: Boolean(t.flip_h),
      flip_v: Boolean(t.flip_v),
    };
    gestureBox = { ...box };
    canvasGesture.begin(contentGestureIdentity(), base, kind, pointer, box);
    return true;
  }
  function drawContentHandles(ctx: CanvasRenderingContext2D) {
    const box = gestureBox;
    if (!box) return;
    const handles = handlesOf(box);
    const maskMode = controller.state.target === "mask";
    ctx.save();
    ctx.strokeStyle = maskMode ? "#5ba8ff" : "#f2c14e";
    ctx.lineWidth = 1.5;
    ctx.strokeRect(box.x, box.y, box.width, box.height);
    for (const h of handles) {
      ctx.fillStyle = h.kind === "center" ? (maskMode ? "#5ba8ff" : "#f2c14e") : "#1c1c1c";
      ctx.fillRect(h.x - 5, h.y - 5, 10, 10);
      ctx.strokeRect(h.x - 5, h.y - 5, 10, 10);
    }
    ctx.restore();
  }
  function cancelContentGesture() {
    canvasGesture.cancel();
    gestureBox = null;
  }
  function canvasMode(): "content" | "mask" | null {
    const sel = controller.selectedNode();
    if (!sel || !canTransformNode(sel)) return null;
    return controller.state.target === "mask" ? "mask" : "content";
  }

  function renderTree() {
    if (!el.box) return;
    const activation = host.readContext().activationId;
    if (lastActivation !== null && lastActivation !== activation) thumbs.invalidate();
    lastActivation = activation;
    const tree = currentTree();
    // 常驻图层面板：有树显示树，无树显示主图行占位与同一面板的旧栈兼容入口。
    setHidden(el.box, false);
    setHidden(el.empty, Boolean(tree));
    setHidden(el.summary, !tree);
    setHidden(el.details, !tree);
    const legacyBox = get(doc, "layers-legacy-box");
    setHidden(legacyBox, Boolean(tree));

    if (!tree || !el.list) {
      renderLegacy();
      return;
    }
    const rows = displayRows(tree, controller.state.folded);
    if (controller.state.selected == null || !findNode(tree, controller.state.selected)) {
      controller.state.selected = rows[0]?.node.id ?? null;
    }
    const selected = controller.state.selected;
    const thumbRequests: Array<{ id: number; key: string }> = [];
    el.list.replaceChildren();
    for (const row of rows) {
      const n = row.node;
      const isGroup = nodeKind(n) === "group";
      const folded = controller.state.folded.has(n.id);
      const isSelected = n.id === selected;
      const line = doc.createElement("div");
      line.className = "layer-row";
      line.dataset.nodeId = String(n.id);
      line.style.paddingLeft = `${row.depth * 12}px`;
      line.setAttribute("role", "listitem");
      line.setAttribute("aria-selected", String(isSelected));
      if (isSelected) line.dataset.selected = "1";
      if (n.visible === false || row.parentHidden) line.dataset.hiddenLayer = "1";
      if (n.background_for != null) {
        const siblings = locateNode(tree, n.id)?.parent.children ?? [];
        const subject = siblings.find((c) => c.id === n.background_for);
        const subAt = siblings.findIndex((c) => c.id === n.background_for);
        const bgAt = siblings.findIndex((c) => c.id === n.id);
        if (!subject || subAt < 0 || subAt !== bgAt + 1) {
          line.dataset.invalidLink = "1";
          line.title = "背景关联无效或位置不符；请解除关联或重新指定。";
        }
      }
      (line as any).draggable = true;
      (line as any).addEventListener("dragstart", (event: any) => {
        dragNodeId = n.id;
        event.dataTransfer?.setData?.("text/plain", String(n.id));
      });
      (line as any).addEventListener("dragover", (event: any) => {
        if (dragNodeId == null || dragNodeId === n.id) return;
        const rect = (event.currentTarget as HTMLElement).getBoundingClientRect?.();
        const upper = rect ? event.clientY < rect.top + rect.height / 2 : false;
        line.dataset.drop = upper ? "above" : "below";
        event.preventDefault?.();
      });
      (line as any).addEventListener("dragleave", () => { delete line.dataset.drop; });
      (line as any).addEventListener("drop", (event: any) => {
        const from = dragNodeId ?? Number(event.dataTransfer?.getData?.("text/plain"));
        dragNodeId = null;
        const where = line.dataset.drop === "above" ? "above" : "below";
        delete line.dataset.drop;
        if (Number.isFinite(from) && from !== n.id) {
          void controller.moveNode(from, { kind: where, targetId: n.id });
        }
        event.preventDefault?.();
      });
      (line as any).addEventListener("dragend", () => {
        dragNodeId = null;
        for (const child of Array.from(el.list?.children ?? [])) delete (child as any).dataset?.drop;
      });

      const fold = doc.createElement("button");
      fold.type = "button";
      fold.className = "layer-fold";
      fold.textContent = isGroup ? (folded ? "▸" : "▾") : "";
      fold.disabled = !isGroup;
      fold.setAttribute("aria-label", `${folded ? "展开" : "折叠"}${n.name || "组"}`);
      fold.setAttribute("aria-expanded", String(!folded));
      fold.addEventListener("click", () => { controller.toggleFold(n.id); render(); });

      const vis = doc.createElement("input");
      vis.type = "checkbox";
      vis.className = "layer-visible";
      vis.checked = n.visible !== false;
      vis.title = "显隐";
      vis.setAttribute("aria-label", `${n.name || `#${n.id}`} 显隐`);
      vis.addEventListener("change", () => { void controller.setFlag(n.id, "visible", vis.checked); });

      const contentBtn = doc.createElement("button");
      contentBtn.type = "button";
      contentBtn.className = "layer-focus";
      contentBtn.dataset.focus = "content";
      contentBtn.title = "内容";
      contentBtn.setAttribute("aria-label", `${n.name || `#${n.id}`} 内容`);
      contentBtn.setAttribute("aria-pressed", String(isSelected && controller.state.target === "content"));
      contentBtn.addEventListener("click", () => { cancelContentGesture(); controller.select(n.id, "content"); render(); });

      const maskBtn = doc.createElement("button");
      maskBtn.type = "button";
      maskBtn.className = "layer-focus layer-mask-focus";
      maskBtn.dataset.focus = "mask";
      if (n.mask?.object_id) maskBtn.dataset.hasMask = "1";
      maskBtn.disabled = !canHaveMask(n);
      maskBtn.title = "蒙版";
      maskBtn.setAttribute("aria-label", `${n.name || `#${n.id}`} 蒙版`);
      maskBtn.setAttribute("aria-pressed", String(isSelected && controller.state.target === "mask"));
      maskBtn.addEventListener("click", () => { cancelContentGesture(); controller.select(n.id, "mask"); render(); });

      const label = doc.createElement("button");
      label.type = "button";
      label.className = "layer-name";
      label.textContent = n.name || `#${n.id}`;
      label.addEventListener("click", () => {
        cancelContentGesture();
        controller.select(n.id, isSelected ? controller.state.target : "content");
        render();
      });

      const lock = doc.createElement("button");
      lock.type = "button";
      lock.className = "layer-lock";
      lock.textContent = n.locked ? "锁" : "未锁";
      lock.title = n.locked ? "已锁定，点击解锁" : "未锁定，点击锁定";
      lock.setAttribute("aria-label", `${n.name || `#${n.id}`} ${n.locked ? "解锁" : "锁定"}`);
      lock.setAttribute("aria-pressed", String(Boolean(n.locked)));
      lock.addEventListener("click", () => { void controller.setFlag(n.id, "locked", !n.locked); });

      const kind = doc.createElement("span");
      kind.className = "tool-hint layer-kind";
      kind.textContent = layerKindLabel(n);
      const thumbKey = thumbKeyOf(n, host.readContext().revision);
      contentBtn.dataset.thumbKey = thumbKey;
      maskBtn.dataset.thumbKey = thumbKey;
      thumbRequests.push({ id: n.id, key: thumbKey });
      const entry = thumbs.get(n.id, thumbKey);
      applyThumb(contentBtn, entry.contentUrl, entry.error, "内容");
      applyThumb(maskBtn, entry.maskUrl, entry.error, "蒙版");
      const stepUp = doc.createElement("button");
      stepUp.type = "button";
      stepUp.className = "layer-step";
      stepUp.textContent = "↑";
      stepUp.title = "上移一层";
      stepUp.setAttribute("aria-label", `${n.name || `#${n.id}`} 上移`);
      stepUp.addEventListener("click", () => {
        controller.select(n.id, controller.state.target);
        void controller.stepMove(n.id, "up");
      });
      const stepDown = doc.createElement("button");
      stepDown.type = "button";
      stepDown.className = "layer-step";
      stepDown.textContent = "↓";
      stepDown.title = "下移一层";
      stepDown.setAttribute("aria-label", `${n.name || `#${n.id}`} 下移`);
      stepDown.addEventListener("click", () => {
        controller.select(n.id, controller.state.target);
        void controller.stepMove(n.id, "down");
      });
      line.append(fold, vis, contentBtn, maskBtn, label, lock, stepUp, stepDown, kind);
      el.list.append(line);
    }
    thumbs.request(thumbRequests);
    applyDiagnosticsToDom();
    void refreshDiagnostics();
    const sel = controller.selectedNode();
    if (el.summaryName) el.summaryName.textContent = sel?.name || `#${sel?.id ?? ""}`;
    if (el.summaryTarget) {
      if (sel && isEffect(sel)) {
        const parent = locateNode(tree, sel.id)?.parent;
        el.summaryTarget.textContent = `作用于 ${parent && parent.id !== ROOT_ID ? (parent.name || `#${parent.id}`) : "整幅合成"}`;
      } else {
        const focus = controller.state.target === "mask" ? "蒙版" : "内容";
        el.summaryTarget.textContent = `${layerKindLabel(sel)} · ${focus}`;
      }
    }
    if (el.summaryFocusContent) {
      el.summaryFocusContent.setAttribute("aria-pressed", String(controller.state.target === "content"));
      el.summaryFocusContent.disabled = !canHaveMask(sel);
    }
    if (el.summaryFocusMask) {
      el.summaryFocusMask.setAttribute("aria-pressed", String(controller.state.target === "mask"));
      el.summaryFocusMask.disabled = !canHaveMask(sel);
    }
    if (el.summaryOpacity) el.summaryOpacity.value = String(sel?.opacity ?? 100);
    if (el.summaryBlend) el.summaryBlend.value = sel?.blend ?? "Normal";
    const hasSel = Boolean(sel && sel.id !== ROOT_ID);
    setHidden(el.props, !hasSel);
    if (sel) {
      if (el.name) el.name.value = sel.name ?? "";
      if (el.opacity) el.opacity.value = String(sel.opacity ?? 100);
      if (el.blend) el.blend.value = sel.blend ?? "Normal";
      if (el.visible) el.visible.checked = sel.visible !== false;
      if (el.locked) el.locked.checked = Boolean(sel.locked);
    }
    const isAdjustment = Boolean(sel && nodeKind(sel) === "adjustment");
    setHidden(el.adjustment, !isAdjustment);
    if (isAdjustment && sel) {
      const parent = locateNode(tree, sel.id)?.parent;
      if (el.adjustTarget) {
        el.adjustTarget.replaceChildren();
        const rootOpt = doc.createElement("option");
        rootOpt.value = String(ROOT_ID);
        rootOpt.textContent = "整幅合成";
        el.adjustTarget.append(rootOpt);
        for (const node of allNodes(tree)) {
          if (node.id === ROOT_ID || !isContent(node)) continue;
          const option = doc.createElement("option");
          option.value = String(node.id);
          option.textContent = node.name || `#${node.id}`;
          el.adjustTarget.append(option);
        }
        el.adjustTarget.value = String(parent?.id ?? ROOT_ID);
      }
      const p = sel.content?.params ?? {};
      const setNum = (input: HTMLInputElement | null, value: unknown) => {
        if (input) input.value = String(value ?? 0);
      };
      setNum(el.adjustExposure, p.exposure_ev);
      setNum(el.adjustHighlights, p.highlights);
      setNum(el.adjustShadows, p.shadows);
      setNum(el.adjustTemperature, p.temperature);
      setNum(el.adjustTint, p.tint);
      setNum(el.adjustSaturation, p.saturation);
      setNum(el.adjustSoften, p.soften_permille);
    }
    const canTransform = canTransformNode(sel);
    setHidden(el.transform, !canTransform);
    const canMask = canHaveMask(sel);
    setHidden(el.maskBox, !canMask);
    setHidden(get(doc, "layer-tree-bg"), !tree);
    const draft = controller.state.draft;
    if (draft && host.candidateFrameInfo) {
      const info = host.candidateFrameInfo();
      controller.confirmCandidateFrame(info.gen, info.normalMode);
    }
    const canAdopt = Boolean(draft && draft.frameReady && draft.checkBase === "none");
    if (el.bgCommit) el.bgCommit.disabled = !canAdopt;
    if (el.bgCancel) el.bgCancel.disabled = !draft;
    if (el.bgHint) {
      setText(el.bgHint, !draft ? ""
        : draft.checkBase !== "none" ? "正在检查边缘底色；切回正常合成并看到当前候选帧后才可采用。"
        : draft.frameReady ? "当前候选的正常合成帧已呈现，可核对发丝与边缘后采用。"
        : "正在等待当前候选的正常合成帧；检查底与失败帧不能解锁采用。");
    }
    if (canMask && sel) {
      if (el.maskInset) el.maskInset.value = String(sel.mask?.inset ?? 0);
      if (el.maskFeather) el.maskFeather.value = String(sel.mask?.feather ?? 0);
      if (el.maskSmooth) el.maskSmooth.value = String(sel.mask?.smooth ?? 0);
      if (el.defringe) el.defringe.checked = Boolean(sel.mask?.defringe);
    }
    const sh = sel?.shadow;
    if (el.shadow) el.shadow.checked = Boolean(sh?.enabled);
    if (el.shadowColor) el.shadowColor.value = linearToSrgbHex(sh?.color);
    if (el.shadowDensity) el.shadowDensity.value = String(sh?.density_percent ?? 100);
    if (el.shadowX) el.shadowX.value = String(sh?.offset_x_permille ?? 0);
    if (el.shadowY) el.shadowY.value = String(sh?.offset_y_permille ?? 0);
    if (el.shadowBlur) el.shadowBlur.value = String(sh?.blur_permille ?? 0);
    const st = sel?.stroke as Record<string, unknown> | null | undefined;
    if (el.stroke) el.stroke.checked = Boolean(st?.enabled);
    if (el.strokeColor) el.strokeColor.value = linearToSrgbHex(st?.color as number[] | undefined);
    if (el.strokeWidth) el.strokeWidth.value = String(st?.width_permille ?? 12);
    if (el.strokeOpacity) el.strokeOpacity.value = String(st?.opacity_percent ?? 100);
    if (canTransform && sel?.transform) {
      const t = sel.transform;
      if (el.cx) el.cx.value = String(t.center_x_permille ?? 500);
      if (el.cy) el.cy.value = String(t.center_y_permille ?? 500);
      if (el.scale) el.scale.value = String(t.scale_percent ?? 100);
      if (el.angle) el.angle.value = String((t.angle_millideg ?? 0) / 1000);
      if (el.flipH) el.flipH.checked = Boolean(t.flip_h);
      if (el.flipV) el.flipV.checked = Boolean(t.flip_v);
    }
  }

  function render() {
    renderTree();
    renderLegacy();
  }

  async function importManagedAsset(intentKind: string): Promise<{ reference: any; name: string } | null> {
    const hint = await host.invoke("prod_boot_hint").catch(() => ({}));
    const preset = hint?.fix08Asset;
    const presetIntent = hint?.fix08AssetIntent;
    let path: string | undefined;
    if (preset && (!presetIntent || presetIntent === intentKind)) {
      path = preset;
    } else {
      const chosen = await host.invoke("plugin:dialog|open", {
        options: { multiple: false, filters: [{ name: "图片", extensions: ["png", "jpg", "jpeg"] }] },
      });
      path = Array.isArray(chosen) ? chosen[0] : chosen;
    }
    if (!path) return null;
    const name = String(path).split(/[\\/]/).pop() || "素材";
    legacyStatus("正在导入本机素材…");
    const reference = await layerController.importAsset(path, name);
    if (!reference) return null;
    return { reference, name };
  }

  let addBusy = false;
  async function commitAddedLayer(
    cmd: string,
    req: Record<string, unknown>,
    message: string,
  ): Promise<boolean> {
    if (addBusy) return false;
    const ctx = host.readContext();
    addBusy = true;
    try {
      const out = await host.invoke(cmd, {
        req: { ...req, activation: ctx.activationId },
      });
      if (ctx.activationId !== host.getActivationId()) return false;
      if (out?.document) host.setDocument(out.document);
      if (out?.revision != null) host.setRevision(out.revision);
      if (out?.renderGeneration != null) host.setEditGeneration(out.renderGeneration);
      void host.refreshVariantIdentity();
      if (out?.nodeId != null) controller.select(out.nodeId, "content");
      render();
      await host.requestPreview();
      void host.refreshStatus?.();
      panelStatus(message);
      return true;
    } catch (err) {
      showError(err);
      return false;
    } finally {
      addBusy = false;
    }
  }

  async function addPhotoLayer(source: unknown, name: string): Promise<boolean> {
    return commitAddedLayer(
      "prod_layer_add_photo",
      { name, source, insert: insertionTargetFor(currentTree(), controller.state.selected) },
      "已添加照片图层，可一步撤销。",
    );
  }

  async function addContentLayer(kind: unknown, name: string, message: string): Promise<boolean> {
    return commitAddedLayer(
      "prod_layer_add_content",
      { name, kind, insert: insertionTargetFor(currentTree(), controller.state.selected) },
      message,
    );
  }

  async function pickFile(intent: { kind: string; layerId?: number }) {
    const picked = await importManagedAsset(intent.kind);
    if (!picked) return;
    const { reference, name } = picked;
    if (intent.kind === "layer-add-photo") {
      await addPhotoLayer({ Managed: { asset: reference } }, name);
    } else if (intent.kind === "add") void layerController.addImage(reference);
    else if (intent.kind === "replace") void layerController.replaceAsset(intent.layerId ?? 0, reference);
    else if (intent.kind === "relink") {
      await layerController.relink(intent.layerId ?? 0, reference.locator);
      render();
    }
  }

  function closePhotoSources() {
    setHidden(el.addPhotoSources, true);
    setHidden(el.addPhotoVersions, true);
    setHidden(el.addSolidRow, true);
    setHidden(el.bgSources, true);
    setText(el.addPhotoHint, "");
  }

  function startBackgroundDraft(bg: LayerNode) {
    const sel = controller.selectedNode();
    if (!sel) return;
    const draft = controller.tryReplaceBackground(sel.id, bg);
    host.setCandidatePreview?.(draft);
    setHidden(el.bgSources, true);
    render();
  }

  async function openVersionPicker() {
    setHidden(el.addPhotoSources, true);
    setHidden(el.addPhotoVersions, false);
    const out = await host.invoke("prod_recent_work").catch(() => ({}));
    const cards = Array.isArray(out?.cards) ? out.cards : [];
    if (el.addPhotoVersionList) {
      el.addPhotoVersionList.replaceChildren();
      for (const card of cards) {
        const opt = doc.createElement("option");
        opt.value = String(card?.revisionToken ?? card?.primaryRevisionToken ?? "");
        opt.textContent = String(card?.name || card?.displayName || card?.displayPath || "已保存版本");
        el.addPhotoVersionList.append(opt);
      }
    }
    setText(el.addPhotoHint, "已保存版本画面需先生成固定快照；本机文件可直接添层。");
    if (el.addPhotoVersionApply) el.addPhotoVersionApply.disabled = true;
  }

  function bindEvents() {
    if (legacyEl.enabled) {
      legacyEl.enabled.addEventListener("change", () => void layerController.setEnabled(legacyEl.enabled!.checked));
    }
    if (legacyEl.diagnose) {
      legacyEl.diagnose.addEventListener("click", () => { void layerController.diagnose().then(render); });
    }
    if (legacyEl.templatePhotoCard) {
      legacyEl.templatePhotoCard.addEventListener("click", () => {
        const cutout = Array.isArray(host.getDocument()?.local_regions)
          && host.getDocument().local_regions.some((r: any) => r.enabled && r.geometry?.auto_kind === "subject");
        void layerController.previewTemplate(cutout).then(() => {
          if (legacyEl.templateApply) legacyEl.templateApply.disabled = false;
          if (legacyEl.templateCancel) legacyEl.templateCancel.disabled = false;
        });
      });
    }
    if (legacyEl.templateApply) {
      legacyEl.templateApply.addEventListener("click", () => {
        void layerController.confirmTemplate().then((out: any) => {
          if (legacyEl.templateApply) legacyEl.templateApply.disabled = true;
          if (legacyEl.templateCancel) legacyEl.templateCancel.disabled = true;
          if (out?.document) host.setDocument(out.document);
          if (out?.revision) host.setRevision(out.revision);
          void host.refreshVariantIdentity();
          render();
          void host.requestPreview();
        });
      });
    }
    if (legacyEl.templateCancel) {
      legacyEl.templateCancel.addEventListener("click", () => {
        layerController.cancelTemplate();
        if (legacyEl.templateApply) legacyEl.templateApply.disabled = true;
        if (legacyEl.templateCancel) legacyEl.templateCancel.disabled = true;
      });
    }
    if (legacyEl.importBtn) {
      legacyEl.importBtn.addEventListener("click", () => void pickFile({ kind: "import", layerId: 0 }));
    }
    if (legacyEl.addImage) {
      legacyEl.addImage.addEventListener("click", () => void pickFile({ kind: "add", layerId: 0 }));
    }
    const closeConvert = () => {
      if (legacyEl.convertApply) legacyEl.convertApply.disabled = true;
      if (legacyEl.convertCancel) legacyEl.convertCancel.disabled = true;
      setText(legacyEl.convertHint, "");
    };
    if (legacyEl.convertTry) {
      legacyEl.convertTry.addEventListener("click", () => {
        if (legacyEl.convertApply) legacyEl.convertApply.disabled = false;
        if (legacyEl.convertCancel) legacyEl.convertCancel.disabled = false;
        setText(legacyEl.convertHint, "将用原栈实际采用的已确认主体覆盖生成树蒙版，并互斥切换旧栈与树；确认后可用撤销恢复旧栈。");
      });
    }
    if (legacyEl.convertCancel) legacyEl.convertCancel.addEventListener("click", closeConvert);
    if (legacyEl.convertApply) {
      legacyEl.convertApply.addEventListener("click", () => {
        const ctx = host.readContext();
        const doc = host.getDocument();
        const ranges = Array.isArray(doc?.manual_masks)
          ? doc.manual_masks
          : (Array.isArray(doc?.local_regions) ? doc.local_regions : []);
        const range = ranges.find((r: any) => r.enabled !== false && r.object_id) ?? null;
        const cover = range ? {
          object_id: range.object_id,
          content_id: range.content_id ?? "",
          enabled: true,
          inset: range.inset ?? 0,
          smooth: range.smooth ?? 0,
          feather: range.feather ?? 0,
          defringe: Boolean(range.defringe),
        } : null;
        void host.invoke("prod_layer_convert_legacy_stack", {
          req: { activation: ctx.activationId, expectedRevision: ctx.revision, cover },
        }).then((out: any) => {
          if (ctx.activationId !== host.getActivationId()) return;
          if (out?.document) host.setDocument(out.document);
          if (out?.revision != null) host.setRevision(out.revision);
          if (out?.renderGeneration != null) host.setEditGeneration(out.renderGeneration);
          void host.refreshVariantIdentity();
          closeConvert();
          render();
          void host.requestPreview();
          panelStatus("已转换为图层树，可一步撤销恢复旧栈。");
        }).catch((err: unknown) => {
          showError(err);
          closeConvert();
        });
      });
    }

    const detailsToggle = el.detailsToggle;
    if (detailsToggle) {
      detailsToggle.addEventListener("click", () => {
        if (el.details) el.details.hidden = !el.details.hidden;
        detailsToggle.setAttribute("aria-expanded", String(!el.details?.hidden));
      });
    }
    if (el.summaryFocusContent) {
      el.summaryFocusContent.addEventListener("click", () => {
        const sel = controller.selectedNode();
        if (sel) { controller.select(sel.id, "content"); render(); }
      });
    }
    if (el.summaryFocusMask) {
      el.summaryFocusMask.addEventListener("click", () => {
        const sel = controller.selectedNode();
        if (sel && canHaveMask(sel)) { controller.select(sel.id, "mask"); render(); }
      });
    }
    if (el.list) {
      el.list.addEventListener("keydown", (event: KeyboardEvent) => {
        if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
        const tree = controller.tree();
        if (!tree) return;
        const rows = displayRows(tree, controller.state.folded);
        if (!rows.length) return;
        const at = rows.findIndex((r) => r.node.id === controller.state.selected);
        const next = Math.max(0, Math.min(rows.length - 1, at + (event.key === "ArrowDown" ? 1 : -1)));
        controller.select(rows[next].node.id, controller.state.target);
        render();
        event.preventDefault();
      });
    }
    const applySelected = (fn: (sel: LayerNode, value: any) => unknown, value: any) => {
      const sel = controller.selectedNode();
      if (sel) void fn(sel, value);
    };
    if (el.name) el.name.addEventListener("change", () => applySelected((s, v) => controller.rename(s.id, String(v)), el.name!.value));
    if (el.summaryOpacity) {
      el.summaryOpacity.addEventListener("change", () =>
        applySelected((s, v) => controller.setOpacity(s.id, Number(v)), el.summaryOpacity!.value));
    }
    if (el.summaryBlend) {
      el.summaryBlend.addEventListener("change", () =>
        applySelected((s, v) => controller.setBlend(s.id, v as LayerBlend), el.summaryBlend!.value));
    }
    if (el.opacity) el.opacity.addEventListener("change", () => applySelected((s, v) => controller.setOpacity(s.id, Number(v)), el.opacity!.value));
    if (el.blend) el.blend.addEventListener("change", () => applySelected((s, v) => controller.setBlend(s.id, v as LayerBlend), el.blend!.value));
    if (el.visible) el.visible.addEventListener("change", () => applySelected((s, v) => controller.setFlag(s.id, "visible", Boolean(v)), el.visible!.checked));
    if (el.locked) el.locked.addEventListener("change", () => applySelected((s, v) => controller.setFlag(s.id, "locked", Boolean(v)), el.locked!.checked));
    if (el.addPhoto) {
      el.addPhoto.addEventListener("click", () => {
        const show = !el.addPhotoSources || el.addPhotoSources.hidden;
        closePhotoSources();
        setHidden(el.addPhotoSources, !show);
      });
    }
    if (el.addPhotoFile) {
      el.addPhotoFile.addEventListener("click", () => {
        closePhotoSources();
        void pickFile({ kind: "layer-add-photo" });
      });
    }
    if (el.addPhotoVersion) {
      el.addPhotoVersion.addEventListener("click", () => void openVersionPicker());
    }
    if (el.addPhotoCancel) el.addPhotoCancel.addEventListener("click", closePhotoSources);
    if (el.addPhotoVersionCancel) el.addPhotoVersionCancel.addEventListener("click", closePhotoSources);
    if (el.addSolid) {
      el.addSolid.addEventListener("click", () => {
        const show = !el.addSolidRow || el.addSolidRow.hidden;
        closePhotoSources();
        setHidden(el.addSolidRow, !show);
      });
    }
    if (el.addSolidCancel) el.addSolidCancel.addEventListener("click", () => setHidden(el.addSolidRow, true));
    if (el.addSolidApply) {
      el.addSolidApply.addEventListener("click", () => {
        setHidden(el.addSolidRow, true);
        const color = srgbHexToLinear(el.addSolidColor?.value ?? "#808080");
        void addContentLayer({ Solid: { color, interpretation: 1 } }, "纯色", "已添加纯色图层，可一步撤销。");
      });
    }
    if (el.addGroup) {
      el.addGroup.addEventListener("click", () => {
        closePhotoSources();
        void addContentLayer("Group", "组", "已新建组，可继续往组内添加。");
      });
    }
    if (el.addAdjust) el.addAdjust.addEventListener("click", () => void controller.addAdjustment());
    if (el.adjustTarget) {
      el.adjustTarget.addEventListener("change", () =>
        applySelected((s, v) => controller.setAdjustmentTarget(s.id, Number(v)), el.adjustTarget!.value));
    }
    for (const [input, key] of [
      [el.adjustExposure, "exposure_ev"],
      [el.adjustHighlights, "highlights"],
      [el.adjustShadows, "shadows"],
      [el.adjustTemperature, "temperature"],
      [el.adjustTint, "tint"],
      [el.adjustSaturation, "saturation"],
      [el.adjustSoften, "soften_permille"],
    ] as const) {
      if (!input) continue;
      input.addEventListener("change", () =>
        applySelected((s, v) => controller.setAdjustmentParams(s.id, { [key]: Number(v) }), input.value));
    }
    if (el.bgTry) {
      el.bgTry.addEventListener("click", () => {
        closePhotoSources();
        setHidden(el.bgSources, !el.bgSources?.hidden);
      });
    }
    if (el.bgSourcesCancel) el.bgSourcesCancel.addEventListener("click", () => setHidden(el.bgSources, true));
    if (el.bgSolid) {
      el.bgSolid.addEventListener("click", () => {
        startBackgroundDraft({
          id: 999,
          name: "纯色背景",
          content: { kind: "solid", color: [0.5, 0.5, 0.5], interpretation: 1 },
          visible: true,
          opacity: 100,
          blend: "Normal",
          transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100, angle_millideg: 0, flip_h: false, flip_v: false, mask_linked: true },
          children: [],
        });
      });
    }
    if (el.bgFile) {
      el.bgFile.addEventListener("click", () => {
        void importManagedAsset("layer-bg-file").then((picked) => {
          if (!picked) return;
          startBackgroundDraft({
            id: 999,
            name: picked.name,
            content: { kind: "photo", source: { ManagedImage: { asset: picked.reference } } },
            visible: true,
            opacity: 100,
            blend: "Normal",
            transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100, angle_millideg: 0, flip_h: false, flip_v: false, mask_linked: true },
            children: [],
          });
        });
      });
    }
    if (el.bgSaved) {
      el.bgSaved.addEventListener("click", () => {
        setHidden(el.bgSources, true);
        panelStatus("已保存版本背景需先生成固定快照；本机文件与纯色可直接试用。");
      });
    }
    if (el.bgCopyMask) {
      el.bgCopyMask.addEventListener("click", () => {
        const doc = host.getDocument();
        const ranges = Array.isArray(doc?.manual_masks) ? doc.manual_masks : (Array.isArray(doc?.local_regions) ? doc.local_regions : []);
        const range = ranges.find((r: any) => r.enabled !== false && r.object_id) ?? ranges[0];
        if (!range?.object_id) {
          panelStatus("当前没有可复制的主体范围；请先识别或手画主体。");
          return;
        }
        applySelected((s) => controller.setMask(s.id, setEdge(maskFromObject(range.object_id, range.content_id ?? ""), {
          inset: range.inset ?? 0, smooth: range.smooth ?? 0, feather: range.feather ?? 0,
        })), null);
      });
    }
    for (const [button, base] of [
      [el.bgCheckDark, "dark"], [el.bgCheckLight, "light"], [el.bgCheckNormal, "none"],
    ] as const) {
      if (!button) continue;
      button.addEventListener("click", () => {
        controller.setCandidateCheckBase(base);
        host.setCandidatePreview?.(controller.state.draft);
        render();
      });
    }
    if (el.bgCommit) {
      el.bgCommit.addEventListener("click", () => {
        void Promise.resolve(controller.commitBackground()).then((ok) => {
          if (ok) host.setCandidatePreview?.(null);
          render();
        });
      });
    }
    if (el.bgCancel) {
      el.bgCancel.addEventListener("click", () => {
        controller.cancelDraft();
        host.setCandidatePreview?.(null);
        render();
      });
    }
    if (el.matchAdopt) {
      el.matchAdopt.addEventListener("click", () => {
        const sel = controller.selectedNode();
        if (!sel || nodeKind(sel) !== "photo") return;
        void controller.adoptMatch(sel.id, {
          exposure_ev: Number(el.matchEv?.value ?? 0),
          temperature: Number(el.matchTemp?.value ?? 0),
          tint: 0,
        }, "manual");
      });
    }
    if (el.addRepair) {
      el.addRepair.addEventListener("click", () => {
        const sel = controller.selectedNode();
        const photo = sel && nodeKind(sel) === "photo" ? sel : null;
        if (photo) void controller.addRepair(photo.id);
        else panelStatus("请先选中一张照片，再添加修复层。");
      });
    }
    if (el.duplicate) {
      el.duplicate.addEventListener("click", () => applySelected((s) => controller.duplicate(s.id), null));
    }
    for (const [input, key, conv] of [
      [el.cx, "center_x_permille", Number],
      [el.cy, "center_y_permille", Number],
      [el.scale, "scale_percent", Number],
      [el.angle, "angle_millideg", (v: string) => Math.round(Number(v) * 1000)],
    ] as const) {
      if (!input) continue;
      input.addEventListener("change", () =>
        applySelected((s, v) => controller.setTransform(s.id, { [key]: conv(v) }), input.value));
    }
    for (const [input, key] of [[el.flipH, "flip_h"], [el.flipV, "flip_v"]] as const) {
      if (!input) continue;
      input.addEventListener("change", () =>
        applySelected((s, v) => controller.setTransform(s.id, { [key]: Boolean(v) }), input.checked));
    }
    for (const [button, factory] of [[el.maskWhite, maskWhite], [el.maskBlack, maskBlack]] as const) {
      if (!button) continue;
      button.addEventListener("click", () => applySelected((s) => controller.setMask(s.id, factory()), null));
    }
    if (el.maskClear) {
      el.maskClear.addEventListener("click", () => applySelected((s) => controller.clearMask(s.id), null));
    }
    if (el.maskCopyRange) {
      el.maskCopyRange.addEventListener("click", () => {
        const sel = controller.selectedNode();
        if (!sel) return;
        const doc = host.getDocument();
        const ranges = Array.isArray(doc?.manual_masks)
          ? doc.manual_masks
          : (Array.isArray(doc?.local_regions) ? doc.local_regions : []);
        const candidate = ranges.find((r: any) => r.enabled !== false && r.object_id) ?? ranges[0];
        if (!candidate?.object_id) {
          panelStatus("当前没有可复制的命名范围；请先在局部工具中确认范围。");
          return;
        }
        const copied = setEdge(maskFromObject(candidate.object_id, candidate.content_id ?? ""), {
          inset: candidate.inset ?? 0,
          smooth: candidate.smooth ?? 0,
          feather: candidate.feather ?? 0,
        });
        copied.defringe = Boolean(candidate.defringe);
        void controller.setMask(sel.id, copied);
      });
    }
    if (el.maskPaint) {
      el.maskPaint.addEventListener("click", () => {
        const sel = controller.selectedNode();
        if (!sel) return;
        if (host.onMaskPaint) host.onMaskPaint(sel.id);
        else panelStatus(`图层 #${sel.id} 已设为蒙版目标；请在局部工具中补擦或绘画。`);
      });
    }
    if (el.maskLink) {
      el.maskLink.addEventListener("click", () =>
        applySelected((s) => controller.setMaskLinked(s.id, !(s.transform?.mask_linked !== false)), null));
    }
    for (const [input, key] of [[el.maskInset, "inset"], [el.maskFeather, "feather"], [el.maskSmooth, "smooth"]] as const) {
      if (!input) continue;
      input.addEventListener("change", () =>
        applySelected((s, v) => controller.setMask(s.id, setEdge(s.mask ?? null, {
          inset: key === "inset" ? Number(v) : undefined,
          smooth: key === "smooth" ? Number(v) : undefined,
          feather: key === "feather" ? Number(v) : undefined,
        })), input.value));
    }
    if (el.defringe) {
      el.defringe.addEventListener("change", () =>
        applySelected((s, v) => controller.setMask(s.id, {
          object_id: "", content_id: "", enabled: true, inset: 0, smooth: 0, feather: 0,
          ...(s.mask ?? {}), defringe: Boolean(v),
        }), el.defringe!.checked));
    }
    const commitShadow = () => {
      const sel = controller.selectedNode();
      if (!sel) return;
      const enabled = Boolean(el.shadow?.checked);
      void controller.setShadow(sel.id, {
        enabled,
        offset_x_permille: Number(el.shadowX?.value ?? 0),
        offset_y_permille: Number(el.shadowY?.value ?? 0),
        blur_permille: Number(el.shadowBlur?.value ?? 0),
        color: srgbHexToLinear(el.shadowColor?.value ?? "#000000"),
        density_percent: enabled ? Math.max(0, Math.min(100, Number(el.shadowDensity?.value ?? 100))) : 0,
      });
    };
    for (const input of [el.shadow, el.shadowColor, el.shadowDensity, el.shadowX, el.shadowY, el.shadowBlur]) {
      if (input) input.addEventListener("change", commitShadow);
    }
    const commitStroke = () => {
      const sel = controller.selectedNode();
      if (!sel) return;
      void controller.setStroke(sel.id, {
        enabled: Boolean(el.stroke?.checked),
        color: srgbHexToLinear(el.strokeColor?.value ?? "#000000"),
        width_permille: Math.max(0, Math.min(200, Number(el.strokeWidth?.value ?? 12))),
        opacity_percent: Math.max(0, Math.min(100, Number(el.strokeOpacity?.value ?? 100))),
      });
    };
    for (const input of [el.stroke, el.strokeColor, el.strokeWidth, el.strokeOpacity]) {
      if (input) input.addEventListener("change", commitStroke);
    }
    if (el.clip) el.clip.addEventListener("click", () => applySelected((s) => controller.setClip(s.id), null));
    if (el.background) {
      el.background.addEventListener("click", () => {
        const sel = controller.selectedNode();
        const tree = controller.tree();
        if (!sel || !tree) return;
        const subject = primaryPhoto(tree);
        if (subject && sel.id !== subject.id) void controller.setBackgroundFor(sel.id, subject.id);
      });
    }
    if (el.remove) el.remove.addEventListener("click", () => applySelected((s) => controller.remove(s.id), null));
    if (el.group) {
      el.group.addEventListener("click", () => {
        const ids = flatRows(controller.tree()).filter((r) => r.depth === 0).map((r) => r.node.id);
        if (ids.length >= 2) void controller.group(ids);
      });
    }
    if (el.ungroup) el.ungroup.addEventListener("click", () => applySelected((s) => controller.ungroup(s.id), null));
    if (el.moveUp) el.moveUp.addEventListener("click", () => applySelected((s) => controller.stepMove(s.id, "up"), null));
    if (el.moveDown) el.moveDown.addEventListener("click", () => applySelected((s) => controller.stepMove(s.id, "down"), null));
    if (el.moveInto) {
      el.moveInto.addEventListener("click", () => {
        const sel = controller.selectedNode();
        const tree = controller.tree();
        if (!sel || !tree) return;
        const loc = locateNode(tree, sel.id);
        const group = loc?.parent.children?.find((c) => nodeKind(c) === "group" && c.id !== sel.id);
        if (group) void controller.moveNode(sel.id, { kind: "inside", targetId: group.id });
        else panelStatus("同层没有可移入的组；请先新建组。");
      });
    }
    if (el.moveOut) {
      el.moveOut.addEventListener("click", () => applySelected((s) => controller.moveNode(s.id, { kind: "outside" }), null));
    }
    if (el.clearLink) {
      el.clearLink.addEventListener("click", () => applySelected((s) => controller.clearBackgroundFor(s.id), null));
    }
    async function relinkSelected(allowReplace: boolean) {
      const sel = controller.selectedNode();
      if (!sel) return;
      const hint = await host.invoke("prod_boot_hint").catch(() => ({}));
      let path: string | undefined = hint?.fix08Asset;
      if (!path || (hint?.fix08AssetIntent && hint.fix08AssetIntent !== "layer-relink")) {
        const chosen = await host.invoke("plugin:dialog|open", { options: { multiple: false } });
        path = Array.isArray(chosen) ? chosen[0] : chosen;
      }
      if (!path) return;
      const ctx = host.readContext();
      try {
        const out = await host.invoke("prod_layer_tree_relink_source", {
          req: { activation: ctx.activationId, nodeId: sel.id, path, allowReplace },
        });
        if (ctx.activationId !== host.getActivationId()) return;
        if (out?.document) host.setDocument(out.document);
        if (out?.revision != null) host.setRevision(out.revision);
        if (out?.renderGeneration != null) host.setEditGeneration(out.renderGeneration);
        void host.refreshVariantIdentity();
        render();
        await host.requestPreview();
        void host.refreshStatus?.();
      void host.refreshStatus?.();
        panelStatus(allowReplace ? "已显式替换该层素材；画面变化可一步撤销。" : "已按同身份重连该层素材。");
      } catch (err) {
        showError(err);
      }
    }
    if (el.relinkSource) el.relinkSource.addEventListener("click", () => void relinkSelected(false));
    if (el.replaceSource) el.replaceSource.addEventListener("click", () => void relinkSelected(true));
  }

  bindEvents();
  render();
  return {
    render,
    controller,
    invalidateLegacy: () => layerController.invalidate(),
    diagnoseLegacy: () => layerController.diagnose(),
    pickFile,
    invalidateThumbs: () => thumbs.invalidate(),
    dispose: () => thumbs.dispose(),
    contentGesture: () => canvasGesture,
    contentGestureIdentity,
    beginContentGesture,
    setGestureBox: (box) => { gestureBox = box; },
    activeGestureBox: () => gestureBox,
    drawContentHandles,
    cancelContentGesture,
    canvasMode,
  };
}
