// V4-09 · 组图的桌面命令契约（严格 TS）：线上载荷沿用 Rust 命令的 camelCase。
// 组图详情、候选引用、版本清单、小图元信息与精修/交接请求都集中在这里声明。

import type { PreviewMetaWire } from "./photo_set_preview_loader.js";

export type PreviewModeWire = "pages" | "small_square" | "small_original";
export type PreviewCenterWire = [number, number];

export interface SetMemberWire {
  memberId: string;
  ordinal?: number;
  path: string;
  sha256?: string | null;
  displayName: string;
  variantId?: string;
  variantName?: string;
  variantToken?: string;
  variantRevision?: number;
  variantMissing?: boolean;
  verified?: boolean;
  relPath?: string | null;
  previewCenter?: PreviewCenterWire | null;
}

export interface SetDetailWire {
  setId: string;
  displayName: string;
  revision: number;
  perPage?: number;
  aspectMode?: string;
  targetRatio?: string;
  previewMode?: string;
  lastMemberId?: string | null;
  members?: SetMemberWire[];
}

export interface SetListWire {
  setId: string;
  displayName: string;
  memberCount: number;
  updatedAt?: number;
}

export interface PreparedCandidateWire {
  refId: string;
  path: string;
  sha256: string;
  displayName: string;
  relPath?: string | null;
  origin?: "workspace" | "file";
}

export interface MemberVersionWire {
  variantId: string;
  name: string;
  revision: number;
  revisionToken: string;
  current: boolean;
}

export interface MemberVersionsReceipt {
  setId?: string | null;
  memberId?: string | null;
  refId?: string;
  verified: boolean;
  reason?: string | null;
  variantId?: string;
  sha256?: string;
  variants: MemberVersionWire[];
}

export interface MemberEditReceipt {
  setId: string;
  memberId: string;
  path: string;
  variantId: string;
  variantName: string;
  variantToken: string;
  verified: boolean;
  sha256: string;
  hasVariants: boolean;
  needsOriginalChoice: boolean;
}

export interface CreateSetRequestWire {
  workspaceId: string;
  bindingGeneration: number;
  displayName: string;
  layout: {
    perPage: number;
    aspectMode: string;
    targetRatio: string;
    previewMode: PreviewModeWire;
  };
  photoIds: string[];
}

export interface RewriteSetRequestWire {
  setId: string;
  expectedRevision: number;
  displayName: string;
  layout: {
    perPage: number;
    aspectMode: string;
    targetRatio: string;
    previewMode: PreviewModeWire;
  };
  lastMemberId: string | null;
  members: Array<Record<string, unknown>>;
}

export interface RelinkPlanReceipt {
  setId: string;
  memberId: string;
  revision: number;
  oldPath: string;
  newPath: string;
  newSha256: string;
}

export interface RelinkCommitReceipt extends RelinkPlanReceipt {
  reconnected: boolean;
}

export interface LayoutHandoffRowWire {
  ordinal: number;
  memberId: string;
  displayName: string;
  variantId: string;
  variantName: string;
  variantToken: string;
  revision: number;
  contentId: string;
  importable: boolean;
  usable: boolean;
  reason: string | null;
}

export interface LayoutHandoffPlanReceipt {
  setId: string;
  revision: number;
  assetId: string | null;
  assetRevision: number | null;
  pendingCount: number | null;
  remaining: number | null;
  capacity: number;
  importableCount: number;
  rows: LayoutHandoffRowWire[];
}

export interface LayoutHandoffSelectionWire {
  memberId: string;
  variantId: string;
  variantToken: string;
  revision: number;
}

export interface PhotoSetPreviewMeta extends PreviewMetaWire {}
