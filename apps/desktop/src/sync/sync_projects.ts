// V4-10/3 · 同步确认窗的分组项目选择：默认勾选、整组操作、「只看已调」与请求键投影。
// 纯逻辑，不碰 DOM；正式控制器与 node:test 共用。

import type {
  SyncCandidateGroupWire,
  SyncCandidateItemWire,
  SyncCandidatesWire,
  SyncSegmentOptions,
} from "./sync_contracts.js";

export type SyncProjectCatalog = SyncCandidatesWire;
export type SyncProjectGroup = SyncCandidateGroupWire;
export type SyncProjectItem = SyncCandidateItemWire;

export interface SyncProjectRequestParts {
  keys: string[];
  segments: SyncSegmentOptions;
  autoMaskIds: number[];
  creativeKeys: string[];
  portraitKeys: string[];
  lutFromSource: boolean;
  pending: string[];
}

export interface SyncProjectGroupView {
  id: string;
  label: string;
  items: SyncProjectItem[];
  selectableKeys: string[];
  visibleSelectedCount: number;
  hiddenSelectedCount: number;
  hiddenItemCount: number;
  allSelected: boolean;
  partiallySelected: boolean;
}

export interface SyncProjectView {
  modifiedOnly: boolean;
  groups: SyncProjectGroupView[];
  selectedCount: number;
  hiddenSelectedCount: number;
}

const PROJECT_REASONS: Record<string, string> = {
  "raw.no_manual": "来源未手调 RAW 显影",
  "geometry.neutral": "来源未改变构图",
  "style.lut_masked": "来源 LUT 只作用于蒙版，不能跨片同步",
  "style.lut_missing": "来源全图 LUT 已失联，请恢复依赖或排除该项",
  "target.lut_missing": "目标基线 LUT 已失联，待恢复或排除此行",
  "style.protected": "参考匹配带皮肤保护范围，需在目标重新核对",
  "style.positioned": "带位置的光效不能跨片复用",
  "style.scoped": "只作用于局部范围，不能跨片复用",
  "light.group_paused": "来源分组已关闭，组内取值不可用",
  "portrait.group_disabled": "人物该组已关闭",
  "portrait.entry_disabled": "人物条目已关闭",
};

/** 候选不可用原因的稳定中文说明；未知稳定码保留原码便于核对。 */
export function syncProjectReason(reason: string | null | undefined): string {
  if (!reason) return "该项当前不可用";
  return PROJECT_REASONS[reason] ?? reason;
}

export function allProjectItems(catalog: SyncProjectCatalog | null | undefined): SyncProjectItem[] {
  const out: SyncProjectItem[] = [];
  for (const group of catalog?.groups ?? []) {
    for (const item of group.items ?? []) out.push(item);
  }
  return out;
}

/** 首次打开默认选中：服务判定已修改、可用且默认纳入的项目（全局光色含曲线与全图风格）。 */
export function defaultProjectKeys(catalog: SyncProjectCatalog | null | undefined): string[] {
  return allProjectItems(catalog)
    .filter((item) => item.available && item.defaultSelected)
    .map((item) => item.key);
}

/**
 * 项目旁的说明：不可用原因、开关/强度状态或手动复位标记。
 * 开关与复位沿用单张面板的语义：开关复制当前启用状态，未调的可用项选中即复位目标。
 */
export function projectItemNote(item: SyncProjectItem): string | null {
  if (!item.available) return syncProjectReason(item.reason);
  if (item.kind === "light" && item.enabled !== null) {
    return item.enabled ? "开关：开" : "开关：关";
  }
  if (item.kind === "film" || item.kind === "creative") {
    const strength = item.value == null ? "" : `强度 ${item.value}%`;
    if (item.enabled === false) return strength ? `${strength} · 已关闭` : "已关闭";
    if (item.kind === "creative" && item.enabled === null) {
      return item.modified ? null : "复位项";
    }
    return strength || null;
  }
  if (item.kind === "lut") {
    return item.value == null ? "未设置（选中可清除目标 LUT）" : `强度 ${item.value}%`;
  }
  if (!item.modified) return "复位项";
  return null;
}

function visibleUnderFilter(item: SyncProjectItem, modifiedOnly: boolean): boolean {
  return !modifiedOnly || item.modified;
}

/** 分组视图：「只看已调」仅隐藏未调项，已选中的隐藏项保留并计数；整组操作只作用于可见且可用的项目。 */
export function syncProjectView(
  catalog: SyncProjectCatalog | null | undefined,
  selectedKeys: Iterable<string>,
  modifiedOnly: boolean,
): SyncProjectView {
  const selected = new Set(selectedKeys);
  const groups: SyncProjectGroupView[] = [];
  let selectedCount = 0;
  let hiddenSelectedCount = 0;
  for (const group of catalog?.groups ?? []) {
    const items: SyncProjectItem[] = [];
    const selectableKeys: string[] = [];
    let visibleSelectedCount = 0;
    let selectableSelectedCount = 0;
    let groupHiddenSelected = 0;
    let hiddenItemCount = 0;
    for (const item of group.items ?? []) {
      const isSelected = selected.has(item.key);
      if (isSelected) selectedCount += 1;
      if (!visibleUnderFilter(item, modifiedOnly)) {
        hiddenItemCount += 1;
        if (isSelected) groupHiddenSelected += 1;
        continue;
      }
      items.push(item);
      if (isSelected) visibleSelectedCount += 1;
      if (item.available) {
        selectableKeys.push(item.key);
        if (isSelected) selectableSelectedCount += 1;
      }
    }
    hiddenSelectedCount += groupHiddenSelected;
    if (!items.length && !groupHiddenSelected) continue;
    const allSelected = selectableKeys.length > 0
      && selectableSelectedCount === selectableKeys.length;
    groups.push({
      id: group.id,
      label: group.label,
      items,
      selectableKeys,
      visibleSelectedCount,
      hiddenSelectedCount: groupHiddenSelected,
      hiddenItemCount,
      allSelected,
      partiallySelected: selectableSelectedCount > 0 && !allSelected,
    });
  }
  return { modifiedOnly, groups, selectedCount, hiddenSelectedCount };
}

