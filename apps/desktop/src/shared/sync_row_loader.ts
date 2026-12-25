// V4-10/8 · 同步逐行准备与按需备图控制器。
// 受控队列优先当前行及邻近行；前后帧只为当前窗口加载并随切行回收，
// 候选由服务保留到确认子集或取消。纯逻辑，正式界面与 node:test 共用。

import type {
  PortraitPreviewWire,
  SyncImpactItemWire,
} from "./sync_contracts.js";

export interface SyncLoaderMaskLike {
  sourceMaskId: number;
  action?: string;
  needs?: readonly unknown[] | null;
  coveragePng?: string | null;
}

export interface SyncLoaderRow {
  rowId: number;
  photoId: string;
  variantId?: string | null;
  state?: string;
  changed: boolean;
  newVersion?: boolean;
  reason?: string | null;
  beforePng?: string | null;
  afterPng?: string | null;
  selectionPng?: string | null;
  impact?: readonly SyncImpactItemWire[] | null;
  masks?: readonly SyncLoaderMaskLike[] | null;
  portraits?: readonly PortraitPreviewWire[] | null;
}

export interface SyncFrameRowWire {
  rowId: number;
  beforePng: string | null;
  afterPng: string | null;
  reason?: string | null;
}

export interface SyncFramesWire {
  token: number;
  rows: SyncFrameRowWire[];
  cachedRows?: number[];
}

export interface SyncLoaderOptions {
  open: () => Promise<{ token: number; rows: SyncLoaderRow[] }>;
  prepareRow: (token: number, rowId: number) => Promise<SyncLoaderRow>;
  loadFrames: (token: number, rowIds: number[]) => Promise<SyncFramesWire>;
  discard?: (token: number) => void;
  onChange?: (snapshot: SyncLoaderSnapshot) => void;
  concurrency?: number;
  frameRadius?: number;
}

export type SyncFrameStatus = "idle" | "loading" | "ready" | "failed";
export type SyncPrepareStatus = "pending" | "preparing" | "ready" | "failed";

export interface SyncConfirmPlan {
  /** 是否可接纳当前已明确的写入范围。 */
  confirmable: boolean;
  /** `null` 表示整批；数组表示明确确认的已准备子集。 */
  rows: number[] | null;
  subset: boolean;
  changedCount: number;
  preparedCount: number;
  totalCount: number;
  unpreparedIds: number[];
  failedIds: number[];
  excludedIds: number[];
  frameFailedIds: number[];
  reviewBlockedIds: number[];
  outsideIds: number[];
}

export interface SyncLoaderSnapshot {
  token: number | null;
  rows: SyncLoaderRow[];
  currentIndex: number;
  currentRowId: number | null;
  preparedIds: number[];
  preparingIds: number[];
  failedIds: number[];
  excludedIds: number[];
  frameStatus: Map<number, SyncFrameStatus>;
  frameErrors: Map<number, string>;
  prepareStatus: Map<number, SyncPrepareStatus>;
  confirm: SyncConfirmPlan;
  frameWindow: number[];
}

export function syncFrameWindow(
  currentIndex: number,
  total: number,
  radius = 1,
): number[] {
  if (total <= 0) return [];
  const center = Math.max(0, Math.min(total - 1, Math.trunc(currentIndex)));
  const ids: number[] = [];
  for (let index = Math.max(0, center - radius); index <= Math.min(total - 1, center + radius); index++) {
    ids.push(index);
  }
  return ids;
}

function rowNeedsReview(row: SyncLoaderRow): boolean {
  if ((row.masks?.length ?? 0) > 0) return true;
  return (row.portraits ?? []).some((portrait) => portrait.action !== "skipped");
}

function rowPreparationFailed(row: SyncLoaderRow): boolean {
  if ((row.masks ?? []).some((mask) => mask.action === "failed")) return true;
  return (row.portraits ?? []).some((portrait) => portrait.action === "failed");
}

function errorText(error: unknown): string {
  if (error instanceof Error && error.message) return error.message;
  const text = String(error ?? "");
  return text || "未知错误";
}

export class SyncRowLoader {
  private readonly options: SyncLoaderOptions;
  private readonly concurrency: number;
  private readonly frameRadius: number;
  private token: number | null = null;
  private order: number[] = [];
  private rows = new Map<number, SyncLoaderRow>();
  private prepared = new Set<number>();
  private failed = new Set<number>();
  private preparing = new Set<number>();
  private queued = new Set<number>();
  private excluded = new Set<number>();
  private frames = new Map<number, { beforePng: string; afterPng: string }>();
  private frameStatus = new Map<number, SyncFrameStatus>();
  private frameErrors = new Map<number, string>();
  private currentIndex = 0;
  private session = 0;
  private disposed = false;
  private notifyScheduled = false;

