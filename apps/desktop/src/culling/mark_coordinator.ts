// V4-04/1.5 · 选片标记控制器（严格 TS，协调单张、批量、撤回与确认）。
// 统一冻结目标、来源签名、在途状态、回执接纳与读回；迟到/过期回执不覆盖新来源。
// 读取失败或提交后读回失败时给出明确状态，未读到标记时拒绝写入而不是当作未标记。

import type {
  BatchPlan,
  BatchSelection,
  CurationMarksReceipt,
  CurationProjectionEntry,
  CurationQuery,
  FlagCode,
  MarkApplyReceipt,
  MarkCommandItem,
  MarkTarget,
  MarkUndoReceipt,
} from "./contracts.js";
import {
  MARK,
  MARK_LABEL,
  adoptBatch,
  batchPlanBlockedReason,
  batchPlanNotice,
  createMarkState,
  flagOf,
  freezeBatch,
  nextFlag,
  planBatchMark,
  rejectBatch,
  sourceSignature,
  type MarkState,
} from "./mark_controller.js";
import { confirmPairItem, resolvePairConfirm } from "./pair_confirm.js";

export type MarkReadState = "idle" | "loading" | "ready" | "failed" | "stale";
export type MarkBusy = "saving" | "undoing" | null;

export interface MarkSource {
  workspaceId: string | null;
  bindingGeneration: number;
}

export interface MarkCoordinatorDeps {
  invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
  readSource: () => MarkSource | null;
  readEntries: () => CurationProjectionEntry[];
  readQuery: () => CurationQuery;
  readVisibleEntryIds: () => string[];
  readSelection: () => BatchSelection;
  /** 来源签名（工作区 id + 查询修订 + 焦点）；用户在提交后改变焦点/筛选则不再自动前进。 */
  readSignature: () => string;
  onBusy?: (busy: MarkBusy) => void;
  onNotice?: (text: string | null) => void;
  onState?: () => void;
}

export interface MarkSnapshot {
  marks: MarkState;
  readState: MarkReadState;
  busy: MarkBusy;
  notice: string | null;
  error: string | null;
}

export type OperationBlockedReason =
  | "busy"
  | "unread"
  | "none-checked"
  | "all-hidden"
  | "already-target"
  | "candidate-changed"
  | "already-paired"
  | "missing"
  | "no-source";

export type OperationOutcome =
  | {
    kind: "applied";
    applied: number;
    advanceTo: string | null;
    readbackFailed: boolean;
    message: string;
  }
  | { kind: "blocked"; reason: OperationBlockedReason; message: string }
  | { kind: "conflict"; message: string }
  | { kind: "stale-source"; message: string }
  | { kind: "failed"; message: string };

export type UndoOutcome =
  | { kind: "undone" | "none" | "conflict"; message: string; readbackFailed?: boolean }
  | { kind: "blocked"; reason: OperationBlockedReason; message: string }
  | { kind: "stale-source"; message: string }
  | { kind: "failed"; message: string };

export interface ApplySingleOptions {
  advanceTo?: string | null;
  seen?: [string, string] | null;
}

interface Submission {
  items: MarkCommandItem[];
  flags: Record<string, FlagCode>;
  revisions: Record<string, number>;
  signature: string;
  advanceTo: string | null;
  seen?: [string, string] | null;
  /** 普通改标会更新撤回资格；配对确认不改。 */
  updatesUndo: boolean;
  single: boolean;
  flag: FlagCode;
  confirm?: boolean;
}

function errorCode(error: unknown): string {
  if (typeof error === "string") return error;
  if (error && typeof error === "object" && "message" in error) {
    return String((error as { message?: unknown }).message ?? error);
  }
  return String(error);
}

export function createMarkCoordinator(deps: MarkCoordinatorDeps): MarkCoordinator {
  return new MarkCoordinator(deps);
}

export class MarkCoordinator {
  private deps: MarkCoordinatorDeps;
  private marks: MarkState = createMarkState();
  private readState: MarkReadState = "idle";
  private busy: MarkBusy = null;
  private notice: string | null = null;
  private error: string | null = null;
  // 每次重置/换来源递增，迟到回执据此丢弃。
  private sourceEpoch = 0;
  private sourceKey: string | null = null;

