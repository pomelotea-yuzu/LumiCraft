// V4-07/3.1-3.4 · 长列表按需窗口的纯计算（严格 TS，可单测）。
// 数据层始终持有完整筛选、排序、勾选与标记；这里只决定当前挂载哪些卡片，
// 以及用全长占位保持滚动条与锚点位置。

export interface IndexedWorkspace {
  entries: readonly { photoId: string; name: string }[];
  selected?: readonly string[];
  stars?: readonly string[];
  starIds?: readonly string[];
}

export interface PhotoIndex {
  byId: Map<string, { photoId: string; name: string }>;
  starred: Set<string>;
  selected: Set<string>;
}

/** 每次数据变化时重建一次查表，避免逐卡重复 find/includes（随记 35）。 */
export function buildPhotoIndex(workspace: IndexedWorkspace | null | undefined): PhotoIndex {
  const byId = new Map<string, { photoId: string; name: string }>();
  for (const entry of workspace?.entries ?? []) byId.set(entry.photoId, entry);
  return {
    byId,
    starred: new Set([...(workspace?.stars ?? []), ...(workspace?.starIds ?? [])]),
    selected: new Set(workspace?.selected ?? []),
  };
}

export interface RowWindowInput {
  count: number;
  columns: number;
  scrollTop: number;
  viewportHeight: number;
  gap: number;
  measuredHeights: ReadonlyMap<number, number>;
  estimateHeight: number;
  overscan?: number;
}

export interface RowWindow {
  columns: number;
  rowCount: number;
  startRow: number;
  endRow: number;
  startIndex: number;
  endIndex: number;
  heights: number[];
  offsets: number[];
  totalHeight: number;
  topSpacer: number;
  bottomSpacer: number;
}

/** 按 CSS auto-fill 的最小列宽规则推算列数。 */
export function gridColumns(width: number, thumbSize: number, gap = 8): number {
  const minCol = Math.max(40, Math.min(thumbSize, width));
  if (width <= 0) return 1;
  return Math.max(1, Math.floor((width + gap) / (minCol + gap)));
}

/** 网格行高估算：列宽对应的 4:3 缩略图 + 信息栏 24px（上边距 6 + 最小行高 18），
 *  减去 #grid-slot 左右各 2px 内边距。首行挂载后由实测中位数覆盖，避免滚动时总高收缩回弹。 */
export function estimateGridCardHeight(viewportWidth: number, columns: number, gap = 8): number {
  const cols = Math.max(1, Math.floor(columns));
  const contentWidth = Math.max(0, viewportWidth - 4);
  const colWidth = Math.max(0, (contentWidth - (cols - 1) * gap) / cols);
  return Math.max(1, colWidth * 0.75 + 24);
}

/** 按实际行高（已测量优先）计算可见行区间与上下占位高度。 */
export function buildRowWindow(input: RowWindowInput): RowWindow {
  const columns = Math.max(1, Math.floor(input.columns));
  const rowCount = Math.ceil(Math.max(0, input.count) / columns);
  const gap = Math.max(0, input.gap);
  const estimate = Math.max(1, input.estimateHeight);
  const overscan = Math.max(0, input.overscan ?? 2);
  const heights: number[] = [];
  const offsets: number[] = [0];
  for (let row = 0; row < rowCount; row += 1) {
    const h = Math.max(1, input.measuredHeights.get(row) ?? estimate);
    heights.push(h);
    offsets.push(offsets[row] + h + gap);
  }
  const totalHeight = rowCount ? Math.max(0, offsets[rowCount] - gap) : 0;
  if (!rowCount) {
    return {
      columns, rowCount, startRow: 0, endRow: 0, startIndex: 0, endIndex: 0,
      heights, offsets, totalHeight, topSpacer: 0, bottomSpacer: 0,
    };
  }
  const viewTop = Math.max(0, input.scrollTop - overscan * estimate);
  const viewBottom = Math.max(0, input.scrollTop + Math.max(0, input.viewportHeight) + overscan * estimate);
  let startRow = 0;
  while (startRow + 1 < rowCount && offsets[startRow + 1] < viewTop) startRow += 1;
  let endRow = startRow + 1;
  while (endRow < rowCount && offsets[endRow] < viewBottom) endRow += 1;
  return {
    columns,
    rowCount,
    startRow,
    endRow,
    startIndex: startRow * columns,
    endIndex: Math.min(input.count, endRow * columns),
    heights,
    offsets,
    totalHeight,
    topSpacer: offsets[startRow],
    bottomSpacer: Math.max(0, totalHeight - (offsets[endRow - 1] + heights[endRow - 1])),
  };
}

export interface StripWindowInput {
  count: number;
  scrollLeft: number;
  viewportWidth: number;
  gap: number;
  measuredWidths: ReadonlyMap<number, number>;
  estimateWidth: number;
  overscan?: number;
}

export interface StripWindow {
  start: number;
  end: number;
  offsets: number[];
  totalWidth: number;
  leftSpacer: number;
  rightSpacer: number;
}

/** 照片带横向可见区间：卡片宽度按实测优先，全长占位保留可拖动滚动条。 */
export function buildStripWindow(input: StripWindowInput): StripWindow {
  const count = Math.max(0, input.count);
  const gap = Math.max(0, input.gap);
  const estimate = Math.max(1, input.estimateWidth);
  const overscan = Math.max(0, input.overscan ?? 3);
  const offsets: number[] = [0];
  for (let i = 0; i < count; i += 1) {
    offsets.push(offsets[i] + Math.max(1, input.measuredWidths.get(i) ?? estimate) + gap);
  }
  const totalWidth = count ? Math.max(0, offsets[count] - gap) : 0;
  if (!count) {
    return { start: 0, end: 0, offsets, totalWidth, leftSpacer: 0, rightSpacer: 0 };
  }
  const viewLeft = Math.max(0, input.scrollLeft - overscan * estimate);
  const viewRight = Math.max(0, input.scrollLeft + Math.max(0, input.viewportWidth) + overscan * estimate);
  let start = 0;
  while (start + 1 < count && offsets[start + 1] < viewLeft) start += 1;
  let end = start + 1;
  while (end < count && offsets[end] < viewRight) end += 1;
  return {
    start,
    end,
    offsets,
    totalWidth,
    leftSpacer: offsets[start],
    rightSpacer: Math.max(0, totalWidth - (offsets[end - 1] + (input.measuredWidths.get(end - 1) ?? estimate))),
  };
}

/** 行高/列数变化后，把原锚点索引映射回新的滚动偏移，减少视觉跳动。 */
export function scrollOffsetForIndex(window: RowWindow, index: number): number {
  if (index < 0 || !window.rowCount) return 0;
  const row = Math.min(window.rowCount - 1, Math.floor(index / window.columns));
  return window.offsets[row];
}