  constructor(options: SyncLoaderOptions) {
    this.options = options;
    this.concurrency = Math.max(1, Math.trunc(options.concurrency ?? 1));
    this.frameRadius = Math.max(0, Math.trunc(options.frameRadius ?? 1));
  }

  async start(): Promise<SyncLoaderSnapshot> {
    if (this.disposed) return this.getSnapshot();
    const session = ++this.session;
    const opened = await this.options.open();
    if (this.disposed || session !== this.session) {
      this.options.discard?.(opened.token);
      return this.getSnapshot();
    }
    this.token = opened.token;
    this.order = opened.rows.map((row) => row.rowId);
    this.rows = new Map(opened.rows.map((row) => [row.rowId, {
      ...row,
      state: row.state ?? "pending",
      beforePng: row.beforePng ?? null,
      afterPng: row.afterPng ?? null,
    }]));
    this.queued = new Set(this.order);
    this.notify();
    this.pumpPrepare();
    this.scheduleFrames();
    return this.getSnapshot();
  }

  dispose(discard = true): void {
    if (this.disposed) return;
    this.disposed = true;
    this.session += 1;
    const token = this.token;
    this.token = null;
    this.queued.clear();
    this.preparing.clear();
    this.frames.clear();
    this.frameStatus.clear();
    this.frameErrors.clear();
    if (token != null && discard) this.options.discard?.(token);
  }

  setCurrentIndex(index: number): void {
    if (this.disposed) return;
    const next = Math.max(0, Math.min(Math.max(0, this.order.length - 1), Math.trunc(index)));
    if (next === this.currentIndex) return;
    this.currentIndex = next;
    this.recycleFrames();
    this.notify();
    this.pumpPrepare();
    this.scheduleFrames();
  }

  excludeRow(rowId: number): void {
    if (this.disposed || !this.rows.has(rowId)) return;
    this.excluded.add(rowId);
    this.queued.delete(rowId);
    this.frames.delete(rowId);
    this.frameStatus.delete(rowId);
    this.frameErrors.delete(rowId);
    this.notify();
    this.scheduleFrames();
  }

  restoreRow(rowId: number): void {
    if (this.disposed || !this.rows.has(rowId) || !this.excluded.has(rowId)) return;
    this.excluded.delete(rowId);
    this.frameErrors.delete(rowId);
    this.frameStatus.delete(rowId);
    if (!this.prepared.has(rowId) && !this.failed.has(rowId)) this.queued.add(rowId);
    this.notify();
    this.pumpPrepare();
    this.scheduleFrames();
  }

  retryRow(rowId: number): void {
    if (this.disposed || !this.rows.has(rowId) || this.excluded.has(rowId)) return;
    if (!this.failed.has(rowId) && this.prepared.has(rowId)) return;
    this.failed.delete(rowId);
    this.queued.add(rowId);
    const row = this.rows.get(rowId);
    if (row) this.rows.set(rowId, { ...row, state: "pending" });
    this.notify();
    this.pumpPrepare();
  }

  retryFrames(rowId: number): void {
    if (this.disposed || this.excluded.has(rowId)) return;
    if (!this.windowRowIds().includes(rowId)) return;
    if (this.frameStatus.get(rowId) !== "failed") return;
    this.frameErrors.delete(rowId);
    this.frameStatus.delete(rowId);
    this.notify();
    this.scheduleFrames();
  }

