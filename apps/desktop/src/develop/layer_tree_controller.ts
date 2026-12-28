// V4-18 · 图层树的状态与操作（严格 TypeScript）。只发整树补丁与只读投影，不承载像素、不做成像计算。
// 一次用户动作 = 一次补丁 = 一次可撤销步；切图／方案／工具／视口让在途回执退出。
// 数据口径与 core/src/layer_composition.rs 一致：根/组/照片/纯色/调整/修复，
// 自底向上存储，界面反向展示；剪贴按 ID 指向同组紧邻底层，背景按 ID 关联主体。

import * as layerMaskOps from "./layer_tree_mask.js";
import type { LayerMaskRef } from "./layer_tree_mask.js";
export type { LayerMaskRef } from "./layer_tree_mask.js";

export const ROOT_ID = 1;
export const MAX_NODES = 64;
export const MAX_LABEL_CHARS = 128;

export type LayerKind = "root" | "group" | "photo" | "solid" | "adjustment" | "repair" | "";
export type LayerTarget = "content" | "mask";
export type LayerBlend = "Normal" | "Multiply" | "Screen";

export interface LayerTransform {
  center_x_permille?: number;
  center_y_permille?: number;
  scale_percent?: number;
  angle_millideg?: number;
  flip_h?: boolean;
  flip_v?: boolean;
  mask_linked?: boolean;
  [key: string]: unknown;
}

export interface LayerShadow {
  enabled?: boolean;
  color?: number[];
  density_percent?: number;
  offset_x_permille?: number;
  offset_y_permille?: number;
  blur_permille?: number;
  [key: string]: unknown;
}

export interface LayerNodeContent {
  kind?: LayerKind;
  source?: unknown;
  color?: number[];
  interpretation?: number;
  params?: Record<string, unknown>;
  ref?: Record<string, unknown>;
  [key: string]: unknown;
}

export interface LayerNode {
  id: number;
  name?: string;
  kind?: unknown;
  content?: LayerNodeContent;
  visible?: boolean;
  locked?: boolean;
  opacity?: number;
  blend?: string;
  transform?: LayerTransform;
  mask?: LayerMaskRef | null;
  shadow?: LayerShadow | null;
  clip_to?: number | null;
  background_for?: number | null;
  children?: LayerNode[];
  [key: string]: unknown;
}

export interface LayerTree {
  version?: number;
  enabled?: boolean;
  template?: string;
  root: LayerNode;
  [key: string]: unknown;
}

export interface BackgroundOrigin {
  activationId?: number;
  workspaceId?: string;
  photoId?: string;
  sourceId?: string;
  sourceSha256?: string;
  variantId?: string;
  revisionToken?: string;
  revision?: number;
  editContext?: number;
  editGeneration?: number;
  [key: string]: unknown;
}

export interface BackgroundFrameCredential {
  planId: string;
  seq: number;
  revision: number;
  editGeneration?: number;
  activation: number;
  serviceGeneration: number;
}

export interface BackgroundMatchState {
  exposureEv: number;
  temperature: number;
  tint: number;
  useExposure: boolean;
  useColor: boolean;
  strength: number;
  sourceMark: string;
  active: boolean;
}

export interface BackgroundDraft {
  subjectId: number;
  background: LayerNode;
  note: string;
  candidateGen: number;
  frameReady: boolean;
  checkBase: "none" | "dark" | "light";
  matchEnabled: boolean;
  matchReason?: string;
  origin: BackgroundOrigin | null;
  subjectMask: LayerMaskRef | null;
  serviceGeneration: number;
  serviceRevision: number;
  backgroundNodeId: number;
  maskContentId: string;
  frameCredential: BackgroundFrameCredential | null;
  adoptIntent: number | null;
  match: BackgroundMatchState;
  matchAvailability: { exposure: boolean; color: boolean; reason: string };
}

export interface LayerTreeState {
  selected: number | null;
  target: LayerTarget;
  solo: number | null;
  folded: Set<number>;
  busy: boolean;
  generation: number;
  candidateGen: number;
  draft: BackgroundDraft | null;
}

export interface LayerTreeControllerOptions {
  currentTree: () => LayerTree | null;
  applyTree: (tree: LayerTree, origin?: unknown) => Promise<unknown> | null;
  status: (text: string) => void;
  captureIntent?: () => unknown;
  onDraftCleared?: () => void;
}

export interface LayerTreeController {
  state: LayerTreeState;
  tree: () => LayerTree | null;
  enter: () => Promise<unknown> | null;
  selectedNode: () => LayerNode | null;
  select: (id: number | null, target?: LayerTarget) => void;
  setSolo: (id: number | null) => void;
  toggleFold: (id: number) => void;
  invalidate: () => void;
  flatRows: () => Array<{ node: LayerNode; depth: number }>;
  rename: (id: number, name: string) => Promise<unknown> | null;
  setFlag: (id: number, flag: "visible" | "locked", value: boolean) => Promise<unknown> | null;
  setOpacity: (id: number, value: number) => Promise<unknown> | null;
  setBlend: (id: number, blend: LayerBlend) => Promise<unknown> | null;
  setTransform: (id: number, patch: LayerTransform) => Promise<unknown> | null;
  addAdjustment: (params?: Record<string, unknown>) => Promise<unknown> | null;
  addRepair: (photoId: number, objectId?: string, contentId?: string) => Promise<unknown> | null;
  tryReplaceBackground: (subjectId: number, backgroundNode: LayerNode) => BackgroundDraft | null;
  confirmCandidateFrame: (candidateGen: number, normalMode: boolean, credential?: BackgroundFrameCredential) => boolean;
  setCandidateCheckBase: (base: "none" | "dark" | "light") => void;
  markCandidateFailed: (candidateGen: number, reason?: string) => void;
  bindBackgroundCandidate: (ack: { generation: number; revision?: number; backgroundNodeId?: number; maskContentId?: string; matchApplied?: boolean }) => boolean;
  configureBackgroundMatch: (patch: Partial<BackgroundMatchState>, availability?: { exposure: boolean; color: boolean; reason: string }) => void;
  discardDraft: (message?: string) => null;
  cancelDraft: () => null;
  commitBackground: () => Promise<unknown> | null;
  setMask: (id: number, mask: LayerMaskRef | null) => Promise<unknown> | null;
  clearMask: (id: number) => Promise<unknown> | null;
  setAdjustmentTarget: (
    id: number,
    targetId: number,
    options?: { mask?: "remove" | LayerMaskRef },
  ) => Promise<unknown> | null;
  setAdjustmentParams: (id: number, patch: Record<string, unknown>) => Promise<unknown> | null;
  setMaskLinked: (id: number, linked: boolean, size?: { width?: number; height?: number }) => Promise<unknown> | null;
  setShadow: (id: number, shadow: LayerShadow | null) => Promise<unknown> | null;
  setStroke: (id: number, stroke: Record<string, unknown> | null) => Promise<unknown> | null;
  adoptMatch: (subjectId: number, suggestion: Record<string, unknown>, sourceMark?: string) => Promise<unknown> | null;
  duplicate: (id: number, options?: { detachBackground?: boolean }) => Promise<unknown> | null;
  moveNode: (id: number, to: { kind: "above" | "below" | "inside" | "outside"; targetId?: number }) => Promise<unknown> | null;
  stepMove: (id: number, direction: "up" | "down") => Promise<unknown> | null;
  clearBackgroundFor: (id: number) => Promise<unknown> | null;
  reorder: (from: number, to: number) => Promise<unknown> | null;
  remove: (id: number) => Promise<unknown> | null;
  setClip: (id: number) => Promise<unknown> | null;
  setBackgroundFor: (backgroundId: number, subjectId: number) => Promise<unknown> | null;
  isPrimary: (nodeOrId: LayerNode | number | null | undefined) => boolean;
  ensureUnlocked: (ids: number[]) => boolean;
  group: (ids: number[]) => Promise<unknown> | null;
  ungroup: (id: number) => Promise<unknown> | null;
}