function orderedSelectedKeys(
  catalog: SyncProjectCatalog | null | undefined,
  selected: ReadonlySet<string>,
): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const item of allProjectItems(catalog)) {
    if (!selected.has(item.key) || seen.has(item.key)) continue;
    seen.add(item.key);
    out.push(item.key);
  }
  return out;
}

/**
 * 整组勾选/清除：只作用于当前可见且可用的项目。
 * 过滤生效时不清除被隐藏的已选项，避免「只看已调」下整组操作误删手动复位项。
 */
export function toggleProjectGroup(
  catalog: SyncProjectCatalog | null | undefined,
  selectedKeys: Iterable<string>,
  groupId: string,
  modifiedOnly: boolean,
): string[] {
  const selected = new Set(selectedKeys);
  const group = (catalog?.groups ?? []).find((entry) => entry.id === groupId);
  if (!group) return orderedSelectedKeys(catalog, selected);
  const selectable = (group.items ?? [])
    .filter((item) => item.available && visibleUnderFilter(item, modifiedOnly))
    .map((item) => item.key);
  if (selectable.length) {
    const allSelected = selectable.every((key) => selected.has(key));
    for (const key of selectable) {
      if (allSelected) selected.delete(key);
      else selected.add(key);
    }
  }
  return orderedSelectedKeys(catalog, selected);
}

/** 默认折叠没有已选可用项的分组；有命中就展开，保留「展开细选」入口。 */
export function defaultCollapsedGroups(
  catalog: SyncProjectCatalog | null | undefined,
  selectedKeys: Iterable<string>,
  modifiedOnly: boolean,
): string[] {
  const selected = new Set(selectedKeys);
  const collapsed: string[] = [];
  for (const group of catalog?.groups ?? []) {
    const hasVisibleSelection = (group.items ?? []).some((item) => (
      selected.has(item.key) && item.available && visibleUnderFilter(item, modifiedOnly)
    ));
    if (!hasVisibleSelection) collapsed.push(group.id);
  }
  return collapsed;
}

/**
 * 把已选项目投影为正式同步请求字段：
 * 标量/胶片/光色键走 keys，显影与构图各成独立段，局部蒙版传稳定 ID，
 * 全图 LUT 走显式选择、可复用全图创意项与人像强度走独立键。
 */
export function projectRequestParts(
  catalog: SyncProjectCatalog | null | undefined,
  selectedKeys: Iterable<string>,
): SyncProjectRequestParts {
  const selected = new Set(selectedKeys);
  const parts: SyncProjectRequestParts = {
    keys: [],
    segments: { rawDevelop: false, geometry: false },
    autoMaskIds: [],
    creativeKeys: [],
    portraitKeys: [],
    lutFromSource: false,
    pending: [],
  };
  for (const item of allProjectItems(catalog)) {
    if (!selected.has(item.key) || !item.available) continue;
    if (item.kind === "scalar" || item.kind === "film" || item.kind === "light") {
      parts.keys.push(item.key);
    } else if (item.kind === "segment") {
      if (item.key === "segment.raw_develop") parts.segments.rawDevelop = true;
      else if (item.key === "segment.geometry") parts.segments.geometry = true;
    } else if (item.kind === "mask") {
      const id = Number(item.sourceId);
      if (Number.isFinite(id)) parts.autoMaskIds.push(id);
    } else if (item.kind === "lut") {
      if (item.key === "style.local_lut") parts.lutFromSource = true;
      else parts.pending.push(item.key);
    } else if (item.kind === "creative") {
      parts.creativeKeys.push(item.key);
    } else if (item.kind === "portrait") {
      parts.portraitKeys.push(item.key);
    } else {
      parts.pending.push(item.key);
    }
  }
  return parts;
}

/** 是否至少有一项能进入当前正式同步请求。 */
export function hasRequestableProject(parts: SyncProjectRequestParts): boolean {
  return parts.keys.length > 0
    || parts.creativeKeys.length > 0
    || parts.portraitKeys.length > 0
    || parts.lutFromSource
    || parts.segments.rawDevelop === true
    || parts.segments.geometry === true
    || parts.autoMaskIds.length > 0;
}

/** 过滤隐藏的已选数量说明；没有隐藏时返回 null。 */
export function hiddenSelectionNote(view: SyncProjectView): string | null {
  if (!view.hiddenSelectedCount) return null;
  return `已选 ${view.selectedCount} 项，其中 ${view.hiddenSelectedCount} 项被「只看已调」隐藏`;
}