  getSnapshot(): SyncLoaderSnapshot {
    const rows = this.order.map((rowId) => this.renderRow(rowId));
    const preparedIds = this.order.filter((rowId) => this.prepared.has(rowId));
    const preparingIds = this.order.filter((rowId) => this.preparing.has(rowId));
    const failedIds = this.order.filter((rowId) => this.failed.has(rowId));
    const excludedIds = this.order.filter((rowId) => this.excluded.has(rowId));
    const frameWindow = this.windowRowIds();
    const frameStatus = new Map<number, SyncFrameStatus>();
    const frameErrors = new Map<number, string>();
    const prepareStatus = new Map<number, SyncPrepareStatus>();
    for (const rowId of this.order) {
      const status = this.excluded.has(rowId)
        ? "idle"
        : this.frameStatus.get(rowId) ?? "idle";
      frameStatus.set(rowId, status);
      const error = this.frameErrors.get(rowId);
      if (error != null) frameErrors.set(rowId, error);
      let prepare: SyncPrepareStatus = "pending";
      if (this.prepared.has(rowId)) prepare = "ready";
      else if (this.failed.has(rowId)) prepare = "failed";
      else if (this.preparing.has(rowId)) prepare = "preparing";
      prepareStatus.set(rowId, prepare);
    }
    const confirm = this.confirmPlan(rows);
    return {
      token: this.token,
      rows,
      currentIndex: this.currentIndex,
      currentRowId: this.order[this.currentIndex] ?? null,
      preparedIds,
      preparingIds,
      failedIds,
      excludedIds,
      frameStatus,
      frameErrors,
      prepareStatus,
      confirm,
      frameWindow,
    };
  }

  private renderRow(rowId: number): SyncLoaderRow {
    const base = this.rows.get(rowId) ?? { rowId, photoId: "", changed: false };
    const frame = this.frames.get(rowId);
    const state = this.prepared.has(rowId)
      ? "ready"
      : this.failed.has(rowId)
        ? "failed"
        : base.state ?? "pending";
    return {
      ...base,
      state,
      beforePng: this.excluded.has(rowId) ? null : frame?.beforePng ?? null,
      afterPng: this.excluded.has(rowId) ? null : frame?.afterPng ?? null,
    };
  }

  private confirmPlan(rows: SyncLoaderRow[]): SyncConfirmPlan {
    const byId = new Map(rows.map((row) => [row.rowId, row]));
    const unpreparedIds: number[] = [];
    const failedIds: number[] = [];
    const excludedIds: number[] = [];
    const frameFailedIds: number[] = [];
    const reviewBlockedIds: number[] = [];
    const subsetRows: number[] = [];
    for (const rowId of this.order) {
      const row = byId.get(rowId);
      if (!row) continue;
      if (this.excluded.has(rowId)) {
        excludedIds.push(rowId);
        continue;
      }
      if (!this.prepared.has(rowId)) {
        if (this.failed.has(rowId)) failedIds.push(rowId);
        else unpreparedIds.push(rowId);
        continue;
      }
      if (!row.changed) continue;
      if (this.failed.has(rowId)) {
        failedIds.push(rowId);
        continue;
      }
      if (this.frameErrors.has(rowId)) {
        frameFailedIds.push(rowId);
        continue;
      }
      const review = rowNeedsReview(row);
      if (review && this.frameStatus.get(rowId) !== "ready") {
        reviewBlockedIds.push(rowId);
        continue;
      }
      subsetRows.push(rowId);
    }
    const full = this.order.length > 0
      && subsetRows.length > 0
      && unpreparedIds.length === 0
      && failedIds.length === 0
      && excludedIds.length === 0
      && frameFailedIds.length === 0
      && reviewBlockedIds.length === 0;
    const outsideIds = [...new Set([
      ...unpreparedIds,
      ...failedIds,
      ...excludedIds,
      ...frameFailedIds,
      ...reviewBlockedIds,
    ])];
    return {
      confirmable: full || subsetRows.length > 0,
      rows: full ? null : subsetRows,
      subset: !full,
      changedCount: subsetRows.length,
      preparedCount: this.order.filter((rowId) => this.prepared.has(rowId)).length,
      totalCount: this.order.length,
      unpreparedIds,
      failedIds,
      excludedIds,
      frameFailedIds,
      reviewBlockedIds,
      outsideIds: full ? [] : outsideIds,
    };
  }

  private windowRowIds(): number[] {
    return syncFrameWindow(this.currentIndex, this.order.length, this.frameRadius)
      .map((index) => this.order[index])
      .filter((rowId): rowId is number => rowId != null);
  }

  private recycleFrames(): void {
    const window = new Set(this.windowRowIds());
    for (const rowId of [...this.frames.keys()]) {
      if (!window.has(rowId)) this.frames.delete(rowId);
    }
    for (const [rowId, status] of [...this.frameStatus]) {
      if (!window.has(rowId) && status === "loading") this.frameStatus.delete(rowId);
    }
  }

