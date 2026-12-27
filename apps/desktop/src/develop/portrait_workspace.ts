// V4-17 · 人像工作区控制器（严格 TS）。
//
// 正式「人像」页的八类入口（肤质/肤色/祛瑕/五官/头发/妆容/脸形/身形）、人物选择、
// 范围确认、共用参数行与只读对照。人物条目、范围对象与成像仍归 Rust 服务；
// 本模块只持有当前会话的目标与控件状态，并保证迟到回执按激活/修订/目标丢弃。
//
// 纯逻辑（人物配对、上下文文案、对照配方）与 DOM 装配分开，便于离线单测。

import { createParamRow } from "../shared/param_row.js";
import type { ParamItem, ParamRow } from "../shared/param_row.js";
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
export interface PortraitItemObserveOptions {
  /** 当前选中的参数 key（如 texture.smooth / tone.cool_warm / facial.left_eye.whiten）。 */
  fieldKey?: string;
  /** 当前选中的修复项 ID（普通修复或本人祛瑕）。 */
  repairId?: number | null;
  /** 当前选中的形变部位 ID。 */
  partId?: string | null;
  /** 当前形变条目 ID（按人形变条目）。 */
  shapingEntryId?: string | null;
}

export function portraitItemObserve(
  category: PortraitCategory,
  entryId: string | null,
  options?: PortraitItemObserveOptions,
): string {
  const fieldKey = options?.fieldKey ?? "";
  const repairId = options?.repairId;
  const partId = options?.partId ?? "";
  const shapingEntryId = options?.shapingEntryId ?? "";
  switch (category) {
    case "texture":
      if (entryId && fieldKey) return `portrait:field@${entryId}:${fieldKey}`;
      return "portrait:texture";
    case "tone":
      if (entryId && fieldKey) return `portrait:field@${entryId}:${fieldKey}`;
      return "portrait:tone";
    case "facial":
      if (entryId && fieldKey) return `portrait:field@${entryId}:${fieldKey}`;
      return entryId ? `features:facial@${entryId}` : "features:facial";
    case "hair":
      if (entryId && fieldKey) return `portrait:field@${entryId}:${fieldKey}`;
      return entryId ? `features:hair@${entryId}` : "features:hair";
    case "makeup":
      if (entryId && fieldKey) return `portrait:field@${entryId}:${fieldKey}`;
      return entryId ? `features:cosmetic@${entryId}` : "features:cosmetic";
    case "faceShape":
    case "bodyShape":
      if (shapingEntryId && partId) return `refine:part@${shapingEntryId}:${partId}`;
      return "refine:shaping";
    case "blemish":
      return repairId != null && Number.isFinite(Number(repairId))
        ? `repair:item@${Number(repairId)}`
        : "";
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

// V4-17/10：脸形/身形待设部位顺序与覆盖类型（作用区/支撑/保护/排除）。
const FACE_SHAPE_TEMPLATES = [
  "face_left", "face_right", "jaw", "eye_left", "eye_right",
  "brow_left", "brow_right", "nose", "mouth",
];
const BODY_SHAPE_TEMPLATES = [
  "shoulder_left", "shoulder_right", "neck", "waist",
  "arm_left", "arm_right", "leg_left", "leg_right",
];
const SHAPE_OVERLAY_KINDS = [
  { key: "action", label: "实际作用区" },
  { key: "support", label: "支撑" },
  { key: "protect", label: "保护" },
  { key: "exclude", label: "排除" },
];

function shapePoint(value: any): { x: number; y: number } {
  if (Array.isArray(value)) return { x: Number(value[0] ?? 0), y: Number(value[1] ?? 0) };
  return { x: Number(value?.x ?? 0), y: Number(value?.y ?? 0) };
}

function shapeFixedEndKind(kindOrId: string): boolean {
  return kindOrId === "shoulder" || kindOrId === "upper_limb" || kindOrId === "lower_limb"
    || kindOrId.startsWith("shoulder_") || kindOrId.startsWith("arm_") || kindOrId.startsWith("leg_");
}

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
  /** V4-17/14：统一手势意图（生产页接共享 gestureController）；缺省按无草稿一次性提交。 */
  ensureGesture?: () => Promise<any>;
  finishGesture?: () => Promise<any>;
  cancelGesture?: () => Promise<any>;
  awaitSettleDecision?: () => Promise<any>;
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
  setCoverageOverlay?: (
    target: { entryId: string; part: string; shaping?: boolean; kind?: string } | null,
  ) => void;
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
  /** V4-17/7：手工取样祛瑕的画布点选模式。 */
  blemishPickActive(): boolean;
  pickBlemishAt(source: { x: number; y: number }): Promise<void>;
  /** V4-17/7：按 ID 换源的画布点选模式。 */
  blemishSourcePickActive(): boolean;
  pickBlemishSourceAt(source: { x: number; y: number }): Promise<void>;
  /** V4-17/10：脸形/身形手工标定的画布点选模式。 */
  shapeCalibrationActive(): boolean;
  pickShapeCalibrationAt(source: { x: number; y: number }): Promise<void>;
  /** 当前选中形变部位（供画布绘制标定/固定端引导）。 */
  shapePartView(): any | null;
  /** 标定已点的起点（尚未完成时）。 */
  shapeCalibrationStart(): { x: number; y: number } | null;
  /** 当前作用区覆盖类型（action/support/protect/exclude）。 */
  shapeOverlayKind(): string;
  dispose(): void;
}

// ---------- V4-17/8：快速精修草稿（纯函数，供面板与测试共用） ----------

export const QUICK_RETOUCH_ITEMS = [
  { key: "texture.smooth", group: "texture", label: "保纹理柔肤", suggested: 0.25 },
  { key: "tone.reduce_red", group: "tone", label: "减红", suggested: 0.15 },
  { key: "light.under_eye", group: "light", label: "眼下", suggested: 0.20 },
  { key: "light.shine", group: "light", label: "减油光", suggested: 0.15 },
] as const;

export interface QuickItemState {
  key: string;
  group: "texture" | "tone" | "light";
  label: string;
  original: number;
  suggested: number;
  include: boolean;
  fixed: boolean;
  candidate: number;
  available: boolean;
}

export interface QuickRetouchDraft {
  total: number;
  items: QuickItemState[];
  blemishes: Set<string>;
  firstTime: boolean;
}

function readQuickOriginal(entry: any, key: string): number {
  const [group, field] = key.split(".");
  const value = Number(entry?.[group]?.[field] ?? 0);
  return Number.isFinite(value) ? value : 0;
}

/** 打开快速精修时的默认草稿：首次引导默认勾选；已存在条目原值为零的项默认保留。 */
export function createQuickRetouchDraft(
  entry: any,
  options?: { firstTime?: boolean },
): QuickRetouchDraft {
  const firstTime = Boolean(options?.firstTime);
  const entryEnabled = entry?.enabled !== false;
  const items: QuickItemState[] = QUICK_RETOUCH_ITEMS.map((item) => {
    const original = readQuickOriginal(entry, item.key);
    const available = entryEnabled && entry?.[`${item.group}_enabled`] !== false;
    const include = available && (firstTime || original !== 0);
    return {
      key: item.key,
      group: item.group,
      label: item.label,
      original,
      suggested: item.suggested,
      include,
      fixed: false,
      candidate: item.suggested,
      available,
    };
  });
  return { total: 100, items, blemishes: new Set<string>(), firstTime };
}

/** 按总强度、逐项纳入与固定候选求某项实际写入值。 */
export function quickRetouchActual(draft: QuickRetouchDraft, item: QuickItemState): number {
  if (!item.available || !item.include) return item.original;
  if (item.fixed) return Math.max(0, Math.min(1, Number(item.candidate) || 0));
  const t = Math.max(0, Math.min(100, Number(draft.total) || 0)) / 100;
  const value = item.original + (item.suggested - item.original) * t;
  return Math.max(0, Math.min(1, value));
}

/** 面板汇总：跟随总强度、固定候选、保留原值与勾选的祛瑕。 */
export function quickRetouchSummary(draft: QuickRetouchDraft): {
  follow: string[];
  fixed: string[];
  kept: string[];
  blemishes: string[];
} {
  const follow: string[] = [];
  const fixed: string[] = [];
  const kept: string[] = [];
  for (const item of draft.items) {
    if (!item.available || !item.include) kept.push(item.key);
    else if (item.fixed) fixed.push(item.key);
    else follow.push(item.key);
  }
  return { follow, fixed, kept, blemishes: [...draft.blemishes] };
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
  // V4-17/14：统一手势意图草稿（肤质/五官滑杆与快速精修共用；松手一次确认）。
  interface PortraitDraftSession {
    mutations: Array<(segment: any) => void>;
    segment: any;
    allowEmpty: boolean;
    open: boolean;
    sealed: boolean;
    cancelled: boolean;
    flushing: boolean;
    flushPromise: Promise<void>;
    finishPromise: Promise<void> | null;
  }
  let portraitDraft: PortraitDraftSession | null = null;
  // 部位参数：服务预检通过后经统一手势写 refine 段，输入只保留最新待核对值。
  interface ShapeDraftSession {
    pending: { partId: string; adjust: Record<string, number> } | null;
    open: boolean;
    sealed: boolean;
    cancelled: boolean;
    flushing: boolean;
    flushPromise: Promise<void>;
    finishPromise: Promise<void> | null;
    lastValue: { partId: string; value: number } | null;
  }
  let shapeDraft: ShapeDraftSession | null = null;
  let busy = false;
  let compareKind: "" | "item" | "person" | "all" = "";
  let blemishWire: any = null;
  let blemishSelected = new Set<string>();
  // V4-17/7：手工取样、换源点选与采用前预览。
  let blemishPick = false;
  let blemishManual: { x: number; y: number; radius: number; preview: any } | null = null;
  let blemishSourcePick: number | null = null;
  // V4-17/8：快速精修草稿（本次操作状态，不落文档）。
  let quickOpen = false;
  let quickDraft: QuickRetouchDraft | null = null;
  let quickEntryId = "";
  let quickRequestId = "";
  const firstRangeAdopted = new Set<string>();
  // V4-17/12：多人共同调整标量的提示与逐人失败回执。
  let sharedHint = "";
  let sharedIssues: any[] = [];
  // V4-17/13：单项对照的当前参数 key / 修复项 ID，以及对照观察身份刷新。
  let selectedParamPath = "";
  let activeRepairId: number | null = null;
  // V4-17/9：五官/头发/妆容候选与范围状态。
  let featureCandidates: any[] = [];
  let featureSuggestFor = "";
  // V4-17/10：脸形/身形候选、手工标定与作用区状态。
  let shapeCandidates: any[] = [];
  let shapeSuggestFor = "";
  let shapeCalibration: {
    partId: string;
    start: { x: number; y: number } | null;
    previous: any | null;
  } | null = null;
  let shapeHint = "";
  let shapeCalibrateDiff: { partId: string; previous: any } | null = null;
  let shapeOverlayKind = "action";
  // V4-17/15：旧单槽肤质提示与显式切换（草稿预览撤下旧槽；采用同一步建中性条目）。
  let legacyDismissed = false;
  let legacyStage: {
    requestId: string;
    activation: number;
    revision: number;
    personObjectId: string;
    skinObjectId: string;
  } | null = null;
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

  function shapeTemplates(): string[] {
    return category === "faceShape" ? FACE_SHAPE_TEMPLATES : BODY_SHAPE_TEMPLATES;
  }

  function currentShapePart(partId?: string): any | null {
    const id = partId ?? shapePart;
    if (!id) return null;
    return (currentShaping()?.parts ?? []).find((part) => part.part_id === id) ?? null;
  }

  function shapePartGeometryText(part: any): string {
    const geometry = part?.geometry;
    if (!geometry) return "未标定";
    const start = shapePoint(geometry.start);
    const end = shapePoint(geometry.end);
    const inner = Number(part?.inner ?? part?.params?.inner ?? 0);
    const outer = Number(part?.outer ?? part?.params?.outer ?? 0);
    const boundary = Number(geometry.boundary ?? 0);
    const fixed = shapeFixedEndKind(String(part?.kind ?? part?.part_id ?? ""))
      ? `固定端 (${start.x.toFixed(1)}, ${start.y.toFixed(1)})（位移为 0）→ `
      : `起点 (${start.x.toFixed(1)}, ${start.y.toFixed(1)}) → `;
    return `${fixed}移动端 (${end.x.toFixed(1)}, ${end.y.toFixed(1)}) · 边界 ${boundary.toFixed(1)} · 内/外 ${inner.toFixed(1)}/${outer.toFixed(1)}`;
  }

  function shapeOverlayTarget(): { entryId: string; part: string; shaping: true; kind: string } | null {
    const group = currentGroup();
    if (!group?.shapingEntryId || !shapePart) return null;
    return { entryId: group.shapingEntryId, part: shapePart, shaping: true, kind: shapeOverlayKind };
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
      quickOpen = false;
      quickDraft = null;
      quickRequestId = "";
      firstRangeAdopted.clear();
      featureCandidates = [];
      featureSuggestFor = "";
      shapeCandidates = [];
      shapeSuggestFor = "";
      shapeCalibration = null;
      shapeHint = "";
      shapeCalibrateDiff = null;
      shapeOverlayKind = "action";
      sharedHint = "";
      sharedIssues = [];
      selectedParamPath = "";
      activeRepairId = null;
      if (compareKind === "item" || compareKind === "person") {
        compareKind = "";
        deps.setObserve?.("");
      }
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
      if (portraitDraft) {
        portraitDraft.cancelled = true;
        portraitDraft.mutations = [];
        portraitDraft = null;
      }
      if (shapeDraft) {
        shapeDraft.cancelled = true;
        shapeDraft.pending = null;
        shapeDraft = null;
      }
      legacyDismissed = false;
      legacyStage = null;
    }
    scope = nextScope;
    portraitSegment = clone(ctx.portraitSegment ?? null);
    refineSegment = clone(ctx.refineSegment ?? ctx.refine ?? null);
    persons = portraitPersons(portraitSegment, refineSegment, coverageOf);
    if (shapePart && !(currentShaping()?.parts ?? []).some((part) => part.part_id === shapePart)) {
      shapePart = "";
      if (coverageVisible && (category === "faceShape" || category === "bodyShape")) {
        coverageVisible = false;
        deps.setCoverageOverlay?.(null);
      }
    }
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

  function defaultParamPathForCategory(): string {
    switch (category) {
      case "texture": return "texture.smooth";
      case "tone": return "tone.even";
      case "facial": return "facial.left_eye.whiten";
      case "hair": return "hair.tint";
      case "makeup": return "cosmetic.lipstick.opacity";
      default: return "";
    }
  }

  function pathMatchesCategory(path: string, target: PortraitCategory): boolean {
    if (!path) return false;
    if (target === "texture") return path.startsWith("texture.");
    if (target === "tone") return path.startsWith("tone.") || path.startsWith("light.");
    if (target === "facial") return path.startsWith("facial.");
    if (target === "hair") return path.startsWith("hair.");
    if (target === "makeup") return path.startsWith("cosmetic.");
    return false;
  }

  function featurePathFromKey(key: string): string {
    if (key.startsWith("portrait.facial.") || key.startsWith("portrait.hair.")) {
      return key.slice("portrait.".length);
    }
    if (key.startsWith("portrait.makeup.")) {
      return `cosmetic.${key.slice("portrait.makeup.".length)}`;
    }
    return "";
  }

  function currentCompareObserve(kind: "item" | "person"): string {
    const group = currentGroup();
    if (kind === "person") {
      return portraitPersonObserve(group?.portraitEntryId ?? group?.shapingEntryId ?? null);
    }
    return portraitItemObserve(category, group?.portraitEntryId ?? null, {
      fieldKey: selectedParamPath,
      repairId: activeRepairId,
      partId: shapePart,
      shapingEntryId: group?.shapingEntryId ?? null,
    });
  }

  function refreshCompareObserve(): void {
    if (compareKind !== "item" && compareKind !== "person") return;
    const next = currentCompareObserve(compareKind);
    const current = deps.readObserve?.() ?? "";
    if (!next) {
      compareKind = "";
      deps.setObserve?.("");
      return;
    }
    if (current !== next) deps.setObserve?.(next);
  }

  function selectParamPath(path: string): void {
    if (!path || selectedParamPath === path) return;
    selectedParamPath = path;
    if (compareKind === "item") {
      refreshCompareObserve();
      renderCompare();
    }
  }

  function renderAll(): void {
    renderCategories();
    renderPeople();
    renderRange();
    renderParams();
    refreshCompareObserve();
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

  function keepShapePartIfPresent(): void {
    if (!shapePart) return;
    const group = persons.find((item) => item.key === selection.primary);
    const has = (group?.shapingEntry?.parts ?? []).some((part: any) => part.part_id === shapePart);
    if (!has) shapePart = "";
  }

  function choosePerson(key: string): void {
    if (selection.multi) {
      const next = toggleSelected(selection, key);
      const primaryChanged = next.primary !== selection.primary;
      selection = next;
      sharedHint = "";
      sharedIssues = [];
      activeRepairId = null;
      if (primaryChanged) {
        void cancelGesture();
        cancelStaged();
        featureCandidates = [];
        featureSuggestFor = "";
        shapeCandidates = [];
        shapeSuggestFor = "";
        shapeCalibration = null;
        shapeHint = "";
        shapeCalibrateDiff = null;
        keepShapePartIfPresent();
        if (coverageVisible && (category === "faceShape" || category === "bodyShape")) {
          coverageVisible = false;
          deps.setCoverageOverlay?.(null);
        }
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
    shapeCandidates = [];
    shapeSuggestFor = "";
    shapeCalibration = null;
    shapeHint = "";
    shapeCalibrateDiff = null;
    sharedHint = "";
    sharedIssues = [];
    activeRepairId = null;
    if (coverageVisible && (category === "faceShape" || category === "bodyShape")) {
      coverageVisible = false;
      deps.setCoverageOverlay?.(null);
    }
    selection = selectSingle(selection, key);
    keepShapePartIfPresent();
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
    const shapeCategory = category === "faceShape" || category === "bodyShape";
    const coverageReady = shapeCategory
      ? Boolean(group?.shapingEntryId && shapePart)
      : Boolean(group?.portraitEntryId);
    if (el.coverageView) {
      el.coverageView.disabled = busy || !hasSource() || !coverageReady;
      el.coverageView.setAttribute("aria-pressed", String(coverageVisible));
      el.coverageView.dataset.active = coverageVisible ? "1" : "0";
      el.coverageView.textContent = coverageVisible ? "隐藏有效覆盖" : "查看有效覆盖";
      el.coverageView.title = coverageReady
        ? (shapeCategory
          ? "按当前呈现帧查看所选部位的作用区/支撑/保护/排除（扣邻人）"
          : "按当前呈现帧查看有效覆盖（部位∩本人边界，扣除保护与邻人）")
        : shapeCategory
          ? "先标定并选择脸形/身形部位"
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

  // ---------- 快速精修（V4-17/8） ----------

  function quickAllOriginalZero(entry: any): boolean {
    return QUICK_RETOUCH_ITEMS.every((item) => readQuickOriginal(entry, item.key) === 0);
  }

  /** 草稿目标值与当前条目/未封存草稿一致时不发起空手势（避免首补丁无变化被判过期）。 */
  function quickPreviewUnchanged(actual: Map<string, number>): boolean {
    const session = portraitDraft && !portraitDraft.sealed ? portraitDraft : null;
    if (session && !session.open) return false;
    const base = session?.open ? session.segment : context().portraitSegment;
    const entry = base?.entries?.find((item: PortraitEntryLike) => item.entry_id === quickEntryId);
    if (!entry) return false;
    const same = (value: unknown, target: number): boolean => Math.abs(Number(value ?? 0) - target) < 1e-6;
    return same(entry.texture?.smooth, actual.get("texture.smooth") ?? 0)
      && same(entry.tone?.reduce_red, actual.get("tone.reduce_red") ?? 0)
      && same(entry.light?.under_eye, actual.get("light.under_eye") ?? 0)
      && same(entry.light?.shine, actual.get("light.shine") ?? 0);
  }

  function queueQuickPreview(): void {
    if (!quickOpen || !quickDraft) return;
    const entryId = quickEntryId;
    const actual = new Map(quickDraft.items.map((item) => [item.key, quickRetouchActual(quickDraft!, item)]));
    if (quickPreviewUnchanged(actual)) return;
    queuePortraitDraft((segment) => {
      if (!quickOpen || !quickDraft) return;
      const entry = segment?.entries?.find((item: PortraitEntryLike) => item.entry_id === entryId);
      if (!entry) return;
      entry.texture = { ...(entry.texture ?? {}), smooth: actual.get("texture.smooth") ?? 0 };
      entry.tone = { ...(entry.tone ?? {}), reduce_red: actual.get("tone.reduce_red") ?? 0 };
      entry.light = {
        ...(entry.light ?? {}),
        under_eye: actual.get("light.under_eye") ?? 0,
        shine: actual.get("light.shine") ?? 0,
      };
    });
  }

  async function openQuickRetouch(): Promise<void> {
    if (busy || !hasSource()) return;
    const entry = currentEntry();
    const entryId = currentGroup()?.portraitEntryId;
    if (!entryId || !entry?.skin_object_id || entry.enabled === false) {
      setStatus("先采用有效范围并启用当前人物再快速精修");
      return;
    }
    if (portraitDraft && !portraitDraft.sealed) await cancelGesture();
    quickEntryId = entryId;
    const firstTime = firstRangeAdopted.has(entryId) && quickAllOriginalZero(entry);
    quickDraft = createQuickRetouchDraft(entry, { firstTime });
    quickOpen = true;
    quickRequestId = nextStageRequestId("quick");
    if (!blemishWire) void detectBlemishes();
    renderParams();
    queueQuickPreview();
    deps.status("快速精修草稿：可调总强度、逐项纳入或固定候选；取消不改原修订");
  }

  async function cancelQuickRetouch(): Promise<void> {
    if (!quickOpen && !quickDraft) return;
    await cancelGesture();
    quickOpen = false;
    quickDraft = null;
    renderParams();
    deps.status("已取消快速精修草稿，原修订不变");
  }

  async function applyQuickRetouch(): Promise<void> {
    if (!quickDraft || busy) return;
    const draft = quickDraft;
    const entryId = quickEntryId;
    const requestId = quickRequestId;
    const act = activation();
    if (act == null) return;
    if (currentGroup()?.portraitEntryId !== entryId) {
      await cancelQuickRetouch();
      setStatus("已切换人物，快速精修草稿未采用");
      return;
    }
    const revision = Number(context().revision ?? 0);
    const actual = new Map(draft.items.map((item) => [item.key, quickRetouchActual(draft, item)]));
    const candidates: any[] = blemishWire?.candidates ?? [];
    const blemishes = [...draft.blemishes]
      .map((id) => candidates.find((item: any) => item.id === id))
      .filter(Boolean)
      .map((item: any) => ({ x: item.x, y: item.y, radius: item.radius }));
    const req = {
      requestId,
      activation: act,
      revision,
      entryId,
      smooth: actual.get("texture.smooth") ?? 0,
      reduceRed: actual.get("tone.reduce_red") ?? 0,
      underEye: actual.get("light.under_eye") ?? 0,
      shine: actual.get("light.shine") ?? 0,
      blemishes,
    };
    busy = true;
    renderParams();
    try {
      await cancelGesture();
      await deps.awaitSettleDecision?.();
      let out: any;
      try {
        out = await deps.invoke("prod_quick_retouch_apply", { req });
      } catch (error) {
        // 丢回执：按原请求身份查回结算；查不到再报错。
        const queried = await deps
          .invoke("prod_quick_retouch_query", { req: { requestId, activation: act } })
          .catch(() => null);
        if (!queried) throw error;
        const doc = await deps.invoke("prod_document").catch(() => null);
        out = { ...queried, document: doc ?? queried.document, revision: queried.revision };
      }
      if (act !== activation()) return;
      const switched = currentGroup()?.portraitEntryId !== entryId;
      if (out?.document && deps.applyRevision(out, act) === false) return;
      if (!switched) {
        if (out?.changed === false) {
          deps.status("快速精修没有有效变更，未记录历史");
        } else {
          firstRangeAdopted.delete(entryId);
          deps.status("快速精修已采用；可继续逐项微调或整次撤销");
        }
        quickOpen = false;
        quickDraft = null;
        deps.clearError?.();
      } else {
        quickOpen = false;
        quickDraft = null;
      }
      deps.refreshStatus?.();
      deps.requestPreview();
      syncFromDocument();
    } catch (error: any) {
      if (act === activation()) {
        deps.fail(error?.message || String(error));
        renderParams();
      }
    } finally {
      busy = false;
      renderParams();
    }
  }

  function quickSummaryText(draft: QuickRetouchDraft): string {
    const summary = quickRetouchSummary(draft);
    const label = (key: string) => QUICK_RETOUCH_ITEMS.find((item) => item.key === key)?.label ?? key;
    const parts: string[] = [];
    if (summary.follow.length) parts.push(`跟随总强度：${summary.follow.map(label).join("、")}`);
    if (summary.fixed.length) parts.push(`固定候选：${summary.fixed.map(label).join("、")}`);
    if (summary.kept.length) parts.push(`保留原值：${summary.kept.map(label).join("、")}`);
    if (summary.blemishes.length) parts.push(`勾选祛瑕：${summary.blemishes.length} 处`);
    else parts.push("祛瑕：未纳入");
    return parts.join("；");
  }

  function renderQuickPanel(): any {
    const panel = doc.createElement("div");
    panel.id = "pw-quick-panel";
    panel.className = "portrait-subpanel";
    const draft = quickDraft;
    if (!draft) return panel;
    const summary = doc.createElement("p");
    summary.id = "pw-quick-summary";
    summary.className = "tool-hint";
    summary.textContent = quickSummaryText(draft);
    panel.appendChild(summary);
    const totalRow = doc.createElement("label");
    totalRow.className = "tool-row";
    const totalText = doc.createElement("span");
    totalText.textContent = `总强度 ${Math.round(draft.total)}%`;
    totalRow.appendChild(totalText);
    const total = doc.createElement("input");
    total.type = "range";
    total.id = "pw-quick-total";
    total.min = "0";
    total.max = "100";
    total.step = "1";
    total.value = String(draft.total);
    total.disabled = busy;
    total.addEventListener("input", () => {
      draft.total = Number(total.value);
      totalText.textContent = `总强度 ${Math.round(draft.total)}%`;
      updateQuickDisplay();
      queueQuickPreview();
    });
    totalRow.appendChild(total);
    panel.appendChild(totalRow);
    const actualSpans = new Map<string, any>();
    const updateQuickDisplay = (): void => {
      summary.textContent = quickSummaryText(draft);
      for (const item of draft.items) {
        const span = actualSpans.get(item.key);
        if (span) span.textContent = quickRetouchActual(draft, item).toFixed(3);
      }
    };
    for (const item of draft.items) {
      const row = doc.createElement("div");
      row.className = "tool-row";
      row.dataset.quickRow = item.key;
      const check = doc.createElement("input");
      check.type = "checkbox";
      check.dataset.quickItem = item.key;
      check.setAttribute?.("aria-label", `纳入${item.label}`);
      check.checked = item.include;
      check.disabled = busy || !item.available;
      check.addEventListener("change", () => {
        item.include = check.checked;
        updateQuickDisplay();
        queueQuickPreview();
      });
      row.appendChild(check);
      const label = doc.createElement("span");
      label.textContent = `${item.label}${item.available ? "" : "（组已停用）"} · 原 ${item.original.toFixed(2)}`;
      row.appendChild(label);
      const candidate = doc.createElement("input");
      candidate.type = "text";
      candidate.dataset.quickValue = item.key;
      candidate.value = String(item.candidate);
      candidate.disabled = busy || !item.available;
      candidate.title = "输入候选实际值后固定，不再随总强度变化";
      candidate.addEventListener("change", () => {
        const parsed = Number(candidate.value);
        if (!Number.isFinite(parsed) || parsed < 0 || parsed > 1) {
          candidate.value = String(item.candidate);
          deps.fail("候选值需在 0–1 之间");
          return;
        }
        item.candidate = parsed;
        item.fixed = true;
        item.include = true;
        check.checked = true;
        updateQuickDisplay();
        queueQuickPreview();
      });
      row.appendChild(candidate);
      const actual = doc.createElement("span");
      actual.id = `pw-quick-actual-${item.key}`;
      actual.dataset.quickActual = item.key;
      actual.textContent = quickRetouchActual(draft, item).toFixed(3);
      actualSpans.set(item.key, actual);
      row.appendChild(actual);
      panel.appendChild(row);
    }
    const blemishBox = doc.createElement("div");
    blemishBox.id = "pw-quick-blemishes";
    for (const [index, candidate] of (blemishWire?.candidates ?? []).entries()) {
      const row = doc.createElement("label");
      const check = doc.createElement("input");
      check.type = "checkbox";
      check.dataset.quickBlemish = candidate.id;
      check.setAttribute?.("aria-label", `纳入祛瑕 #${index + 1}`);
      check.checked = draft.blemishes.has(candidate.id);
      check.disabled = busy;
      check.addEventListener("change", () => {
        if (check.checked) draft.blemishes.add(candidate.id);
        else draft.blemishes.delete(candidate.id);
        updateQuickDisplay();
      });
      row.appendChild(check);
      const text = doc.createElement("span");
      text.textContent = `祛瑕 #${index + 1} r${candidate.radius} · ${Number(candidate.score ?? 0).toFixed(2)}`;
      row.appendChild(text);
      blemishBox.appendChild(row);
    }
    if (!blemishWire) {
      const hint = doc.createElement("p");
      hint.className = "tool-hint";
      hint.textContent = "祛瑕候选加载中；默认不纳入，可逐处勾选。";
      blemishBox.appendChild(hint);
    }
    panel.appendChild(blemishBox);
    const actions = doc.createElement("div");
    actions.className = "tool-row";
    const apply = doc.createElement("button");
    apply.type = "button";
    apply.id = "pw-quick-apply";
    apply.textContent = "采用快速精修";
    apply.disabled = busy;
    apply.addEventListener("click", () => { void applyQuickRetouch(); });
    actions.appendChild(apply);
    const cancel = doc.createElement("button");
    cancel.type = "button";
    cancel.id = "pw-quick-cancel";
    cancel.textContent = "取消";
    cancel.disabled = busy;
    cancel.addEventListener("click", () => { void cancelQuickRetouch(); });
    actions.appendChild(cancel);
    panel.appendChild(actions);
    return panel;
  }

  // ---------- V4-17/12：多人共同调整肤质/肤色/光影标量 ----------

  function sharedActive(): boolean {
    return selection.multi && (category === "texture" || category === "tone");
  }

  function selectedGroups(): PersonGroup[] {
    const keys = selection.multi ? selection.selected : selection.primary ? [selection.primary] : [];
    return keys
      .map((key) => persons.find((group) => group.key === key))
      .filter((group): group is PersonGroup => Boolean(group));
  }

  function sharedFieldGroups(): Array<"texture" | "tone" | "light"> {
    return category === "texture" ? ["texture"] : ["tone", "light"];
  }

  function fieldGroupOf(path: string): "texture" | "tone" | "light" {
    const head = path.split(".")[0];
    return head === "texture" ? "texture" : head === "light" ? "light" : "tone";
  }

  function sharedTargetIssue(group: PersonGroup, fieldGroup: "texture" | "tone" | "light"): string {
    const entry = group.portraitEntry;
    if (!group.portraitEntryId || !entry) return "未建档";
    if (entry.enabled === false) return "条目已停用";
    if (!entry.skin_object_id) return "缺皮肤范围";
    if ((entry as any)[`${fieldGroup}_enabled`] === false) {
      return fieldGroup === "texture" ? "肤质组已停用" : fieldGroup === "tone" ? "肤色组已停用" : "光影组已停用";
    }
    return "";
  }

  function sharedIssueText(reason: string): string {
    switch (reason) {
      case "missing_entry": return "未建档";
      case "entry_disabled": return "条目已停用";
      case "group_disabled": return "对应组已停用";
      case "missing_range": return "缺皮肤范围";
      default: return reason || "不可用";
    }
  }

  function sharedRowState(path: string, fieldGroup: "texture" | "tone" | "light"): {
    values: number[];
    mixed: boolean;
    issues: Array<{ label: string; reason: string }>;
    allEligible: boolean;
  } {
    const groups = selectedGroups();
    const values = groups.map((group) => {
      const value = getPath(group.portraitEntry ?? {}, path);
      return Number.isFinite(value) ? value : 0;
    });
    const issues = groups
      .map((group) => ({ label: group.label, reason: sharedTargetIssue(group, fieldGroup) }))
      .filter((item) => Boolean(item.reason));
    const unique = new Set(values.map((value) => value.toFixed(4)));
    return {
      values,
      mixed: unique.size > 1,
      issues,
      allEligible: groups.length > 0 && issues.length === 0,
    };
  }

  function applySharedRowDisplay(row: ParamRow, item: SliderSpec): void {
    const fieldGroup = fieldGroupOf(item.path);
    const state = sharedRowState(item.path, fieldGroup);
    const output = row.output as any;
    const number = row.number as any;
    if (state.mixed) {
      (row.row as any).dataset.mixed = "1";
      output.textContent = "混合";
      if (number && doc.activeElement !== row.input && doc.activeElement !== row.number) {
        number.value = "";
        number.placeholder = "混合";
      }
    } else {
      delete (row.row as any).dataset.mixed;
      row.setValue(state.values[0] ?? 0);
      if (number) number.placeholder = "";
    }
    row.setDisabled(busy || !state.allEligible);
    (row.row as any).title = !state.allEligible
      ? state.issues.map((issue) => `${issue.label}：${issue.reason}`).join("；")
      : "";
  }

  function bindSharedInput(input: any, groupName: string, field: string): () => void {
    const commit = (): void => {
      void commitSharedScalar(groupName, field, Number(input?.value ?? 0));
    };
    input?.addEventListener?.("change", commit);
    return () => input?.removeEventListener?.("change", commit);
  }

  async function commitSharedScalar(groupName: string, field: string, value: number): Promise<void> {
    const groups = selectedGroups();
    const entryIds = groups
      .map((group) => group.portraitEntryId)
      .filter((id): id is string => Boolean(id));
    const act = activation();
    if (!entryIds.length || act == null || busy) return;
    const revision = Number(context().revision ?? 0);
    busy = true;
    try {
      const out = await deps.invoke("prod_portrait_shared_adjust", {
        req: { entryIds, group: groupName, field, value, revision, activation: act },
      });
      if (act !== activation()) return;
      if (out?.ok === false) {
        sharedHint = String(out?.hint ?? "共同调整未写入；请调整选择或先补齐条件");
        sharedIssues = Array.isArray(out?.targets) ? out.targets : [];
        deps.fail(sharedHint);
        renderParams();
        return;
      }
      if (out?.document && deps.applyRevision(out, act) === false) return;
      sharedHint = String(out?.hint ?? `已共同调整 ${entryIds.length} 人`);
      sharedIssues = [];
      deps.status(sharedHint);
      deps.clearError?.();
      deps.refreshStatus?.();
      deps.requestPreview();
      syncFromDocument();
    } catch (error: any) {
      if (act === activation()) {
        const message = String(error?.message ?? error ?? "");
        sharedHint = message.includes("shared_revision")
          ? "修订已变化：原有值已保留，请重试共同调整"
          : message;
        sharedIssues = [];
        deps.fail(sharedHint);
        deps.refreshStatus?.();
        syncFromDocument();
      }
    } finally {
      busy = false;
      renderParams();
    }
  }

  function renderSharedPanel(): any {
    const box = doc.createElement("div");
    box.className = "portrait-subpanel";
    box.id = "pw-shared-panel";
    const groups = selectedGroups();
    const summary = doc.createElement("p");
    summary.className = "tool-hint";
    summary.id = "pw-shared-summary";
    summary.textContent = `共同调整 ${groups.length} 人：${groups.map((group) => group.label).join("、")}`;
    box.appendChild(summary);
    const hint = doc.createElement("p");
    hint.className = "tool-hint";
    hint.id = "pw-shared-hint";
    hint.textContent = sharedHint
      || "不同值显示「混合」；拖动或输入后以同一绝对值写入所选人物，其余字段各自保留。";
    box.appendChild(hint);
    const targetList = doc.createElement("div");
    targetList.id = "pw-shared-targets";
    for (const group of groups) {
      const row = doc.createElement("p");
      row.className = "tool-hint";
      row.dataset.sharedTarget = group.key;
      const reasons: string[] = [];
      for (const fieldGroup of sharedFieldGroups()) {
        const reason = sharedTargetIssue(group, fieldGroup);
        if (reason && !reasons.includes(reason)) reasons.push(reason);
      }
      row.textContent = `${group.label} · ${reasons.length ? reasons.join(" / ") : "可用"}`;
      targetList.appendChild(row);
    }
    box.appendChild(targetList);
    if (sharedIssues.length) {
      const issueLine = doc.createElement("p");
      issueLine.className = "tool-hint";
      issueLine.id = "pw-shared-service-issues";
      issueLine.textContent = `服务核对：${sharedIssues
        .map((target: any) => `${target.entryId} ${sharedIssueText(String(target.reason ?? ""))}`)
        .join("；")}`;
      box.appendChild(issueLine);
    }
    const specs = category === "texture" ? TEXTURE_SLIDERS : TONE_SLIDERS;
    for (const item of specs) {
      const groupName = fieldGroupOf(item.path);
      const field = item.path.split(".").slice(1).join(".");
      const row = createParamRow(doc, item, {
        onBind: (input) => bindSharedInput(input as any, groupName, field),
        onCommit: (_key, value) => { void commitSharedScalar(groupName, field, value); },
        onReset: () => { void commitSharedScalar(groupName, field, 0); },
        onInvalid: (_key, message) => setStatus(message),
      });
      rows.set(item.key, row);
      box.appendChild(row.row);
      applySharedRowDisplay(row, item);
    }
    return box;
  }

  function legacySkinSlot(): any | null {
    const slot = context().skinSlot;
    if (!slot || slot.enabled === false || legacyDismissed) return null;
    if (!slot.person_object_id) return null;
    return slot;
  }

  function legacySkinNotice(): any | null {
    const slot = legacySkinSlot();
    if (!slot || (category !== "texture" && category !== "tone")) return null;
    const box = doc.createElement("div");
    box.className = "portrait-subpanel";
    box.id = "pw-legacy-skin";
    const group = persons.find((item) => item.personObjectId === slot.person_object_id);
    const text = doc.createElement("p");
    text.className = "tool-hint";
    text.id = "pw-legacy-skin-text";
    const smooth = Number(slot.params?.smooth ?? 0);
    text.textContent = legacyStage
      ? `旧版肤质（${group?.label ?? "旧单槽人物"}）：已暂存新版范围；采用会同时撤下旧槽并建立中性人物条目（可一步撤销）。`
      : `旧版肤质（${group?.label ?? "旧单槽人物"}）：仍使用旧单槽柔肤 ${smooth.toFixed(2)}；可原样续修，或显式切换到新版逐人条目。`;
    box.appendChild(text);
    const actions = doc.createElement("div");
    actions.className = "tool-row";
    const add = (id: string, label: string, handler: () => void): void => {
      const button = doc.createElement("button");
      button.type = "button";
      button.id = id;
      button.textContent = label;
      button.disabled = busy;
      button.addEventListener("click", handler);
      actions.appendChild(button);
    };
    if (!legacyStage) {
      add("pw-legacy-continue", "原样续修", () => deps.manualFallback?.("texture"));
      add("pw-legacy-switch", "显式切换到新版", () => { void startLegacySwitch(); });
      add("pw-legacy-dismiss", "取消", () => {
        legacyDismissed = true;
        renderParams();
      });
    } else {
      add("pw-legacy-adopt", "采用切换", () => { void adoptLegacySwitch(); });
      add("pw-legacy-cancel", "取消切换", () => { void cancelLegacySwitch(); });
    }
    box.appendChild(actions);
    return box;
  }

  async function startLegacySwitch(): Promise<void> {
    const slot = legacySkinSlot();
    const act = activation();
    if (!slot || act == null || busy) return;
    busy = true;
    try {
      await settleBeforeOneShot();
      const ctx = context();
      const revision = Number(ctx.revision ?? 0);
      const requestId = nextStageRequestId("legacy");
      const skin = await deps.invoke("prod_skin_detect_for", { personId: slot.person_object_id });
      if (act !== activation()) return;
      if (!skin?.key || !skin.candidates?.length) {
        setStatus("未找到可用的新版皮肤范围；可原样续修旧版肤质或用手绘范围");
        return;
      }
      const wire = await deps.invoke("prod_portrait_stage_skin", {
        req: {
          requestId,
          activation: act,
          revision,
          entryId: "",
          personObjectId: slot.person_object_id,
          seen: skin.key,
          clearLegacySkin: true,
        },
      });
      if (act !== activation()) return;
      const skinObj = (wire?.objects ?? []).find((item: any) => item?.role === "skin");
      const skinObjectId = String(skinObj?.objectId ?? "");
      if (!skinObjectId) {
        deps.fail("没有生成新版皮肤范围");
        return;
      }
      legacyStage = {
        requestId,
        activation: act,
        revision,
        personObjectId: String(slot.person_object_id),
        skinObjectId,
      };
      candidate = {
        requestId,
        activation: act,
        revision,
        personObjectId: String(slot.person_object_id),
        objectId: skinObjectId,
        developPrefix: String(skinObj?.developPrefix ?? ""),
        kind: "skin",
      };
      rangeStatus = "candidate";
      rangeDetail = "新版范围候选已暂存；采用切换会同时撤下旧槽。";
      // 草稿预览：撤下旧槽（skin 清空）+ 暂存的新条目范围，采用前不写档。
      if (deps.applyPatches) {
        const tempEntry = {
          entry_id: `legacy-switch-${requestId}`,
          person_object_id: String(slot.person_object_id),
          enabled: true,
          texture_enabled: true,
          tone_enabled: true,
          light_enabled: true,
          texture: { smooth: 0 },
          tone: { even: 0, reduce_red: 0, cool_warm: 0, neck: 0 },
          light: { under_eye: 0, shine: 0, fine_light: 0 },
          restore_strokes: [],
          skin_object_id: skinObjectId,
          protection_object_id: null,
          features: null,
          blemish_repair_ids: [],
        };
        await deps.applyPatches([{ kind: "skin", clear: true }]);
        if (act !== activation()) return;
        queuePortraitDraft((segment) => {
          if (!segment) return;
          segment.entries = [...(segment.entries ?? []), tempEntry];
        }, true);
      }
      renderParams();
      deps.requestPreview();
      deps.status("已暂存新版范围：采用会撤下旧槽并建立中性人物条目（可撤销）");
    } catch (error: any) {
      if (act === activation()) deps.fail(error?.message || String(error));
    } finally {
      busy = false;
      renderParams();
    }
  }

  async function adoptLegacySwitch(): Promise<void> {
    const stage = legacyStage;
    if (!stage || busy) return;
    if (!candidate || candidate.requestId !== stage.requestId) {
      candidate = {
        requestId: stage.requestId,
        activation: stage.activation,
        revision: stage.revision,
        personObjectId: stage.personObjectId,
        objectId: stage.skinObjectId,
        developPrefix: "",
        kind: "skin",
      };
    }
    await adoptRange();
    if (activation() === stage.activation && !context().skinSlot) {
      legacyStage = null;
      rangeDetail = "已切换到新版肤质；旧槽已撤下，可一步撤销恢复旧效果。";
      renderParams();
    }
  }

  async function cancelLegacySwitch(): Promise<void> {
    const stage = legacyStage;
    legacyStage = null;
    if (stage?.requestId) {
      void deps
        .invoke("prod_portrait_stage_cancel", {
          req: { requestId: stage.requestId, activation: stage.activation },
        })
        .catch(() => {});
    }
    if (candidate?.requestId === stage?.requestId) candidate = null;
    await cancelGesture();
    rangeStatus = entryHasRange(currentEntry()) ? "adopted" : "idle";
    rangeDetail = "";
    renderAll();
  }

  function renderParams(): void {
    if (!el.params) return;
    for (const row of rows.values()) row.dispose();
    rows.clear();
    refreshObservation();
    const nodes: any[] = [];
    if (selection.multi) {
      if (sharedActive()) {
        nodes.push(renderSharedPanel());
      } else {
        const notice = doc.createElement("p");
        notice.className = "tool-hint";
        notice.id = "pw-shared-notice";
        notice.textContent = "共同调整仅支持肤质、肤色和光影标量；祛瑕、五官、头发、妆容、脸形身形与快速精修请退出多选后逐人调整。";
        nodes.push(notice);
      }
      el.params.replaceChildren?.(...nodes);
      paintRows();
      return;
    }
    if (!pathMatchesCategory(selectedParamPath, category)) {
      selectedParamPath = defaultParamPathForCategory();
    }
    if (category === "blemish") {
      const repairs = associatedBlemishRepairs();
      if (activeRepairId != null && !repairs.some((item) => Number(item.id) === activeRepairId)) {
        activeRepairId = null;
      }
      if (activeRepairId == null && repairs.length) activeRepairId = Number(repairs[0].id);
    }
    const entry = currentEntry();
    const legacyNotice = legacySkinNotice();
    if (legacyNotice) nodes.push(legacyNotice);
    if (category === "texture" || category === "tone") {
      const quickRow = doc.createElement("div");
      quickRow.className = "tool-row";
      quickRow.id = "pw-quick-row";
      const quickButton = doc.createElement("button");
      quickButton.type = "button";
      quickButton.id = "pw-quick-open";
      quickButton.textContent = quickOpen ? "收起快速精修" : "快速精修";
      quickButton.disabled = busy || !entry?.skin_object_id || entry.enabled === false;
      quickButton.addEventListener("click", () => {
        if (quickOpen) void cancelQuickRetouch();
        else void openQuickRetouch();
      });
      quickRow.appendChild(quickButton);
      nodes.push(quickRow);
      if (quickOpen && quickDraft) nodes.push(renderQuickPanel());
    }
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
      nodes.push(renderFeatureRangeControls("hair", currentEntry()?.features?.hair?.hair ?? null));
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
      if (selection.multi) {
        if (sharedActive()) applySharedRowDisplay(row, specItem);
        continue;
      }
      let value = 0;
      if (category === "facial") {
        value = Number(currentFeatureItem()?.params?.[specItem.path] ?? 0);
      } else if (category === "makeup") {
        value = Number(currentMakeupItem()?.params?.[specItem.path] ?? 0);
      } else {
        value = entry ? getPath(entry, specItem.path) : 0;
      }
      if (doc.activeElement !== row.input && doc.activeElement !== row.number) row.setValue(value);
      let disabled = busy || !entry || !entry.skin_object_id || entry.enabled === false;
      let reason = disabled
        ? (!entry
          ? "先采用当前人物的范围并建档"
          : !entry.skin_object_id
            ? "先采用范围后调节参数"
            : "当前人物已停用；启用后可调")
        : "";
      if (!disabled && (category === "facial" || category === "hair" || category === "makeup")) {
        const item = currentFeatureEntry();
        if (!item || item.enabled === false || !item.range_object_id) {
          disabled = true;
          reason = !item
            ? "该部位尚未建立范围"
            : item.enabled === false
              ? "该部位已停用；启用后可调"
              : "缺部位范围：先识别候选或手绘范围后再调参数";
        }
      }
      row.setDisabled(disabled);
      (row.row as any).title = reason;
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

  function currentFeatureLabel(): string {
    if (category === "facial") return featurePart;
    if (category === "hair") return "hair";
    if (category === "makeup") return makeupPart;
    return "";
  }

  function currentFeatureEntry(): any {
    const entry = currentEntry();
    if (!entry) return null;
    if (category === "facial") return currentFeatureItem();
    if (category === "hair") return entry.features?.hair?.hair ?? null;
    if (category === "makeup") return currentMakeupItem();
    return null;
  }

  async function suggestFeatureCandidates(label: string): Promise<void> {
    const entryId = currentGroup()?.portraitEntryId;
    const act = activation();
    if (!entryId || act == null || busy) return;
    try {
      const wire = await deps.invoke("prod_feature_suggest", { req: { entryId, activation: act } });
      if (act !== activation() || currentGroup()?.portraitEntryId !== entryId) return;
      if (wire?.entry_id !== entryId) return;
      featureSuggestFor = label;
      featureCandidates = (wire?.candidates ?? []).filter((item: any) => item?.label === label);
      renderParams();
      deps.status(featureCandidates.length ? "部位候选已就绪；采用时会裁剪到有效皮肤并避开保护" : "未获得该部位候选，可手绘范围");
    } catch (error: any) {
      if (act === activation()) deps.fail(error?.message || String(error));
    }
  }

  async function commitFeatureRange(label: string, protection: boolean, strokes: any[]): Promise<void> {
    const entryId = currentGroup()?.portraitEntryId;
    if (!entryId || busy) return;
    busy = true;
    let act: number | undefined;
    try {
      await settleBeforeOneShot();
      act = activation();
      if (act == null) return;
      const out = await deps.invoke("prod_feature_paint_range", {
        req: { entryId, label, protection, strokes, activation: act },
      });
      if (act !== activation()) return;
      if (out?.document && deps.applyRevision(out, act) === false) return;
      deps.status(protection ? "部位保护已更新；可撤销" : "部位范围已确认；可调参数");
      deps.clearError?.();
      deps.refreshStatus?.();
      deps.requestPreview();
      syncFromDocument();
    } catch (error: any) {
      if (act === activation()) {
        const message = error?.message || String(error);
        deps.fail(message.includes("range_empty")
          ? "候选越界或已被保护覆盖，部位范围缺失，参数保持禁用；可改区或先擦保护。"
          : message);
      }
    } finally {
      busy = false;
      renderParams();
    }
  }

  async function adoptFeatureCandidate(label: string, candidate: any): Promise<void> {
    const cx = (Number(candidate.x0) + Number(candidate.x1)) / 2;
    const cy = (Number(candidate.y0) + Number(candidate.y1)) / 2;
    const radius = Math.max(2, Math.round(Math.max(
      Number(candidate.x1) - Number(candidate.x0),
      Number(candidate.y1) - Number(candidate.y0),
    ) / 2));
    await commitFeatureRange(label, false, [
      { erase: false, radius, feather: 0.25, paths: [[{ x: cx, y: cy }]] },
    ]);
    featureCandidates = [];
    featureSuggestFor = "";
    renderParams();
  }

  async function toggleFeatureItem(): Promise<void> {
    const item = currentFeatureEntry();
    if (!item || busy) return;
    const next = draftFeatures((entry) => {
      const target = featureTarget(entry);
      if (target) target.enabled = target.enabled === false;
    });
    if (!next) return;
    await commitPortrait(next, item.enabled === false ? "已启用该部位" : "已停用该部位（参数保留）");
  }

  async function resetFeatureItem(): Promise<void> {
    const item = currentFeatureEntry();
    if (!item || busy) return;
    const next = draftFeatures((entry) => {
      const target = featureTarget(entry);
      if (!target) return;
      if (category === "facial") {
        if (featurePart === "lips") target.params = { hue: 0, saturation: 0, wrinkle: 0 };
        else if (featurePart === "teeth") target.params = { reduce_cast: 0, whiten: 0 };
        else target.params = { whiten: 0, reduce_cast: 0, iris_detail: 0, sparkle: 0 };
      } else if (category === "hair") {
        target.params = { tint: 0, gloss: 0 };
      } else {
        target.params = { color: target.params?.color ?? [0.43, 0.16, 0.11], opacity: 0 };
      }
    });
    if (next) await commitPortrait(next, "已复位该部位");
  }

  function renderFeatureRangeControls(label: string, item: any): any {
    const box = doc.createElement("div");
    box.className = "portrait-subpanel";
    box.id = "pw-feature-range";
    const entry = currentEntry();
    const hasSkin = Boolean(entry?.skin_object_id);
    const hasRange = Boolean(item?.range_object_id);
    const hint = doc.createElement("p");
    hint.className = "tool-hint";
    hint.id = "pw-feature-range-hint";
    hint.textContent = !hasSkin
      ? "先采用当前人物的皮肤范围，再建立部位范围。"
      : !item
        ? "该部位尚未建立；可识别候选或手绘范围；无范围时参数禁用。"
        : !hasRange
          ? "缺范围：该部位参数已禁用；请识别候选或手绘范围（裁剪到有效皮肤并避开保护）。"
          : item.protection_object_id
            ? "范围已确认，保护已设置；可继续保护或擦除。"
            : "范围已确认；可画保护/擦除或复位该部位。";
    box.appendChild(hint);
    const row = doc.createElement("div");
    row.className = "tool-row";
    const addButton = (id: string, text: string, disabled: boolean, handler: () => void): any => {
      const button = doc.createElement("button");
      button.type = "button";
      button.id = id;
      button.textContent = text;
      button.disabled = disabled;
      button.addEventListener("click", handler);
      row.appendChild(button);
      return button;
    };
    addButton("pw-feature-suggest", "识别候选", busy || !hasSkin, () => {
      void suggestFeatureCandidates(label);
    });
    const paint = addButton(
      "pw-feature-paint",
      paintPart === "feature-range" ? "退出手绘" : "手绘范围",
      busy || !hasSkin,
      () => {
        paintPart = paintPart === "feature-range" ? "" : "feature-range";
        deps.status(paintPart ? `在画面涂抹${label} 范围（Esc 取消）` : "");
        renderParams();
        deps.drawOverlay?.();
      },
    );
    paint.setAttribute("aria-pressed", String(paintPart === "feature-range"));
    const protect = addButton(
      "pw-feature-protect",
      "画保护",
      busy || !hasRange,
      () => {
        paintPart = paintPart === "feature-protect" ? "" : "feature-protect";
        deps.status(paintPart ? "在画面涂抹部位保护（Esc 取消）" : "");
        renderParams();
        deps.drawOverlay?.();
      },
    );
    protect.setAttribute("aria-pressed", String(paintPart === "feature-protect"));
    const unprotect = addButton(
      "pw-feature-unprotect",
      "擦保护",
      busy || !item?.protection_object_id,
      () => {
        paintPart = paintPart === "feature-unprotect" ? "" : "feature-unprotect";
        deps.status(paintPart ? "在画面擦除部位保护（Esc 取消）" : "");
        renderParams();
        deps.drawOverlay?.();
      },
    );
    unprotect.setAttribute("aria-pressed", String(paintPart === "feature-unprotect"));
    addButton(
      "pw-feature-toggle",
      item?.enabled === false ? "启用该部位" : "停用该部位",
      busy || !item,
      () => { void toggleFeatureItem(); },
    );
    addButton("pw-feature-reset", "复位该部位", busy || !item, () => { void resetFeatureItem(); });
    box.appendChild(row);
    if (featureSuggestFor === label && featureCandidates.length) {
      const list = doc.createElement("div");
      list.id = "pw-feature-candidates";
      for (const [index, candidate] of featureCandidates.entries()) {
        const candidateRow = doc.createElement("div");
        candidateRow.className = "tool-row";
        const text = doc.createElement("span");
        const reliable = Number(candidate.reliability ?? 0) >= 0.6 && !candidate.reason;
        text.textContent = `候选 #${index + 1} ${candidate.x0},${candidate.y0}–${candidate.x1},${candidate.y1}${reliable ? "" : `（不可靠：${candidate.reason || "低置信"}）`}`;
        candidateRow.appendChild(text);
        const adopt = doc.createElement("button");
        adopt.type = "button";
        adopt.dataset.featureAdopt = label;
        adopt.textContent = "采用";
        adopt.disabled = busy || !reliable || !hasSkin;
        adopt.addEventListener("click", () => { void adoptFeatureCandidate(label, candidate); });
        candidateRow.appendChild(adopt);
        list.appendChild(candidateRow);
      }
      box.appendChild(list);
    }
    return box;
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
    box.appendChild(renderFeatureRangeControls(featurePart, item));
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
      row.setDisabled(busy || !item || item.enabled === false || !item.range_object_id);
      box.appendChild(row.row);
    }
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
    box.appendChild(renderFeatureRangeControls(makeupPart, item));
    const colorPresets: Array<{ name: string; color: number[] }> = [
      { name: "自然", color: [0.43, 0.16, 0.11] },
      { name: "红棕", color: [0.5, 0.12, 0.08] },
      { name: "粉调", color: [0.6, 0.25, 0.22] },
    ];
    const colorRow = doc.createElement("label");
    colorRow.className = "tool-row";
    const colorLabel = doc.createElement("span");
    colorLabel.textContent = "颜色";
    colorRow.appendChild(colorLabel);
    const colorSelect = doc.createElement("select");
    colorSelect.id = "pw-makeup-color";
    for (const [index, preset] of colorPresets.entries()) {
      const option = doc.createElement("option");
      option.value = String(index);
      option.textContent = preset.name;
      colorSelect.appendChild(option);
    }
    colorSelect.disabled = busy || !item || item.enabled === false || !item.range_object_id;
    colorSelect.addEventListener("change", () => {
      const preset = colorPresets[Number(colorSelect.value)] ?? colorPresets[0];
      const next = draftFeatures((entry) => {
        const target = featureTarget(entry);
        if (!target) return;
        if (!target.params) target.params = {};
        target.params.color = [...preset.color];
      });
      if (next) void commitPortrait(next, "妆容颜色已更新");
    });
    colorRow.appendChild(colorSelect);
    box.appendChild(colorRow);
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
    opacity.setDisabled(busy || !item || item.enabled === false || !item.range_object_id);
    box.appendChild(opacity.row);
    return box;
  }

  function renderShapePanel(kind: "faceShape" | "bodyShape"): any {
    const box = doc.createElement("div");
    box.className = "portrait-subpanel";
    const group = currentGroup();
    const shaping = currentShaping();
    const parts = shaping?.parts ?? [];
    const hint = doc.createElement("p");
    hint.className = "tool-hint";
    hint.id = "pw-shape-hint";
    hint.textContent = !group?.personObjectId
      ? "先选择或采用当前人物范围，再核对候选或手工标定。"
      : shapeCalibration
        ? (shapeHint || "在画面点选锚点；Esc 取消并保留原标定")
        : shapeHint || (shaping
          ? "先核对当前标定、支撑、保护与固定端；可调位移量、边界或保护。"
          : "尚未建立形变条目；识别候选或手工标定时会按同一人物补建。");
    box.appendChild(hint);

    const tools = doc.createElement("div");
    tools.className = "tool-row";
    const suggest = doc.createElement("button");
    suggest.type = "button";
    suggest.id = "pw-shape-suggest";
    suggest.textContent = "识别候选";
    suggest.disabled = busy || !group?.personObjectId || shapeCalibration != null;
    suggest.title = "按当前人物核对人脸与姿态候选；不可靠项交手绘标定";
    suggest.addEventListener("click", () => { void suggestShapeCandidates(); });
    tools.appendChild(suggest);
    const cancel = doc.createElement("button");
    cancel.type = "button";
    cancel.id = "pw-shape-calibrate-cancel";
    cancel.textContent = "取消标定";
    cancel.hidden = !shapeCalibration;
    cancel.disabled = !shapeCalibration;
    cancel.addEventListener("click", () => cancelShapeCalibration());
    tools.appendChild(cancel);
    const overlaySelect = doc.createElement("select");
    overlaySelect.id = "pw-shape-overlay-kind";
    overlaySelect.disabled = busy || !shapePart;
    for (const item of SHAPE_OVERLAY_KINDS) {
      const option = doc.createElement("option");
      option.value = item.key;
      option.textContent = item.label;
      overlaySelect.appendChild(option);
    }
    overlaySelect.value = shapeOverlayKind;
    overlaySelect.addEventListener("change", () => {
      shapeOverlayKind = String(overlaySelect.value || "action");
      if (coverageVisible) deps.setCoverageOverlay?.(shapeOverlayTarget());
      renderParams();
    });
    tools.appendChild(overlaySelect);
    const overlayButton = doc.createElement("button");
    overlayButton.type = "button";
    overlayButton.id = "pw-shape-overlay";
    overlayButton.textContent = coverageVisible ? "隐藏覆盖" : "查看覆盖";
    overlayButton.setAttribute("aria-pressed", String(coverageVisible));
    overlayButton.disabled = busy || !hasSource() || !group?.shapingEntryId || !shapePart;
    overlayButton.title = "按当前呈现帧查看所选部位的作用区/支撑/保护/排除";
    overlayButton.addEventListener("click", () => toggleShapeOverlay());
    tools.appendChild(overlayButton);
    box.appendChild(tools);

    if (shapeSuggestFor && shapeSuggestFor === group?.personObjectId && shapeCandidates.length) {
      const list = doc.createElement("div");
      list.id = "pw-shape-candidates";
      for (const candidate of shapeCandidates) {
        const face = FACE_PART_IDS.has(candidate.label);
        if ((kind === "faceShape") !== face) continue;
        const row = doc.createElement("div");
        row.className = "tool-row";
        const reliable = Number(candidate.reliability ?? 0) >= 0.6 && !candidate.reason;
        const text = doc.createElement("span");
        text.textContent = `${PART_LABELS[candidate.label] ?? candidate.label} · ${reliable ? "可用" : `不可靠（${candidate.reason || "低置信"}）`}`;
        row.appendChild(text);
        const adopt = doc.createElement("button");
        adopt.type = "button";
        adopt.dataset.shapeAdopt = candidate.label;
        adopt.textContent = reliable ? "采用" : "手工标定";
        adopt.disabled = busy || !group?.personObjectId;
        adopt.addEventListener("click", () => {
          if (reliable) void adoptShapeCandidate(candidate);
          else startShapeCalibration(candidate.label);
        });
        row.appendChild(adopt);
        list.appendChild(row);
      }
      if (list.children.length) box.appendChild(list);
    }

    for (const partId of shapeTemplates()) {
      const part = parts.find((item) => item.part_id === partId);
      const row = doc.createElement("div");
      row.className = "portrait-shape-part";
      row.dataset.shapePart = partId;
      const head = doc.createElement("p");
      head.className = "tool-hint";
      head.textContent = `${PART_LABELS[partId] ?? partId}${part ? (part.enabled === false ? " · 已停用" : " · 已标定") : " · 待标定"}`;
      row.appendChild(head);
      if (!part) {
        const calibrateBtn = doc.createElement("button");
        calibrateBtn.type = "button";
        calibrateBtn.dataset.shapeCalibrate = partId;
        calibrateBtn.textContent = shapeCalibration?.partId === partId ? "标定中…" : "手工标定";
        calibrateBtn.disabled = busy || !group?.personObjectId
          || (shapeCalibration != null && shapeCalibration.partId !== partId);
        calibrateBtn.addEventListener("click", () => {
          if (shapeCalibration?.partId === partId) cancelShapeCalibration();
          else startShapeCalibration(partId);
        });
        row.appendChild(calibrateBtn);
        box.appendChild(row);
        continue;
      }
      const info = doc.createElement("p");
      info.className = "tool-hint";
      info.dataset.shapeGeometry = partId;
      info.textContent = `${shapePartGeometryText(part)}${part.range_object_id ? " · 支撑已确认" : " · 缺支撑"}${part.protect_object_id ? " · 保护已设" : ""}${part.exclude_object_id ? " · 排除已设" : ""} · 恢复 ${Math.round(Number(part.restore ?? 0) * 100)}%`;
      row.appendChild(info);
      if (shapeCalibrateDiff?.partId === partId) {
        const diff = doc.createElement("p");
        diff.className = "tool-hint";
        diff.id = "pw-shape-calibrate-diff";
        diff.textContent = `重标定前后：${shapePartGeometryText(shapeCalibrateDiff.previous)} → ${shapePartGeometryText(part)}`;
        row.appendChild(diff);
      }
      const amountRow = createParamRow(doc, {
        key: `portrait.shape.${partId}`,
        label: PART_LABELS[partId] ?? partId,
        min: -1,
        max: 1,
        step: 0.01,
        default: 0,
        unit: "float",
      }, {
        onBind: (input) => bindShapeInput(input as any, partId),
        onInput: (_key, value) => onShapeInput(partId, value),
        onCommit: (_key, value) => { void onShapeCommit(partId, value); },
        onReset: () => { void onShapeCommit(partId, 0, true); },
      });
      rows.set(`portrait.shape.${partId}`, amountRow);
      amountRow.setValue(Number(part.params?.amount ?? 0));
      amountRow.setDisabled(busy || part.enabled === false || !part.range_object_id || !part.geometry);
      (amountRow.row as any).title = !part.geometry
        ? "先标定该部位"
        : !part.range_object_id
          ? "缺支撑：请画支撑或重新标定"
          : "";
      row.appendChild(amountRow.row);

      const restoreRow = doc.createElement("label");
      restoreRow.className = "tool-row";
      const restoreText = doc.createElement("span");
      restoreText.textContent = `恢复 ${Math.round(Number(part.restore ?? 0) * 100)}%`;
      restoreRow.appendChild(restoreText);
      const restore = doc.createElement("input");
      restore.type = "range";
      restore.id = `pw-shape-restore-${partId}`;
      restore.dataset.shapeRestore = partId;
      restore.min = "0";
      restore.max = "1";
      restore.step = "0.05";
      restore.value = String(Number(part.restore ?? 0));
      restore.disabled = busy || part.enabled === false;
      restore.addEventListener("change", () => {
        void commitShapeAdjust(partId, { restore: Number(restore.value) });
      });
      restoreRow.appendChild(restore);
      row.appendChild(restoreRow);

      const boundaryRow = doc.createElement("label");
      boundaryRow.className = "tool-row";
      const boundaryText = doc.createElement("span");
      const currentBoundary = Number((part.geometry as any)?.boundary ?? 4);
      boundaryText.textContent = `边界 ${currentBoundary.toFixed(1)}`;
      boundaryRow.appendChild(boundaryText);
      const boundary = doc.createElement("input");
      boundary.type = "range";
      boundary.id = `pw-shape-boundary-${partId}`;
      boundary.dataset.shapeBoundary = partId;
      boundary.min = "1";
      boundary.max = String(Math.max(8, Math.round(currentBoundary * 3)));
      boundary.step = "0.5";
      boundary.value = String(currentBoundary);
      boundary.disabled = busy || part.enabled === false || !part.geometry;
      boundary.addEventListener("change", () => {
        void commitShapeAdjust(partId, { boundary: Number(boundary.value) });
      });
      boundaryRow.appendChild(boundary);
      row.appendChild(boundaryRow);

      const actions = doc.createElement("div");
      actions.className = "tool-row";
      const addButton = (
        id: string,
        text: string,
        disabled: boolean,
        handler: () => void,
        pressed?: boolean,
      ): any => {
        const button = doc.createElement("button");
        button.type = "button";
        button.id = `${id}-${partId}`;
        button.dataset.shapeAction = id;
        button.textContent = text;
        button.disabled = disabled;
        if (pressed != null) button.setAttribute("aria-pressed", String(pressed));
        button.addEventListener("click", handler);
        actions.appendChild(button);
        return button;
      };
      const selected = shapePart === partId;
      addButton("pw-shape-select", selected ? "已选该部位" : "选择该部位", busy, () => {
        shapePart = partId;
        if (compareKind === "item") {
          refreshCompareObserve();
          renderCompare();
        }
        renderParams();
        deps.drawOverlay?.();
      }, selected);
      addButton("pw-shape-recalibrate", shapeCalibration?.partId === partId ? "标定中…" : "重标定",
        busy || !group?.personObjectId, () => {
          if (shapeCalibration?.partId === partId) cancelShapeCalibration();
          else startShapeCalibration(partId);
        });
      const paintButton = (id: string, text: string, role: string, disabled: boolean): void => {
        addButton(id, paintPart === role ? `退出${text}` : text, disabled, () => {
          shapePart = partId;
          if (compareKind === "item") {
            refreshCompareObserve();
            renderCompare();
          }
          paintPart = paintPart === role ? "" : role;
          shapeCalibration = null;
          shapeHint = paintPart
            ? `在画面涂抹${PART_LABELS[partId] ?? partId}${text}（Esc 取消）`
            : "";
          renderParams();
          deps.drawOverlay?.();
          if (shapeHint) deps.status(shapeHint);
        }, paintPart === role);
      };
      paintButton("pw-shape-support", "支撑", "shape-support",
        busy || !hasSource() || !group?.shapingEntryId);
      paintButton("pw-shape-protect", "画保护", "shape-protect",
        busy || !hasSource() || !group?.shapingEntryId);
      paintButton("pw-shape-unprotect", "擦保护", "shape-unprotect",
        busy || !hasSource() || !part.protect_object_id);
      paintButton("pw-shape-exclude", "画排除", "shape-exclude",
        busy || !hasSource() || !group?.shapingEntryId);
      paintButton("pw-shape-unexclude", "擦排除", "shape-unexclude",
        busy || !hasSource() || !part.exclude_object_id);
      addButton("pw-shape-toggle", part.enabled === false ? "启用" : "停用",
        busy || !group?.shapingEntryId, () => { void toggleShapePart(partId); });
      addButton("pw-shape-reset", "复位", busy || !group?.shapingEntryId, () => {
        void onShapeCommit(partId, 0, true);
      });
      row.appendChild(actions);
      box.appendChild(row);
    }
    return box;
  }

  function renderBlemishPanel(): any {
    const box = doc.createElement("div");
    box.className = "portrait-subpanel";
    const entry = currentEntry();
    const hasSkin = Boolean(entry?.skin_object_id);
    const detect = doc.createElement("button");
    detect.type = "button";
    detect.id = "pw-blemish-detect";
    detect.textContent = "检测瑕疵候选";
    detect.disabled = busy || !hasSkin;
    detect.title = hasSkin ? "在当前人的皮肤范围内查找候选" : "先采用皮肤范围";
    detect.addEventListener("click", () => { void detectBlemishes(); });
    box.appendChild(detect);
    const manual = doc.createElement("button");
    manual.type = "button";
    manual.id = "pw-blemish-manual";
    manual.textContent = blemishPick ? "取消手工取样" : "手工取样";
    manual.setAttribute("aria-pressed", String(blemishPick));
    manual.disabled = busy || !hasSkin || !hasSource();
    manual.title = "在画面点选祛瑕位置；采用前会核对全尺寸目标与供体足迹";
    manual.addEventListener("click", () => {
      blemishPick = !blemishPick;
      blemishSourcePick = null;
      if (!blemishPick) blemishManual = null;
      renderParams();
      deps.drawOverlay?.();
      if (blemishPick) deps.status("在画面点选祛瑕位置（Esc 取消）");
    });
    box.appendChild(manual);
    const status = doc.createElement("p");
    status.className = "tool-hint";
    status.textContent = blemishWire
      ? (blemishWire.candidates?.length
          ? `检出 ${blemishWire.candidates.length} 处；勾选后先核对全尺寸足迹再采用`
          : "未检出候选，可手工取样或到「修复」手动点修")
      : "候选只在当前人的有效皮肤内、保护外；采用前核对全尺寸目标与供体足迹。";
    box.appendChild(status);
    const list = doc.createElement("div");
    list.id = "pw-blemish-list";
    list.setAttribute("role", "listbox");
    for (const [index, item] of (blemishWire?.candidates ?? []).entries()) {
      const row = doc.createElement("label");
      const check = doc.createElement("input");
      check.type = "checkbox";
      const adoptedId = repairIdForCandidate(item);
      check.checked = adoptedId != null || blemishSelected.has(item.id);
      check.disabled = busy || !hasSkin;
      check.addEventListener("change", () => {
        void toggleCandidateRepair(item, check.checked);
      });
      row.appendChild(check);
      const text = doc.createElement("span");
      text.textContent = `#${index + 1} r${item.radius} · ${Number(item.score ?? 0).toFixed(2)}${adoptedId != null || blemishSelected.has(item.id) ? " · 已纳入" : ""}`;
      row.appendChild(text);
      list.appendChild(row);
    }
    box.appendChild(list);
    if (blemishManual) {
      const preview = blemishManual.preview;
      const previewBox = doc.createElement("div");
      previewBox.id = "pw-blemish-manual-preview";
      const info = doc.createElement("p");
      info.className = "tool-hint";
      const ta = preview?.target_anchor ?? [blemishManual.x, blemishManual.y];
      const sa = preview?.source_anchor ?? [0, 0];
      info.textContent = preview?.valid
        ? `手工取样：目标 (${Number(ta[0]).toFixed(1)}, ${Number(ta[1]).toFixed(1)}) · 来源 (${Number(sa[0]).toFixed(1)}, ${Number(sa[1]).toFixed(1)})`
        : `手工取样不可用：${preview?.reason === "target_outside" ? "目标越出本人有效皮肤/落在保护或邻人区" : "找不到可靠供体，可换区或改源"}`;
      previewBox.appendChild(info);
      const adopt = doc.createElement("button");
      adopt.type = "button";
      adopt.id = "pw-blemish-manual-adopt";
      adopt.textContent = "采用手工祛瑕";
      adopt.disabled = busy || !preview?.valid;
      adopt.addEventListener("click", () => { void adoptManualBlemish(); });
      previewBox.appendChild(adopt);
      const cancel = doc.createElement("button");
      cancel.type = "button";
      cancel.id = "pw-blemish-manual-cancel";
      cancel.textContent = "取消";
      cancel.addEventListener("click", () => {
        blemishManual = null;
        blemishPick = false;
        renderParams();
      });
      previewBox.appendChild(cancel);
      box.appendChild(previewBox);
    }
    const repairs = associatedBlemishRepairs();
    const repairsBox = doc.createElement("div");
    repairsBox.id = "pw-blemish-repairs";
    repairsBox.setAttribute("role", "listbox");
    for (const repair of repairs) {
      const row = doc.createElement("div");
      row.className = "tool-row";
      row.dataset.repairId = String(repair.id);
      row.dataset.active = String(activeRepairId === Number(repair.id));
      row.addEventListener("click", () => {
        activeRepairId = Number(repair.id);
        refreshCompareObserve();
        renderParams();
        renderCompare();
      });
      const label = doc.createElement("span");
      label.textContent = `#${repair.id} 点修${repair.enabled === false ? " · 已停用" : ""}${activeRepairId === Number(repair.id) ? " · 已选对照" : ""}${blemishSourcePick === Number(repair.id) ? " · 点选新源" : ""}`;
      row.appendChild(label);
      const resample = doc.createElement("button");
      resample.type = "button";
      resample.textContent = "换源";
      resample.dataset.blemishAction = "resample";
      resample.disabled = busy;
      resample.title = "自动在本人有效皮肤内重新寻找可靠供体";
      resample.addEventListener("click", () => { void resampleRepair(Number(repair.id)); });
      row.appendChild(resample);
      const pick = doc.createElement("button");
      pick.type = "button";
      pick.textContent = "点选新源";
      pick.dataset.blemishAction = "pick-source";
      pick.setAttribute("aria-pressed", String(blemishSourcePick === Number(repair.id)));
      pick.disabled = busy;
      pick.addEventListener("click", () => {
        blemishSourcePick = blemishSourcePick === Number(repair.id) ? null : Number(repair.id);
        blemishPick = false;
        renderParams();
        deps.drawOverlay?.();
        if (blemishSourcePick != null) deps.status(`在画面点选祛瑕 #${repair.id} 的新来源（Esc 取消）`);
      });
      row.appendChild(pick);
      const toggle = doc.createElement("button");
      toggle.type = "button";
      toggle.textContent = repair.enabled === false ? "启用" : "停用";
      toggle.dataset.blemishAction = "toggle";
      toggle.disabled = busy;
      toggle.addEventListener("click", () => {
        void toggleRepairEnabled(Number(repair.id), repair.enabled === false);
      });
      row.appendChild(toggle);
      const remove = doc.createElement("button");
      remove.type = "button";
      remove.textContent = "删除";
      remove.dataset.blemishAction = "remove";
      remove.disabled = busy;
      remove.addEventListener("click", () => { void removeRepair(Number(repair.id)); });
      row.appendChild(remove);
      repairsBox.appendChild(row);
    }
    box.appendChild(repairsBox);
    return box;
  }

  function renderCompare(): void {
    const observe = deps.readObserve?.() ?? "";
    const single = currentCompareObserve("item");
    const person = currentCompareObserve("person");
    const active = Boolean(observe && observe !== "before" && observe !== "after");
    const set = (button: any, on: boolean): void => {
      if (!button) return;
      button.dataset.active = on ? "1" : "0";
      button.setAttribute("aria-pressed", String(on));
    };
    set(el.compareItem, active && Boolean(single) && observe === single && compareKind === "item");
    set(el.comparePerson, active && Boolean(person) && observe === person && compareKind === "person");
    set(el.compareAll, Boolean(context().compare));
  }

  function syncContextBar(): void {
    const group = currentGroup();
    const selectedCount = selectionCount(selection);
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

  function portraitPatch(segment: any): any[] {
    return [{ kind: "portrait", segmentJson: JSON.stringify(segment) }];
  }

  function refinePatch(segment: any): any[] {
    return [{ kind: "refine", segmentJson: JSON.stringify(segment) }];
  }

  function newPortraitDraft(allowEmpty = false): PortraitDraftSession {
    return {
      mutations: [],
      segment: null,
      allowEmpty,
      open: false,
      sealed: false,
      cancelled: false,
      flushing: false,
      flushPromise: Promise.resolve(),
      finishPromise: null,
    };
  }

  async function flushPortraitDrafts(session: PortraitDraftSession): Promise<void> {
    if (session.flushing) return;
    session.flushing = true;
    try {
      while (session.mutations.length) {
        if (session.cancelled) return;
        const act = activation();
        if (!session.open) {
          // ensure 会等待前一结算完成；此后取到的确认文档才是下一笔的有效基线。
          try {
            await deps.ensureGesture?.();
          } catch (error: any) {
            if (!session.cancelled
              && !String(error?.message || error).includes("gesture.cancelled")
              && act === activation()) {
              deps.fail(error?.message || String(error));
            }
            if (!session.cancelled) session.mutations = [];
            return;
          }
          if (session.cancelled) return;
          if (act !== activation()) {
            session.mutations = [];
            return;
          }
          session.segment = clone(context().portraitSegment ?? null);
          session.open = true;
        }
        const mutators = session.mutations.splice(0);
        const base = session.segment ?? context().portraitSegment ?? null;
        const next = base ? clone(base) : (session.allowEmpty ? { version: 1, entries: [] } : null);
        if (!next) {
          session.mutations = [];
          deps.fail("当前人物缺少精修条目");
          return;
        }
        for (const mutate of mutators) mutate(next);
        session.segment = next;
        try {
          await deps.applyPatches?.(portraitPatch(next));
        } catch (error: any) {
          if (!session.cancelled) {
            session.mutations = [];
            if (act === activation()) deps.fail(error?.message || String(error));
          }
          return;
        }
        if (session.cancelled) return;
        if (act !== activation()) return;
        deps.requestPreview();
      }
    } finally {
      session.flushing = false;
    }
  }

  function queuePortraitDraft(mutate: (segment: any) => void, allowEmpty = false): void {
    if (!portraitDraft || portraitDraft.sealed) portraitDraft = newPortraitDraft(allowEmpty);
    const session = portraitDraft;
    if (allowEmpty) session.allowEmpty = true;
    session.mutations.push(mutate);
    if (!session.flushing) session.flushPromise = flushPortraitDrafts(session);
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
    selectParamPath(item.path);
    const entryId = selection.primary;
    if (!entryId) return;
    queuePortraitDraft((segment) => {
      const entry = segment?.entries?.find((item: PortraitEntryLike) => item.entry_id === entryId);
      if (entry) setPath(entry, item.path, value);
    });
  }

  async function onSliderCommit(key: string, value: number, reset = false): Promise<void> {
    if (key.startsWith("portrait.facial.") || key.startsWith("portrait.makeup.")) {
      await onFeatureCommit(key, value, reset);
      return;
    }
    const item = findSpec(key);
    if (!item) return;
    selectParamPath(item.path);
    if (reset) {
      if (portraitDraft && !portraitDraft.sealed) await cancelGesture();
      const next = draftSegment((entry) => setPath(entry, item.path, 0));
      if (next) await commitPortrait(next, "已复位该项");
      return;
    }
    const session = portraitDraft;
    if (session && !session.sealed) {
      await finishGesture();
      return;
    }
    const next = draftSegment((entry) => setPath(entry, item.path, value));
    if (next) await commitPortrait(next, "人像参数已更新");
  }

  async function finishGesture(note?: string): Promise<void> {
    const session = portraitDraft;
    if (!session) return;
    if (session.finishPromise) return session.finishPromise;
    if (session.sealed) return;
    session.sealed = true;
    const act = activation();
    const run = (async () => {
      try {
        while (session.flushing) await session.flushPromise;
        if (session.cancelled || !session.open) return;
        const result = deps.finishGesture ? await deps.finishGesture() : null;
        if (act !== activation()) return;
        if (result && (result.status === "rejected" || result.status === "unsettled" || result.status === "unknown")) {
          deps.fail(result.reason || `gesture.${result.status}`);
          return;
        }
        if (result && result.revision != null) deps.applyRevision?.(result, act);
        deps.status(note ?? "人像参数已更新");
        deps.clearError?.();
        deps.refreshStatus?.();
        deps.requestPreview();
        // 若已开始下一笔（新会话），不重建控件，避免打断新手势的拖动。
        if (!portraitDraft || portraitDraft === session) syncFromDocument();
      } catch (error: any) {
        if (act === activation()) deps.fail(error?.message || String(error));
      } finally {
        if (portraitDraft === session) portraitDraft = null;
      }
    })();
    session.finishPromise = run;
    return run;
  }

  async function cancelGesture(): Promise<void> {
    const p = portraitDraft;
    const s = shapeDraft;
    const pCancellable = Boolean(p && !p.sealed);
    const sCancellable = Boolean(s && !s.sealed);
    if (!pCancellable && !sCancellable) return;
    if (p && pCancellable) {
      p.cancelled = true;
      p.mutations = [];
      if (portraitDraft === p) portraitDraft = null;
    }
    if (s && sCancellable) {
      s.cancelled = true;
      s.pending = null;
      if (shapeDraft === s) shapeDraft = null;
    }
    try {
      await deps.cancelGesture?.();
    } catch {
      // 切图/提交后令牌可能已失效
    }
    deps.requestPreview();
  }

  /** 一次性命令（复位/标定/补画/采用）前：等封存确认落定并取消未确认草稿。 */
  async function settleBeforeOneShot(): Promise<void> {
    if (portraitDraft && !portraitDraft.sealed) {
      portraitDraft.cancelled = true;
      portraitDraft.mutations = [];
      portraitDraft = null;
    }
    if (shapeDraft && !shapeDraft.sealed) {
      shapeDraft.cancelled = true;
      shapeDraft.pending = null;
      shapeDraft = null;
    }
    if (deps.awaitSettleDecision) await deps.awaitSettleDecision();
    else if (deps.cancelGesture) await deps.cancelGesture().catch(() => {});
  }

  async function commitPortrait(segment: any, note: string): Promise<void> {
    if (busy) return;
    busy = true;
    let act: number | undefined;
    try {
      await settleBeforeOneShot();
      act = activation();
      if (act == null) return;
      let out: any = null;
      let finalNote = note;
      const entryId = selection.primary;
      if (category === "makeup" && (makeupPart === "lipstick" || makeupPart === "blush") && entryId) {
        // 旧唇色/腮红槽重叠：确认后旧项归零与采用新项合成一步（可整步撤销）。
        const conflict = await deps
          .invoke("prod_feature_makeup_conflict", { req: { entryId, label: makeupPart } })
          .catch(() => null);
        if (conflict?.conflict) {
          const partName = makeupPart === "lipstick" ? "旧唇色" : "旧腮红";
          const confirmFn = (doc as any).defaultView?.confirm;
          const agreed = confirmFn
            ? confirmFn(`${partName}与新部位重叠，采用新项会把${partName}归零（可整步撤销）。继续？`)
            : true;
          if (!agreed) {
            deps.status("已取消；旧妆容保持不变");
            return;
          }
          out = await deps.invoke("prod_feature_adopt_makeup", {
            req: { label: makeupPart, segment, activation: act },
          });
          finalNote = `已采用新妆容并将${partName}归零（可撤销）`;
        }
      }
      if (!out) out = await deps.invoke("prod_portrait_apply", { req: { segment, activation: act } });
      if (deps.applyRevision(out, act) === false) return;
      note = finalNote;
      if (selection.primary) firstRangeAdopted.delete(selection.primary);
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

  function featureTargetIn(
    entry: PortraitEntryLike,
    cat: PortraitCategory,
    part: string,
    mpart: string,
  ): any {
    if (!entry.features) entry.features = defaultFeatures();
    const features: any = entry.features;
    if (cat === "facial") {
      if (!features.facial) features.facial = {};
      const key = part;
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
    if (cat === "hair") {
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
    if (cat === "makeup") {
      if (!features.cosmetic) features.cosmetic = {};
      const key = mpart;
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

  function featureTarget(entry: PortraitEntryLike): any {
    return featureTargetIn(entry, category, featurePart, makeupPart);
  }

  function onFeatureInput(key: string, value: number): void {
    selectParamPath(featurePathFromKey(key));
    const item = currentFeatureEntry();
    if (!item || !item.range_object_id || item.enabled === false) return;
    const entryId = selection.primary;
    if (!entryId) return;
    const field = key.split(".").pop() ?? "";
    const cat = category;
    const part = featurePart;
    const mpart = makeupPart;
    queuePortraitDraft((segment) => {
      const entry = segment?.entries?.find((item: PortraitEntryLike) => item.entry_id === entryId);
      if (!entry) return;
      const target = featureTargetIn(entry, cat, part, mpart);
      if (!target) return;
      if (!target.params) target.params = {};
      target.params[field] = value;
    });
  }

  async function onFeatureCommit(key: string, value: number, reset = false): Promise<void> {
    selectParamPath(featurePathFromKey(key));
    const field = key.split(".").pop() ?? "";
    if (!reset) {
      const item = currentFeatureEntry();
      if (!item || !item.range_object_id || item.enabled === false) {
        setStatus("该部位缺少范围或已停用；先确认范围并启用后再调参数");
        return;
      }
    }
    if (reset) {
      if (portraitDraft && !portraitDraft.sealed) await cancelGesture();
      const next = draftFeatures((entry) => {
        const target = featureTarget(entry);
        if (!target) return;
        if (!target.params) target.params = {};
        target.params[field] = 0;
      });
      if (next) await commitPortrait(next, "已复位该项");
      return;
    }
    const session = portraitDraft;
    if (session && !session.sealed) {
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

  // ---------- V4-17/10：脸形/身形候选、标定、作用区与保护 ----------

  function bindShapeInput(input: any, partId: string): () => void {
    const commitValue = (): void => { void onShapeCommit(partId, Number(input?.value ?? 0)); };
    input?.addEventListener?.("change", commitValue);
    return () => input?.removeEventListener?.("change", commitValue);
  }

  function newShapeDraft(): ShapeDraftSession {
    return {
      pending: null,
      open: false,
      sealed: false,
      cancelled: false,
      flushing: false,
      flushPromise: Promise.resolve(),
      finishPromise: null,
      lastValue: null,
    };
  }

  function queueShapeAdjust(partId: string, adjust: Record<string, number>): ShapeDraftSession {
    if (!shapeDraft || shapeDraft.sealed) shapeDraft = newShapeDraft();
    const session = shapeDraft;
    session.pending = {
      partId,
      adjust: { ...(session.pending?.partId === partId ? session.pending.adjust : {}), ...adjust },
    };
    if (!session.flushing) session.flushPromise = flushShapeAdjusts(session);
    return session;
  }

  /** 部位参数输入：只保留最新待核对值；预检通过后送入统一手势草稿，失败保留原值。 */
  async function flushShapeAdjusts(session: ShapeDraftSession): Promise<void> {
    if (session.flushing) return;
    session.flushing = true;
    try {
      while (session.pending) {
        if (session.cancelled) return;
        const act = activation();
        if (!session.open) {
          try {
            await deps.ensureGesture?.();
          } catch (error: any) {
            if (!session.cancelled
              && !String(error?.message || error).includes("gesture.cancelled")
              && act === activation()) {
              deps.fail(error?.message || String(error));
            }
            if (!session.cancelled) session.pending = null;
            return;
          }
          if (session.cancelled) return;
          if (act !== activation()) {
            session.pending = null;
            return;
          }
          session.open = true;
        }
        const group = currentGroup();
        if (!group?.shapingEntryId) {
          session.pending = null;
          return;
        }
        const { partId, adjust } = session.pending;
        session.pending = null;
        let preview: any;
        try {
          preview = await deps.invoke("prod_shaping_adjust_preview", {
            req: { entryId: group.shapingEntryId, partId, ...adjust, activation: act },
          });
        } catch (error: any) {
          if (!session.cancelled && act === activation()) {
            shapeHint = error?.message || String(error);
            deps.fail(shapeHint);
          }
          continue;
        }
        if (session.cancelled) return;
        if (act !== activation()) return;
        const action = preview?.action ?? preview;
        if (!action || action.ok === false || !preview?.segment) {
          shapeHint = String(action?.hint ?? "参数未通过；已保留原值");
          deps.fail(shapeHint);
          renderParams();
          continue;
        }
        try {
          await deps.applyPatches?.(refinePatch(preview.segment));
        } catch (error: any) {
          session.pending = null;
          if (!session.cancelled) {
            session.open = false;
            await deps.cancelGesture?.().catch(() => {});
            if (act === activation()) {
              shapeHint = error?.message || String(error);
              deps.fail(shapeHint);
            }
          }
          return;
        }
        if (session.cancelled) return;
        if (act !== activation()) return;
        shapeHint = String(action.hint ?? "已核对部位参数");
        deps.requestPreview();
      }
    } finally {
      session.flushing = false;
    }
  }

  async function finishShapeGesture(note?: string): Promise<void> {
    const session = shapeDraft;
    if (!session) return;
    if (session.finishPromise) return session.finishPromise;
    if (session.sealed) return;
    session.sealed = true;
    const act = activation();
    const run = (async () => {
      try {
        while (session.flushing) await session.flushPromise;
        if (session.cancelled || !session.open) return;
        const result = deps.finishGesture ? await deps.finishGesture() : null;
        if (act !== activation()) return;
        if (result && (result.status === "rejected" || result.status === "unsettled" || result.status === "unknown")) {
          shapeHint = result.reason || "部位参数未确认";
          deps.fail(shapeHint);
          renderParams();
          return;
        }
        if (result && result.revision != null) deps.applyRevision?.(result, act);
        if (result?.status === "confirmed") shapeHint = "已更新部位参数";
        if (!shapeHint) shapeHint = note ?? "已更新部位参数";
        deps.status(shapeHint);
        deps.clearError?.();
        deps.refreshStatus?.();
        deps.requestPreview();
        if (!shapeDraft || shapeDraft === session) {
          syncFromDocument();
          deps.refreshCoverageOverlay?.();
        }
      } catch (error: any) {
        if (act === activation()) {
          shapeHint = error?.message || String(error);
          deps.fail(shapeHint);
        }
      } finally {
        if (shapeDraft === session) shapeDraft = null;
      }
    })();
    session.finishPromise = run;
    return run;
  }

  function onShapeInput(partId: string, value: number): void {
    if (partId && shapePart !== partId) {
      shapePart = partId;
      if (compareKind === "item") {
        refreshCompareObserve();
        renderCompare();
      }
    }
    const session = queueShapeAdjust(partId, { amount: value });
    session.lastValue = { partId, value };
  }

  async function onShapeCommit(partId: string, value: number, reset = false): Promise<void> {
    if (partId && shapePart !== partId) {
      shapePart = partId;
      if (compareKind === "item") {
        refreshCompareObserve();
        renderCompare();
      }
    }
    if (reset) {
      const group = currentGroup();
      if (!group?.shapingEntryId || busy) return;
      busy = true;
      let act: number | undefined;
      try {
        await settleBeforeOneShot();
        act = activation();
        if (act == null) return;
        const out = await deps.invoke("prod_refine_reset_part", {
          req: { entryId: group.shapingEntryId, partId, activation: act },
        });
        if (act !== activation()) return;
        if (out?.document && deps.applyRevision(out, act) === false) return;
        shapeHint = "已复位该部位（保留标定与保护）";
        deps.status(shapeHint);
        deps.clearError?.();
        deps.refreshStatus?.();
        deps.requestPreview();
        syncFromDocument();
      } catch (error: any) {
        if (act === activation()) {
          shapeHint = error?.message || String(error);
          deps.fail(shapeHint);
        }
      } finally {
        busy = false;
        renderParams();
      }
      return;
    }
    const session = shapeDraft;
    if (session && !session.sealed) {
      if (session.lastValue?.partId !== partId || session.lastValue.value !== value) {
        const next = queueShapeAdjust(partId, { amount: value });
        next.lastValue = { partId, value };
      }
      await finishShapeGesture();
      return;
    }
    await commitShapeAdjust(partId, { amount: value });
  }

  async function suggestShapeCandidates(): Promise<void> {
    const group = currentGroup();
    const act = activation();
    if (!group?.personObjectId || act == null || busy) return;
    const entryId = group.shapingEntryId || group.portraitEntryId || "";
    if (!entryId) {
      setStatus("先采用当前人物范围或选择人物");
      return;
    }
    try {
      const wire = await deps.invoke("prod_refine_suggest", { entryId });
      const ctx = context();
      if (act !== activation() || currentGroup()?.personObjectId !== group.personObjectId) return;
      if (wire?.personObjectId !== group.personObjectId) return;
      if (Number(wire?.revision) !== Number(ctx.revision) || Number(wire?.activation) !== Number(act)) return;
      shapeSuggestFor = group.personObjectId;
      shapeCandidates = wire.candidates ?? [];
      renderParams();
      deps.status(shapeCandidates.some((item: any) => Number(item.reliability ?? 0) >= 0.6)
        ? "候选已就绪：可靠项可直接采用，其余需手工标定"
        : "没有可靠候选；可用手工标定补足待设部位");
    } catch (error: any) {
      if (act === activation()) deps.fail(error?.message || String(error));
    }
  }

  async function adoptShapeCandidate(candidate: any): Promise<void> {
    const group = currentGroup();
    if (!group?.personObjectId || busy) return;
    if (!(Number(candidate?.reliability ?? 0) >= 0.6) || candidate?.reason) {
      startShapeCalibration(candidate.label);
      return;
    }
    const x0 = Number(candidate.x0);
    const x1 = Number(candidate.x1);
    const y0 = Number(candidate.y0);
    const y1 = Number(candidate.y1);
    const cy = (y0 + y1) / 2;
    await commitShapeCalibrate(candidate.label, { x: x0, y: cy }, { x: x1, y: cy });
  }

  function startShapeCalibration(partId: string): void {
    if (busy || !hasSource()) return;
    const group = currentGroup();
    if (!group?.personObjectId) {
      setStatus("先选择或采用当前人物");
      return;
    }
    if (paintPart) paintPart = "";
    const existing = currentShapePart(partId);
    shapeCalibration = {
      partId,
      start: null,
      previous: existing ? clone(existing) : null,
    };
    shapePart = partId;
    shapeCalibrateDiff = null;
    shapeHint = shapeFixedEndKind(String(existing?.kind ?? partId))
      ? `请点选${PART_LABELS[partId] ?? partId}的固定端（位移为 0 的起点）；Esc 取消并保留原标定`
      : `请点选${PART_LABELS[partId] ?? partId}的起点；Esc 取消并保留原标定`;
    renderParams();
    deps.drawOverlay?.();
    deps.status(shapeHint);
  }

  function cancelShapeCalibration(): void {
    if (!shapeCalibration) return;
    shapeCalibration = null;
    shapeHint = "已取消重标定；原标定、位移量与保护保持不变";
    renderParams();
    deps.drawOverlay?.();
    deps.status(shapeHint);
  }

  function shapeCalibrationActive(): boolean {
    return visible && Boolean(shapeCalibration);
  }

  async function pickShapeCalibrationAt(source: { x: number; y: number }): Promise<void> {
    const cal = shapeCalibration;
    if (!cal || !visible) return;
    const x = Number(source?.x ?? NaN);
    const y = Number(source?.y ?? NaN);
    if (!Number.isFinite(x) || !Number.isFinite(y)) return;
    if (!cal.start) {
      cal.start = { x, y };
      const existing = currentShapePart(cal.partId);
      shapeHint = `起点 (${x.toFixed(1)}, ${y.toFixed(1)}) 已设置；请点选${shapeFixedEndKind(String(existing?.kind ?? cal.partId)) ? "移动端（固定端保持不动）" : "终点"}；Esc 取消并保留原标定`;
      renderParams();
      deps.status(shapeHint);
      deps.drawOverlay?.();
      return;
    }
    const start = cal.start;
    shapeCalibration = null;
    await commitShapeCalibrate(cal.partId, start, { x, y });
    deps.drawOverlay?.();
  }

  async function commitShapeCalibrate(
    partId: string,
    start: { x: number; y: number },
    end: { x: number; y: number },
  ): Promise<void> {
    const initial = currentGroup();
    if (!initial?.personObjectId || busy) return;
    busy = true;
    let act: number | undefined;
    try {
      await settleBeforeOneShot();
      act = activation();
      if (act == null) return;
      const group = currentGroup();
      if (!group?.personObjectId) return;
      const out = await deps.invoke("prod_shaping_calibrate", {
        req: {
          entryId: group.shapingEntryId ?? "",
          personObjectId: group.personObjectId,
          partId,
          start: [start.x, start.y],
          end: [end.x, end.y],
          activation: act,
        },
      });
      if (act !== activation()) return;
      if (out?.ok === false) {
        shapeHint = String(out?.hint ?? "标定未通过；已保留此前编辑");
        deps.fail(shapeHint);
        renderParams();
        return;
      }
      if (out?.document && deps.applyRevision(out, act) === false) return;
      shapePart = partId;
      shapeCalibrateDiff = out?.previous ? { partId, previous: out.previous } : null;
      shapeHint = String(out?.hint ?? "已标定");
      shapeCandidates = [];
      shapeSuggestFor = "";
      deps.status(shapeHint);
      deps.clearError?.();
      deps.refreshStatus?.();
      deps.requestPreview();
      syncFromDocument();
      deps.refreshCoverageOverlay?.();
    } catch (error: any) {
      if (act === activation()) {
        shapeHint = error?.message || String(error);
        deps.fail(shapeHint);
      }
    } finally {
      busy = false;
      renderParams();
    }
  }

  /** 离散调整（恢复/边界/数值输入/复位）：先预检再走统一手势一次确认。 */
  async function commitShapeAdjust(
    partId: string,
    adjust: Record<string, number>,
  ): Promise<void> {
    const initial = currentGroup();
    if (!initial?.shapingEntryId || busy) {
      if (!initial?.shapingEntryId) setStatus("先标定该部位");
      return;
    }
    busy = true;
    let act: number | undefined;
    try {
      await settleBeforeOneShot();
      act = activation();
      if (act == null) return;
      const group = currentGroup();
      if (!group?.shapingEntryId) {
        setStatus("先标定该部位");
        return;
      }
      const preview = await deps.invoke("prod_shaping_adjust_preview", {
        req: { entryId: group.shapingEntryId, partId, ...adjust, activation: act },
      });
      if (act !== activation()) return;
      const action = preview?.action ?? preview;
      if (!action || action.ok === false || !preview?.segment) {
        shapeHint = String(action?.hint ?? "参数未通过；已保留原值");
        deps.fail(shapeHint);
        renderParams();
        return;
      }
      if (deps.applyPatches) {
        const result = await deps.applyPatches(refinePatch(preview.segment), { commit: true });
        if (act !== activation()) return;
        if (result && (result.status === "rejected" || result.status === "unsettled" || result.status === "unknown")) {
          shapeHint = result.reason || "部位参数未确认";
          deps.fail(shapeHint);
          renderParams();
          return;
        }
        if (result?.revision != null) deps.applyRevision?.(result, act);
      } else {
        const out = await deps.invoke("prod_shaping_adjust", {
          req: { entryId: group.shapingEntryId, partId, ...adjust, activation: act },
        });
        if (act !== activation()) return;
        if (out?.ok === false) {
          shapeHint = String(out?.hint ?? "参数未通过；已保留原值");
          deps.fail(shapeHint);
          renderParams();
          return;
        }
        if (out?.document && deps.applyRevision(out, act) === false) return;
      }
      shapeHint = String(action.hint ?? "已更新部位参数");
      deps.status(shapeHint);
      deps.clearError?.();
      deps.refreshStatus?.();
      deps.requestPreview();
      syncFromDocument();
      deps.refreshCoverageOverlay?.();
    } catch (error: any) {
      if (act === activation()) {
        shapeHint = error?.message || String(error);
        deps.fail(shapeHint);
      }
    } finally {
      busy = false;
      renderParams();
    }
  }

  async function toggleShapePart(partId: string): Promise<void> {
    const initial = currentGroup();
    const initialPart = currentShapePart(partId);
    if (!initial?.shapingEntryId || !initialPart || busy) return;
    busy = true;
    let act: number | undefined;
    try {
      await settleBeforeOneShot();
      act = activation();
      if (act == null) return;
      const group = currentGroup();
      const part = currentShapePart(partId);
      if (!group?.shapingEntryId || !part) return;
      const out = await deps.invoke("prod_refine_set_part", {
        req: { entryId: group.shapingEntryId, partId, enabled: part.enabled === false, activation: act },
      });
      if (act !== activation()) return;
      if (out?.document && deps.applyRevision(out, act) === false) return;
      shapeHint = part.enabled === false
        ? "已启用该部位"
        : "已停用该部位（参数与标定保留）";
      deps.status(shapeHint);
      deps.clearError?.();
      deps.refreshStatus?.();
      deps.requestPreview();
      syncFromDocument();
    } catch (error: any) {
      if (act === activation()) {
        shapeHint = error?.message || String(error);
        deps.fail(shapeHint);
      }
    } finally {
      busy = false;
      renderParams();
    }
  }

  async function commitShapePaint(stroke: any): Promise<void> {
    const initial = currentGroup();
    if (!initial?.shapingEntryId || !shapePart || busy) return;
    const mode = paintPart === "shape-support"
      ? "support"
      : paintPart === "shape-protect" || paintPart === "shape-unprotect"
        ? "protect"
        : "exclude";
    const erase = paintPart === "shape-unprotect" || paintPart === "shape-unexclude";
    busy = true;
    let act: number | undefined;
    try {
      await settleBeforeOneShot();
      act = activation();
      if (act == null) return;
      const group = currentGroup();
      if (!group?.shapingEntryId || !shapePart) return;
      const out = await deps.invoke("prod_shaping_paint", {
        req: {
          entryId: group.shapingEntryId,
          partId: shapePart,
          mode,
          strokes: [{ ...stroke, erase }],
          activation: act,
        },
      });
      if (act !== activation()) return;
      if (out?.ok === false) {
        shapeHint = String(out?.hint ?? "笔迹未生效；已保留原编辑");
        deps.fail(shapeHint);
        renderParams();
        return;
      }
      if (out?.document && deps.applyRevision(out, act) === false) return;
      shapeHint = String(out?.hint ?? "已更新");
      deps.status(shapeHint);
      deps.clearError?.();
      deps.refreshStatus?.();
      deps.requestPreview();
      syncFromDocument();
      deps.refreshCoverageOverlay?.();
    } catch (error: any) {
      if (act === activation()) {
        shapeHint = error?.message || String(error);
        deps.fail(shapeHint);
      }
    } finally {
      busy = false;
      renderParams();
    }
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
    const requestId = candidate.requestId;
    const revision = candidate.revision;
    busy = true;
    let act: number | undefined;
    try {
      await settleBeforeOneShot();
      act = activation();
      if (act == null) return;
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
      if (entryId) {
        selection = selectSingle(selection, entryId);
        firstRangeAdopted.add(entryId);
      }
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
      case "faceShape":
      case "bodyShape":
        return shapePart;
      default:
        return "skin";
    }
  }

  function toggleShapeOverlay(kind?: string): void {
    if (kind) shapeOverlayKind = kind;
    const target = shapeOverlayTarget();
    if (!target) {
      setStatus("先标定并选择脸形/身形部位");
      return;
    }
    if (!coverageVisible) {
      coverageVisible = true;
      deps.setCoverageOverlay?.(target);
    } else {
      coverageVisible = false;
      deps.setCoverageOverlay?.(null);
    }
    renderRange();
    renderParams();
  }

  function toggleCoverageView(): void {
    if (category === "faceShape" || category === "bodyShape") {
      toggleShapeOverlay();
      return;
    }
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
    if (paintPart.startsWith("shape-")) {
      await commitShapePaint(stroke);
      return;
    }
    if (paintPart === "feature-range" || paintPart === "feature-protect" || paintPart === "feature-unprotect") {
      const label = currentFeatureLabel();
      if (label) {
        const protection = paintPart !== "feature-range";
        const strokeToSend = { ...stroke, erase: paintPart === "feature-unprotect" };
        await commitFeatureRange(label, protection, [strokeToSend]);
      }
      return;
    }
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
    blemishPick = false;
    blemishManual = null;
    blemishSourcePick = null;
  }

  function associatedBlemishRepairs(): any[] {
    const entry = currentEntry();
    const ids: number[] = Array.isArray(entry?.blemish_repair_ids)
      ? entry!.blemish_repair_ids!.map(Number)
      : [];
    if (!ids.length) return [];
    const ctx = context();
    const seg = ctx.doc?.sampled_repairs ?? ctx.document?.sampled_repairs ?? null;
    const items: any[] = seg?.items ?? [];
    return ids
      .map((id) => items.find((item: any) => item?.entry === "sampled" && Number(item?.id) === id))
      .filter(Boolean);
  }

  function repairIdForCandidate(candidate: any): number | null {
    const hit = associatedBlemishRepairs().find((item) =>
      item?.target_anchor
      && Math.abs(Number(item.target_anchor.x) - Number(candidate.x)) < 0.75
      && Math.abs(Number(item.target_anchor.y) - Number(candidate.y)) < 0.75);
    return hit ? Number(hit.id) : null;
  }

  async function refreshAfterBlemish(out: any, act: number | undefined): Promise<void> {
    if (act !== activation()) return;
    if (out?.document) deps.applyRevision(out, act);
    deps.clearError?.();
    deps.refreshStatus?.();
    deps.requestPreview();
    syncFromDocument();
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
      deps.status("瑕疵候选已就绪，逐处勾选并核对全尺寸足迹后采用");
    } catch (error: any) {
      if (act === activation()) deps.fail(error?.message || String(error));
    }
  }

  async function toggleCandidateRepair(candidate: any, checked: boolean): Promise<void> {
    const entryId = currentGroup()?.portraitEntryId;
    if (!entryId || busy) return;
    const act = activation();
    busy = true;
    try {
      if (checked) {
        const preview = await deps.invoke("prod_blemish_repair_preview", {
          req: { entryId, x: candidate.x, y: candidate.y, radius: candidate.radius, activation: act },
        });
        if (act !== activation()) return;
        if (!preview?.valid) {
          deps.fail(
            preview?.reason === "target_outside"
              ? "候选足迹越出本人有效皮肤或落在保护/邻人区，已拒绝采用；可缩小范围或改源。"
              : "找不到可靠供体，已拒绝采用；可改源或取消。",
          );
          renderParams();
          return;
        }
        const out = await deps.invoke("prod_blemish_repair_adopt", {
          req: { entryId, x: candidate.x, y: candidate.y, radius: candidate.radius, activation: act },
        });
        if (act !== activation()) return;
        blemishSelected.add(candidate.id);
        if (out?.repairId != null) activeRepairId = Number(out.repairId);
        await refreshAfterBlemish(out, act);
        deps.status(`已采用一处祛瑕 #${out?.repairId ?? ""}`);
      } else {
        const repairId = repairIdForCandidate(candidate);
        if (repairId != null) {
          const out = await deps.invoke("prod_blemish_repair_remove", {
            req: { entryId, repairId, activation: act },
          });
          if (act !== activation()) return;
          await refreshAfterBlemish(out, act);
        }
        blemishSelected.delete(candidate.id);
        renderParams();
      }
    } catch (error: any) {
      if (act === activation()) {
        blemishSelected.delete(candidate.id);
        deps.fail(error?.message || String(error));
        renderParams();
      }
    } finally {
      busy = false;
    }
  }

  async function adoptManualBlemish(): Promise<void> {
    const entryId = currentGroup()?.portraitEntryId;
    const manual = blemishManual;
    if (!entryId || !manual || busy) return;
    const act = activation();
    busy = true;
    try {
      const out = await deps.invoke("prod_blemish_repair_adopt", {
        req: { entryId, x: manual.x, y: manual.y, radius: manual.radius, activation: act },
      });
      if (act !== activation()) return;
      blemishManual = null;
      if (out?.repairId != null) activeRepairId = Number(out.repairId);
      await refreshAfterBlemish(out, act);
      deps.status(`已采用手工祛瑕 #${out?.repairId ?? ""}`);
    } catch (error: any) {
      if (act === activation()) deps.fail(error?.message || String(error));
    } finally {
      busy = false;
      renderParams();
    }
  }

  async function resampleRepair(repairId: number, sourceAnchor?: [number, number]): Promise<void> {
    const entryId = currentGroup()?.portraitEntryId;
    if (!entryId || busy) return;
    const act = activation();
    busy = true;
    try {
      const out = await deps.invoke("prod_blemish_repair_resample", {
        req: { entryId, repairId, sourceAnchor: sourceAnchor ?? null, activation: act },
      });
      if (act !== activation()) return;
      blemishSourcePick = null;
      await refreshAfterBlemish(out, act);
      deps.status(`已换源祛瑕 #${repairId}`);
    } catch (error: any) {
      if (act === activation()) deps.fail(error?.message || String(error));
    } finally {
      busy = false;
      renderParams();
    }
  }

  async function toggleRepairEnabled(repairId: number, enabled: boolean): Promise<void> {
    const entryId = currentGroup()?.portraitEntryId;
    if (!entryId || busy) return;
    const act = activation();
    busy = true;
    try {
      const out = await deps.invoke("prod_blemish_repair_enabled", {
        req: { entryId, repairId, enabled, activation: act },
      });
      if (act !== activation()) return;
      await refreshAfterBlemish(out, act);
      deps.status(enabled ? `已启用祛瑕 #${repairId}` : `已停用祛瑕 #${repairId}`);
    } catch (error: any) {
      if (act === activation()) deps.fail(error?.message || String(error));
    } finally {
      busy = false;
      renderParams();
    }
  }

  async function removeRepair(repairId: number): Promise<void> {
    const entryId = currentGroup()?.portraitEntryId;
    if (!entryId || busy) return;
    const act = activation();
    busy = true;
    try {
      const out = await deps.invoke("prod_blemish_repair_remove", {
        req: { entryId, repairId, activation: act },
      });
      if (act !== activation()) return;
      blemishSelected.clear();
      await refreshAfterBlemish(out, act);
      deps.status(`已删除祛瑕 #${repairId}`);
    } catch (error: any) {
      if (act === activation()) deps.fail(error?.message || String(error));
    } finally {
      busy = false;
      renderParams();
    }
  }

  function blemishPickActive(): boolean {
    return visible && blemishPick;
  }

  async function pickBlemishAt(source: { x: number; y: number }): Promise<void> {
    const entryId = currentGroup()?.portraitEntryId;
    if (!entryId || !visible) return;
    const act = activation();
    const x = Number(source?.x ?? NaN);
    const y = Number(source?.y ?? NaN);
    if (!Number.isFinite(x) || !Number.isFinite(y)) return;
    try {
      const preview = await deps.invoke("prod_blemish_repair_preview", {
        req: { entryId, x, y, radius: 6, activation: act },
      });
      if (act !== activation()) return;
      blemishManual = { x, y, radius: 6, preview };
      blemishPick = false;
      renderParams();
      if (preview?.valid) {
        const ta = preview.target_anchor ?? [x, y];
        const sa = preview.source_anchor ?? [0, 0];
        deps.status(`手工取样就绪：目标 (${Number(ta[0]).toFixed(1)}, ${Number(ta[1]).toFixed(1)})，来源 (${Number(sa[0]).toFixed(1)}, ${Number(sa[1]).toFixed(1)})`);
      } else {
        deps.status("手工取样位置无效或供体越界；可换一处或调整范围");
      }
    } catch (error: any) {
      if (act === activation()) deps.fail(error?.message || String(error));
    }
  }

  function blemishSourcePickActive(): boolean {
    return visible && blemishSourcePick != null;
  }

  async function pickBlemishSourceAt(source: { x: number; y: number }): Promise<void> {
    if (blemishSourcePick == null) return;
    const x = Number(source?.x ?? NaN);
    const y = Number(source?.y ?? NaN);
    if (!Number.isFinite(x) || !Number.isFinite(y)) return;
    await resampleRepair(blemishSourcePick, [x, y]);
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
    const observe = currentCompareObserve(kind);
    if (!observe) {
      compareKind = "";
      setStatus(kind === "item"
        ? "该类别暂无可用的单项对照；请先选择参数、修复项或部位"
        : "当前人物缺少对照目标");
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
      void cancelGesture();
      selection = selection.multi ? exitMulti(selection) : enterMulti(selection);
      sharedHint = "";
      sharedIssues = [];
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
    if (shapeCalibration) {
      cancelShapeCalibration();
      return true;
    }
    if (quickOpen) {
      void cancelQuickRetouch();
      return true;
    }
    if (blemishPick || blemishManual || blemishSourcePick != null) {
      blemishPick = false;
      blemishManual = null;
      blemishSourcePick = null;
      setStatus("已退出祛瑕取样");
      renderParams();
      deps.drawOverlay?.();
      return true;
    }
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
    blemishPick = false;
    blemishManual = null;
    blemishSourcePick = null;
    shapeCalibration = null;
    shapeCandidates = [];
    shapeSuggestFor = "";
    shapeHint = "";
    shapeCalibrateDiff = null;
    sharedHint = "";
    sharedIssues = [];
    selectedParamPath = "";
    activeRepairId = null;
    quickOpen = false;
    quickDraft = null;
    quickRequestId = "";
    legacyStage = null;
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
    featureCandidates = [];
    featureSuggestFor = "";
    shapeCandidates = [];
    shapeSuggestFor = "";
    shapeCalibration = null;
    shapeHint = "";
    shapeCalibrateDiff = null;
    sharedHint = "";
    sharedIssues = [];
    selectedParamPath = "";
    activeRepairId = null;
    if (quickOpen) {
      quickOpen = false;
      quickDraft = null;
      quickRequestId = "";
    }
    category = mapped;
    shapePart = "";
    if (compareKind === "item") {
      compareKind = "";
      deps.setObserve?.("");
    }
    if (coverageVisible) {
      if (category === "faceShape" || category === "bodyShape") {
        coverageVisible = false;
        deps.setCoverageOverlay?.(null);
      } else {
        const entryId = currentGroup()?.portraitEntryId;
        deps.setCoverageOverlay?.(entryId ? { entryId, part: coveragePart() } : null);
      }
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
    blemishPickActive,
    pickBlemishAt,
    blemishSourcePickActive,
    pickBlemishSourceAt,
    shapeCalibrationActive,
    pickShapeCalibrationAt,
    shapePartView: () => currentShapePart(),
    shapeCalibrationStart: () => shapeCalibration?.start ?? null,
    shapeOverlayKind: () => shapeOverlayKind,
    dispose: () => {
      for (const row of rows.values()) row.dispose();
      rows.clear();
      for (const fn of disposers) fn();
      disposers.length = 0;
    },
  };
}