export const MESSAGES: Record<string, string> = {
  "layer_composition.node_count": `一棵树最多 ${MAX_NODES} 个节点。`,
  "layer_composition.node_id": "节点 ID 重复或为 0。",
  "layer_composition.root_kind": "根节点类型无效。",
  "layer_composition.label": `图层名称不能超过 ${MAX_LABEL_CHARS} 个字符。`,
  "layer_composition.opacity": "不透明度须在 0–100 之间。",
  "layer_composition.transform": "图层变换参数超出允许范围。",
  "layer_composition.invalid_color": "纯色图层颜色无效。",
  "layer_composition.adjustment": "调整层参数无效。",
  "layer_composition.child_kind": "该父节点不能包含此类型子层。",
  "layer_composition.clip_target": "剪贴层必须紧贴在底层正上方；结构变化已取消。",
  "layer_composition.background_target": "指定背景的主体不存在、类型不符或不在同一组。",
  "layer_composition.repair_target": "修复层只能作用于一张照片。",
  "layer_composition.mask_ref": "蒙版引用无效或缺失。",
  "layer_composition.legacy_conflict": "旧合成栈与图层树不能同时启用；请先转换或停用一侧。",
  "layer_composition.composition_conflict": "不能同时启用旧合成栈与图层树。",
  "layer_composition.tree_invalid": "图层树数据无效，已保留上一次确认状态。",
  "layer_composition.tree_version": "图层树版本不受支持，请用兼容版本打开。",
  "layer_add.tree_invalid": "图层树结构不合法，已保留上一次确认状态。",
  "layer_add.target_missing": "插入目标不存在；请先选择有效图层。",
  "layer_add.target_locked": "目标或所在组已锁定；解锁后再添加。",
  "layer_add.not_group": "插入目标不是组，无法添加到组内。",
  "layer_thumb.no_tree": "尚未建立图层树。",
  "layer_thumb.asset_missing": "该层素材失联；请重新定位或显式替换。",
  "layer_thumb.source_decode": "原片缩略图解码失败；内容保持未改动。",
  "layer_thumb.eval": "图层内容求值失败；小图暂不可用。",
  "layer_thumb.failed": "图层小图加载失败。",
  "legacy_convert.no_stack": "当前没有可转换的旧合成栈。",
  "legacy_convert.cover_missing": "找不到或无法核验原主体覆盖；已保留旧栈。",
  "legacy_convert.cover_mismatch": "主体覆盖身份与当前原片不符；已保留旧栈。",
  "layer_adjust.mask_missing": "调整层没有可投影的蒙版。",
  "layer_adjust.target_missing": "新的作用对象不存在或已移除。",
  "layer_adjust.target_invalid": "作用对象须是内容层、组或整幅合成。",
  "layer_adjust.same_target": "调整已作用于该对象。",
  "layer_adjust.not_adjustment": "请先选中调整层。",
  "layer_mask.manual_missing": "当前没有可复制的命名蒙版。",
  "layer_mask.project_missing": "范围投影结果缺少对象引用，请重试。",
  "layer_mask.project_build": "范围投影生成失败，请重试。",
  "layer_mask.project_store": "范围投影保存失败，请重试。",
  "service.fault.layer_adjust.mask_missing": "调整层没有可投影的蒙版。",
  "service.fault.layer_adjust.target_missing": "新的作用对象不存在或已移除。",
  "service.fault.layer_adjust.target_invalid": "作用对象须是内容层、组或整幅合成。",
  "service.fault.layer_adjust.same_target": "调整已作用于该对象。",
  "service.fault.layer_adjust.not_adjustment": "请先选中调整层。",
  "service.fault.layer_mask.manual_missing": "当前没有可复制的命名蒙版。",
  "service.fault.layer_mask.project_build": "范围投影生成失败，请重试。",
  "service.fault.layer_mask.project_store": "范围投影保存失败，请重试。",
};

export function messageOf(reason: unknown): string {
  const key = typeof reason === "string" ? reason : "";
  return MESSAGES[key] ?? key ?? "";
}

/** Rust Serde 外部标记 `kind` → 内部种类串。 */
export function nodeKind(node: LayerNode | null | undefined): LayerKind {
  const c = node?.content;
  if (c && typeof c.kind === "string") return c.kind as LayerKind;
  const k = node?.kind;
  if (!k) return "";
  if (typeof k === "string") return k.toLowerCase() as LayerKind;
  if (typeof k === "object" && k !== null) {
    for (const name of ["Photo", "Solid", "Group", "Adjustment", "Repair", "Root"]) {
      if (Object.hasOwn(k, name)) return name.toLowerCase() as LayerKind;
    }
  }
  return "";
}

export function isEffect(node: LayerNode | null | undefined): boolean {
  const k = nodeKind(node);
  return k === "adjustment" || k === "repair";
}

export function isContent(node: LayerNode | null | undefined): boolean {
  const k = nodeKind(node);
  return k === "group" || k === "photo" || k === "solid";
}

/** 外部（档库／服务 Serde）树 → 控制器内部模型。字段 snake_case 保持，只把外部标记枚举归一。 */
export function treeFromWire(tree: LayerTree | null | undefined): LayerTree | null {
  if (!tree) return tree ?? null;
  return { ...tree, root: nodeFromWire(tree.root) };
}

function nodeFromWire(node: LayerNode | null | undefined): LayerNode {
  if (!node) return node as unknown as LayerNode;
  const kind = nodeKind(node);
  let content: LayerNodeContent;
  const raw = node.kind as Record<string, unknown> | undefined;
  switch (kind) {
    case "photo": {
      const p = (raw?.Photo ?? raw ?? {}) as Record<string, unknown>;
      content = { kind: "photo", source: p.source ?? p };
      break;
    }
    case "solid": {
      const s = (raw?.Solid ?? raw ?? {}) as Record<string, unknown>;
      content = { kind: "solid", color: s.color as number[] | undefined, interpretation: s.interpretation as number | undefined };
      break;
    }
    case "group":
      content = { kind: "group" };
      break;
    case "root":
      content = { kind: "root" };
      break;
    case "adjustment": {
      const a = (raw?.Adjustment ?? raw ?? {}) as Record<string, unknown>;
      content = { kind: "adjustment", params: (a.params ?? a) as Record<string, unknown> };
      break;
    }
    case "repair": {
      const r = (raw?.Repair ?? raw ?? {}) as Record<string, unknown>;
      content = { kind: "repair", ref: (r.ref ?? r) as Record<string, unknown> };
      break;
    }
    default:
      content = (node.kind ?? {}) as LayerNodeContent;
  }
  return {
    ...node,
    content,
    children: (node.children ?? []).map(nodeFromWire),
  };
}

/** 控制器内部模型 → 生产命令 wire（Rust LayerComposition 可直反序列化）。 */
export function treeToWire(tree: LayerTree | null | undefined): LayerTree | null {
  if (!tree) return tree ?? null;
  return { ...tree, root: nodeToWire(tree.root) };
}

function nodeToWire(node: LayerNode | null | undefined): LayerNode {
  if (!node) return node as unknown as LayerNode;
  const c = node.content ?? {};
  let kind: unknown;
  switch (c.kind) {
    case "photo":
      kind = { Photo: c.source };
      break;
    case "solid":
      kind = { Solid: { color: c.color, interpretation: c.interpretation } };
      break;
    case "group":
      kind = "Group";
      break;
    case "root":
      kind = "Root";
      break;
    case "adjustment":
      kind = { Adjustment: c.params };
      break;
    case "repair":
      kind = { Repair: c.ref };
      break;
    default:
      kind = c;
  }
  const { content: _content, ...rest } = node;
  void _content;
  return {
    ...rest,
    id: node.id ?? 0,
    name: node.name ?? "",
    kind,
    visible: node.visible !== false,
    locked: Boolean(node.locked),
    opacity: node.opacity ?? 100,
    blend: node.blend ?? "Normal",
    transform: node.transform ?? {
      center_x_permille: 500,
      center_y_permille: 500,
      scale_percent: 100,
      angle_millideg: 0,
      flip_h: false,
      flip_v: false,
      mask_linked: true,
    },
    children: (node.children ?? []).map(nodeToWire),
  };
}

/** 单个节点的生产命令 wire 形式（背景候选等单节点载荷）。 */
export function layerNodeToWire(node: LayerNode): LayerNode {
  return nodeToWire(node);
}

