// V4-17 · 人像工作区控制器（严格 TS）。
//
// 正式「人像」页的八类入口（肤质/肤色/祛瑕/五官/头发/妆容/脸形/身形）、人物选择、
// 范围确认、共用参数行与只读对照。人物条目、范围对象与成像仍归 Rust 服务；
// 本模块只持有当前会话的目标与控件状态，并保证迟到回执按激活/修订/目标丢弃。
//
// 纯逻辑（人物配对、上下文文案、对照配方）与 DOM 装配分开，便于离线单测。

import { createParamRow } from "../shared/param_row.js";
import type { ParamItem, ParamRow } from "../shared/param_row.js";
// 复用已有取样修复候选转换（JS 模块，浏览器与 node:test 共用）。
import { syncCandidateRepairs } from "./blemish_candidates.js";
import {
  createSelectionState,
  enterMulti,
  exitMulti,
  hitPortraitAt,
  pruneSelection,
  resolveCandidateIndex,
  scopeChanged,
  selectSingle,
  selectionCount,
  toggleSelected,
} from "./portrait_selection.js";
import type { PersonBox, SelectionScope, SelectionState } from "./portrait_selection.js";

export type PortraitCategory =
  | "texture"
  | "tone"
  | "blemish"
  | "facial"
  | "hair"
  | "makeup"
  | "faceShape"
  | "bodyShape";

export type RangeStatus =
  | "idle"
  | "picking"
  | "candidate"
  | "adopted"
  | "waiting"
  | "failed"
  | "unsupported";

export const PORTRAIT_CATEGORIES: ReadonlyArray<{ key: PortraitCategory; label: string }> = [
  { key: "texture", label: "肤质" },
  { key: "tone", label: "肤色" },
  { key: "blemish", label: "祛瑕" },
  { key: "facial", label: "五官" },
  { key: "hair", label: "头发" },
  { key: "makeup", label: "妆容" },
  { key: "faceShape", label: "脸形" },
  { key: "bodyShape", label: "身形" },
];

export const CATEGORY_LABEL: Record<PortraitCategory, string> = {
  texture: "肤质",
  tone: "肤色",
  blemish: "祛瑕",
  facial: "五官",
  hair: "头发",
  makeup: "妆容",
  faceShape: "脸形",
  bodyShape: "身形",
};

/** 旧「局部」子工具名 → 新人像类别（入口迁移与工具查找兼容）。 */
export function portraitCategoryFromLegacyTool(tool: string | undefined | null): PortraitCategory | null {
  switch (tool) {
    case "skin":
    case "portrait":
    case "texture":
      return "texture";
    case "tone":
      return "tone";
    case "blemish":
      return "blemish";
    case "facial":
      return "facial";
    case "hair":
      return "hair";
    case "makeup":
      return "makeup";
    case "warp":
    case "faceShape":
      return "faceShape";
    case "bodyShape":
    case "shaping":
      return "bodyShape";
    default:
      return null;
  }
}

export interface PortraitEntryLike {
  entry_id: string;
  person_object_id: string;
  enabled?: boolean;
  texture_enabled?: boolean;
  tone_enabled?: boolean;
  light_enabled?: boolean;
  texture?: { smooth?: number };
  tone?: { even?: number; reduce_red?: number; cool_warm?: number; neck?: number };
  light?: { under_eye?: number; shine?: number; fine_light?: number };
  restore_strokes?: unknown[];
  skin_object_id?: string | null;
  protection_object_id?: string | null;
  features?: any;
  blemish_repair_ids?: string[];
}

export interface ShapingPartLike {
  part_id: string;
  enabled?: boolean;
  kind?: string;
  params?: { amount?: number };
  geometry?: unknown;
  range_object_id?: string | null;
  protect_object_id?: string | null;
  exclude_object_id?: string | null;
  restore?: number;
}

export interface ShapingEntryLike {
  entry_id: string;
  person_object_id: string;
  enabled?: boolean;
  parts?: ShapingPartLike[];
}

export interface PersonGroup {
  /** 选择键：成对时以人像条目 ID 为主，只有形变时用形变条目 ID。 */
  key: string;
  personObjectId: string;
  portraitEntryId: string | null;
  shapingEntryId: string | null;
  portraitEntry: PortraitEntryLike | null;
  shapingEntry: ShapingEntryLike | null;
  label: string;
  /** 一对多、多对多或归属不明：保留各自条目，不自动配对。 */
  ambiguous: boolean;
  order: number;
}

/**
 * V4-17/2：把当前版本的人像条目与形变条目配对成人物列表。
 *
 * 规则：仅在两段各有一条且指向同一本人覆盖对象时才自动关联；各段保留原 ID。
 * 只有一段时仍列出该人（首次采用另一类部位时再补建）。一对多或多对多不猜，
 * 各自列出并标 ambiguous。
 */
export function portraitPersons(
  portraitSegment: { entries?: PortraitEntryLike[] } | null | undefined,
  refineSegment: { shaping?: { entries?: ShapingEntryLike[] } } | null | undefined,
  coverageOf?: (personObjectId: string) => string | null | undefined,
): PersonGroup[] {
  const portraits = portraitSegment?.entries ?? [];
  const shapings = refineSegment?.shaping?.entries ?? [];
  const groups: PersonGroup[] = [];
  const visited = new Set<string>();
  const identityOf = (id: string): string => coverageOf?.(id) || id;
  let order = 0;

  const pushPair = (
    personObjectId: string,
    ps: PortraitEntryLike[],
    ss: ShapingEntryLike[],
  ): void => {
    if (ps.length <= 1 && ss.length <= 1) {
      const p = ps[0] ?? null;
      const s = ss[0] ?? null;
      const index = order;
      order += 1;
      groups.push({
        key: p?.entry_id ?? s?.entry_id ?? personObjectId,
        personObjectId,
        portraitEntryId: p?.entry_id ?? null,
        shapingEntryId: s?.entry_id ?? null,
        portraitEntry: p,
        shapingEntry: s,
        label: `人物 ${index + 1}`,
        ambiguous: false,
        order: index,
      });
      return;
    }
    for (const p of ps) {
      const index = order;
      order += 1;
      groups.push({
        key: p.entry_id,
        personObjectId,
        portraitEntryId: p.entry_id,
        shapingEntryId: null,
        portraitEntry: p,
        shapingEntry: null,
        label: `人物 ${index + 1}（精修条目 ${p.entry_id}）`,
        ambiguous: true,
        order: index,
      });
    }
    for (const s of ss) {
      const index = order;
      order += 1;
      groups.push({
        key: s.entry_id,
        personObjectId,
        portraitEntryId: null,
        shapingEntryId: s.entry_id,
        portraitEntry: null,
        shapingEntry: s,
        label: `人物 ${index + 1}（形变条目 ${s.entry_id}）`,
        ambiguous: true,
        order: index,
      });
    }
  };

  for (const p of portraits) {
    const id = String(p?.person_object_id ?? "");
    if (!id) {
      const index = order;
      order += 1;
      groups.push({
        key: p.entry_id,
        personObjectId: "",
        portraitEntryId: p.entry_id,
        shapingEntryId: null,
        portraitEntry: p,
        shapingEntry: null,
        label: `人物 ${index + 1}`,
        ambiguous: true,
        order: index,
      });
      continue;
    }
    const identity = identityOf(id);
    if (visited.has(identity)) continue;
    visited.add(identity);
    // 同覆盖异 ID：两段 ID 不同但覆盖内容同一时按同一人配对，各段仍保留原 ID。
    pushPair(
      id,
      portraits.filter((e) => identityOf(String(e.person_object_id ?? "")) === identity),
      shapings.filter((e) => identityOf(String(e.person_object_id ?? "")) === identity),
    );
  }
  for (const s of shapings) {
    const id = String(s?.person_object_id ?? "");
    if (!id) continue;
    const identity = identityOf(id);
    if (visited.has(identity)) continue;
    visited.add(identity);
    pushPair(
      id,
      [],
      shapings.filter((e) => identityOf(String(e.person_object_id ?? "")) === identity),
    );
  }
  return groups;
}

export interface PortraitContextInput {
  category: PortraitCategory;
  personLabel: string | null;
  selectedCount: number;
  rangeStatus: RangeStatus;
  rangeDetail?: string;
  modeHint?: string;
  ambiguous?: boolean;
}

export interface PortraitContextText {
  toolLine: string;
  badge: string;
  badgeStatus: RangeStatus;
  targetLine: string;
  actionLine: string;
  exitLine: string;
}

const BADGE_TEXT: Record<RangeStatus, string> = {
  idle: "待确认范围",
  picking: "识别中",
  candidate: "候选待采用",
  adopted: "已确认",
  waiting: "等待中",
  failed: "识别失败",
  unsupported: "不可用",
};

const ADOPTED_ACTION: Record<PortraitCategory, string> = {
  texture: "调节保纹理柔肤；需要修边或保护时展开「范围与蒙版设置」。",
  tone: "调节肤色与光影；保护处和另一人保持原样。",
  blemish: "检测瑕疵候选后逐处勾选；取样与保护在本面板核对。",
  facial: "选择五官部位后调整；未建档的部位可识别候选或手绘。",
  hair: "调整发色与光泽；发丝间隙与背景保持原样。",
  makeup: "选择妆容部位设置颜色与浓度；旧唇色冲突会先提示。",
  faceShape: "核对部位与标定后调整脸形；保护与恢复按人保存。",
  bodyShape: "核对部位与标定后调整身形；邻人与背景直线保持原样。",
};

/** V4-17/1：常驻上下文栏文案（人物、部位、范围状态、下一步与退出方式）。 */
export function describePortraitContext(input: PortraitContextInput): PortraitContextText {
  const label = CATEGORY_LABEL[input.category] ?? input.category;
  const toolLine = `人像 · ${label}${input.modeHint ? ` · ${input.modeHint}` : ""}`;
  const badge = BADGE_TEXT[input.rangeStatus] ?? "待确认范围";
  const count = input.selectedCount;
  const targetLine = input.personLabel
    ? `当前人物：${input.personLabel}${count > 1 ? `（已选 ${count} 人）` : ""}${input.rangeDetail ? ` · ${input.rangeDetail}` : ""}`
    : "当前人物：未选择";
  let actionLine: string;
  if (!input.personLabel) {
    actionLine = "点「识别当前人」在本机查找人物；单人照自动选中并预览范围，多人从列表或画面选人。";
  } else if (input.ambiguous) {
    actionLine = "该人物有多条归属不明的条目；请先核对归属，或继续从原有条目操作。";
  } else {
    switch (input.rangeStatus) {
      case "picking":
        actionLine = "正在本机识别当前人的范围，完成后核对覆盖再采用。";
        break;
      case "candidate":
        actionLine = "核对覆盖后点「采用范围」；确认后才写入当前版本，可撤销。";
        break;
      case "adopted":
        actionLine = ADOPTED_ACTION[input.category];
        break;
      case "failed":
        actionLine = "识别未完成；可重试、手绘范围，或先处理其他类别。";
        break;
      case "unsupported":
        actionLine = "当前系统或照片不可用自动识别；可用手绘或标定入口。";
        break;
      case "waiting":
        actionLine = "等待当前操作完成；可继续查看画面，结果按当前人物接纳。";
        break;
      default:
        actionLine = "点「识别当前人」生成范围候选；候选不会改动照片。";
        break;
    }
  }
  const exitLine = "Esc 取消当前操作 · 点「返回调整」结束人像工具";
  return { toolLine, badge, badgeStatus: input.rangeStatus, targetLine, actionLine, exitLine };
}

/** V4-17/1：按类别给出单项对照的观察配方（无可用配方返回空串）。 */
export function portraitItemObserve(category: PortraitCategory, entryId: string | null): string {
  switch (category) {
    case "texture":
      return "portrait:texture";
    case "tone":
      return "portrait:tone";
    case "facial":
      return entryId ? `features:facial@${entryId}` : "features:facial";
    case "hair":
      return entryId ? `features:hair@${entryId}` : "features:hair";
    case "makeup":
      return entryId ? `features:cosmetic@${entryId}` : "features:cosmetic";
    case "faceShape":
    case "bodyShape":
      return "refine:shaping";
    default:
      return "";
  }
}