  constructor(deps: MarkCoordinatorDeps) {
    this.deps = deps;
  }

  snapshot(): MarkSnapshot {
    return {
      marks: this.marks,
      readState: this.readState,
      busy: this.busy,
      notice: this.notice,
      error: this.error,
    };
  }

  get currentMarks(): MarkState {
    return this.marks;
  }

  /** 换来源或重连：丢弃旧状态、在途标记与错误。 */
  reset(): void {
    this.sourceEpoch += 1;
    this.sourceKey = null;
    this.marks = createMarkState();
    this.readState = "idle";
    this.setBusy(null);
    this.setNotice(null);
    this.error = null;
    this.deps.onState?.();
  }

  private setBusy(busy: MarkBusy): void {
    if (this.busy === busy) return;
    this.busy = busy;
    this.deps.onBusy?.(busy);
  }

  private setNotice(notice: string | null): void {
    this.notice = notice;
    this.deps.onNotice?.(notice);
  }

  private sourceSignatureKey(source: MarkSource): string {
    return `${source.workspaceId ?? ""}|${source.bindingGeneration}`;
  }

  private sameSource(source: MarkSource): boolean {
    const current = this.deps.readSource();
    return Boolean(
      current?.workspaceId === source.workspaceId
      && (current?.bindingGeneration ?? 0) === source.bindingGeneration,
    );
  }

  private currentSourceSnapshot(): MarkSource | null {
    const source = this.deps.readSource();
    if (!source?.workspaceId) return null;
    return { workspaceId: source.workspaceId, bindingGeneration: source.bindingGeneration ?? 0 };
  }

  /** 读取当前来源的标记与确认配对；失败保留上次已读值，写入前会检查读取状态。 */
  async load(): Promise<{ ok: boolean; stale?: boolean; message?: string }> {
    const source = this.currentSourceSnapshot();
    if (!source) return { ok: false };
    const key = this.sourceSignatureKey(source);
    if (this.sourceKey !== key) {
      this.sourceKey = key;
      this.marks = createMarkState();
      this.error = null;
    }
    const epoch = this.sourceEpoch;
    if (this.readState !== "ready") this.readState = "loading";
    this.deps.onState?.();
    try {
      const payload = (await this.deps.invoke("prod_curation_marks", {
        workspaceId: source.workspaceId,
      })) as CurationMarksReceipt | null | undefined;
      if (epoch !== this.sourceEpoch || !this.sameSource(source)) {
        return { ok: false, stale: true };
      }
      this.marks = {
        ...this.marks,
        flags: { ...(payload?.flags ?? {}) },
        revisions: { ...(payload?.revisions ?? {}) },
        confirmedPairs: payload?.pairs ?? [],
        pending: null,
        lastUndone: false,
      };
      this.readState = "ready";
      this.error = null;
      this.deps.onState?.();
      return { ok: true };
    } catch {
      if (epoch !== this.sourceEpoch || !this.sameSource(source)) {
        return { ok: false, stale: true };
      }
      this.readState = "failed";
      this.error = "标记暂不可读取，已保留上次已读值；可重试读取";
      this.deps.onState?.();
      return { ok: false, message: this.error };
    }
  }

  planBatch(flag?: FlagCode): BatchPlan {
    return planBatchMark({
      selection: this.deps.readSelection(),
      entries: this.deps.readEntries(),
      query: this.deps.readQuery(),
      visibleEntryIds: this.deps.readVisibleEntryIds(),
      ...(flag === undefined ? {} : { flag }),
    });
  }

  private blockedWhileBusy(): OperationOutcome | null {
    if (!this.busy) return null;
    const label = this.busy === "saving" ? "正在保存标记" : "正在撤回";
    return { kind: "blocked", reason: "busy", message: `${label}，完成后再改标` };
  }

  private blockedWhenUnread(): OperationOutcome | null {
    if (this.readState === "ready") return null;
    const message = this.readState === "stale"
      ? "标记已提交但尚未刷新成功；请先重试读取标记"
      : this.readState === "failed"
        ? "标记暂不可读取，请先重试读取"
        : "标记尚未读取完成，请稍后重试";
    return { kind: "blocked", reason: "unread", message };
  }