/** 当前照片层来源；受管图片和固定快照不是主图。 */
function currentPhotoSource(node: LayerNode | null | undefined): Record<string, unknown> | null {
  if (!node || nodeKind(node) !== "photo") return null;
  const source = (node.content?.source ?? {}) as Record<string, unknown>;
  if (!Object.hasOwn(source, "CurrentPhoto")) return null;
  const current = source.CurrentPhoto;
  return current && typeof current === "object" ? (current as Record<string, unknown>) : {};
}

/** 主图：当前照片中非实例的规范主节点，按自底向上顺序只取一个。 */
export function primaryPhoto(tree: LayerTree | null | undefined): LayerNode | null {
  for (const node of allNodes(tree)) {
    const current = currentPhotoSource(node);
    if (current && current.instance !== true) return node;
  }
  return null;
}

/** 深度优先遍历所有节点（含根与效果行）。 */
export function allNodes(tree: LayerTree | { root?: LayerNode } | null | undefined): LayerNode[] {
  const out: LayerNode[] = [];
  function walk(node: LayerNode | null | undefined) {
    if (!node) return;
    out.push(node);
    for (const child of node.children ?? []) walk(child);
  }
  walk(tree?.root);
  return out;
}

export function findNode(tree: LayerTree | null | undefined, id: number | null): LayerNode | null {
  return allNodes(tree).find((n) => n.id === id) ?? null;
}

/** 父节点与在同父 children 中的下标。 */
export function locateNode(
  tree: LayerTree | null | undefined,
  id: number,
): { parent: LayerNode; index: number; node: LayerNode } | null {
  let found: { parent: LayerNode; index: number; node: LayerNode } | null = null;
  function walk(node: LayerNode) {
    for (let i = 0; i < (node.children ?? []).length; i += 1) {
      const child = node.children![i];
      if (child.id === id) {
        found = { parent: node, index: i, node: child };
        return;
      }
      walk(child);
      if (found) return;
    }
  }
  if (tree?.root) walk(tree.root);
  return found;
}

/** 界面反向展示的扁平行：{node, depth}，内容子层在前、效果行缩进在后。 */
export function flatRows(tree: LayerTree | null | undefined): Array<{ node: LayerNode; depth: number }> {
  const rows: Array<{ node: LayerNode; depth: number }> = [];
  function emit(node: LayerNode, depth: number) {
    rows.push({ node, depth });
    for (const child of node.children ?? []) emit(child, depth + 1);
  }
  if (tree?.root) {
    for (const child of tree.root.children ?? []) emit(child, 0);
  }
  return rows;
}

/**
 * 面板显示次序：最上方对应画面最前方（自底向上存储的 children 倒序）。
 * 折叠组的后代隐藏；效果行显示在目标之后（缩进）。
 */
/** 按求值器口径把有效关联背景排到主体正下方（存储顺序中紧邻主体之前）。 */
export function evaluatedOrder(children: LayerNode[]): LayerNode[] {
  const list = [...children];
  for (const bg of children) {
    if (bg.background_for == null || !isContent(bg)) continue;
    const at = list.findIndex((c) => c.id === bg.id);
    const subjectAt = list.findIndex((c) => c.id === bg.background_for && isContent(c));
    if (at < 0 || subjectAt < 0) continue;
    const subject = list[subjectAt];
    if (!subject.mask || !subject.mask.object_id) continue;
    if (subjectAt === at + 1) continue;
    list.splice(at, 1);
    const now = list.findIndex((c) => c.id === subject.id);
    list.splice(Math.max(0, now), 0, bg);
  }
  return list;
}

export function displayRows(
  tree: LayerTree | null | undefined,
  folded: Set<number> | null | undefined,
): Array<{ node: LayerNode; depth: number; parentHidden: boolean }> {
  const rows: Array<{ node: LayerNode; depth: number; parentHidden: boolean }> = [];
  function emit(node: LayerNode, depth: number, parentHidden: boolean) {
    const children = evaluatedOrder(node.children ?? []);
    const front = children.filter((c) => isContent(c)).reverse();
    const effects = children.filter((c) => isEffect(c)).reverse();
    for (const child of [...front, ...effects]) {
      const hiddenByParent = parentHidden || node.visible === false;
      rows.push({ node: child, depth, parentHidden: hiddenByParent });
      if (!folded?.has(child.id)) emit(child, depth + 1, hiddenByParent);
    }
  }
  if (tree?.root) emit(tree.root, 0, tree.root.visible === false);
  return rows;
}

function nextId(tree: LayerTree): number {
  return allNodes(tree).reduce((m, n) => Math.max(m, n.id ?? 0), ROOT_ID) + 1;
}

function isIdentityTransform(transform: LayerTransform | null | undefined): boolean {
  const t = transform ?? {};
  return (t.center_x_permille ?? 500) === 500
    && (t.center_y_permille ?? 500) === 500
    && (t.scale_percent ?? 100) === 100
    && (t.angle_millideg ?? 0) === 0
    && !t.flip_h
    && !t.flip_v;
}

/** 校验整树：ID 唯一、剪贴、同父背景、修复目标、节点数与值域。返回稳定错误码或 null。 */
export function validateTree(tree: LayerTree | null | undefined): string | null {
  const nodes = allNodes(tree);
  if (nodes.length > MAX_NODES) return "layer_composition.node_count";
  const ids = new Set<number>();
  const photoIds = new Set<number>();
  for (const node of nodes) {
    if (!node.id || ids.has(node.id)) return "layer_composition.node_id";
    ids.add(node.id);
    if (nodeKind(node) === "photo") photoIds.add(node.id);
    if ((node.name ?? "").length > MAX_LABEL_CHARS) return "layer_composition.label";
    if ((node.opacity ?? 100) < 0 || (node.opacity ?? 100) > 100) return "layer_composition.opacity";
    if (node.blend && !["Normal", "Multiply", "Screen"].includes(node.blend)) return "layer_composition.blend";
  }
  function checkRelations(node: LayerNode): string | null {
    const children = node.children ?? [];
    let clipBase: number | null = null;
    const backgroundSubjects = new Set<number>();
    for (const child of children) {
      if (child.clip_to != null) {
        if (!isContent(child) || clipBase == null || child.clip_to !== clipBase) {
          return "layer_composition.clip_target";
        }
      } else if (isContent(child)) {
        clipBase = child.id;
      }
      if (child.background_for != null) {
        if (!isContent(child) || child.background_for === child.id) {
          return "layer_composition.background_target";
        }
        const subject = children.find((c) => c.id === child.background_for && isContent(c));
        if (!subject || backgroundSubjects.has(child.background_for)) {
          return "layer_composition.background_target";
        }
        backgroundSubjects.add(child.background_for);
      }
      if (isContent(child)) {
        const inner = checkRelations(child);
        if (inner) return inner;
      }
    }
    return null;
  }
  const relationError = checkRelations(tree?.root ?? { id: ROOT_ID });
  if (relationError) return relationError;
  for (const node of nodes) {
    if (nodeKind(node) === "repair") {
      const ref = node.content?.ref ?? {};
      if (!ref.object_id || !ref.content_id) return "layer_composition.mask_ref";
      if (!photoIds.has(Number(ref.photo_id))) return "layer_composition.repair_target";
    }
  }
  return null;
}

/** 节点自身或任一祖先锁定。 */
export function hasLockedAncestor(tree: LayerTree | null | undefined, id: number): boolean {
  function walk(node: LayerNode, locked: boolean): boolean {
    const now = locked || Boolean(node.locked);
    if (node.id === id) return now;
    for (const child of node.children ?? []) {
      if (walk(child, now)) return true;
    }
    return false;
  }
  return tree?.root ? walk(tree.root, false) : false;
}

/** 剪贴关系是否全部成立；连续剪贴共享同一底层。 */
export function clipRelationsIntact(tree: LayerTree | null | undefined): boolean {
  function check(node: LayerNode): boolean {
    let clipBase: number | null = null;
    for (const child of node.children ?? []) {
      if (child.clip_to != null) {
        if (!isContent(child) || clipBase == null || child.clip_to !== clipBase) return false;
      } else if (isContent(child)) {
        clipBase = child.id;
      }
      if (isContent(child) && !check(child)) return false;
    }
    return true;
  }
  return tree?.root ? check(tree.root) : true;
}

