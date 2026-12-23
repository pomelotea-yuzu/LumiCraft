// V4-04/1.1 · 选片列表、查询、标记目标与桌面命令的严格 TS 契约。
// 字段沿用 Rust 命令的 camelCase 线上载荷；标记目标按文件与配对分键域，
// 独立项以工作区 photoId 为身份，已确认配对以服务 pairId 为身份。

/** 四态标记的稳定码，与 Rust SharedFlag 一致。 */
export type FlagCode = 0 | 1 | 2 | 3;

// ---- 工作区与选片列表 ----

/** 工作区清单里的一条线上条目（不含绝对路径）。 */
export interface WorkspaceEntryWire {
  photoId: string;
  name: string;
  failed?: boolean;
  reason?: string | null;
}

/** 工作区清单与星标投影。 */
export interface WorkspaceWire {
  workspaceId: string;
  currentPhotoId?: string | null;
  entries: WorkspaceEntryWire[];
  starIds?: string[];
  starGeneration?: number;
  projectId?: string | null;
  bindingGeneration?: number;
  stateGeneration?: number;
}

/** 轻量筛选元数据（设备、拍摄时间与是否已存修法）。 */
export interface CurationMeta {
  devices: Record<string, string | null>;
  times: Record<string, string | null>;
  edited: Record<string, boolean | null>;
  pending: number;
}

export interface CurationMetadataReceipt {
  devices?: Record<string, string | null>;
  times?: Record<string, string | null>;
  edited?: Record<string, boolean | null>;
  pending?: number;
}

/** 待确认的 RAW/JPEG 候选配对（仅建议，尚未持久生效）。 */
export interface PairSuggestionWire {
  rawId: string;
  jpegId: string;
}

export interface BrowsePairsReceipt {
  pairs?: PairSuggestionWire[];
}

/** 已确认配对的共享目标；仅一侧在当前清单时另一侧为 null。 */
export interface ConfirmedPairWire {
  pairId: string;
  rawId: string | null;
  jpegId: string | null;
  sharedFlag: FlagCode;
  editSource?: "raw" | "jpeg" | "";
  revision: number;
}

/** `prod_curation_marks` 回执：按 photoId 索引的标记与修订，以及确认配对。 */
export interface CurationMarksReceipt {
  flags?: Record<string, FlagCode>;
  revisions?: Record<string, number>;
  pairs?: ConfirmedPairWire[];
}

// ---- 选片投影列表 ----

export interface CurationEntryMember {
  photoId: string;
  name: string;
  format: string;
  device: string | null;
  edited: boolean | null;
  time: string | null;
  starred: boolean;
  primary: boolean;
}

/** 合并卡片上承载的已确认共享目标。 */
export interface CurationPairRef {
  pairId: string;
  rawId: string | null;
  jpegId: string | null;
  sharedFlag: FlagCode;
  revision: number;
  editSource?: "raw" | "jpeg" | "";
}

/** 选片投影条目：界面筛选、卡片、批量目标与标记都以它为唯一列表来源。 */
export interface CurationProjectionEntry {
  photoId: string;
  name: string;
  flag: FlagCode;
  explicitSide: boolean;
  members: CurationEntryMember[];
  format: string;
  device: string | null;
  edited: boolean | null;
  time: string | null;
  /** 已确认配对的共享目标；独立项与未确认候选为 null。 */
  pair: CurationPairRef | null;
  /** 仅供就近提示的未确认候选关系。 */
  suggestedPair: PairSuggestionWire | null;
  revision: number;
  failed: boolean;
}

// ---- 查询 ----

export interface CurationQuery {
  search: string;
  flags: number[];
  formats: string[];
  devices: string[];
  edited: string[];
  sort: "name" | "time";
  reverse: boolean;
  starredOnly: boolean;
}

export interface CurationCondition {
  kind: "search" | "flag" | "format" | "device" | "edited";
  value: string | number;
}