  /** 单张改标：已确认配对写共享目标，其余按本文件身份写独立标记。 */
  async applySingle(photoId: string, flag?: FlagCode, options: ApplySingleOptions = {}): Promise<OperationOutcome> {
    const busy = this.blockedWhileBusy();
    if (busy) return busy;
    const unread = this.blockedWhenUnread();
    if (unread) return unread;
    const source = this.currentSourceSnapshot();
    if (!source?.workspaceId) {
      return { kind: "blocked", reason: "no-source", message: "当前没有选片来源" };
    }
    const entries = this.deps.readEntries();
    const entry = entries.find((e) => e.photoId === photoId)
      ?? entries.find((e) => e.members.some((m) => m.photoId === photoId));
    const targetFlag: FlagCode = flag ?? nextFlag(flagOf(this.marks, photoId));
    const item: MarkCommandItem = entry?.pair
      ? { kind: "pair", pairId: entry.pair.pairId, expectedRevision: entry.pair.revision, flag: targetFlag }
      : { kind: "file", photoId, expectedRevision: entry?.revision ?? 0, flag: targetFlag };
    const flags: Record<string, FlagCode> = { [photoId]: targetFlag };
    const revisions: Record<string, number> = {};
    if (entry?.pair) {
      for (const member of entry.members) {
        flags[member.photoId] = targetFlag;
        revisions[member.photoId] = entry.pair.revision + 1;
      }
    } else {
      revisions[photoId] = (entry?.revision ?? 0) + 1;
    }
    return this.submit(source, {
      items: [item],
      flags,
      revisions,
      signature: this.deps.readSignature(),
      advanceTo: options.advanceTo ?? null,
      seen: options.seen ?? null,
      updatesUndo: true,
      single: true,
      flag: targetFlag,
    });
  }

  /** 批量改标：按实际结果成员计算目标，排除已是目标状态，只提交可写范围。 */
  async applyBatch(flag: FlagCode): Promise<OperationOutcome> {
    const busy = this.blockedWhileBusy();
    if (busy) return busy;
    const unread = this.blockedWhenUnread();
    if (unread) return unread;
    const source = this.currentSourceSnapshot();
    if (!source?.workspaceId) {
      return { kind: "blocked", reason: "no-source", message: "当前没有选片来源" };
    }
    const plan = this.planBatch(flag);
    if (plan.targetCount === 0) {
      const reason: OperationBlockedReason = plan.hidden.length + plan.hiddenShared.length > 0
        ? "all-hidden"
        : "none-checked";
      const message = batchPlanBlockedReason(plan, flag);
      return { kind: "blocked", reason, message };
    }
    const frozenPlan = this.planBatch(flag);
    if (frozenPlan.writable.length === 0) {
      const message = batchPlanBlockedReason(frozenPlan, flag);
      return { kind: "blocked", reason: "already-target", message };
    }
    // 提交前先显示会改的张数、已是目标状态和隐藏勾选。
    this.setNotice(batchPlanNotice(flag, frozenPlan));
    const items: MarkCommandItem[] = [];
    const flags: Record<string, FlagCode> = {};
    const revisions: Record<string, number> = {};
    for (const planned of frozenPlan.writable) {
      if (planned.target.kind === "pair") {
        items.push({ ...planned.target, flag });
        for (const id of planned.photoIds) {
          flags[id] = flag;
          revisions[id] = planned.target.expectedRevision + 1;
        }
      } else {
        items.push({ ...planned.target, flag });
        flags[planned.target.photoId] = flag;
        revisions[planned.target.photoId] = planned.target.expectedRevision + 1;
      }
    }
    return this.submit(source, {
      items,
      flags,
      revisions,
      signature: this.deps.readSignature(),
      advanceTo: null,
      updatesUndo: true,
      single: false,
      flag,
    });
  }