/** 同父关联背景与主体；返回需成对移动的单位 ID（自底向上顺序）。 */
export function linkedUnit(tree: LayerTree | null | undefined, id: number): number[] {
  const loc = locateNode(tree, id);
  if (!loc) return [id];
  const siblings = loc.parent.children ?? [];
  const subject = loc.node.background_for != null
    ? siblings.find((c) => c.id === loc.node.background_for && isContent(c))
    : null;
  if (subject) {
    const bgIndex = siblings.findIndex((c) => c.id === loc.node.id);
    const subIndex = siblings.findIndex((c) => c.id === subject.id);
    return bgIndex < subIndex ? [loc.node.id, subject.id] : [subject.id, loc.node.id];
  }
  const bg = siblings.find((c) => c.background_for === loc.node.id && isContent(c));
  if (bg) {
    const bgIndex = siblings.findIndex((c) => c.id === bg.id);
    const subIndex = siblings.findIndex((c) => c.id === loc.node.id);
    return bgIndex < subIndex ? [bg.id, loc.node.id] : [loc.node.id, bg.id];
  }
  return [id];
}

/** 无树时的初始模型：只有一行当前照片。 */
export function initialTree(): LayerTree {
  const transform = (): LayerTransform => ({
    center_x_permille: 500,
    center_y_permille: 500,
    scale_percent: 100,
    angle_millideg: 0,
    flip_h: false,
    flip_v: false,
    mask_linked: true,
  });
  return {
    version: 1,
    enabled: true,
    template: "",
    root: {
      id: ROOT_ID,
      name: "整幅作品",
      content: { kind: "root" },
      visible: true,
      locked: false,
      opacity: 100,
      blend: "Normal",
      transform: transform(),
      children: [
        {
          id: 2,
          name: "当前照片",
          content: { kind: "photo", source: { CurrentPhoto: { instance: false, subject_cutout: false } } },
          visible: true,
          locked: false,
          opacity: 100,
          blend: "Normal",
          transform: transform(),
          children: [],
        },
      ],
    },
  };
}

/**
 * 打开图层树的控制器。所有变更经 applyTree 一次性提交为可撤销步；
 * 查看操作（选择/单看/折叠/切主题）只改内存状态，不写历史。
 */