/** 当前人物的整体对照配方（旁路该人全部精修、关联祛瑕与逐人形变）。 */
export function portraitPersonObserve(entryId: string | null): string {
  return entryId ? `portrait:all@${entryId}` : "portrait:all";
}

// ---------- 参数行定义 ----------

interface SliderSpec extends ParamItem {
  path: string;
}

function spec(
  key: string,
  label: string,
  path: string,
  min: number,
  max: number,
  step: number,
  def = 0,
): SliderSpec {
  return { key, label, path, min, max, step, default: def, unit: "float" };
}

const TEXTURE_SLIDERS: SliderSpec[] = [
  spec("portrait.texture.smooth", "保纹理柔肤", "texture.smooth", 0, 1, 0.01),
];

const TONE_SLIDERS: SliderSpec[] = [
  spec("portrait.tone.even", "均匀肤色", "tone.even", 0, 1, 0.01),
  spec("portrait.tone.reduce_red", "减红", "tone.reduce_red", 0, 1, 0.01),
  spec("portrait.tone.cool_warm", "冷暖", "tone.cool_warm", -1, 1, 0.01),
  spec("portrait.tone.neck", "脸颈协调", "tone.neck", 0, 1, 0.01),
  spec("portrait.light.under_eye", "眼下", "light.under_eye", 0, 1, 0.01),
  spec("portrait.light.shine", "油光", "light.shine", 0, 1, 0.01),
  spec("portrait.light.fine_light", "细小明暗", "light.fine_light", 0, 1, 0.01),
];

const FACIAL_PARTS: ReadonlyArray<{ label: string; name: string; fields: Array<[string, string]> }> = [
  { label: "left_eye", name: "左眼", fields: [["whiten", "眼白提亮"], ["reduce_cast", "减偏"], ["iris_detail", "虹膜细节"], ["sparkle", "眼神光"]] },
  { label: "right_eye", name: "右眼", fields: [["whiten", "眼白提亮"], ["reduce_cast", "减偏"], ["iris_detail", "虹膜细节"], ["sparkle", "眼神光"]] },
  { label: "lips", name: "嘴唇", fields: [["hue", "色相"], ["saturation", "饱和度"], ["wrinkle", "唇纹"]] },
  { label: "teeth", name: "牙齿", fields: [["reduce_cast", "减偏"], ["whiten", "提亮"]] },
];

const MAKEUP_PARTS: ReadonlyArray<{ label: string; name: string }> = [
  { label: "brow", name: "眉色" },
  { label: "eyeshadow", name: "眼影" },
  { label: "blush", name: "腮红" },
  { label: "lipstick", name: "唇妆" },
];

const HAIR_SLIDERS: SliderSpec[] = [
  spec("portrait.hair.tint", "发色", "hair.tint", 0, 1, 0.01),
  spec("portrait.hair.gloss", "光泽", "hair.gloss", 0, 1, 0.01),
];

const FACE_PART_IDS = new Set([
  "face_left", "face_right", "jaw", "eye_left", "eye_right", "brow_left", "brow_right", "nose", "mouth",
]);
const PART_LABELS: Record<string, string> = {
  face_left: "左脸轮廓", face_right: "右脸轮廓", jaw: "下颌",
  eye_left: "左眼", eye_right: "右眼", brow_left: "左眉", brow_right: "右眉",
  nose: "鼻宽", mouth: "嘴宽", shoulder_left: "左肩", shoulder_right: "右肩",
  neck: "颈宽", waist: "腰身", arm_left: "左臂", arm_right: "右臂",
  leg_left: "左腿", leg_right: "右腿",
};

function getPath(target: any, path: string): number {
  const parts = path.split(".");
  let node = target;
  for (const part of parts) node = node?.[part];
  return typeof node === "number" && Number.isFinite(node) ? node : 0;
}

function setPath(target: any, path: string, value: number): void {
  const parts = path.split(".");
  let node = target;
  for (let i = 0; i < parts.length - 1; i += 1) {
    const part = parts[i];
    if (node[part] == null || typeof node[part] !== "object") node[part] = {};
    node = node[part];
  }
  node[parts[parts.length - 1]] = value;
}

function clone<T>(value: T): T {
  return value == null ? value : (JSON.parse(JSON.stringify(value)) as T);
}

export interface PortraitWorkspaceDeps {
  document: any;
  invoke: (name: string, args?: any) => Promise<any>;
  readContext: () => any;
  status: (text: string) => void;
  clearError?: () => void;
  fail: (message: string) => void;
  applyRevision: (out: any, activation: any) => boolean | void;
  requestPreview: () => any;
  refreshStatus?: () => void;
  drawOverlay?: () => void;
  applyPatches?: (patches: any[], options?: any) => Promise<any> | any;
  readSampledItems?: () => any[];
  /** 写观察配方（portrait:/features:/refine: 或空串清空），由页面回写预览状态。 */
  setObserve?: (observe: string) => void;
  readObserve?: () => string;
  setWholeCompare?: () => Promise<void> | void;
  setFull100?: () => void;
  /** 把当前呈现帧中人物框区域画到缩略图 canvas；不可用时返回 false。 */
  drawPersonThumb?: (canvas: any, box: PersonBox) => boolean;
  /** 记录本人覆盖对象 → 覆盖内容身份，供同覆盖异 ID 配对。 */
  noteCoverage?: (personObjectId: string, contentId: string) => void;
  /** 缺少自动观测时的手动入口（切到旧局部子工具的手绘/标定）。 */
  manualFallback?: (category: PortraitCategory) => void;
  /** V4-17/5：显示或隐藏有效覆盖视图（按当前呈现帧映射）；null 清空。 */
  setCoverageOverlay?: (target: { entryId: string; part: string } | null) => void;
  /** V4-17/5：修订或范围变化后刷新有效覆盖视图。 */
  refreshCoverageOverlay?: () => void;
}

interface RangeCandidate {
  requestId: string;
  activation: number;
  revision: number;
  personObjectId: string;
  objectId: string;
  developPrefix: string;
  kind: "skin" | "hair" | "body" | "face";
}

interface DetectionState {
  activation: number | null;
  key: string;
  candidates: any[];
  selected: number;
}

interface PartAvailabilityWire {
  label: string;
  available: boolean;
  reliability: number;
  reason: string;
}

export interface PortraitWorkspaceController {
  setVisible(visible: boolean): void;
  setCategory(category: PortraitCategory | string): void;
  syncFromDocument(): void;
  category(): PortraitCategory;
  selectedKey(): string | null;
  /** 明确多选时的人物键集合；单人为空数组。 */
  selectedKeys(): string[];
  /** 画布点击命中人物（源坐标）；只选择不写编辑。 */
  pickAtSource(source: { x: number; y: number } | null): boolean;
  /** Esc / 失焦 / 指针取消：退出画布命中与未采用的候选。 */
  handleEscape(): boolean;
  /** 进入对照或离开工具时清理提示、候选与画布捕获状态。 */
  resetInteraction(): void;
  /** 手工建人当前绘制角色（空串=未在绘制），供画布指针捕获。 */
  paintRole(): string;
  /** 画布松手后提交一笔手绘笔迹到当前暂存目标。 */
  commitPaintStroke(stroke: any): Promise<void>;
  dispose(): void;
}