  /** 显式确认配对共享标记：单独提交关系确认，不覆盖普通改标撤回记录。 */
  async confirmPair(
    target: { rawId: string; jpegId: string },
    flag: FlagCode,
  ): Promise<OperationOutcome> {
    const busy = this.blockedWhileBusy();
    if (busy) return busy;
    const unread = this.blockedWhenUnread();
    if (unread) return unread;
    const source = this.currentSourceSnapshot();
    if (!source?.workspaceId) {
      return { kind: "blocked", reason: "no-source", message: "当前没有选片来源" };
    }
    const entries = this.deps.readEntries();
    const rawEntry = entries.find((e) => e.photoId === target.rawId);
    const resolved = resolvePairConfirm(entries, target.rawId, target.jpegId, rawEntry?.suggestedPair ?? null);
    if (!resolved.ok) {
      const message = resolved.reason === "already-paired"
        ? "这对照片已确认配对或关系已变化，已刷新最新状态"
        : resolved.reason === "candidate-changed"
          ? "候选配对已变化，请按最新候选核对"
          : "照片已不在当前清单中";
      return { kind: "blocked", reason: resolved.reason, message };
    }
    const item = confirmPairItem(resolved.target, entries, flag);
    if (!item) {
      return { kind: "blocked", reason: "candidate-changed", message: "配对候选已变化，请重新核对" };
    }
    return this.submit(source, {
      items: [item],
      flags: { [item.rawId]: flag, [item.jpegId]: flag },
      revisions: {},
      signature: this.deps.readSignature(),
      advanceTo: null,
      updatesUndo: false,
      single: true,
      flag,
      confirm: true,
    });
  }

  /** 撤回当前来源最近一次普通改标；区分无记录与冲突并保留最新已保存值。 */
  async undo(): Promise<UndoOutcome> {
    if (this.busy) {
      const label = this.busy === "saving" ? "正在保存标记" : "正在撤回";
      return { kind: "blocked", reason: "busy", message: `${label}，完成后再撤回` };
    }
    if (this.readState !== "ready") {
      const unread = this.blockedWhenUnread();
      return unread
        ? { kind: "blocked", reason: "unread", message: unread.message }
        : { kind: "blocked", reason: "unread", message: "标记暂不可读取，请先重试读取" };
    }
    const source = this.currentSourceSnapshot();
    if (!source?.workspaceId) {
      return { kind: "blocked", reason: "no-source", message: "当前没有选片来源" };
    }
    const epoch = this.sourceEpoch;
    this.setBusy("undoing");
    try {
      const receipt = (await this.deps.invoke("prod_curation_undo_marks", {
        scope: source.workspaceId,
        bindingGeneration: source.bindingGeneration,
      })) as MarkUndoReceipt | null | undefined;
      if (epoch !== this.sourceEpoch || !this.sameSource(source)) {
        this.setBusy(null);
        this.setNotice(null);
        return { kind: "stale-source", message: "来源已变化，撤回结果未写入当前来源" };
      }
      const outcome = receipt?.outcome
        ?? (receipt?.undone ? "undone" : "none");
      this.setBusy(null);
      if (outcome === "none") {
        this.marks = { ...this.marks, canUndo: false };
        this.setNotice(null);
        this.deps.onState?.();
        return { kind: "none", message: "没有可撤回的改标" };
      }
      if (outcome === "conflict") {
        this.marks = { ...this.marks, canUndo: false };
        this.setNotice(null);
        const back = await this.load();
        this.deps.onState?.();
        return {
          kind: "conflict",
          message: back.ok
            ? "撤回冲突：目标已被新提交或配对变化更新，保留最新已保存值"
            : "撤回冲突：目标已被更新，最新标记读取失败，请重试读取",
          readbackFailed: !back.ok,
        };
      }
      // undone：回读最新标记投影。
      const back = await this.load();
      this.marks = { ...this.marks, canUndo: false, lastUndone: true };
      this.setNotice(null);
      this.deps.onState?.();
      return {
        kind: "undone",
        message: back.ok ? "已撤回上次改标" : "已撤回上次改标；标记刷新失败，等待刷新",
        readbackFailed: !back.ok,
      };
    } catch (error) {
      this.setBusy(null);
      this.setNotice(null);
      const code = errorCode(error);
      if (epoch !== this.sourceEpoch || !this.sameSource(source) || code.includes("service.stale.workspace")) {
        return { kind: "stale-source", message: "来源已变化，撤回未生效" };
      }
      this.error = `${code}：撤回失败`;
      this.deps.onState?.();
      return { kind: "failed", message: this.error };
    }
  }