  private pickNextRow(): number | null {
    const indices = new Map(this.order.map((rowId, index) => [rowId, index]));
    const candidates = [...this.queued]
      .filter((rowId) => !this.excluded.has(rowId)
        && !this.prepared.has(rowId)
        && !this.failed.has(rowId)
        && !this.preparing.has(rowId))
      .sort((left, right) => {
        const delta = Math.abs((indices.get(left) ?? 0) - this.currentIndex)
          - Math.abs((indices.get(right) ?? 0) - this.currentIndex);
        return delta !== 0 ? delta : (indices.get(left) ?? 0) - (indices.get(right) ?? 0);
      });
    return candidates[0] ?? null;
  }

  private pumpPrepare(): void {
    if (this.disposed || this.token == null) return;
    while (this.preparing.size < this.concurrency) {
      const rowId = this.pickNextRow();
      if (rowId == null) break;
      this.queued.delete(rowId);
      this.preparing.add(rowId);
      const token = this.token;
      const session = this.session;
      void this.options.prepareRow(token, rowId).then((row) => {
        if (this.disposed || session !== this.session || this.token !== token) return;
        this.preparing.delete(rowId);
        const merged: SyncLoaderRow = {
          ...this.rows.get(rowId),
          ...row,
          rowId,
          state: "ready",
        };
        this.rows.set(rowId, merged);
        this.prepared.add(rowId);
        if (rowPreparationFailed(merged)) this.failed.add(rowId);
        else this.failed.delete(rowId);
        this.notify();
        this.pumpPrepare();
        this.scheduleFrames();
      }).catch((error: unknown) => {
        if (this.disposed || session !== this.session || this.token !== token) return;
        this.preparing.delete(rowId);
        const base = this.rows.get(rowId) ?? { rowId, photoId: "", changed: false };
        this.rows.set(rowId, {
          ...base,
          state: "failed",
          changed: false,
          reason: errorText(error),
        });
        this.failed.add(rowId);
        this.notify();
        this.pumpPrepare();
      });
    }
  }

  private scheduleFrames(): void {
    if (this.disposed || this.token == null) return;
    const window = this.windowRowIds();
    const needed = window.filter((rowId) => {
      if (this.excluded.has(rowId)) return false;
      if (!this.prepared.has(rowId) || this.failed.has(rowId)) return false;
      const row = this.rows.get(rowId);
      if (!row?.changed) return false;
      return !this.frameStatus.has(rowId);
    });
    if (!needed.length) return;
    for (const rowId of needed) this.frameStatus.set(rowId, "loading");
    const token = this.token;
    const session = this.session;
    void this.options.loadFrames(token, needed).then((result) => {
      if (this.disposed || session !== this.session || this.token !== token) return;
      const windowNow = new Set(this.windowRowIds());
      for (const frame of result.rows ?? []) {
        if (this.excluded.has(frame.rowId)) {
          this.frameStatus.delete(frame.rowId);
          continue;
        }
        if (!windowNow.has(frame.rowId)) {
          this.frames.delete(frame.rowId);
          this.frameStatus.delete(frame.rowId);
          continue;
        }
        if (frame.beforePng && frame.afterPng) {
          this.frames.set(frame.rowId, {
            beforePng: frame.beforePng,
            afterPng: frame.afterPng,
          });
          this.frameStatus.set(frame.rowId, "ready");
          this.frameErrors.delete(frame.rowId);
        } else {
          this.frameStatus.set(frame.rowId, "failed");
          this.frameErrors.set(frame.rowId, frame.reason || "备图失败");
        }
      }
      for (const rowId of needed) {
        if (this.frameStatus.get(rowId) === "loading") {
          this.frameStatus.set(rowId, "failed");
          this.frameErrors.set(rowId, "备图结果缺失");
        }
      }
      this.notify();
      this.scheduleFrames();
    }).catch((error: unknown) => {
      if (this.disposed || session !== this.session || this.token !== token) return;
      const windowNow = new Set(this.windowRowIds());
      for (const rowId of needed) {
        if (!windowNow.has(rowId)) {
          if (this.frameStatus.get(rowId) === "loading") this.frameStatus.delete(rowId);
          continue;
        }
        if (this.frameStatus.get(rowId) === "loading") {
          this.frameStatus.set(rowId, "failed");
          this.frameErrors.set(rowId, errorText(error));
        }
      }
      this.notify();
    });
  }

  private notify(): void {
    if (this.disposed || this.notifyScheduled) return;
    this.notifyScheduled = true;
    queueMicrotask(() => {
      this.notifyScheduled = false;
      if (this.disposed) return;
      this.options.onChange?.(this.getSnapshot());
    });
  }
}
