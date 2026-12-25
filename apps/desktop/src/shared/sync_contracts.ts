// V4-10/2 · 同步确认窗与预查/请求的严格线格式类型。
// 版本身份用确切修订令牌或无档显式分支；文件身份带位置与规范路径键，供展示与去重核对。

export interface SyncVariantWire {
  variantId: string;
  name: string;
  revision: number;
  revisionToken: string;
  current: boolean;
}

export type SyncPrecheckStatus = "ready" | "noRecord" | "unavailable";

export interface SyncPrecheckRowWire {
  photoId: string;
  name: string;
  bindingSha256: string | null;
  location?: string;
  fileKey?: string;
  status: SyncPrecheckStatus;
  reason?: string | null;
  variants: SyncVariantWire[];
  currentVariantId?: string | null;
  preferredVariantId?: string | null;
}

export interface SyncPrecheckWire {
  workspaceId: string;
  rows: SyncPrecheckRowWire[];
}

export interface SyncSourceConfirmation {
  sourcePhotoId: string;
  bindingSha256: string;
  savedReference?: boolean;
  noRecord: boolean;
  variantId: string | null;
  revision: number | null;
  revisionToken: string | null;
  activationId: number;
  editContext: number;
}

export type SyncTargetExpectationWire =
  | { kind: "exact"; variantId: string; revision: number; revisionToken: string }
  | { kind: "noRecord" };

export interface SyncTargetChoiceWire {
  photoId: string;
  variantId: string | null;
  expectedRevision: number | null;
  expectation: SyncTargetExpectationWire;
  bindingSha256: string;
}

export interface SyncRequestBase {
  workspaceId?: string;
  sourcePhotoId?: string;
  activationId?: number;
  editContext?: number;
  baseRevision?: number;
  sourceVariantId?: string | null;
  targetIds?: string[];
}

export interface SyncSegmentOptions {
  rawDevelop?: boolean;
  geometry?: boolean;
}

export interface SyncRequestWire extends SyncRequestBase {
  targetIds: string[];
  sourceConfirmation: SyncSourceConfirmation;
  targetVariants: SyncTargetChoiceWire[];
  keys: string[];
  film: { keys: string[] };
  lightColorKeys: string[];
  segments: { rawDevelop: boolean; geometry: boolean };
  autoMaskIds: number[];
  lut: string;
  creativeKeys: string[];
  portraitKeys: string[];
  portraitTargets: PortraitTargetChoiceWire[];
  rowActions: SyncRowChoiceWire[];
}

export type SyncRowConflictActionWire = "default" | "replace" | "newVersion";

export interface SyncRowChoiceWire {
  photoId: string;
  variantId?: string | null;
  action: SyncRowConflictActionWire;
}

export interface SyncProjectRequestOptions {
  lutFromSource?: boolean;
  creativeKeys?: readonly string[];
  portraitKeys?: readonly string[];
  portraitTargets?: readonly PortraitTargetChoiceWire[];
  rowActions?: readonly SyncRowChoiceWire[];
}

export type PortraitActionKind = "default" | "skip" | "existing" | "replace" | "newVersion" | "new";

export interface PortraitTargetChoiceWire {
  photoId: string;
  variantId?: string | null;
  sourceEntryId: string;
  action: PortraitActionKind;
  targetEntryId?: string;
  point?: [number, number] | null;
}

export interface PortraitTargetEntryWire {
  entryId: string;
  personObjectId: string;
  label: string;
}

export interface PortraitPreviewWire {
  sourceEntryId: string;
  name: string;
  strengths: string[];
  action: string;
  reason?: string | null;
  targetEntries: PortraitTargetEntryWire[];
  targetEntryId?: string | null;
  newEntry?: boolean;
  needsPerson?: boolean;
}

export interface SyncImpactItemWire {
  key: string;
  status: string;
  reason?: string | null;
}

export interface SyncTargetRow {
  photoId: string;
  name: string;
  location: string;
  fileKey: string;
  status: string;
  bindingSha256: string | null;
  reason: string | null;
  variants: SyncVariantWire[];
  preferredVariantId: string | null;
  needsChoice: boolean;
  chosen: string | null;
  chosenIds: Array<string | null>;
}

export interface PresentTargetsResult {
  rows: SyncTargetRow[];
  unavailable: SyncTargetRow[];
  needsSelection: boolean;
  confirmable: boolean;
}

export interface SyncMaskCandidate {
  id: number;
  name: string;
  kinds: string[];
  refined: boolean;
  params: number;
}

// V4-10/3 · 同步分组候选的线格式：服务从已确认来源返回稳定键、分组、基线改动与可用状态。
export type SyncCandidateKind =
  | "scalar"
  | "light"
  | "lut"
  | "film"
  | "creative"
  | "segment"
  | "mask"
  | "portrait";

export interface SyncCandidateItemWire {
  key: string;
  label: string;
  group: string;
  kind: SyncCandidateKind;
  value: number | null;
  default: number | null;
  enabled: boolean | null;
  sourceId: string | null;
  strength: string | null;
  modified: boolean;
  available: boolean;
  reason: string | null;
  defaultSelected: boolean;
  combo: boolean;
  photoScoped: boolean;
}

export interface SyncCandidateGroupWire {
  id: string;
  label: string;
  items: SyncCandidateItemWire[];
}

export interface SyncCandidatesWire {
  formatVersion: number;
  groups: SyncCandidateGroupWire[];
}