  private async submit(source: MarkSource, submission: Submission): Promise<OperationOutcome> {
    const epoch = this.sourceEpoch;
    const signature = submission.signature;
    const frozen = freezeBatch(this.marks, {
      scope: source.workspaceId ?? "",
      bindingGeneration: source.bindingGeneration,
      targets: submission.items,
      signature,
      advanceTo: submission.advanceTo,
    });
    this.marks = frozen.state;
    this.error = null;
    this.setBusy("saving");
    if (submission.single) this.setNotice(null);
    try {
      const receipt = (await this.deps.invoke("prod_curation_apply_marks", {
        req: {
          ...frozen.request,
          ...(submission.seen ? { seen: submission.seen } : {}),
        },
      })) as MarkApplyReceipt | null | undefined;
      if (epoch !== this.sourceEpoch || !this.sameSource(source)) {
        this.setBusy(null);
        this.setNotice(null);
        return { kind: "stale-source", message: "来源已变化，旧提交未写入当前来源" };
      }
      const applied = typeof receipt?.applied === "number" ? receipt.applied : submission.items.length;
      // 同一来源下，即使查询或焦点已切换也刷新标记；自动前进另按用户意图判定。
      const adopted = adoptBatch(this.marks, frozen.intent, { applied }, {
        signature: this.deps.readSignature(),
        flags: submission.flags,
        revisions: submission.revisions,
      });
      const stillSameIntent = this.deps.readSignature() === signature;
      const advanceTo = submission.single && !submission.confirm && applied > 0 && stillSameIntent
        ? submission.advanceTo
        : null;
      this.marks = {
        ...adopted.state,
        pending: null,
        ...(submission.updatesUndo && applied > 0 ? { canUndo: true } : {}),
      };
      this.setBusy(null);
      this.setNotice(null);
      this.deps.onState?.();
      const baseMessage = submission.confirm
        ? `已确认共享标记：${MARK_LABEL[submission.flag] ?? "未标记"}`
        : submission.single
          ? (applied > 0
            ? `已标记为「${MARK_LABEL[submission.flag] ?? "未标记"}」`
            : "标记没有实际变更")
          : `已改标 ${applied} 个目标`;
      const back = await this.load();
      if (!back.ok && !back.stale) {
        // 写入已成功但读回失败：明确说明已提交、等待刷新，后续写入先要求重试读取。
        this.readState = "stale";
        this.error = "已提交；标记刷新失败，等待刷新";
        this.deps.onState?.();
        return {
          kind: "applied",
          applied,
          advanceTo,
          readbackFailed: true,
          message: `${baseMessage}；标记刷新失败，等待刷新`,
        };
      }
      return { kind: "applied", applied, advanceTo, readbackFailed: false, message: baseMessage };
    } catch (error) {
      this.setBusy(null);
      this.setNotice(null);
      const code = errorCode(error);
      if (epoch !== this.sourceEpoch || !this.sameSource(source) || code.includes("service.stale.workspace")) {
        return { kind: "stale-source", message: "来源已变化，旧提交未写入当前来源" };
      }
      if (code.includes("service.archive.stale_write") || code.includes("service.stale.")) {
        this.marks = rejectBatch(this.marks, frozen.intent);
        this.deps.onState?.();
        const back = await this.load();
        this.deps.onState?.();
        return {
          kind: "conflict",
          message: back.ok
            ? "标记已被其他操作更新，已刷新最新标记，请重试"
            : "标记已被其他操作更新；最新标记读取失败，请重试读取",
        };
      }
      this.marks = rejectBatch(this.marks, frozen.intent);
      this.error = `${code}：标记未保存`;
      this.deps.onState?.();
      return { kind: "failed", message: this.error };
    }
  }
}

export { MARK, sourceSignature, type MarkTarget };