export interface CurationQueryResult {
  visible: CurationProjectionEntry[];
  resultRevision: string;
}

// ---- 标记目标与命令（文件与配对分键域） ----

/** 独立文件目标：以工作区 photoId 为身份，缺摘要或同内容文件仍各自独立。 */
export interface FileMarkTarget {
  kind: "file";
  photoId: string;
  expectedRevision: number;
}

/** 已确认配对共享目标：以服务 pairId 为身份，两侧共享一次写入。 */
export interface PairMarkTarget {
  kind: "pair";
  pairId: string;
  expectedRevision: number;
}

export type MarkTarget = FileMarkTarget | PairMarkTarget;

export interface FileMarkItem extends FileMarkTarget {
  flag: FlagCode;
}

export interface PairMarkItem extends PairMarkTarget {
  flag: FlagCode;
}

/** 显式确认共享标记（待确认候选经用户核对后单独提交）。 */
export interface ConfirmPairRequestItem {
  kind: "confirmPair";
  rawId: string;
  jpegId: string;
  expectedRawRevision?: number;
  expectedJpegRevision?: number;
  flag: FlagCode;
}

export type MarkCommandItem = FileMarkItem | PairMarkItem | ConfirmPairRequestItem;

/** `prod_curation_apply_marks` 输入。 */
export interface MarkBatchRequestWire {
  scope: string;
  bindingGeneration?: number;
  items: MarkCommandItem[];
  seen?: [string, string] | null;
}

export interface MarkApplyReceipt {
  applied: number;
}

/** `prod_curation_undo_marks` 输入与回执。 */
export interface MarkUndoRequestWire {
  scope: string;
  bindingGeneration?: number;
}

// ---- 批量计划（提交前计数与冻结可写范围） ----

/** 勾选来源：独立文件勾选与合并卡片整组勾选（锚点 photoId）。 */
export interface BatchSelection {
  files: Iterable<string>;
  pairCards: Iterable<string>;
}

export interface BatchPlanInput {
  selection: BatchSelection;
  /** 完整投影（含被当前筛选隐藏的成员，用于判定隐检与配对共享）。 */
  entries: CurationProjectionEntry[];
  query: CurationQuery;
  /** 当前查询结果可见条目 photoId（含滚出视口的卡片）。 */
  visibleEntryIds: Iterable<string>;
  /** 本次要写入的目标值；给出时冻结可写范围并排除已是目标状态的成员。 */
  flag?: FlagCode;
}

export interface PlannedBatchTarget {
  target: MarkTarget;
  entryPhotoId: string;
  /** 该目标覆盖的成员 photoId（配对共享时为清单内在场两侧，独立项为自身）。 */
  photoIds: string[];
}

export type BatchPlanReason = "none-checked" | "all-hidden" | "already-target";

export interface BatchPlan {
  /** 本批独立目标数（双方共享只计一次）。 */
  targetCount: number;
  targets: PlannedBatchTarget[];
  /** 被筛选隐藏的普通勾选（保留原标记）。 */
  hidden: string[];
  /** 隐藏勾选但属于已纳入批次的已确认配对另一侧（随配对共享标记）。 */
  hiddenShared: string[];
  /** 已是目标状态而排除的成员 photoId（仅给出 flag 时）。 */
  alreadyTarget: string[];
  /** 冻结后的可写目标（给出 flag 时排除已是目标状态）。 */
  writable: PlannedBatchTarget[];
  writablePhotoIds: string[];
  reason: BatchPlanReason | null;
}

export interface MarkUndoReceipt {
  undone: boolean;
  /** 区分已撤回、无撤回记录与修订冲突；旧后端只回 undone。 */
  outcome?: "undone" | "none" | "conflict";
}

/** `prod_workspace_thumbnail` 输入。 */
export interface WorkspaceThumbnailRequest {
  workspaceId: string;
  photoId: string;
}