export function createLayerTreeController(options: LayerTreeControllerOptions): LayerTreeController {
  const state: LayerTreeState = {
    selected: null,
    target: "content",
    solo: null,
    folded: new Set<number>(),
    busy: false,
    generation: 0,
    candidateGen: 0,
    draft: null,
  };

  // FIX10：结构动作按调用顺序串行提交；待写期间用乐观树承接后续动作的基线，
  // 避免后发整树用旧快照覆盖先发改动，失败或切代时作废整条队列。
  let shadowTree: LayerTree | null = null;
  let writeChain: Promise<void> = Promise.resolve();
  let queuedWrites = 0;
  let queueGeneration = 0;

  function tree(): LayerTree | null {
    return shadowTree ?? options.currentTree();
  }

  function selectedNode(): LayerNode | null {
    return tree() ? findNode(tree(), state.selected) : null;
  }

  function originMatches(origin: BackgroundOrigin | null): boolean {
    if (!origin) return true;
    const current = options.captureIntent?.() as BackgroundOrigin | null | undefined;
    if (!current || typeof current !== "object") return true;
    const keys = [
      "activationId", "workspaceId", "photoId", "sourceId", "sourceSha256",
      "variantId", "revisionToken", "revision", "editContext",
    ] as const;
    for (const key of keys) {
      if (!Object.hasOwn(origin, key)) continue;
      const a = origin[key];
      const b = current[key];
      if (key === "sourceSha256") {
        if (String(a ?? "").toLowerCase() !== String(b ?? "").toLowerCase()) return false;
      } else if ((a ?? "") !== (b ?? "")) {
        return false;
      }
    }
    return true;
  }

  function dropDraft(message?: string) {
    if (!state.draft) return;
    state.draft = null;
    if (message) options.status(message);
    options.onDraftCleared?.();
  }

  function select(id: number | null, target: LayerTarget = "content") {
    if (state.draft && id !== state.selected) {
      dropDraft("已切换选中对象，换底草稿已作废。");
    }
    state.selected = id;
    state.target = target;
  }

  function setSolo(id: number | null) {
    state.solo = id;
  }

  function toggleFold(id: number) {
    if (state.folded.has(id)) state.folded.delete(id);
    else state.folded.add(id);
  }

  function invalidate() {
    state.generation += 1;
    queueGeneration += 1;
    shadowTree = null;
    if (state.draft) dropDraft();
  }

  function commit(next: LayerTree, note?: string | null): Promise<unknown> {
    const error = validateTree(next);
    if (error) {
      options.status(messageOf(error));
      return Promise.resolve(null);
    }
    const gen = state.generation;
    const queueGen = queueGeneration;
    const origin = options.captureIntent?.() ?? null;
    shadowTree = next;
    queuedWrites += 1;
    state.busy = true;
    const run = async (): Promise<unknown> => {
      if (gen !== state.generation || queueGen !== queueGeneration) return null;
      try {
        const ok = await options.applyTree(next, origin);
        if (gen !== state.generation || queueGen !== queueGeneration) return null;
        if (ok === false) {
          queueGeneration += 1;
          shadowTree = null;
          return null;
        }
        if (state.draft) dropDraft();
        if (note) options.status(note);
        return ok;
      } catch (err) {
        options.status(messageOf(err));
        queueGeneration += 1;
        shadowTree = null;
        return null;
      }
    };
    const promise = writeChain.then(run, run);
    writeChain = promise.then(() => undefined, () => undefined);
    void promise.finally(() => {
      queuedWrites = Math.max(0, queuedWrites - 1);
      if (queuedWrites === 0) {
        state.busy = false;
        shadowTree = null;
      }
    });
    return promise;
  }

  function rename(id: number, name: string) {
    const node = findNode(tree(), id);
    if (!node || node.id === ROOT_ID) return null;
    const next = structuredClone(tree()!);
    findNode(next, id)!.name = String(name ?? "").slice(0, MAX_LABEL_CHARS);
    return commit(next, "已重命名。");
  }

  function setFlag(id: number, flag: "visible" | "locked", value: boolean) {
    const next = structuredClone(tree()!);
    const node = findNode(next, id);
    if (!node) return null;
    node[flag] = Boolean(value);
    return commit(next, null);
  }

  function setOpacity(id: number, value: number) {
    const next = structuredClone(tree()!);
    const node = findNode(next, id);
    if (!node) return null;
    node.opacity = Math.max(0, Math.min(100, Math.round(value)));
    return commit(next, null);
  }

  function setBlend(id: number, blend: LayerBlend) {
    const next = structuredClone(tree()!);
    const node = findNode(next, id);
    if (!node) return null;
    node.blend = blend;
    return commit(next, null);
  }

  /** 换底草稿：固定照片、版本、修订、主体与范围；只替换指定主体的背景层。 */
  function tryReplaceBackground(subjectId: number, backgroundNode: LayerNode): BackgroundDraft | null {
    const current = tree();
    if (!current) return null;
    const subject = findNode(current, subjectId);
    if (!subject || !isContent(subject)) {
      options.status("请先选中主体内容层。");
      return null;
    }
    if (hasLockedAncestor(current, subjectId)) {
      options.status("主体或所在组已锁定；请先解锁。");
      return null;
    }
    const mask = subject.mask;
    if (!mask || mask.enabled === false || !mask.object_id || !mask.content_id) {
      options.status("请先复制或识别主体蒙版，再试换背景。");
      return null;
    }
    const loc = locateNode(current, subjectId);
    if (!loc) return null;
    const siblings = loc.parent.children ?? [];
    const existing = siblings.find((c) => c.background_for === subjectId && isContent(c));
    if (existing) {
      const index = siblings.findIndex((c) => c.id === existing.id);
      if (index !== loc.index - 1 || hasLockedAncestor(current, existing.id)) {
        options.status("旧背景关联无效或位置不符；请先明确修正或取消。");
        return null;
      }
    }
    state.candidateGen += 1;
    const origin = (options.captureIntent?.() ?? null) as BackgroundOrigin | null;
    state.draft = {
      subjectId,
      background: structuredClone(backgroundNode),
      note: "换底草稿：取消不改作品；看到当前候选的正常合成帧后方可采用。",
      candidateGen: state.candidateGen,
      frameReady: false,
      checkBase: "none",
      matchEnabled: false,
      origin,
      subjectMask: structuredClone(mask),
      serviceGeneration: 0,
      serviceRevision: 0,
      backgroundNodeId: 0,
      maskContentId: String(mask.content_id ?? ""),
      frameCredential: null,
      adoptIntent: null,
      match: {
        exposureEv: 0, temperature: 0, tint: 0, useExposure: true, useColor: true,
        strength: 1, sourceMark: "", active: false,
      },
      matchAvailability: { exposure: false, color: false, reason: "" },
    };
    options.status(state.draft.note);
    return state.draft;
  }

  function touchDraft(): number | null {
    const draft = state.draft;
    if (!draft) return null;
    state.candidateGen += 1;
    draft.candidateGen = state.candidateGen;
    draft.frameReady = false;
    draft.frameCredential = null;
    draft.adoptIntent = null;
    draft.serviceGeneration = 0;
    return draft.candidateGen;
  }

  /** 只有最新代次的正常合成候选帧已呈现，且与草稿身份、服务代次一致，才解锁采用。 */
  function confirmCandidateFrame(
    candidateGen: number,
    normalMode: boolean,
    credential?: BackgroundFrameCredential,
  ): boolean {
    const draft = state.draft;
    if (
      !draft || draft.candidateGen !== candidateGen || !normalMode
      || draft.checkBase !== "none"
    ) return false;
    if (!originMatches(draft.origin)) {
      dropDraft("照片或版本已变化，换底草稿已作废。");
      return false;
    }
    if (credential) {
      if (draft.serviceGeneration <= 0 || credential.serviceGeneration !== draft.serviceGeneration) {
        return false;
      }
      if (!credential.planId || !Number.isFinite(credential.seq)) return false;
      if (draft.origin?.activationId != null && credential.activation !== draft.origin.activationId) {
        return false;
      }
      if (draft.origin?.revision != null && credential.revision !== draft.origin.revision) {
        return false;
      }
      draft.frameCredential = { ...credential };
    } else {
      draft.frameCredential = null;
    }
    draft.frameReady = true;
    draft.matchReason = undefined;
    return true;
  }

  function setCandidateCheckBase(base: "none" | "dark" | "light") {
    const draft = state.draft;
    if (!draft || draft.checkBase === base) return;
    draft.checkBase = base;
    draft.matchReason = undefined;
    touchDraft();
  }

  function configureBackgroundMatch(
    patch: Partial<BackgroundMatchState>,
    availability?: { exposure: boolean; color: boolean; reason: string },
  ) {
    const draft = state.draft;
    if (!draft) return;
    draft.match = { ...draft.match, ...patch };
    draft.matchEnabled = draft.match.active;
    if (availability) draft.matchAvailability = { ...availability };
    draft.matchReason = availability?.reason || undefined;
    touchDraft();
  }

  function bindBackgroundCandidate(ack: {
    generation: number;
    revision?: number;
    backgroundNodeId?: number;
    maskContentId?: string;
    matchApplied?: boolean;
  }): boolean {
    const draft = state.draft;
    if (!draft || !originMatches(draft.origin)) return false;
    if (
      ack.revision != null && draft.origin?.revision != null
      && ack.revision !== draft.origin.revision
    ) return false;
    draft.serviceGeneration = ack.generation;
    draft.serviceRevision = ack.revision ?? draft.serviceRevision;
    draft.backgroundNodeId = ack.backgroundNodeId ?? draft.backgroundNodeId;
    draft.maskContentId = ack.maskContentId || draft.maskContentId;
    draft.matchEnabled = ack.matchApplied ?? draft.matchEnabled;
    draft.frameReady = false;
    draft.frameCredential = null;
    draft.adoptIntent = null;
    return true;
  }

  function markCandidateFailed(candidateGen: number, reason = "候选帧失败，需重试。") {
    const draft = state.draft;
    if (!draft || draft.candidateGen !== candidateGen) return;
    draft.frameReady = false;
    draft.frameCredential = null;
    draft.adoptIntent = null;
    draft.matchReason = reason;
    options.status(reason);
  }

  function discardDraft(message?: string): null {
    dropDraft(message);
    return null;
  }

  function cancelDraft(): null {
    dropDraft("已取消换底，作品未改动。");
    return null;
  }

  /** 采用草稿：只替换该主体指定的背景层；没有指定背景则在主体正下方插入新背景。 */
  async function commitBackground() {
    const draft = state.draft;
    if (!draft) return null;
    if (!originMatches(draft.origin)) {
      dropDraft("照片或版本已变化，换底草稿已作废。");
      return null;
    }
    if (!draft.frameReady || draft.checkBase !== "none") {
      options.status("需先看到当前候选的正常合成帧才能采用；检查底或旧帧不能解锁。");
      return null;
    }
    const next = structuredClone(tree()!);
    const subject = findNode(next, draft.subjectId);
    const loc = locateNode(next, draft.subjectId);
    if (!subject || !loc) {
      state.draft = null;
      options.status("主体已变化，草稿作废。");
      return null;
    }
    const existing = allNodes(next).find(
      (n) => n.background_for === draft.subjectId && isContent(n),
    );
    let replaced = false;
    if (existing) {
      const existingLoc = locateNode(next, existing.id);
      if (!existingLoc || existingLoc.parent !== loc.parent || existingLoc.index !== loc.index - 1) {
        options.status("旧背景关联无效或位置不符；请先明确修正或取消。");
        return null;
      }
      const bg = structuredClone(draft.background);
      existing.content = bg.content;
      existing.name = bg.name ?? existing.name;
      existing.background_for = draft.subjectId;
      replaced = true;
    }
    if (!replaced) {
      const bg = structuredClone(draft.background);
      bg.background_for = draft.subjectId;
      loc.parent.children!.splice(loc.index, 0, bg);
    }
    for (const child of findNode(next, draft.subjectId)?.children ?? []) {
      if (nodeKind(child) === "adjustment" && child.content?.params?.match_source) {
        child.visible = false;
      }
    }
    state.draft = null;
    options.onDraftCleared?.();
    return commit(next, "背景已替换，可一步撤销。");
  }

  /** 在选中对象（或整幅作品根）下添加调整层，作用对象由父节点隐含。 */
  function addAdjustment(params?: Record<string, unknown>) {
    const next = structuredClone(tree()!);
    const sel = state.selected ? findNode(next, state.selected) : null;
    const parent = sel && !isEffect(sel) ? sel : next.root;
    const node: LayerNode = {
      id: nextId(next),
      name: "调整",
      content: {
        kind: "adjustment",
        params: params ?? {
          exposure_ev: 0, highlights: 0, shadows: 0, temperature: 0,
          tint: 0, saturation: 0, soften_permille: 0,
        },
      },
      visible: true,
      locked: false,
      opacity: 100,
      blend: "Normal",
      transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100, angle_millideg: 0, flip_h: false, flip_v: false, mask_linked: true },
      children: [],
    };
    parent.children!.push(node);
    const previous = state.selected;
    state.selected = node.id;
    return Promise.resolve(commit(next, "已添加调整层。")).then((ok) => {
      if (!ok) state.selected = previous;
      return ok;
    });
  }

  /** 修复层只属于一张照片：在选中照片下建修复行，笔迹本体由取样工具写入档库对象。 */
  function addRepair(photoId: number, objectId?: string, contentId?: string) {
    const next = structuredClone(tree()!);
    const photo = findNode(next, photoId);
    if (!photo || nodeKind(photo) !== "photo") {
      options.status("修复层只能加到一张照片上。");
      return null;
    }
    if (!objectId || !contentId) {
      options.status("普通修复请使用「修复」工具；图层修复记录需已有修复对象引用。");
      return null;
    }
    const node: LayerNode = {
      id: nextId(next),
      name: "修复",
      content: {
        kind: "repair",
        ref: { photo_id: photoId, object_id: objectId ?? "", content_id: contentId ?? "", enabled: true },
      },
      visible: true,
      locked: false,
      opacity: 100,
      blend: "Normal",
      transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100, angle_millideg: 0, flip_h: false, flip_v: false, mask_linked: true },
      children: [],
    };
    photo.children!.push(node);
    return commit(next, "已添加修复层；用点修/画笔/仿制/区域修补取样。");
  }

  /** 采用匹配光色：把服务算出的建议作为一行调整挂在主体下，可单独停用。 */
  function adoptMatch(subjectId: number, suggestion: Record<string, unknown>, sourceMark = "") {
    const next = structuredClone(tree()!);
    const subject = findNode(next, subjectId);
    if (!subject || nodeKind(subject) !== "photo") {
      options.status("匹配只能采用到主体照片。");
      return null;
    }
    const node: LayerNode = {
      id: nextId(next),
      name: `匹配光色${sourceMark ? ` · ${sourceMark}` : ""}`,
      content: {
        kind: "adjustment",
        params: {
          exposure_ev: suggestion.exposure_ev ?? 0,
          highlights: 0, shadows: 0,
          temperature: suggestion.temperature ?? 0,
          tint: suggestion.tint ?? 0,
          saturation: 0, soften_permille: 0,
          match_source: sourceMark,
        },
      },
      visible: true,
      locked: false,
      opacity: 100,
      blend: "Normal",
      transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100, angle_millideg: 0, flip_h: false, flip_v: false, mask_linked: true },
      children: [],
    };
    subject.children!.push(node);
    return commit(next, "匹配已采用，可单独停用或撤销。");
  }

  function setShadow(id: number, shadow: LayerShadow | null) {
    const next = structuredClone(tree()!);
    const node = findNode(next, id);
    if (!node) return null;
    node.shadow = shadow;
    return commit(next, "投影已更新。");
  }

  function setStroke(id: number, stroke: Record<string, unknown> | null) {
    const next = structuredClone(tree()!);
    const node = findNode(next, id);
    if (!node) return null;
    node.stroke = stroke;
    return commit(next, "外描边已更新。");
  }

  function setMask(id: number, mask: LayerMaskRef | null) {
    const next = structuredClone(tree()!);
    const node = findNode(next, id);
    if (!node) return null;
    node.mask = mask;
    return commit(next, "蒙版已更新。");
  }

  function clearMask(id: number) {
    const current = tree();
    const node = findNode(current, id);
    if (!node || !node.mask) return null;
    const next = structuredClone(current!);
    delete findNode(next, id)!.mask;
    return commit(next, "已移除蒙版，调整作用于完整目标。");
  }

  /** 明示调整作用对象：内容层、组或整幅合成（ROOT_ID）；带蒙版须明确投影或移除范围。 */
  function setAdjustmentTarget(
    id: number,
    targetId: number,
    targetOptions?: { mask?: "remove" | LayerMaskRef },
  ) {
    const current = tree();
    const node = findNode(current, id);
    if (!current || !node || nodeKind(node) !== "adjustment") {
      options.status("请先选中调整层。");
      return null;
    }
    const dest = targetId === ROOT_ID ? current.root : findNode(current, targetId);
    if (!dest || (targetId !== ROOT_ID && !isContent(dest))) {
      options.status("作用对象须是内容层、组或整幅合成。");
      return null;
    }
    if (node.mask?.object_id && !targetOptions?.mask) {
      options.status("带蒙版调整改目标前需核对新范围；请投影原范围、移除蒙版或取消。");
      return null;
    }
    const next = structuredClone(current);
    const loc = locateNode(next, id)!;
    const target = targetId === ROOT_ID ? next.root : findNode(next, targetId)!;
    if (loc.parent === target) return null;
    if (node.mask?.object_id && targetOptions?.mask === "remove") {
      delete loc.node.mask;
    } else if (node.mask?.object_id && typeof targetOptions?.mask === "object") {
      loc.node.mask = structuredClone(targetOptions.mask);
    }
    loc.parent.children!.splice(loc.index, 1);
    target.children!.push(loc.node);
    const note = node.mask?.object_id && targetOptions?.mask === "remove"
      ? `已移除蒙版并改为${target.name || `#${target.id}`}，当前作用于完整目标，可一步撤销。`
      : node.mask?.object_id && targetOptions?.mask
        ? `已投影范围并改为${target.name || `#${target.id}`}，可一步撤销。`
        : `作用对象已改为${target.name || `#${target.id}`}，可一步撤销。`;
    return commit(next, note);
  }

  function setAdjustmentParams(id: number, patch: Record<string, unknown>) {
    const current = tree();
    const node = findNode(current, id);
    if (!node || nodeKind(node) !== "adjustment") return null;
    const next = structuredClone(current!);
    const target = findNode(next, id)!;
    target.content = { ...(target.content ?? {}), params: { ...(target.content?.params ?? {}), ...patch } };
    return commit(next, null);
  }

  function setMaskLinked(id: number, linked: boolean, size?: { width?: number; height?: number }) {
    const node = findNode(tree(), id);
    if (!node) return null;
    const updated = layerMaskOps.setMaskLinked(node, linked, size);
    const next = structuredClone(tree()!);
    Object.assign(findNode(next, id)!, updated);
    return commit(next, linked ? "蒙版已链接到内容。" : "蒙版已解链，可独立移动。");
  }

  function setTransform(id: number, patch: LayerTransform) {
    const next = structuredClone(tree()!);
    const node = findNode(next, id);
    if (!node) return null;
    node.transform = { ...(node.transform ?? {}), ...patch };
    return commit(next, null);
  }

  /** 复制节点：整棵子树分配新 ID，内部剪贴/背景关联改指副本对应层。 */
  function duplicate(id: number, { detachBackground = false }: { detachBackground?: boolean } = {}) {
    const loc = locateNode(tree(), id);
    if (!loc || id === ROOT_ID) return null;
    const next = structuredClone(tree()!);
    const target = locateNode(next, id)!;
    const copy = structuredClone(target.node);
    const mapping = new Map<number, number>();
    let fresh = nextId(next);
    for (const node of allNodes({ root: copy })) mapping.set(node.id, fresh++);
    function remap(node: LayerNode) {
      node.id = mapping.get(node.id)!;
      if (node.clip_to != null) node.clip_to = mapping.get(node.clip_to) ?? node.clip_to;
      if (node.background_for != null) {
        const mapped = detachBackground ? undefined : mapping.get(node.background_for);
        if (mapped == null) delete node.background_for;
        else node.background_for = mapped;
      }
      for (const child of node.children ?? []) remap(child);
    }
    remap(copy);
    const copiedCurrent = currentPhotoSource(copy);
    if (copiedCurrent) copiedCurrent.instance = true;
    if (detachBackground && nodeKind(copy) === "photo") delete copy.background_for;
    target.parent.children!.splice(target.index + 1, 0, copy);
    return commit(next, "已复制；副本独立保存参数与笔迹。");
  }

  /** 关联背景与主体同父且背景紧贴主体下方（存储顺序中紧邻主体之前）。 */
  function backgroundPairsAdjacent(t: LayerTree | null): boolean {
    function check(node: LayerNode): boolean {
      const children = node.children ?? [];
      for (let index = 0; index < children.length; index += 1) {
        const child = children[index];
        if (child.background_for == null) continue;
        if (!isContent(child)) return false;
        const subjectAt = children.findIndex((c) => c.id === child.background_for && isContent(c));
        if (subjectAt !== index + 1) return false;
        if (children.some((c) => c.id !== child.id && c.background_for === child.background_for)) return false;
      }
      return children.every(check);
    }
    return t?.root ? check(t.root) : true;
  }

  /** 在同父 children 内重排（自底向上），关联对视为整体单位。 */
  function reorder(from: number, to: number) {
    const current = tree();
    if (!current || from === ROOT_ID) return null;
    if (hasLockedAncestor(current, from)) {
      options.status("目标或所在组已锁定；请先解锁。");
      return null;
    }
    const unit = linkedUnit(current, from);
    const next = structuredClone(current);
    const a = locateNode(next, from);
    const b = locateNode(next, to);
    if (!a || !b || a.parent !== b.parent) return null;
    if (hasLockedAncestor(current, to)) {
      options.status("目标或所在组已锁定；请先解锁。");
      return null;
    }
    const list = a.parent.children!;
    const picked = unit.map((u) => list.find((c) => c.id === u)).filter((c): c is LayerNode => Boolean(c));
    if (picked.length !== unit.length) return null;
    const destroyTarget = picked.some((p) => p.id === to);
    for (const p of picked) list.splice(list.indexOf(p), 1);
    const at = destroyTarget ? Math.min(a.index, list.length) : list.findIndex((c) => c.id === to);
    list.splice(at < 0 ? list.length : at, 0, ...picked);
    if (!clipRelationsIntact(next) || !backgroundPairsAdjacent(next)) {
      options.status("结构变化会破坏剪贴或背景关联，已取消；请先解除关联。");
      return null;
    }
    return commit(next, "层序已更新，可一步撤销。");
  }

  /** 统一结构移动：上移/下移/移入组/移出组，锁定、剪贴与关联成对校验。 */
  function moveNode(
    id: number,
    to: { kind: "above" | "below" | "inside" | "outside"; targetId?: number },
  ) {
    const current = tree();
    if (!current || id === ROOT_ID) return null;
    const loc = locateNode(current, id);
    if (!loc) return null;
    if (hasLockedAncestor(current, id)) {
      options.status("目标或所在组已锁定；请先解锁。");
      return null;
    }
    const unit = linkedUnit(current, id);
    const next = structuredClone(current);
    const here = locateNode(next, id)!;
    let parent: LayerNode;
    let insertAt: number;
    if (to.kind === "inside") {
      const target = to.targetId != null ? locateNode(next, to.targetId) : { node: next.root, parent: next.root, index: 0 };
      if (!target) return null;
      if (target.node.id !== ROOT_ID && nodeKind(target.node) !== "group") {
        options.status("只能移入组或整幅作品。");
        return null;
      }
      if (hasLockedAncestor(current, target.node.id)) {
        options.status("目标或所在组已锁定；请先解锁。");
        return null;
      }
      parent = target.node;
      insertAt = (parent.children ?? []).length;
    } else if (to.kind === "outside") {
      if (here.parent.id === ROOT_ID) {
        options.status("该层已在根级。");
        return null;
      }
      const groupLoc = locateNode(next, here.parent.id);
      if (!groupLoc || hasLockedAncestor(current, here.parent.id)) {
        options.status("所在组已锁定；请先解锁。");
        return null;
      }
      parent = groupLoc.parent;
      insertAt = groupLoc.index + 1;
    } else {
      const target = to.targetId != null ? locateNode(next, to.targetId) : null;
      if (!target) return null;
      if (hasLockedAncestor(current, target.parent.id)) {
        options.status("目标或所在组已锁定；请先解锁。");
        return null;
      }
      parent = target.parent;
      insertAt = target.index + (to.kind === "above" ? 1 : 0);
    }
    if (unit.length > 1 && here.parent !== parent) {
      options.status("背景与主体须成对移动；请先明确解除关联。");
      return null;
    }
    const list = here.parent.children!;
    const picked = unit.map((u) => list.find((c) => c.id === u)).filter((c): c is LayerNode => Boolean(c));
    if (picked.length !== unit.length) return null;
    const sameParent = here.parent === parent;
    const targetInPicked = to.targetId != null && picked.some((p) => p.id === to.targetId);
    const originalIndex = here.index;
    for (const p of picked) list.splice(list.indexOf(p), 1);
    const adjusted = sameParent && targetInPicked
      ? Math.min(insertAt, list.length)
      : sameParent && insertAt > originalIndex
        ? insertAt - picked.length
        : insertAt;
    parent.children!.splice(Math.max(0, Math.min(adjusted, parent.children!.length)), 0, ...picked);
    if (!clipRelationsIntact(next) || !backgroundPairsAdjacent(next)) {
      options.status("结构变化会破坏剪贴或背景关联，已取消；请先解除关联。");
      return null;
    }
    return commit(next, "层序已更新，可一步撤销。");
  }

  /** 键盘可达的单步上移／下移（按面板显示方向）。 */
  function stepMove(id: number, direction: "up" | "down") {
    const current = tree();
    if (!current) return null;
    const rows = displayRows(current, state.folded);
    const at = rows.findIndex((r) => r.node.id === id);
    if (at < 0) return null;
    const neighbor = rows[at + (direction === "up" ? -1 : 1)];
    if (!neighbor) return null;
    return moveNode(id, { kind: direction === "up" ? "above" : "below", targetId: neighbor.node.id });
  }

  function clearBackgroundFor(id: number) {
    const current = tree();
    const node = findNode(current, id);
    if (!node || node.background_for == null) return null;
    if (hasLockedAncestor(current, id)) {
      options.status("该层或所在组已锁定；请先解锁。");
      return null;
    }
    const next = structuredClone(current!);
    delete findNode(next, id)!.background_for;
    return commit(next, "已解除背景关联，可分别移动。");
  }

  function isPrimary(nodeOrId: LayerNode | number | null | undefined): boolean {
    const current = tree();
    const primary = primaryPhoto(current);
    if (!primary) return false;
    const node = typeof nodeOrId === "object" ? nodeOrId : findNode(current, nodeOrId ?? null);
    return Boolean(node && node.id === primary.id);
  }

  function remove(id: number) {
    const current = tree();
    const node = findNode(current, id);
    if (!node || id === ROOT_ID) return null;
    const primary = primaryPhoto(current);
    if (primary && allNodes({ root: node }).some((n) => n.id === primary.id)) {
      options.status("主节点不能删除；可先隐藏该层或停用合成。");
      return null;
    }
    if (hasLockedAncestor(current, id)) {
      options.status("该层或所在组已锁定；解锁后再删除。");
      return null;
    }
    const next = structuredClone(current!);
    const loc = locateNode(next, id)!;
    loc.parent.children!.splice(loc.index, 1);
    return commit(next, "已删除。");
  }

  /** 剪贴到下方底层；连续剪贴共享同一底层，不转贴到中间邻层。 */
  function setClip(id: number) {
    const current = tree();
    const loc = locateNode(current, id);
    if (!current || !loc || !isContent(loc.node)) return null;
    if (hasLockedAncestor(current, id)) {
      options.status("该层或所在组已锁定；请先解锁。");
      return null;
    }
    if (loc.node.clip_to != null) {
      const next = structuredClone(current);
      delete locateNode(next, id)!.node.clip_to;
      return commit(next, "已解除剪贴。");
    }
    const siblings = loc.parent.children!;
    const below = siblings[loc.index - 1];
    if (!below || !isContent(below)) {
      options.status("下方没有可剪贴的内容底层。");
      return null;
    }
    const baseId = below.clip_to ?? below.id;
    const base = siblings.find((c) => c.id === baseId && isContent(c));
    if (!base) {
      options.status("下方没有可剪贴的内容底层。");
      return null;
    }
    const next = structuredClone(current);
    locateNode(next, id)!.node.clip_to = baseId;
    if (!clipRelationsIntact(next)) {
      options.status("结构变化会破坏剪贴关联，已取消；请先解除关联。");
      return null;
    }
    return commit(next, "已剪贴到下方底层。");
  }

  function setBackgroundFor(backgroundId: number, subjectId: number) {
    const current = tree();
    if (!current) return null;
    const bgLoc = locateNode(current, backgroundId);
    const subjectLoc = locateNode(current, subjectId);
    if (
      !bgLoc || !subjectLoc || !isContent(bgLoc.node) || !isContent(subjectLoc.node)
      || backgroundId === subjectId
    ) {
      options.status("背景与主体须是不同的内容层。");
      return null;
    }
    if (bgLoc.parent.id !== subjectLoc.parent.id) {
      options.status("背景与主体须在同一组内；请先移到同一组或解除关联。");
      return null;
    }
    if (hasLockedAncestor(current, backgroundId) || hasLockedAncestor(current, subjectId)) {
      options.status("背景、主体或所在组已锁定；请先解锁。");
      return null;
    }
    const existing = bgLoc.parent.children!.find(
      (c) => c.background_for === subjectId && c.id !== backgroundId,
    );
    if (existing) {
      options.status("该主体已有背景关联；请先解除原关联后再指定。");
      return null;
    }
    const next = structuredClone(current);
    const bg = locateNode(next, backgroundId)!;
    bg.node.background_for = subjectId;
    const siblings = bg.parent.children!;
    siblings.splice(bg.index, 1);
    const subjectIndex = siblings.findIndex((c) => c.id === subjectId);
    siblings.splice(subjectIndex, 0, bg.node);
    const error = validateTree(next);
    if (error) {
      options.status(messageOf(error));
      return null;
    }
    if (!clipRelationsIntact(next) || !backgroundPairsAdjacent(next)) {
      options.status("结构变化会破坏剪贴或背景关联，已取消；请先解除关联。");
      return null;
    }
    return commit(next, "已指定背景关联。");
  }

  function ensureUnlocked(ids: number[]): boolean {
    const current = tree();
    const locked = ids
      .map((id) => findNode(current, id))
      .filter((node): node is LayerNode => Boolean(node) && hasLockedAncestor(current, node!.id))
      .map((node) => node.name || `#${node.id}`);
    if (locked.length) {
      options.status(`锁定对象：${locked.join("、")}；请解锁后再操作。`);
      return false;
    }
    return true;
  }

  function group(ids: number[]) {
    if (!ids || ids.length < 2) return null;
    const current = tree();
    if (!current || new Set(ids).size !== ids.length || ids.includes(ROOT_ID)) return null;
    if (!ensureUnlocked(ids)) return null;
    const locs = ids.map((id) => locateNode(current, id));
    if (locs.some((loc) => !loc)) return null;
    const parent = locs[0]!.parent;
    if (locs.some((loc) => loc!.parent !== parent)) {
      options.status("只能编组同一层内的内容层。");
      return null;
    }
    const sorted = [...locs].sort((a, b) => a!.index - b!.index);
    if (sorted.some((loc) => isEffect(loc!.node))) {
      options.status("调整或修复效果行不能编入组；请只选择内容层。");
      return null;
    }
    const min = sorted[0]!.index;
    const maxIndex = sorted[sorted.length - 1]!.index;
    if (maxIndex - min + 1 !== sorted.length) {
      options.status("只能编组同一层内连续排列的内容层；非连续选择会改变叠放顺序，已保留原层序。");
      return null;
    }
    const selectedIds = new Set(ids);
    const siblings = parent.children!;
    const pickedNodes = sorted.map((loc) => loc!.node);
    for (const node of pickedNodes) {
      if ((node.blend ?? "Normal") !== "Normal" && node.clip_to == null) {
        options.status("所选内容含非正常混合模式，编组会改变与下方内容的叠加；已保留原层序。");
        return null;
      }
      if (
        node.background_for != null
        && siblings.some((c) => c.id === node.background_for && isContent(c))
        && !selectedIds.has(node.background_for)
      ) {
        options.status("背景与主体须一起编组，或先明确解除关联。");
        return null;
      }
      if (siblings.some((c) => c.background_for === node.id && isContent(c) && !selectedIds.has(c.id))) {
        options.status("背景与主体须一起编组，或先明确解除关联。");
        return null;
      }
      if (node.clip_to != null && !selectedIds.has(node.clip_to)) {
        options.status("剪贴层与其底层须一起编组，或先解除剪贴。");
        return null;
      }
    }
    if (siblings.some((c) => !selectedIds.has(c.id) && c.clip_to != null && selectedIds.has(c.clip_to))) {
      options.status("剪贴层与其底层须一起编组，或先解除剪贴。");
      return null;
    }
    const next = structuredClone(current);
    const parentNext = parent.id === ROOT_ID ? next.root : findNode(next, parent.id)!;
    const picked = sorted.map((loc) => findNode(next, loc!.node.id)!);
    const groupNode: LayerNode = {
      id: nextId(next),
      name: "组",
      content: { kind: "group" },
      visible: true,
      locked: false,
      opacity: 100,
      blend: "Normal",
      transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100, angle_millideg: 0, flip_h: false, flip_v: false, mask_linked: true },
      children: picked,
    };
    const rest = parentNext.children!.filter((n) => !selectedIds.has(n.id));
    rest.splice(min, 0, groupNode);
    parentNext.children = rest;
    if (!clipRelationsIntact(next) || !backgroundPairsAdjacent(next)) {
      options.status("结构变化会破坏剪贴或背景关联，已保留原层序。");
      return null;
    }
    return commit(next, "已编组。");
  }

  function ungroup(id: number) {
    const current = tree();
    const loc = locateNode(current, id);
    if (!current || !loc || nodeKind(loc.node) !== "group") return null;
    const g = loc.node;
    if (hasLockedAncestor(current, id)) {
      options.status("组或所在组已锁定；请先解锁。");
      return null;
    }
    const children = g.children ?? [];
    if (children.some((c) => c.locked)) {
      options.status("组内含锁定子层；请先解锁。");
      return null;
    }
    if (g.visible === false) {
      options.status("组已隐藏；解组会改变显隐，已保留组。");
      return null;
    }
    if (!isIdentityTransform(g.transform)) {
      options.status("组带有位移、缩放、旋转或翻转，解组会丢失变换；已保留组。");
      return null;
    }
    if ((g.opacity ?? 100) !== 100 || (g.blend ?? "Normal") !== "Normal") {
      options.status("组带非默认不透明度或混合模式，解组会改变画面；已保留组。");
      return null;
    }
    if (g.mask != null) {
      options.status("组带蒙版，解组会改变范围；请先移除蒙版。");
      return null;
    }
    const stroke = g.stroke as { enabled?: boolean } | null | undefined;
    if (g.shadow?.enabled || stroke?.enabled) {
      options.status("组带描边或投影效果，解组会改变画面；请先停用。");
      return null;
    }
    if (g.clip_to != null || g.background_for != null) {
      options.status("组参与剪贴或背景关联，解组会改变关系；请先解除关联。");
      return null;
    }
    if (children.some((c) => isEffect(c))) {
      options.status("组带效果行，解组会改变效果；请先在右栏处理。");
      return null;
    }
    if (children.some((c) => c.clip_to == null && (c.blend ?? "Normal") !== "Normal")) {
      options.status("组内层含非正常混合模式，解组会改变与组外内容的叠加；已保留组。");
      return null;
    }
    if (allNodes(current).some((n) => n.id !== id && (n.clip_to === id || n.background_for === id))) {
      options.status("组被剪贴或背景关联引用，解组会改变关系；请先解除关联。");
      return null;
    }
    const next = structuredClone(current);
    const target = locateNode(next, id)!;
    const parent = target.parent;
    parent.children!.splice(target.index, 1, ...(target.node.children ?? []));
    const error = validateTree(next);
    if (error) {
      options.status(messageOf(error));
      return null;
    }
    if (!clipRelationsIntact(next) || !backgroundPairsAdjacent(next)) {
      options.status("解组会破坏剪贴或背景关联，已保留组；请先解除关联。");
      return null;
    }
    return commit(next, "已解组。");
  }

  function enter() {
    if (tree()) return commit(tree()!, null);
    return commit(initialTree(), "已建立当前照片图层；可继续添加内容。");
  }

  return {
    state,
    tree,
    enter,
    selectedNode,
    select,
    setSolo,
    toggleFold,
    invalidate,
    flatRows: () => flatRows(tree()),
    rename,
    setFlag,
    setOpacity,
    setBlend,
    setTransform,
    addAdjustment,
    addRepair,
    tryReplaceBackground,
    confirmCandidateFrame,
    setCandidateCheckBase,
    markCandidateFailed,
    bindBackgroundCandidate,
    configureBackgroundMatch,
    discardDraft,
    cancelDraft,
    commitBackground,
    setMask,
    clearMask,
    setAdjustmentTarget,
    setAdjustmentParams,
    setMaskLinked,
    setShadow,
    setStroke,
    adoptMatch,
    duplicate,
    moveNode,
    stepMove,
    clearBackgroundFor,
    reorder,
    remove,
    setClip,
    setBackgroundFor,
    isPrimary,
    ensureUnlocked,
    group,
    ungroup,
  };
}