export function createPortraitWorkspace(deps: PortraitWorkspaceDeps): PortraitWorkspaceController {
  const doc = deps.document;
  const el = {
    panel: doc.getElementById("portrait-workspace"),
    contextTool: doc.getElementById("pw-context-tool"),
    contextBadge: doc.getElementById("pw-context-badge"),
    contextTarget: doc.getElementById("pw-context-target"),
    contextAction: doc.getElementById("pw-context-action"),
    contextExit: doc.getElementById("pw-context-exit"),
    categories: doc.getElementById("pw-categories"),
    people: doc.getElementById("pw-people"),
    peopleStatus: doc.getElementById("pw-people-status"),
    peopleMulti: doc.getElementById("pw-people-multi"),
    peopleCount: doc.getElementById("pw-people-count"),
    rangeStatus: doc.getElementById("pw-range-status"),
    rangeDetail: doc.getElementById("pw-range-detail"),
    rangeDetect: doc.getElementById("pw-range-detect"),
    rangeAdopt: doc.getElementById("pw-range-adopt"),
    rangeRetry: doc.getElementById("pw-range-retry"),
    rangeAdvanced: doc.getElementById("pw-range-advanced"),
    manualPerson: doc.getElementById("pw-manual-person"),
    manualPart: doc.getElementById("pw-manual-part"),
    manualProtection: doc.getElementById("pw-manual-protection"),
    manualStop: doc.getElementById("pw-manual-stop"),
    manualCancel: doc.getElementById("pw-manual-cancel"),
    coverageView: doc.getElementById("pw-coverage-view"),
    rangeErase: doc.getElementById("pw-range-erase"),
    rangeProtect: doc.getElementById("pw-range-protect-paint"),
    rangeRecompute: doc.getElementById("pw-range-recompute"),
    params: doc.getElementById("pw-params"),
    compareItem: doc.getElementById("pw-compare-item"),
    comparePerson: doc.getElementById("pw-compare-person"),
    compareAll: doc.getElementById("pw-compare-all"),
    view100: doc.getElementById("pw-view-100"),
    status: doc.getElementById("pw-status"),
  };

  let visible = false;
  let category: PortraitCategory = "texture";
  let selection: SelectionState = createSelectionState();
  let scope: SelectionScope | null = null;
  let persons: PersonGroup[] = [];
  let portraitSegment: any = null;
  let refineSegment: any = null;
  let detection: DetectionState = { activation: null, key: "", candidates: [], selected: -1 };
  let pickHint = "";
  let rangeStatus: RangeStatus = "idle";
  let rangeDetail = "";
  let candidate: RangeCandidate | null = null;
  let rangeRequest = 0;
  let featurePart = "left_eye";
  let makeupPart = "lipstick";
  let shapePart = "";
  let gesture: { session: number; gesture: number } | null = null;
  let pendingDraft: Promise<void> = Promise.resolve();
  let busy = false;
  let compareKind: "" | "item" | "person" | "all" = "";
  let blemishWire: any = null;
  let blemishSelected = new Set<string>();
  // V4-17/3：人物观测摘要缓存（同版本同人切回复用；切人/切版本丢弃迟到回执）。
  const observationCache = new Map<string, any>();
  let observationKey = "";
  let observationPendingKey = "";
  let observation: any = null;
  let observationRequest = 0;
  let autoDetectScope: string | null = null;
  // V4-17/4：手工建人与临时范围（暂存于服务内存，显式采用才写档）。
  let stageSeq = 0;
  let paintPart = "";
  let manualRequestId = "";
  let manualRevision = 0;
  let manualPersonObjectId = "";
  let manualStrokes: Record<string, any[]> = {};
  // V4-17/5：有效覆盖检查与重算候选状态。
  let coverageVisible = false;
  let recomputeWire: any = null;
  const rows = new Map<string, ParamRow>();
  const disposers: Array<() => void> = [];

  function context(): any {
    return deps.readContext() ?? {};
  }

  function activation(): number | undefined {
    const value = context().activationId;
    return typeof value === "number" ? value : undefined;
  }

  function currentGroup(): PersonGroup | null {
    return persons.find((group) => group.key === selection.primary) ?? null;
  }

  /** 同覆盖异 ID 配对：上下文可提供人物对象 → 覆盖内容身份映射。 */
  function coverageOf(id: string): string | null | undefined {
    const map = context().personCoverage;
    return map && typeof map === "object" ? map[id] : undefined;
  }

  function scopeNow(): SelectionScope {
    const ctx = context();
    return {
      activation: typeof ctx.activationId === "number" ? ctx.activationId : null,
      variantId: String(ctx.variant?.variantId ?? ctx.variantId ?? ""),
    };
  }

  function currentEntry(): PortraitEntryLike | null {
    return currentGroup()?.portraitEntry ?? null;
  }

  /** 条目是否已采用任一范围（皮肤/保护/五官/头发/妆容），供范围状态显示。 */
  function entryHasRange(entry: PortraitEntryLike | null): boolean {
    if (!entry) return false;
    if (entry.skin_object_id || entry.protection_object_id) return true;
    const features: any = entry.features;
    if (!features) return false;
    const items = [
      features.facial?.left_eye, features.facial?.right_eye, features.facial?.lips,
      features.facial?.teeth, features.hair?.hair, features.cosmetic?.brow,
      features.cosmetic?.eyeshadow, features.cosmetic?.blush, features.cosmetic?.lipstick,
    ];
    return items.some((item: any) => item?.range_object_id || item?.protection_object_id);
  }

  function currentShaping(): ShapingEntryLike | null {
    return currentGroup()?.shapingEntry ?? null;
  }

  function setStatus(text: string): void {
    if (el.status) el.status.textContent = text;
  }

  // ---------- 人物与范围 ----------

  function syncFromDocument(): void {
    const ctx = context();
    const nextScope = scopeNow();
    if (scopeChanged(scope, nextScope)) {
      // 独立版本/会话：检测候选、临时范围与观测缓存作废，不跨版本沿用。
      cancelStaged();
      detection = { activation: null, key: "", candidates: [], selected: -1 };
      candidate = null;
      recomputeWire = null;
      coverageVisible = false;
      deps.setCoverageOverlay?.(null);
      paintPart = "";
      manualRequestId = "";
      manualRevision = 0;
      manualPersonObjectId = "";
      manualStrokes = {};
      rangeStatus = "idle";
      rangeDetail = "";
      rangeRequest += 1;
      autoDetectScope = null;
      observationCache.clear();
      observation = null;
      observationKey = "";
      observationPendingKey = "";
      observationRequest += 1;
    }
    scope = nextScope;
    portraitSegment = clone(ctx.portraitSegment ?? null);
    refineSegment = clone(ctx.refineSegment ?? ctx.refine ?? null);
    persons = portraitPersons(portraitSegment, refineSegment, coverageOf);
    const before = selection.primary;
    selection = pruneSelection(selection, persons.map((group) => group.key));
    if (before !== selection.primary) {
      candidate = null;
      if (rangeStatus === "candidate") rangeStatus = "idle";
    }
    if (selection.primary) {
      const group = currentGroup();
      if (entryHasRange(group?.portraitEntry ?? null)) {
        if (rangeStatus === "idle" || rangeStatus === "candidate") {
          rangeStatus = "adopted";
          rangeDetail = "";
        }
      } else if (rangeStatus === "adopted") {
        rangeStatus = "idle";
      }
    }
    renderAll();
    maybeAutoDetect();
  }

  /** V4-17/3：进入人像且当前版本没有可用人物时，后台自动发起一次本机检测。 */
  function maybeAutoDetect(): void {
    if (!visible || busy || persons.length > 0) return;
    if (detection.activation === activation() && detection.candidates.length > 0) return;
    const key = `${activation() ?? ""}|${scope?.variantId ?? ""}`;
    if (autoDetectScope === key) return;
    autoDetectScope = key;
    void detectPeople(true);
  }

  function renderAll(): void {
    renderCategories();
    renderPeople();
    renderRange();
    renderParams();
    renderCompare();
    syncContextBar();
  }

  function renderCategories(): void {
    if (!el.categories) return;
    const buttons = el.categories.querySelectorAll?.("[data-portrait-category]") ?? [];
    for (const button of buttons) {
      const active = button.dataset?.portraitCategory === category;
      button.dataset.active = active ? "1" : "0";
      button.setAttribute?.("aria-selected", String(active));
      button.setAttribute?.("aria-pressed", String(active));
    }
  }

  function isActivePerson(key: string): boolean {
    if (selection.primary === key) return true;
    return selection.multi && selection.selected.includes(key);
  }

  function choosePerson(key: string): void {
    if (selection.multi) {
      const next = toggleSelected(selection, key);
      const primaryChanged = next.primary !== selection.primary;
      selection = next;
      if (primaryChanged) {
        void cancelGesture();
        cancelStaged();
        candidate = null;
        recomputeWire = null;
        rangeRequest += 1;
        const entry = persons.find((group) => group.key === selection.primary)?.portraitEntry;
        rangeStatus = entryHasRange(entry ?? null) ? "adopted" : "idle";
        rangeDetail = "";
        clearBlemishes();
      }
      renderAll();
      deps.drawOverlay?.();
      return;
    }
    if (selection.primary === key) return;
    void cancelGesture();
    cancelStaged();
    selection = selectSingle(selection, key);
    candidate = null;
    recomputeWire = null;
    rangeRequest += 1;
    const entry = persons.find((group) => group.key === key)?.portraitEntry;
    rangeStatus = entryHasRange(entry ?? null) ? "adopted" : "idle";
    rangeDetail = "";
    clearBlemishes();
    renderAll();
    deps.drawOverlay?.();
  }

  function chooseCandidate(index: number): void {
    detection.selected = index;
    selection = selectSingle(selection, null);
    cancelStaged();
    candidate = null;
    recomputeWire = null;
    rangeStatus = "idle";
    rangeDetail = "";
    renderAll();
    void deriveRange();
  }

  function renderPeople(): void {
    if (!el.people) return;
    const nodes: any[] = [];
    for (const group of persons) {
      const button = doc.createElement("button");
      button.type = "button";
      button.className = "person-candidate";
      button.dataset.personKey = group.key;
      button.dataset.active = isActivePerson(group.key) ? "1" : "0";
      button.setAttribute("aria-pressed", String(isActivePerson(group.key)));
      const skin = group.portraitEntry?.skin_object_id ? " · 肤质已采用" : "";
      const shape = group.shapingEntry?.parts?.length ? ` · 形变 ${group.shapingEntry.parts.length} 项` : "";
      const mark = selection.multi && selection.selected.includes(group.key) ? " · 已勾选" : "";
      button.textContent = `${group.label}${skin}${shape}${mark}${group.ambiguous ? " · 待核对归属" : ""}`;
      button.title = group.ambiguous
        ? "该人物有多条条目且归属不明；可继续从原有条目操作"
        : selection.multi
          ? "多选模式：点按加入或移出共同调整"
          : "选择这个人物作为当前精修对象";
      button.addEventListener("click", () => choosePerson(group.key));
      nodes.push(button);
    }
    const activeDetection = detection.activation === activation() && detection.candidates.length > 0;
    if (activeDetection) {
      detection.candidates.forEach((item, index) => {
        const button = doc.createElement("button");
        button.type = "button";
        button.className = "person-candidate";
        button.dataset.personCandidate = String(index);
        button.dataset.active = index === detection.selected ? "1" : "0";
        button.setAttribute("aria-pressed", String(index === detection.selected));
        // 缩略图：从当前呈现帧裁出人物框；不可用时退回文字标签。
        const thumb = doc.createElement("canvas");
        thumb.width = 36;
        thumb.height = 36;
        thumb.className = "pw-person-thumb";
        const drawn = deps.drawPersonThumb?.(thumb, {
          x0: Number(item.x0 ?? 0),
          y0: Number(item.y0 ?? 0),
          x1: Number(item.x1 ?? 0),
          y1: Number(item.y1 ?? 0),
        }) ?? false;
        if (drawn) button.appendChild(thumb);
        const text = doc.createElement("span");
        text.textContent = `候选 ${index + 1} · ${Math.round(Number(item.coverage ?? 0) * 100)}%`;
        button.appendChild(text);
        button.title = "本机检测到的人物候选；选中后核对范围";
        button.addEventListener("click", () => chooseCandidate(index));
        nodes.push(button);
      });
    }
    el.people.replaceChildren?.(...nodes);
    if (el.peopleMulti) {
      el.peopleMulti.disabled = persons.length < 2;
      el.peopleMulti.setAttribute("aria-pressed", String(selection.multi));
      el.peopleMulti.dataset.active = selection.multi ? "1" : "0";
      el.peopleMulti.textContent = selection.multi ? "退出多选" : "多选";
      el.peopleMulti.title = persons.length < 2
        ? "当前版本不足两人，无法共同调整"
        : selection.multi
          ? "退出多选，回到单人调整"
          : "主动进入多选：共同调整肤质、肤色和光影标量";
    }
    if (el.peopleCount) {
      el.peopleCount.textContent = selection.multi ? `已选 ${selectionCount(selection)} 人` : "";
    }
    if (el.peopleStatus) {
      const hasPersons = persons.length > 0;
      const hasCandidates = activeDetection;
      let text: string;
      if (pickHint) {
        text = pickHint;
      } else if (!hasPersons && !hasCandidates) {
        text = "尚未选择人物。点「识别当前人」在本机查找；不会改动照片。";
      } else if (hasPersons && persons.length > 1) {
        text = selection.multi
          ? "多选模式：点按人物加入或移出；只有明确勾选的人共同调整。"
          : `当前版本有 ${persons.length} 位人物；点选其一或直接在画面点人物，切换类别时保持同一人物。`;
      } else if (hasPersons) {
        text = "已选中当前人物；切换类别时保持同一人物。";
      } else {
        text = `检出 ${detection.candidates.length} 位候选；点选一位或直接在画面点人物核对范围。`;
      }
      el.peopleStatus.textContent = text;
    }
  }

  function renderRange(): void {
    if (el.rangeStatus) {
      el.rangeStatus.textContent = BADGE_TEXT[rangeStatus] ?? "待确认范围";
      el.rangeStatus.dataset.status = rangeStatus;
    }
    if (el.rangeDetail) el.rangeDetail.textContent = rangeDetail;
    const group = currentGroup();
    const hasPerson = Boolean(group || (detection.activation === activation() && detection.candidates.length));
    if (el.rangeDetect) {
      el.rangeDetect.disabled = busy || rangeStatus === "picking" || !hasSource();
      el.rangeDetect.title = !hasSource()
        ? "先打开照片"
        : rangeStatus === "picking"
          ? "正在识别，请稍候"
          : "在本机识别当前人的范围（只生成候选，不改动照片）";
      el.rangeDetect.textContent = entryHasRange(group?.portraitEntry ?? null) ? "重新识别" : "识别当前人";
    }
    if (el.rangeAdopt) {
      el.rangeAdopt.disabled = busy || !candidate || rangeStatus !== "candidate"
        || Boolean(recomputeWire && !recomputeWire.canAdopt);
      el.rangeAdopt.title = candidate
        ? (recomputeWire && !recomputeWire.canAdopt ? "重算候选当前不可采用；请处理受影响项或取消" : "把候选范围写入当前版本（可撤销）")
        : "先生成范围候选";
    }
    if (el.rangeRetry) {
      el.rangeRetry.hidden = rangeStatus !== "failed";
      el.rangeRetry.disabled = busy;
    }
    if (el.rangeAdvanced) {
      el.rangeAdvanced.hidden = !hasPerson;
    }
    if (el.manualPerson) {
      el.manualPerson.disabled = busy || !hasSource();
      el.manualPerson.setAttribute("aria-pressed", String(paintPart === "person"));
      el.manualPerson.dataset.active = paintPart === "person" ? "1" : "0";
    }
    if (el.manualPart) {
      el.manualPart.disabled = busy || !hasSource();
      el.manualPart.setAttribute("aria-pressed", String(paintPart === "part"));
      el.manualPart.dataset.active = paintPart === "part" ? "1" : "0";
      el.manualPart.title = `在画面涂抹${CATEGORY_LABEL[category]}部位范围；可多笔叠加`;
    }
    if (el.manualProtection) {
      el.manualProtection.disabled = busy || !hasSource();
      el.manualProtection.setAttribute("aria-pressed", String(paintPart === "protection"));
      el.manualProtection.dataset.active = paintPart === "protection" ? "1" : "0";
    }
    if (el.manualStop) el.manualStop.hidden = !paintPart;
    if (el.manualCancel) el.manualCancel.disabled = !manualRequestId && !paintPart;
    const entry = group?.portraitEntry ?? null;
    const canAdjust = Boolean(group?.portraitEntryId) && entryHasRange(entry) && !busy;
    if (el.coverageView) {
      el.coverageView.disabled = busy || !hasSource() || !group?.portraitEntryId;
      el.coverageView.setAttribute("aria-pressed", String(coverageVisible));
      el.coverageView.dataset.active = coverageVisible ? "1" : "0";
      el.coverageView.textContent = coverageVisible ? "隐藏有效覆盖" : "查看有效覆盖";
      el.coverageView.title = group?.portraitEntryId
        ? "按当前呈现帧查看有效覆盖（部位∩本人边界，扣除保护与邻人）"
        : "先有当前人物条目再查看有效覆盖";
    }
    if (el.rangeErase) {
      el.rangeErase.disabled = !canAdjust || !hasSource();
      el.rangeErase.setAttribute("aria-pressed", String(paintPart === "erase"));
      el.rangeErase.dataset.active = paintPart === "erase" ? "1" : "0";
    }
    if (el.rangeProtect) {
      el.rangeProtect.disabled = !canAdjust || !hasSource();
      el.rangeProtect.setAttribute("aria-pressed", String(paintPart === "protect-range"));
      el.rangeProtect.dataset.active = paintPart === "protect-range" ? "1" : "0";
    }
    if (el.rangeRecompute) {
      el.rangeRecompute.disabled = busy || !hasSource() || !canAdjust;
      el.rangeRecompute.title = group?.portraitEntryId
        ? "按新识别的人物边界重算当前部位，保留既有补擦与保护"
        : "先采用范围再重算";
    }
  }

  function hasSource(): boolean {
    const ctx = context();
    return Boolean(ctx.activationId) && !ctx.compare;
  }

  const PART_NAMES: Record<string, string> = {
    hair: "头发", body: "身体", face: "面部",
    left_eye: "左眼", right_eye: "右眼", lips: "嘴唇", teeth: "牙齿",
    brow: "眉色", eyeshadow: "眼影", blush: "腮红", lipstick: "唇妆",
    face_left: "左脸轮廓", face_right: "右脸轮廓", jaw: "下颌",
    eye_left: "左眼", eye_right: "右眼", brow_left: "左眉", brow_right: "右眉",
    nose: "鼻宽", mouth: "嘴宽", shoulder_left: "左肩", shoulder_right: "右肩",
    neck: "颈宽", waist: "腰身", arm_left: "左臂", arm_right: "右臂",
    leg_left: "左腿", leg_right: "右腿",
  };

  const OBSERVED_PARTS: Record<PortraitCategory, string[]> = {
    texture: ["face", "body"],
    tone: ["face", "body"],
    blemish: ["face"],
    facial: ["left_eye", "right_eye", "lips", "teeth", "brow", "eyeshadow", "blush"],
    hair: ["hair"],
    makeup: ["brow", "eyeshadow", "blush", "lipstick"],
    faceShape: ["face_left", "face_right", "jaw", "eye_left", "eye_right", "brow_left", "brow_right", "nose", "mouth"],
    bodyShape: ["shoulder_left", "shoulder_right", "neck", "waist", "arm_left", "arm_right", "leg_left", "leg_right"],
  };

  function observationKeyNow(): string {
    const group = currentGroup();
    if (!group?.personObjectId) return "";
    const ctx = context();
    return `${ctx.activationId ?? ""}|${ctx.revision ?? ""}|${group.personObjectId}`;
  }

  /** V4-17/3：按人物对象拉取观测摘要；同版本同人切回复用，切人/切版本丢弃迟到结果。 */
  function refreshObservation(): void {
    const key = observationKeyNow();
    observationKey = key;
    if (!key) {
      observation = null;
      return;
    }
    if (observationCache.has(key)) {
      observation = observationCache.get(key);
      return;
    }
    // 同人同版本的在途请求只发一次（切类别不重复拉取）。
    if (observationPendingKey === key) return;
    observationPendingKey = key;
    observation = null;
    const request = ++observationRequest;
    const act = activation();
    const personObjectId = currentGroup()?.personObjectId ?? "";
    if (!personObjectId) return;
    void deps.invoke("prod_portrait_observe", { req: { personObjectId, activation: act } })
      .then((wire) => {
        if (observationPendingKey === key) observationPendingKey = "";
        if (act !== activation()) return;
        if (wire?.personObjectId && wire.personObjectId !== personObjectId) return;
        // 有效观测按本人缓存，切回同一人时复用；只有仍指向当前目标才更新显示。
        if (observationCache.size >= 16) observationCache.clear();
        observationCache.set(key, wire);
        if (request !== observationRequest || key !== observationKeyNow()) return;
        observation = wire;
        if (visible) renderParams();
      })
      .catch((error: any) => {
        if (observationPendingKey === key) observationPendingKey = "";
        if (request !== observationRequest || key !== observationKeyNow()) return;
        observation = { error: error?.message || String(error) };
        if (visible) renderParams();
      });
  }

  function observationHint(category: PortraitCategory): { text: string; manual: boolean } | null {
    if (!observation || !currentGroup()) return null;
    if (observation.error) {
      return { text: `自动观测不可用（${observation.error}）；可用手绘范围或手工标定。`, manual: true };
    }
    const labels = OBSERVED_PARTS[category] ?? [];
    if (!labels.length) return null;
    const parts: PartAvailabilityWire[] = observation.parts ?? [];
    const byLabel = new Map(parts.map((part) => [part.label, part]));
    const available = labels.filter((label) => byLabel.get(label)?.available);
    const missing = labels.filter((label) => !byLabel.get(label)?.available);
    const notes: string[] = [];
    if (category === "facial" || category === "makeup") {
      const attribution = String(observation.face_attribution ?? "none");
      if (attribution !== "unique") {
        const text = attribution === "ambiguous"
          ? "多张脸落入当前人物，需核对或手绘"
          : attribution === "unresolved"
            ? "人脸未落入当前人物范围"
            : "未检出人脸";
        notes.push(`${text}（${attribution}）`);
      }
    }
    if (available.length) {
      notes.push(`可用：${available.map((label) => PART_NAMES[label] ?? label).join("、")}`);
    }
    if (missing.length) {
      notes.push(`需手绘/标定：${missing.map((label) => PART_NAMES[label] ?? label).join("、")}`);
    }
    if (category === "bodyShape" && observation.pose_available === false) {
      notes.push("姿态观测不可用");
    }
    const attribution = String(observation.face_attribution ?? "none");
    const faceNeedsManual = (category === "facial" || category === "makeup") && attribution !== "unique";
    return { text: notes.join(" · "), manual: missing.length > 0 || faceNeedsManual };
  }

  function observationHintNode(category: PortraitCategory): any | null {
    const hint = observationHint(category);
    if (!hint) return null;
    const box = doc.createElement("div");
    box.className = "portrait-observation";
    const text = doc.createElement("p");
    text.className = "tool-hint";
    text.id = "pw-observation-hint";
    text.textContent = hint.text;
    box.appendChild(text);
    if (hint.manual && deps.manualFallback) {
      const button = doc.createElement("button");
      button.type = "button";
      button.id = "pw-observation-manual";
      button.textContent = "去手绘/标定";
      button.title = "切换到手工范围或标定入口（缺自动结果时补选）";
      button.addEventListener("click", () => deps.manualFallback?.(category));
      box.appendChild(button);
    }
    return box;
  }

  function groupControl(id: string, text: string, handler: () => void): any {
    const button = doc.createElement("button");
    button.type = "button";
    button.id = id;
    button.textContent = text;
    button.addEventListener("click", handler);
    return button;
  }

  function renderGroupControls(entry: PortraitEntryLike | null): any {
    const row = doc.createElement("div");
    row.className = "tool-row";
    row.id = "pw-group-controls";
    const locked = busy || !entry || !entry.skin_object_id || entry.enabled === false;
    const setDisabled = (button: any): void => { button.disabled = locked; };
    if (category === "texture") {
      const toggle = groupControl(
        "pw-group-toggle",
        entry?.texture_enabled === false ? "启用肤质" : "停用肤质",
        () => { void toggleGroup("texture"); },
      );
      toggle.setAttribute("aria-pressed", String(entry?.texture_enabled === false));
      toggle.title = "停用肤质组会保留参数值，启用后恢复效果";
      setDisabled(toggle);
      row.appendChild(toggle);
      const reset = groupControl("pw-group-reset", "复位肤质", () => { void resetGroup("texture"); });
      setDisabled(reset);
      row.appendChild(reset);
      const restore = groupControl("pw-restore-paint", paintPart === "restore" ? "退出恢复笔" : "恢复笔", () => {
        startRangePaint("restore");
      });
      restore.setAttribute("aria-pressed", String(paintPart === "restore"));
      restore.dataset.active = paintPart === "restore" ? "1" : "0";
      restore.disabled = busy || !entry || !entry.skin_object_id || entry.enabled === false || !hasSource();
      restore.title = "在画面涂抹恢复区域，降低该处柔肤强度；不影响肤色与光影";
      row.appendChild(restore);
    } else if (category === "tone") {
      const toneToggle = groupControl(
        "pw-tone-toggle",
        entry?.tone_enabled === false ? "启用肤色" : "停用肤色",
        () => { void toggleGroup("tone"); },
      );
      toneToggle.setAttribute("aria-pressed", String(entry?.tone_enabled === false));
      setDisabled(toneToggle);
      row.appendChild(toneToggle);
      const toneReset = groupControl("pw-tone-reset", "复位肤色", () => { void resetGroup("tone"); });
      setDisabled(toneReset);
      row.appendChild(toneReset);
      const lightToggle = groupControl(
        "pw-light-toggle",
        entry?.light_enabled === false ? "启用光影" : "停用光影",
        () => { void toggleGroup("light"); },
      );
      lightToggle.setAttribute("aria-pressed", String(entry?.light_enabled === false));
      setDisabled(lightToggle);
      row.appendChild(lightToggle);
      const lightReset = groupControl("pw-light-reset", "复位光影", () => { void resetGroup("light"); });
      setDisabled(lightReset);
      row.appendChild(lightReset);
    }
    return row;
  }

  async function toggleGroup(group: "texture" | "tone" | "light"): Promise<void> {
    const label = group === "texture" ? "肤质" : group === "tone" ? "肤色" : "光影";
    const key = `${group}_enabled` as "texture_enabled" | "tone_enabled" | "light_enabled";
    const next = draftSegment((entry) => {
      entry[key] = entry[key] === false;
    });
    if (!next) return;
    const disabling = currentEntry()?.[key] !== false;
    await commitPortrait(next, disabling ? `已停用${label}组（参数保留）` : `已启用${label}组`);
  }

  async function resetGroup(group: "texture" | "tone" | "light"): Promise<void> {
    const next = draftSegment((entry) => {
      if (group === "texture") entry.texture = { smooth: 0 };
      else if (group === "tone") entry.tone = { even: 0, reduce_red: 0, cool_warm: 0, neck: 0 };
      else entry.light = { under_eye: 0, shine: 0, fine_light: 0 };
    });
    if (!next) return;
    await commitPortrait(next, "已复位本组参数");
  }

  function renderParams(): void {
    if (!el.params) return;
    for (const row of rows.values()) row.dispose();
    rows.clear();
    refreshObservation();
    const nodes: any[] = [];
    const entry = currentEntry();
    const appendRows = (specs: SliderSpec[]): void => {
      for (const item of specs) {
        const row = createParamRow(doc, item, {
          onBind: (input) => bindRowInput(input as any, item.key),
          onInput: (key, value) => onSliderInput(key, value),
          onCommit: (key, value) => void onSliderCommit(key, value),
          onReset: (key) => void onSliderCommit(key, 0, true),
          onInvalid: (_key, message) => setStatus(message),
        });
        rows.set(item.key, row);
        nodes.push(row.row);
      }
    };
    if (category === "texture") {
      nodes.push(renderGroupControls(entry));
      appendRows(TEXTURE_SLIDERS);
    } else if (category === "tone") {
      nodes.push(renderGroupControls(entry));
      appendRows(TONE_SLIDERS);
    } else if (category === "blemish") {
      nodes.push(renderBlemishPanel());
    } else if (category === "facial") {
      nodes.push(renderFacialPanel());
    } else if (category === "hair") {
      appendRows(HAIR_SLIDERS);
    } else if (category === "makeup") {
      nodes.push(renderMakeupPanel());
    } else if (category === "faceShape" || category === "bodyShape") {
      nodes.push(renderShapePanel(category));
    }
    const observed = observationHintNode(category);
    if (observed) nodes.push(observed);
    el.params.replaceChildren?.(...nodes);
    paintRows();
  }

  function paintRows(): void {
    const entry = currentEntry();
    for (const [key, row] of rows) {
      const specItem = findSpec(key);
      if (!specItem) continue;
      let value = 0;
      if (category === "facial") {
        value = Number(currentFeatureItem()?.params?.[specItem.path] ?? 0);
      } else if (category === "makeup") {
        value = Number(currentMakeupItem()?.params?.[specItem.path] ?? 0);
      } else {
        value = entry ? getPath(entry, specItem.path) : 0;
      }
      if (doc.activeElement !== row.input && doc.activeElement !== row.number) row.setValue(value);
      const disabled = busy || !entry || !entry.skin_object_id || entry.enabled === false;
      row.setDisabled(disabled);
      (row.row as any).title = disabled
        ? !entry
          ? "先采用当前人物的范围并建档"
          : !entry.skin_object_id
            ? "先采用范围后调节参数"
            : "当前人物已停用；启用后可调"
        : "";
    }
  }

  function findSpec(key: string): SliderSpec | null {
    const all = [...TEXTURE_SLIDERS, ...TONE_SLIDERS, ...HAIR_SLIDERS];
    return all.find((item) => item.key === key) ?? null;
  }

  function currentFeatureItem(): any {
    const features = currentEntry()?.features;
    if (!features) return null;
    switch (featurePart) {
      case "left_eye": return features.facial?.left_eye ?? null;
      case "right_eye": return features.facial?.right_eye ?? null;
      case "lips": return features.facial?.lips ?? null;
      case "teeth": return features.facial?.teeth ?? null;
      default: return null;
    }
  }

  function currentMakeupItem(): any {
    const features = currentEntry()?.features;
    if (!features) return null;
    return features.cosmetic?.[makeupPart] ?? null;
  }

  function renderFacialPanel(): any {
    const box = doc.createElement("div");
    box.className = "portrait-subpanel";
    const tabs = doc.createElement("div");
    tabs.className = "tool-row";
    tabs.setAttribute("role", "tablist");
    tabs.setAttribute("aria-label", "五官部位");
    for (const part of FACIAL_PARTS) {
      const button = doc.createElement("button");
      button.type = "button";
      button.textContent = part.name;
      button.dataset.portraitPart = part.label;
      button.setAttribute("aria-pressed", String(featurePart === part.label));
      button.dataset.active = featurePart === part.label ? "1" : "0";
      button.addEventListener("click", () => {
        featurePart = part.label;
        renderParams();
      });
      tabs.appendChild(button);
    }
    box.appendChild(tabs);
    const item = currentFeatureItem();
    const fields = FACIAL_PARTS.find((part) => part.label === featurePart)?.fields ?? [];
    for (const [field, label] of fields) {
      const row = createParamRow(doc, {
        key: `portrait.facial.${featurePart}.${field}`,
        label,
        min: -1,
        max: 1,
        step: 0.01,
        default: 0,
        unit: "float",
      }, {
        onBind: (input) => bindRowInput(input as any, `portrait.facial.${featurePart}.${field}`),
        onInput: (key, value) => onFeatureInput(key, value),
        onCommit: (key, value) => void onFeatureCommit(key, value),
        onReset: (key) => void onFeatureCommit(key, 0, true),
      });
      rows.set(`portrait.facial.${featurePart}.${field}`, row);
      row.setValue(Number(item?.params?.[field] ?? 0));
      row.setDisabled(busy || !item || item.enabled === false);
      box.appendChild(row.row);
    }
    const hint = doc.createElement("p");
    hint.className = "tool-hint";
    hint.textContent = item
      ? (item.range_object_id ? "该部位已建档；参数只作用于确认过的范围。" : "该部位待设置范围；确认范围后生效。")
      : "当前人物尚未建立该部位；可识别候选或手绘范围。";
    box.appendChild(hint);
    return box;
  }

  function renderMakeupPanel(): any {
    const box = doc.createElement("div");
    box.className = "portrait-subpanel";
    const tabs = doc.createElement("div");
    tabs.className = "tool-row";
    tabs.setAttribute("role", "tablist");
    tabs.setAttribute("aria-label", "妆容部位");
    for (const part of MAKEUP_PARTS) {
      const button = doc.createElement("button");
      button.type = "button";
      button.textContent = part.name;
      button.dataset.portraitPart = part.label;
      button.setAttribute("aria-pressed", String(makeupPart === part.label));
      button.dataset.active = makeupPart === part.label ? "1" : "0";
      button.addEventListener("click", () => {
        makeupPart = part.label;
        renderParams();
      });
      tabs.appendChild(button);
    }
    box.appendChild(tabs);
    const item = currentMakeupItem();
    const opacity = createParamRow(doc, {
      key: `portrait.makeup.${makeupPart}.opacity`,
      label: "浓度",
      min: 0,
      max: 1,
      step: 0.01,
      default: 0,
      unit: "float",
    }, {
      onBind: (input) => bindRowInput(input as any, `portrait.makeup.${makeupPart}.opacity`),
      onInput: (key, value) => onFeatureInput(key, value),
      onCommit: (key, value) => void onFeatureCommit(key, value),
      onReset: (key) => void onFeatureCommit(key, 0, true),
    });
    rows.set(`portrait.makeup.${makeupPart}.opacity`, opacity);
    opacity.setValue(Number(item?.params?.opacity ?? 0));
    opacity.setDisabled(busy || !item || item.enabled === false);
    box.appendChild(opacity.row);
    const hint = doc.createElement("p");
    hint.className = "tool-hint";
    hint.textContent = item ? "选择颜色与浓度；采用前会核对是否与旧唇色/腮红重叠。" : "当前人物尚未建立该妆容部位。";
    box.appendChild(hint);
    return box;
  }

  function renderShapePanel(kind: "faceShape" | "bodyShape"): any {
    const box = doc.createElement("div");
    box.className = "portrait-subpanel";
    const shaping = currentShaping();
    const parts = (shaping?.parts ?? []).filter((part) => {
      const face = FACE_PART_IDS.has(part.part_id);
      return kind === "faceShape" ? face : !face;
    });
    if (!shaping) {
      const hint = doc.createElement("p");
      hint.className = "tool-hint";
      hint.textContent = "当前人物尚未建立形变条目；确认范围后可为同一人物补建脸形/身形。";
      box.appendChild(hint);
      return box;
    }
    if (!parts.length) {
      const hint = doc.createElement("p");
      hint.className = "tool-hint";
      hint.textContent = kind === "faceShape"
        ? "还没有脸形部位；在下方识别候选或手工标定。"
        : "还没有身形部位；在下方识别候选或手工标定。";
      box.appendChild(hint);
      return box;
    }
    for (const part of parts) {
      const row = createParamRow(doc, {
        key: `portrait.shape.${part.part_id}`,
        label: PART_LABELS[part.part_id] ?? part.part_id,
        min: -1,
        max: 1,
        step: 0.01,
        default: 0,
        unit: "float",
      }, {
        onBind: (input) => bindShapeInput(input as any, part.part_id),
        onInput: (key, value) => onShapeInput(part.part_id, value),
        onCommit: (key, value) => void onShapeCommit(part.part_id, value),
        onReset: (key) => void onShapeCommit(part.part_id, 0, true),
      });
      rows.set(`portrait.shape.${part.part_id}`, row);
      row.setValue(Number(part.params?.amount ?? 0));
      row.setDisabled(busy || part.enabled === false || !part.range_object_id);
      box.appendChild(row.row);
    }
    return box;
  }

  function renderBlemishPanel(): any {
    const box = doc.createElement("div");
    box.className = "portrait-subpanel";
    const detect = doc.createElement("button");
    detect.type = "button";
    detect.id = "pw-blemish-detect";
    detect.textContent = "检测瑕疵候选";
    detect.disabled = busy || !currentEntry()?.skin_object_id;
    detect.title = currentEntry()?.skin_object_id ? "在当前人的皮肤范围内查找候选" : "先采用皮肤范围";
    detect.addEventListener("click", () => { void detectBlemishes(); });
    box.appendChild(detect);
    const status = doc.createElement("p");
    status.className = "tool-hint";
    status.textContent = blemishWire
      ? (blemishWire.candidates?.length
          ? `检出 ${blemishWire.candidates.length} 处，默认未勾选`
          : "未检出候选，可在「修复」手动点修")
      : "候选只在当前人的皮肤覆盖内、保护外；勾选后才取样修复。";
    box.appendChild(status);
    const list = doc.createElement("div");
    list.id = "pw-blemish-list";
    list.setAttribute("role", "listbox");
    for (const [index, item] of (blemishWire?.candidates ?? []).entries()) {
      const row = doc.createElement("label");
      const check = doc.createElement("input");
      check.type = "checkbox";
      check.checked = blemishSelected.has(item.id);
      check.addEventListener("change", () => {
        if (check.checked) blemishSelected.add(item.id);
        else blemishSelected.delete(item.id);
        void commitBlemishes();
      });
      row.appendChild(check);
      const text = doc.createElement("span");
      text.textContent = `#${index + 1} r${item.radius} · ${Number(item.score ?? 0).toFixed(2)}${blemishSelected.has(item.id) ? " · 已纳入" : ""}`;
      row.appendChild(text);
      list.appendChild(row);
    }
    box.appendChild(list);
    return box;
  }

  function renderCompare(): void {
    const observe = deps.readObserve?.() ?? "";
    const single = portraitItemObserve(category, currentGroup()?.portraitEntryId ?? null);
    const active = Boolean(observe && observe !== "before" && observe !== "after");
    const set = (button: any, on: boolean): void => {
      if (!button) return;
      button.dataset.active = on ? "1" : "0";
      button.setAttribute("aria-pressed", String(on));
    };
    set(el.compareItem, active && Boolean(single) && observe === single && compareKind === "item");
    set(el.comparePerson, active && compareKind === "person");
    set(el.compareAll, Boolean(context().compare));
  }

  function syncContextBar(): void {
    const group = currentGroup();
    const selectedCount = 1;
    let detail = "";
    if (entryHasRange(group?.portraitEntry ?? null)) {
      detail = category === "texture" || category === "tone" || category === "blemish"
        ? "皮肤范围已确认"
        : `部位：${CATEGORY_LABEL[category]}`;
    } else if (rangeStatus === "candidate") {
      detail = "范围候选待采用";
    }
    const text = describePortraitContext({
      category,
      personLabel: group?.label ?? null,
      selectedCount,
      rangeStatus,
      rangeDetail: detail,
      ambiguous: group?.ambiguous ?? false,
    });
    if (el.contextTool) el.contextTool.textContent = text.toolLine;
    if (el.contextBadge) {
      el.contextBadge.textContent = text.badge;
      el.contextBadge.dataset.status = text.badgeStatus;
    }
    if (el.contextTarget) el.contextTarget.textContent = text.targetLine;
    if (el.contextAction) el.contextAction.textContent = text.actionLine;
    if (el.contextExit) el.contextExit.textContent = text.exitLine;
  }

  // ---------- 参数提交（草稿手势 → 松手一次确认） ----------

  function ensureGesture(): Promise<{ session: number; gesture: number }> {
    if (gesture) return Promise.resolve(gesture);
    const run = async (): Promise<{ session: number; gesture: number }> => {
      const token = await deps.invoke("prod_portrait_gesture_begin");
      if (!gesture) gesture = { session: token.session, gesture: token.gesture };
      return gesture;
    };
    return run();
  }

  /** 滑杆指针/键盘结束：松手一次确认；键盘单步或点击未起手势时按当前值直接提交。 */
  function bindRowInput(input: any, key: string): () => void {
    let pointerActive = false;
    let pointerJustEnded = false;
    const commitValue = (): void => {
      const value = Number(input?.value ?? 0);
      void onSliderCommit(key, value);
    };
    const down = (): void => {
      pointerActive = true;
      pointerJustEnded = false;
    };
    const up = (): void => {
      if (!pointerActive) return;
      pointerActive = false;
      pointerJustEnded = true;
      commitValue();
    };
    const cancel = (): void => {
      pointerActive = false;
      pointerJustEnded = true;
      void cancelGesture();
    };
    input?.addEventListener?.("pointerdown", down);
    input?.addEventListener?.("pointerup", up);
    input?.addEventListener?.("pointercancel", cancel);
    input?.addEventListener?.("change", () => {
      if (pointerJustEnded) {
        pointerJustEnded = false;
        return;
      }
      if (pointerActive) return;
      commitValue();
    });
    input?.addEventListener?.("blur", () => {
      if (!pointerActive) return;
      pointerActive = false;
      commitValue();
    });
    const win = doc.defaultView;
    const onBlur = (): void => {
      if (!pointerActive) return;
      pointerActive = false;
      commitValue();
    };
    win?.addEventListener?.("blur", onBlur);
    return () => win?.removeEventListener?.("blur", onBlur);
  }

  function draftSegment(mutate: (entry: PortraitEntryLike) => void): any | null {
    if (!portraitSegment || !selection.primary) return null;
    const next = clone(portraitSegment);
    const entry = next.entries?.find((item: PortraitEntryLike) => item.entry_id === selection.primary);
    if (!entry) return null;
    mutate(entry);
    return next;
  }

  function onSliderInput(key: string, value: number): void {
    if (key.startsWith("portrait.facial.") || key.startsWith("portrait.makeup.")) {
      onFeatureInput(key, value);
      return;
    }
    const item = findSpec(key);
    if (!item) return;
    const next = draftSegment((entry) => setPath(entry, item.path, value));
    if (!next) return;
    pendingDraft = pendingDraft.then(async () => {
      try {
        const token = await ensureGesture();
        if (activation() !== context().activationId) return;
        await deps.invoke("prod_portrait_gesture_draft", {
          req: { token, segment: next, activation: activation() },
        });
        deps.requestPreview();
      } catch (error: any) {
        deps.fail(error?.message || String(error));
      }
    });
  }

  async function onSliderCommit(key: string, value: number, reset = false): Promise<void> {
    if (key.startsWith("portrait.facial.") || key.startsWith("portrait.makeup.")) {
      await onFeatureCommit(key, value, reset);
      return;
    }
    const item = findSpec(key);
    if (!item) return;
    if (reset) {
      if (gesture) await cancelGesture();
      const next = draftSegment((entry) => setPath(entry, item.path, 0));
      if (next) await commitPortrait(next, "已复位该项");
      return;
    }
    if (gesture) {
      await finishGesture();
      return;
    }
    const next = draftSegment((entry) => setPath(entry, item.path, value));
    if (next) await commitPortrait(next, "人像参数已更新");
  }

  async function finishGesture(note?: string): Promise<void> {
    if (!gesture) return;
    const token = gesture;
    gesture = null;
    const act = activation();
    try {
      await pendingDraft;
      const out = await deps.invoke("prod_portrait_gesture_commit", { req: { token } });
      if (deps.applyRevision(out, act) === false) return;
      deps.status(note ?? "人像参数已更新");
      deps.clearError?.();
      deps.refreshStatus?.();
      deps.requestPreview();
      syncFromDocument();
    } catch (error: any) {
      if (act === activation()) deps.fail(error?.message || String(error));
    }
  }

  async function cancelGesture(): Promise<void> {
    if (!gesture) return;
    const token = gesture;
    gesture = null;
    await pendingDraft;
    try {
      await deps.invoke("prod_portrait_gesture_cancel", { req: { token } });
    } catch {
      // 切图/提交后令牌可能已失效
    }
  }

  async function commitPortrait(segment: any, note: string): Promise<void> {
    if (busy) return;
    const act = activation();
    busy = true;
    try {
      const out = await deps.invoke("prod_portrait_apply", { req: { segment, activation: act } });
      if (deps.applyRevision(out, act) === false) return;
      deps.status(note);
      deps.clearError?.();
      deps.refreshStatus?.();
      deps.requestPreview();
      syncFromDocument();
    } catch (error: any) {
      if (act === activation()) deps.fail(error?.message || String(error));
    } finally {
      busy = false;
      paintRows();
      renderRange();
    }
  }

  // 五官/头发/妆容：写 features 段，仍走同一整段手势。
  function draftFeatures(mutate: (entry: PortraitEntryLike) => void): any | null {
    return draftSegment((entry) => {
      if (!entry.features) entry.features = defaultFeatures();
      mutate(entry);
    });
  }

  function defaultFeatures(): any {
    return {
      version: 1,
      facial_enabled: true,
      hair_enabled: true,
      cosmetic_enabled: true,
      facial: {},
      hair: {},
      cosmetic: {},
    };
  }

  function featureTarget(entry: PortraitEntryLike): any {
    const features = entry.features;
    if (category === "facial") {
      if (!features.facial) features.facial = {};
      const key = featurePart;
      if (!features.facial[key]) {
        features.facial[key] = {
          item_id: `${entry.entry_id}-${key}`,
          enabled: true,
          range_object_id: null,
          protection_object_id: null,
          params: {},
        };
      }
      return features.facial[key];
    }
    if (category === "hair") {
      if (!features.hair) features.hair = {};
      if (!features.hair.hair) {
        features.hair.hair = {
          item_id: `${entry.entry_id}-hair`,
          enabled: true,
          range_object_id: null,
          protection_object_id: null,
          params: {},
        };
      }
      return features.hair.hair;
    }
    if (category === "makeup") {
      if (!features.cosmetic) features.cosmetic = {};
      const key = makeupPart;
      if (!features.cosmetic[key]) {
        features.cosmetic[key] = {
          item_id: `${entry.entry_id}-${key}`,
          enabled: true,
          range_object_id: null,
          protection_object_id: null,
          params: { color: [0.43, 0.16, 0.11], opacity: 0 },
        };
      }
      return features.cosmetic[key];
    }
    return null;
  }

  function onFeatureInput(key: string, value: number): void {
    const field = key.split(".").pop() ?? "";
    const next = draftFeatures((entry) => {
      const target = featureTarget(entry);
      if (!target) return;
      if (!target.params) target.params = {};
      target.params[field] = value;
    });
    if (!next) return;
    pendingDraft = pendingDraft.then(async () => {
      try {
        const token = await ensureGesture();
        if (activation() !== context().activationId) return;
        await deps.invoke("prod_portrait_gesture_draft", {
          req: { token, segment: next, activation: activation() },
        });
        deps.requestPreview();
      } catch (error: any) {
        deps.fail(error?.message || String(error));
      }
    });
  }

  async function onFeatureCommit(key: string, value: number, reset = false): Promise<void> {
    const field = key.split(".").pop() ?? "";
    if (reset) {
      if (gesture) await cancelGesture();
      const next = draftFeatures((entry) => {
        const target = featureTarget(entry);
        if (!target) return;
        if (!target.params) target.params = {};
        target.params[field] = 0;
      });
      if (next) await commitPortrait(next, "已复位该项");
      return;
    }
    if (gesture) {
      await finishGesture();
      return;
    }
    const next = draftFeatures((entry) => {
      const target = featureTarget(entry);
      if (!target) return;
      if (!target.params) target.params = {};
      target.params[field] = value;
    });
    if (next) await commitPortrait(next, "人像参数已更新");
  }

  // 脸形/身形：写 refine 段（沿用现有补丁路径）。
  function bindShapeInput(input: any, partId: string): () => void {
    const commitValue = (): void => { void onShapeCommit(partId, Number(input?.value ?? 0)); };
    input?.addEventListener?.("change", commitValue);
    return () => input?.removeEventListener?.("change", commitValue);
  }

  function onShapeInput(partId: string, value: number): void {
    const next = draftShape(partId, value);
    if (!next) return;
    void deps.applyPatches?.([{ kind: "refine", segmentJson: JSON.stringify(next) }]);
  }

  async function onShapeCommit(partId: string, value: number, reset = false): Promise<void> {
    const next = draftShape(partId, value);
    if (!next) return;
    await deps.applyPatches?.([{ kind: "refine", segmentJson: JSON.stringify(next) }], { commit: true });
    deps.requestPreview();
    if (reset) deps.status("已复位该部位");
  }

  function draftShape(partId: string, value: number): any | null {
    if (!refineSegment) return null;
    const next = clone(refineSegment);
    const entry = next.shaping?.entries?.find((item: ShapingEntryLike) => item.entry_id === currentGroup()?.shapingEntryId);
    const part = entry?.parts?.find((item: ShapingPartLike) => item.part_id === partId);
    if (!part) return null;
    if (!part.params) part.params = {};
    part.params.amount = value;
    return next;
  }

  // ---------- 范围识别与采用 ----------

  async function detectPeople(auto = false): Promise<void> {
    if (busy || !hasSource()) return;
    const act = activation();
    rangeStatus = "picking";
    rangeDetail = "正在检测人物…";
    renderRange();
    syncContextBar();
    try {
      const detected = await deps.invoke("prod_person_detect", { activation: act });
      if (act !== activation()) return;
      const previousBox: PersonBox | null =
        detection.activation === act && detection.selected >= 0
          ? detection.candidates[detection.selected] ?? null
          : null;
      const candidates = detected?.candidates ?? [];
      // 检测错序：按原候选框找回原选择；找不到不按旧序号猜。
      const resolved = resolveCandidateIndex(candidates, previousBox);
      detection = {
        activation: act ?? null,
        key: String(detected?.key ?? ""),
        candidates,
        selected: resolved,
      };
      if (!detection.candidates.length) {
        rangeStatus = "failed";
        rangeDetail = "没有检出人物；可用手绘范围。";
      } else if (detection.candidates.length === 1 && !currentGroup()) {
        // 单人照直接选中并预览范围。
        detection.selected = 0;
        renderPeople();
        await deriveRange();
        return;
      } else {
        rangeStatus = "idle";
        rangeDetail = detection.candidates.length > 1
          ? `检出 ${detection.candidates.length} 人；从列表或画面选人。`
          : "";
      }
      renderAll();
    } catch (error: any) {
      if (act !== activation()) return;
      const code = String(error?.message ?? error ?? "");
      rangeStatus = code.includes("provider_unavailable") ? "unsupported" : "failed";
      rangeDetail = code.includes("no_person") ? "没有检出人物；可用手绘范围。" : (error?.message || String(error));
      renderAll();
      if (!auto) deps.fail(rangeDetail);
    }
  }

  function nextStageRequestId(prefix: string): string {
    stageSeq += 1;
    return `${prefix}-${activation() ?? 0}-${stageSeq}`;
  }

  /** 取消未采用的暂存候选（不写历史）；用于换目标、Esc、离开工具与切版本。 */
  function cancelStaged(): void {
    const id = candidate?.requestId || manualRequestId;
    if (!id) return;
    const act = activation();
    void deps.invoke("prod_portrait_stage_cancel", {
      req: { requestId: id, activation: act },
    }).catch(() => {});
  }

  function stagedObject(wire: any, role: string): any {
    return (wire?.objects ?? []).find((item: any) => item?.role === role) ?? null;
  }

  async function deriveRange(): Promise<void> {
    const act = activation();
    if (act == null) return;
    const request = ++rangeRequest;
    const ctx = context();
    const revision = Number(ctx.revision ?? 0);
    const group = currentGroup();
    const det = detection.activation === act ? detection.candidates[detection.selected] : null;
    const personObjectId = group?.personObjectId ?? "";
    if (!personObjectId && !det) {
      rangeStatus = "failed";
      rangeDetail = "先选择或检测人物。";
      renderRange();
      return;
    }
    if (candidate?.requestId) cancelStaged();
    recomputeWire = null;
    const requestId = nextStageRequestId("pr");
    busy = true;
    rangeStatus = "picking";
    rangeDetail = "正在本机识别范围…";
    renderAll();
    try {
      let resolvedPerson = personObjectId;
      const seen = detection.activation === act ? detection.key : "";
      if (!resolvedPerson) {
        // 暂存本人边界：不写档、不改当前修订，采用时才落定。
        const personWire = await deps.invoke("prod_portrait_stage_person", {
          req: {
            requestId,
            activation: act,
            revision,
            entryId: group?.portraitEntryId ?? "",
            handle: det.handle,
            seen,
          },
        });
        if (request !== rangeRequest || act !== activation()) return;
        resolvedPerson = String(personWire?.personObjectId ?? "");
        const personObj = stagedObject(personWire, "person");
        if (resolvedPerson && personObj?.contentId) {
          deps.noteCoverage?.(resolvedPerson, String(personObj.contentId));
        }
      }
      if (!resolvedPerson) throw new Error("没有生成人物范围");
      let objectId = "";
      let developPrefix = "";
      let kind: RangeCandidate["kind"] = "skin";
      if (category === "hair" || category === "bodyShape") {
        const part = category === "hair" ? "hair" : "body";
        kind = part;
        const index = detection.activation === act ? detection.selected : 0;
        const partWire = await deps.invoke("prod_portrait_stage_part", {
          req: {
            requestId,
            activation: act,
            revision,
            entryId: group?.portraitEntryId ?? "",
            personObjectId: resolvedPerson,
            part,
            personIndex: index,
            seen,
          },
        });
        if (request !== rangeRequest || act !== activation()) return;
        const partObj = stagedObject(partWire, "part");
        objectId = String(partObj?.objectId ?? "");
        developPrefix = String(partObj?.developPrefix ?? "");
      } else {
        const skin = await deps.invoke("prod_skin_detect_for", { personId: resolvedPerson });
        if (request !== rangeRequest || act !== activation()) return;
        if (!skin?.key || !skin.candidates?.length) {
          throw new Error(skin?.reason || "没有找到皮肤范围");
        }
        const stageWire = await deps.invoke("prod_portrait_stage_skin", {
          req: {
            requestId,
            activation: act,
            revision,
            entryId: group?.portraitEntryId ?? "",
            personObjectId: resolvedPerson,
            seen: skin.key,
          },
        });
        if (request !== rangeRequest || act !== activation()) return;
        const skinObj = stagedObject(stageWire, "skin");
        objectId = String(skinObj?.objectId ?? "");
        developPrefix = String(skinObj?.developPrefix ?? "");
      }
      if (!objectId) throw new Error("没有生成范围对象");
      candidate = {
        requestId,
        activation: act,
        revision,
        personObjectId: resolvedPerson,
        objectId,
        developPrefix,
        kind,
      };
      rangeStatus = "candidate";
      rangeDetail = "范围候选已暂存，核对后采用。";
      busy = false;
      renderAll();
    } catch (error: any) {
      if (request !== rangeRequest || act !== activation()) return;
      rangeStatus = "failed";
      rangeDetail = error?.message || String(error);
      busy = false;
      renderAll();
      deps.fail(rangeDetail);
    }
  }

  async function adoptRange(): Promise<void> {
    if (!candidate || busy) return;
    const act = activation();
    const requestId = candidate.requestId;
    const revision = candidate.revision;
    busy = true;
    try {
      let out: any;
      try {
        out = await deps.invoke("prod_portrait_adopt_range", {
          req: { requestId, activation: act, revision },
        });
      } catch (error) {
        // 回执丢失：按原意图查回已接纳结算；查不到再报错。
        const queried = await deps
          .invoke("prod_portrait_adopt_query", { req: { requestId, activation: act } })
          .catch(() => null);
        if (!queried) throw error;
        const doc = await deps.invoke("prod_document").catch(() => null);
        out = { ...queried, document: doc ?? queried.document, revision: queried.revision };
      }
      if (act !== activation()) return;
      if (out?.document && deps.applyRevision(out, act) === false) return;
      const entryId = String(out?.entryId ?? "");
      if (entryId) selection = selectSingle(selection, entryId);
      candidate = null;
      recomputeWire = null;
      manualRequestId = "";
      manualRevision = 0;
      manualPersonObjectId = "";
      manualStrokes = {};
      paintPart = "";
      rangeStatus = "adopted";
      rangeDetail = "范围已写入当前版本，可撤销。";
      deps.status("已采用范围；可继续调节参数或切换类别");
      deps.clearError?.();
      deps.refreshStatus?.();
      deps.requestPreview();
      syncFromDocument();
      deps.refreshCoverageOverlay?.();
    } catch (error: any) {
      if (act === activation()) {
        rangeStatus = "failed";
        rangeDetail = error?.message || String(error);
        renderAll();
        deps.fail(rangeDetail);
      }
    } finally {
      busy = false;
    }
  }

  // ---------- 覆盖检查、补擦、保护与重算（V4-17/5） ----------

  function coveragePart(): string {
    switch (category) {
      case "texture":
      case "tone":
      case "blemish":
        return "skin";
      case "hair":
        return "hair";
      case "facial":
        return featurePart;
      case "makeup":
        return makeupPart;
      default:
        return "skin";
    }
  }

  function toggleCoverageView(): void {
    const entryId = currentGroup()?.portraitEntryId;
    if (!entryId) {
      setStatus("先有当前人物条目再查看有效覆盖");
      return;
    }
    coverageVisible = !coverageVisible;
    deps.setCoverageOverlay?.(
      coverageVisible ? { entryId, part: coveragePart() } : null,
    );
    renderRange();
  }

  function startRangePaint(role: "erase" | "protect-range" | "restore"): void {
    if (busy || !hasSource()) return;
    if (!currentGroup()?.portraitEntryId) {
      setStatus(role === "restore" ? "先采用范围再画恢复笔" : "先采用范围再补擦或画保护");
      return;
    }
    paintPart = paintPart === role ? "" : role;
    rangeDetail = paintPart === "erase"
      ? "在画面涂抹补画或擦除既有范围；松手保存一笔，可撤销。"
      : paintPart === "protect-range"
        ? "在画面涂抹保护范围；松手保存一笔，可撤销。"
        : paintPart === "restore"
          ? "在画面涂抹恢复区域，降低该处柔肤强度；松手保存一笔，可撤销。"
          : "";
    renderAll();
    deps.drawOverlay?.();
  }

  async function commitRestoreStroke(stroke: any): Promise<void> {
    if (busy) return;
    const points: Array<[number, number]> = [];
    for (const path of stroke?.paths ?? []) {
      for (const point of path ?? []) {
        if (Number.isFinite(point?.x) && Number.isFinite(point?.y)) {
          points.push([Number(point.x), Number(point.y)]);
        }
      }
    }
    if (!points.length) return;
    const radius = Math.max(1, Number(stroke?.radius ?? 8));
    const next = draftSegment((entry) => {
      if (!Array.isArray(entry.restore_strokes)) entry.restore_strokes = [];
      entry.restore_strokes.push({ erase: false, radius, points: points.slice(0, 512) });
    });
    if (next) await commitPortrait(next, "恢复笔已更新");
  }

  async function commitRangePaint(stroke: any): Promise<void> {
    const act = activation();
    const group = currentGroup();
    if (act == null || !group?.portraitEntryId || busy) return;
    const protection = paintPart === "protect-range";
    const part = coveragePart();
    const strokes = [{ ...stroke, erase: paintPart === "erase" }];
    busy = true;
    renderAll();
    try {
      const out = await deps.invoke("prod_portrait_paint_range", {
        req: {
          entryId: group.portraitEntryId,
          part,
          protection,
          strokes,
          activation: act,
        },
      });
      if (act !== activation()) return;
      if (out?.document && deps.applyRevision(out, act) === false) return;
      deps.status(protection ? "保护范围已更新；可撤销" : "范围补擦已更新；可撤销");
      deps.clearError?.();
      deps.refreshStatus?.();
      deps.requestPreview();
      syncFromDocument();
      deps.refreshCoverageOverlay?.();
    } catch (error: any) {
      if (act === activation()) deps.fail(error?.message || String(error));
    } finally {
      busy = false;
      renderAll();
    }
  }

  async function recomputeRange(): Promise<void> {
    if (busy || !hasSource()) return;
    const act = activation();
    const group = currentGroup();
    if (act == null || !group?.portraitEntryId) {
      setStatus("先采用范围再重算");
      return;
    }
    if (!entryHasRange(group.portraitEntry)) {
      setStatus("当前人物还没有可重算的范围");
      return;
    }
    const ctx = context();
    const revision = Number(ctx.revision ?? 0);
    if (detection.activation !== act || !detection.candidates.length) {
      await detectPeople();
      if (detection.activation !== act || !detection.candidates.length) {
        setStatus("未获得可用的新人物候选；保留原范围");
        return;
      }
    }
    const det = detection.candidates[Math.max(0, detection.selected)] ?? detection.candidates[0];
    if (!det?.handle) {
      setStatus("未获得可用的新人物候选；保留原范围");
      return;
    }
    if (candidate?.requestId) cancelStaged();
    const requestId = nextStageRequestId("recomp");
    const part = coveragePart();
    busy = true;
    rangeStatus = "picking";
    rangeDetail = "正在按新边界重算范围…";
    renderAll();
    try {
      await deps.invoke("prod_portrait_stage_person", {
        req: {
          requestId,
          activation: act,
          revision,
          entryId: group.portraitEntryId,
          handle: det.handle,
          seen: detection.key,
        },
      });
      if (act !== activation()) return;
      const wire = await deps.invoke("prod_portrait_recompute_stage", {
        req: {
          requestId,
          activation: act,
          revision,
          entryId: group.portraitEntryId,
          part,
        },
      });
      if (act !== activation()) return;
      recomputeWire = wire;
      candidate = {
        requestId,
        activation: act,
        revision,
        personObjectId: String(wire?.newPersonObjectId ?? ""),
        objectId: "",
        developPrefix: "",
        kind: part === "hair" ? "hair" : "skin",
      };
      rangeStatus = wire?.canAdopt ? "candidate" : "failed";
      const blocked = (wire?.affected ?? []).filter(
        (item: any) => item.status === "invalid_donor" || item.status === "blocked",
      );
      rangeDetail = wire?.canAdopt
        ? `重算候选：影响 ${wire.affected?.length ?? 0} 项，重叠 ${Math.round(Number(wire.overlap ?? 0) * 100)}%；采用后随新边界更新引用。`
        : `暂不能采用：${blocked.map((item: any) => `${item.kind}:${item.label}`).join("、") || "归属不清或依赖未解决"}；原范围保留。`;
      busy = false;
      if (!wire?.canAdopt) deps.fail(rangeDetail);
      renderAll();
    } catch (error: any) {
      if (act !== activation()) return;
      rangeStatus = "failed";
      rangeDetail = error?.message || String(error);
      recomputeWire = null;
      busy = false;
      renderAll();
      deps.fail(rangeDetail);
    }
  }

  // ---------- 手工建人（手绘本人边界 + 首个部位一步保存） ----------

  function manualBackendPart(): string {
    switch (category) {
      case "hair": return "hair";
      case "facial": return featurePart;
      case "makeup": return makeupPart;
      case "texture":
      case "tone":
      case "blemish":
      case "faceShape":
      case "bodyShape":
      default:
        return "skin";
    }
  }

  function startManualPaint(role: "person" | "part" | "protection"): void {
    if (busy || !hasSource()) return;
    const ctx = context();
    if (!manualRequestId) {
      if (candidate?.requestId) cancelStaged();
      manualRequestId = nextStageRequestId("manual");
      manualRevision = Number(ctx.revision ?? 0);
      manualPersonObjectId = "";
      manualStrokes = {};
      candidate = null;
    }
    paintPart = role;
    rangeStatus = "picking";
    rangeDetail = role === "person"
      ? "在画面涂抹人物边界；松手完成一笔，可多笔叠加。"
      : role === "protection"
        ? "在画面涂抹保护范围；松手完成一笔，可多笔叠加。"
        : `在画面涂抹${CATEGORY_LABEL[category]}部位范围；松手完成一笔，可多笔叠加。`;
    renderAll();
    deps.drawOverlay?.();
  }

  function stopManualPaint(): void {
    paintPart = "";
    rangeDetail = candidate ? "手工范围已暂存，核对后采用。" : "";
    renderAll();
    deps.drawOverlay?.();
  }

  function cancelManual(): void {
    if (manualRequestId) {
      const act = activation();
      void deps.invoke("prod_portrait_stage_cancel", {
        req: { requestId: manualRequestId, activation: act },
      }).catch(() => {});
    }
    manualRequestId = "";
    manualRevision = 0;
    manualPersonObjectId = "";
    manualStrokes = {};
    paintPart = "";
    candidate = null;
    rangeStatus = entryHasRange(currentGroup()?.portraitEntry ?? null) ? "adopted" : "idle";
    rangeDetail = "";
    renderAll();
    deps.drawOverlay?.();
  }

  async function commitPaintStroke(stroke: any): Promise<void> {
    if (paintPart === "erase" || paintPart === "protect-range") {
      await commitRangePaint(stroke);
      return;
    }
    if (paintPart === "restore") {
      await commitRestoreStroke(stroke);
      return;
    }
    if (!paintPart || !manualRequestId || busy) return;
    const act = activation();
    if (act == null) return;
    const role = paintPart;
    const backendPart = role === "part" ? manualBackendPart() : role;
    const key = role === "part" ? `part:${backendPart}` : role;
    manualStrokes[key] = [...(manualStrokes[key] ?? []), stroke];
    const requestId = manualRequestId;
    const revision = manualRevision;
    const group = currentGroup();
    const entryId = group?.portraitEntryId ?? "";
    const personObjectId = manualPersonObjectId || group?.personObjectId || "";
    busy = true;
    renderAll();
    try {
      const wire = await deps.invoke("prod_portrait_stage_paint", {
        req: {
          requestId,
          activation: act,
          revision,
          entryId,
          personObjectId,
          part: backendPart,
          strokes: manualStrokes[key],
        },
      });
      if (act !== activation() || requestId !== manualRequestId) return;
      if (role === "person") {
        manualPersonObjectId = String(wire?.personObjectId ?? "");
        const personObj = stagedObject(wire, "person");
        if (manualPersonObjectId && personObj?.contentId) {
          deps.noteCoverage?.(manualPersonObjectId, String(personObj.contentId));
        }
      }
      const targetObj = role === "person"
        ? stagedObject(wire, "person")
        : stagedObject(wire, role === "part" ? "part" : role);
      if (targetObj?.objectId) {
        candidate = {
          requestId,
          activation: act,
          revision,
          personObjectId: manualPersonObjectId || personObjectId,
          objectId: String(targetObj.objectId),
          developPrefix: String(targetObj.developPrefix ?? ""),
          kind: backendPart === "hair" ? "hair" : backendPart === "body" ? "body" : "skin",
        };
        rangeStatus = "candidate";
        rangeDetail = role === "person"
          ? "人物边界已暂存；可继续画部位范围，或直接采用建档。"
          : "手工范围已暂存，核对后采用。";
      }
      deps.status("已暂存手工范围；点「采用范围」写入当前版本");
    } catch (error: any) {
      if (act === activation()) {
        rangeDetail = error?.message || String(error);
        deps.fail(rangeDetail);
      }
    } finally {
      if (act === activation() && requestId === manualRequestId) busy = false;
      renderAll();
    }
  }

  // ---------- 祛瑕 ----------

  function clearBlemishes(): void {
    blemishWire = null;
    blemishSelected = new Set<string>();
  }

  async function detectBlemishes(): Promise<void> {
    const entryId = currentGroup()?.portraitEntryId;
    if (!entryId || busy) return;
    const act = activation();
    try {
      const wire = await deps.invoke("prod_portrait_blemish_suggest", { req: { entryId, activation: act } });
      if (act !== activation() || selection.primary !== currentGroup()?.key || wire?.entry_id !== entryId) return;
      const ctx = context();
      if (wire.source_hex !== ctx.sourceHex || wire.revision !== (ctx.revision ?? wire.revision)) return;
      blemishWire = wire;
      blemishSelected = new Set<string>();
      renderParams();
      deps.status("瑕疵候选已就绪，逐处勾选后才会取样修复");
    } catch (error: any) {
      if (act === activation()) deps.fail(error?.message || String(error));
    }
  }

  async function commitBlemishes(): Promise<void> {
    if (!blemishWire || !deps.applyPatches || !deps.readSampledItems) return;
    const items = syncCandidateRepairs(deps.readSampledItems(), blemishWire, blemishSelected);
    await deps.applyPatches([{ kind: "sampledRepairs", segmentJson: JSON.stringify({ version: 1, items }) }], { commit: true });
    deps.requestPreview();
    renderParams();
  }

  // ---------- 对照 ----------

  function toggleCompare(kind: "item" | "person" | "all"): void {
    if (kind === "all") {
      compareKind = compareKind === "all" ? "" : "all";
      void deps.setWholeCompare?.();
      return;
    }
    const next = compareKind === kind ? "" : kind;
    compareKind = next;
    if (!next) {
      deps.setObserve?.("");
      renderCompare();
      return;
    }
    const observe = kind === "item"
      ? portraitItemObserve(category, currentGroup()?.portraitEntryId ?? null)
      : portraitPersonObserve(currentGroup()?.portraitEntryId ?? null);
    if (!observe) {
      compareKind = "";
      setStatus("该类别暂无可用的单项对照");
      renderCompare();
      return;
    }
    deps.setObserve?.(observe);
    renderCompare();
  }

  // ---------- 事件与公开接口 ----------

  function bind(): void {
    const on = (node: any, event: string, handler: (...args: any[]) => void): void => {
      if (!node?.addEventListener) return;
      node.addEventListener(event, handler);
      disposers.push(() => node.removeEventListener?.(event, handler));
    };
    const categoryButtons = el.categories?.querySelectorAll?.("[data-portrait-category]") ?? [];
    for (const button of categoryButtons) {
      on(button, "click", () => setCategory(button.dataset?.portraitCategory));
    }
    on(el.rangeDetect, "click", () => { void detectPeople(); });
    on(el.rangeAdopt, "click", () => { void adoptRange(); });
    on(el.rangeRetry, "click", () => { void detectPeople(); });
    on(el.manualPerson, "click", () => startManualPaint("person"));
    on(el.manualPart, "click", () => startManualPaint("part"));
    on(el.manualProtection, "click", () => startManualPaint("protection"));
    on(el.manualStop, "click", () => stopManualPaint());
    on(el.manualCancel, "click", () => cancelManual());
    on(el.coverageView, "click", () => toggleCoverageView());
    on(el.rangeErase, "click", () => startRangePaint("erase"));
    on(el.rangeProtect, "click", () => startRangePaint("protect-range"));
    on(el.rangeRecompute, "click", () => { void recomputeRange(); });
    on(el.peopleMulti, "click", () => {
      if (persons.length < 2) return;
      selection = selection.multi ? exitMulti(selection) : enterMulti(selection);
      renderAll();
      deps.drawOverlay?.();
    });
    on(el.compareItem, "click", () => toggleCompare("item"));
    on(el.comparePerson, "click", () => toggleCompare("person"));
    on(el.compareAll, "click", () => toggleCompare("all"));
    on(el.view100, "click", () => deps.setFull100?.());
  }

  /** V4-17/2：画布点击人物——只命中明确人物；重叠时提示从列表选。 */
  function pickAtSource(source: { x: number; y: number } | null): boolean {
    if (!source || !visible) return false;
    const active = detection.activation === activation() ? detection.candidates : [];
    const hit = hitPortraitAt({
      source,
      candidates: active.map((item: any) => ({
        x0: Number(item.x0 ?? 0),
        y0: Number(item.y0 ?? 0),
        x1: Number(item.x1 ?? 0),
        y1: Number(item.y1 ?? 0),
        handle: item.handle,
      })),
    });
    if (hit.kind === "ambiguous") {
      pickHint = "该处有多个人物重叠，请在人物列表中选择";
      setStatus(pickHint);
      renderPeople();
      return true;
    }
    if (hit.kind === "candidate" && hit.index != null) {
      pickHint = "";
      chooseCandidate(hit.index);
      setStatus(`已选中候选 ${hit.index + 1}；核对范围后可调整`);
      return true;
    }
    pickHint = "";
    setStatus("未命中明确人物；请在人物列表选择或重新识别");
    renderPeople();
    return false;
  }

  /** Esc / 失焦 / 指针取消：退出画布命中提示与未采用的临时范围。 */
  function handleEscape(): boolean {
    if (!visible) return false;
    const hadCandidate = Boolean(candidate) || rangeStatus === "picking" || Boolean(pickHint)
      || Boolean(paintPart) || Boolean(manualRequestId);
    if (!hadCandidate) return false;
    rangeRequest += 1;
    cancelStaged();
    candidate = null;
    recomputeWire = null;
    pickHint = "";
    paintPart = "";
    manualRequestId = "";
    manualRevision = 0;
    manualPersonObjectId = "";
    manualStrokes = {};
    if (rangeStatus === "picking" || rangeStatus === "candidate") {
      rangeStatus = entryHasRange(currentGroup()?.portraitEntry ?? null) ? "adopted" : "idle";
      rangeDetail = "";
    }
    busy = false;
    setStatus("已取消未采用的候选；已确认编辑不受影响");
    renderAll();
    deps.drawOverlay?.();
    return true;
  }

  /** 进入对照或离开工具：清理提示、未采用候选与画布捕获状态。 */
  function resetInteraction(): void {
    pickHint = "";
    if (candidate || rangeStatus === "picking" || rangeStatus === "candidate"
      || paintPart || manualRequestId) {
      rangeRequest += 1;
      cancelStaged();
      candidate = null;
      recomputeWire = null;
      paintPart = "";
      manualRequestId = "";
      manualRevision = 0;
      manualPersonObjectId = "";
      manualStrokes = {};
      busy = false;
      rangeStatus = entryHasRange(currentGroup()?.portraitEntry ?? null) ? "adopted" : "idle";
      rangeDetail = "";
    }
    renderPeople();
    deps.drawOverlay?.();
  }

  function setCategory(next: PortraitCategory | string): void {
    const mapped = PORTRAIT_CATEGORIES.find((item) => item.key === next)?.key;
    if (!mapped) return;
    if (category === mapped) return;
    void cancelGesture();
    clearBlemishes();
    if (paintPart) paintPart = "";
    category = mapped;
    shapePart = "";
    if (compareKind === "item") {
      compareKind = "";
      deps.setObserve?.("");
    }
    if (coverageVisible) {
      const entryId = currentGroup()?.portraitEntryId;
      deps.setCoverageOverlay?.(entryId ? { entryId, part: coveragePart() } : null);
    }
    renderAll();
  }

  function setVisible(next: boolean): void {
    visible = Boolean(next);
    if (el.panel) el.panel.hidden = !visible;
    if (visible) {
      syncFromDocument();
    } else {
      void cancelGesture();
      clearBlemishes();
      resetInteraction();
      coverageVisible = false;
      deps.setCoverageOverlay?.(null);
      if (compareKind === "item" || compareKind === "person") {
        compareKind = "";
        deps.setObserve?.("");
      }
    }
  }

  bind();
  renderCategories();
  return {
    setVisible,
    setCategory,
    syncFromDocument,
    category: () => category,
    selectedKey: () => selection.primary,
    selectedKeys: () => (selection.multi ? [...selection.selected] : selection.primary ? [selection.primary] : []),
    pickAtSource,
    handleEscape,
    resetInteraction,
    paintRole: () => paintPart,
    commitPaintStroke,
    dispose: () => {
      for (const row of rows.values()) row.dispose();
      rows.clear();
      for (const fn of disposers) fn();
      disposers.length = 0;
    },
  };
}
