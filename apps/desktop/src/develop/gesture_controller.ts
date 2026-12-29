// V4-05 · 正式修图手势控制器（严格 TS）。
//
// 用同一身份把一次拖动（或一次数值/复位提交）绑定到：激活、原片、编辑上下文、
// 开始登记的手势令牌、最新有效输入与可判别的确认结果。
// - 控件即时回显由调用方完成；控制器合并草稿（一在途、一可替换待办），
//   较慢的 begin/apply 回执不会回拨更新的输入（`DraftReceipt.latest`）。
// - 确认结算与清晰帧等待拆开：`finish()` 只等账本/快照/保存登记，清晰帧由回调独立请求。
// - 重复结束复用同一结算；回执丢失时按原身份查结算；账本已推进但快照未发布时
//   可补齐发布而不重复写历史；无法归属时保留未明，允许回原片核对。
// - 前一确认在途时，紧接着的手势可以先回显并封存自己的输入，等前一结算后才以
//   实际确认值为基线登记下一笔；前一状态未明时保留待处理输入并提示核对。

import { createPatchQueue } from "../shared/patch_queue.js";
import type { PatchQueue } from "../shared/patch_queue.js";

export type GesturePatch = { kind: string } & Record<string, unknown>;

export interface GestureToken {
  session: number;
  gesture: number;
}

export type SettleStatus =
  | "confirmed"
  | "unchanged"
  | "cancelled"
  | "rejected"
  | "unsettled"
  | "unknown";

export interface SettleResult {
  status: SettleStatus;
  intent: number;
  activation: number;
  session: number | null;
  gesture: number | null;
  revision: number | null;
  imagingId: string | null;
  document: unknown | null;
  renderGeneration: number | null;
  save: unknown;
  reason: string | null;
  published: boolean;
  from: "commit" | "query" | "local";
}

export interface DraftReceipt {
  intent: number;
  seq: number;
  draft: unknown;
  renderGeneration: number | null;
  /** 回执对应最新本地输入且仍是当前手势：可回写控件；否则只更新内部草稿态。 */
  latest: boolean;
}

export interface GestureView {
  intent: number;
  session: number | null;
  gesture: number | null;
  activation: number;
  /** 已接纳的最后补丁序号（候选帧按它配对）。 */
  patchSeq: number;
  /** 本手势迄今为止是否只含全局参数补丁（全局曝光候选接纳资格）。 */
  globalOnly: boolean;
}

export interface GestureControllerDeps {
  invoke(cmd: string, args?: Record<string, unknown>): Promise<unknown>;
  readActivation(): number;
  readSourceId(): string | null;
  readEditContext(): number;
  /** FIX10：确认时捕获完整身份上下文（真实桌面提供；测试替身可省略）。 */
  readConfirmIdentity?(): Record<string, unknown>;
  requestPreview(): Promise<unknown> | unknown;
  requestClearFrame(): Promise<unknown> | unknown;
  trace?(event: string, fields?: Record<string, unknown>): void;
  onGestureChange?(view: GestureView | null): void;
  onDraft?(receipt: DraftReceipt): void;
  onConfirmed?(result: SettleResult): void;
  onSettled?(result: SettleResult): void;
  /** 手势封存（松手/提交）后同步登记其结算 promise，供上下文切换与导出守卫等待。 */
  onSealed?(promise: Promise<SettleResult>): void;
  onUnknown?(result: SettleResult): void;
  onError?(error: unknown): void;
}

export interface GestureController {
  apply(patches: GesturePatch[] | null | undefined, options?: { commit?: boolean }): Promise<unknown>;
  ensure(): Promise<GestureView>;
  finish(): Promise<SettleResult | null>;
  cancel(): Promise<void>;
  awaitSettleDecision(): Promise<SettleResult | null>;
  retryUncertain(): Promise<SettleResult | null>;
  resetLocal(): void;
  readonly activeGesture: GestureView | null;
  readonly pendingPromise: Promise<unknown> | null;
  readonly hasUnsealed: boolean;
  readonly uncertainResult: SettleResult | null;
  readonly lastSettlement: SettleResult | null;
}

interface Awaitable {
  promise: Promise<void>;
  resolve: () => void;
}

function deferred(): Awaitable {
  let resolve!: () => void;
  const promise = new Promise<void>((r) => {
    resolve = r;
  });
  return { promise, resolve };
}

function numberOrNull(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

function stringOrNull(value: unknown): string | null {
  return typeof value === "string" ? value : null;
}

function errorText(error: unknown): string {
  const message = (error as { message?: unknown } | null)?.message ?? error;
  return String(message ?? "").replace(/[\r\n]/g, " ").slice(0, 160);
}

function errorCode(error: unknown): string {
  const text = errorText(error);
  const match = /(?:service|export|gesture|io|document)[.\w-]+/.exec(text);
  return match ? match[0] : text || "gesture.error";
}

interface PatchBatch {
  patches: GesturePatch[];
  /** 本地输入版本：回执是否对应当前最新输入的判据。 */
  version: number;
  kinds: string;
}

interface GestureState {
  intent: number;
  activation: number;
  sourceId: string | null;
  editContext: number;
  prev: Promise<unknown> | null;
  token: GestureToken | null;
  tokenPromise: Promise<GestureToken> | null;
  seq: number;
  inputVersion: number;
  sealed: boolean;
  cancelled: boolean;
  finalized: boolean;
  finishPromise: Promise<SettleResult> | null;
  lastResult: SettleResult | null;
  rejectedError: unknown;
  globalOnly: boolean;
  cancelSignal: Awaitable;
  queue: PatchQueue<PatchBatch, SettleResult>;
}

const SETTLE_STATUSES: readonly SettleStatus[] = [
  "confirmed",
  "unchanged",
  "cancelled",
  "rejected",
  "unsettled",
  "unknown",
];

const GLOBAL_GESTURE_KINDS = new Set([
  "global", "curve", "mix", "lightColor", "hdr", "lutStack", "creativeStyle",
]);

export function createGestureController(deps: GestureControllerDeps): GestureController {
  let intentCounter = 0;
  let inputVersionCounter = 0;
  let current: GestureState | null = null;
  let lastSettlement: SettleResult | null = null;
  let uncertain: { gesture: GestureState; result: SettleResult } | null = null;
  let uncertainGate: Awaitable | null = null;

  function viewOf(g: GestureState): GestureView {
    return {
      intent: g.intent,
      session: g.token?.session ?? null,
      gesture: g.token?.gesture ?? null,
      activation: g.activation,
      patchSeq: g.seq,
      globalOnly: g.globalOnly,
    };
  }

  function notifyGesture(): void {
    deps.onGestureChange?.(current ? viewOf(current) : null);
  }

  function makeResult(
    g: GestureState,
    status: SettleStatus,
    fields: Partial<SettleResult> = {},
  ): SettleResult {
    return {
      status,
      intent: g.intent,
      activation: g.activation,
      session: g.token?.session ?? null,
      gesture: g.token?.gesture ?? null,
      revision: null,
      imagingId: null,
      document: null,
      renderGeneration: null,
      save: null,
      reason: null,
      published: false,
      from: "local",
      ...fields,
    };
  }

  function interpret(raw: unknown, g: GestureState, from: "commit" | "query"): SettleResult {
    const obj = raw && typeof raw === "object" ? (raw as Record<string, unknown>) : {};
    const rawStatus = typeof obj.status === "string"
      ? obj.status
      : obj.outcome === "committed" ? "confirmed" : "unchanged";
    const status: SettleStatus = SETTLE_STATUSES.includes(rawStatus as SettleStatus)
      ? (rawStatus as SettleStatus)
      : "unknown";
    return makeResult(g, status, {
      revision: numberOrNull(obj.revision),
      imagingId: stringOrNull(obj.imagingId),
      document: obj.document ?? null,
      renderGeneration: numberOrNull(obj.renderGeneration),
      save: obj.save ?? null,
      reason: obj.reason == null ? null : String(obj.reason),
      published: obj.published === true,
      from,
    });
  }

  function resolveGate(): void {
    if (uncertainGate) {
      uncertainGate.resolve();
      uncertainGate = null;
    }
  }

  async function barrier(g: GestureState): Promise<void> {
    if (g.prev) {
      await Promise.race([g.prev.then(() => undefined, () => undefined), g.cancelSignal.promise]);
    }
    if (g.cancelled) return;
    if (uncertainGate) {
      await Promise.race([uncertainGate.promise, g.cancelSignal.promise]);
    }
  }

  function requestToken(g: GestureState): Promise<GestureToken> {
    if (!g.tokenPromise) {
      g.tokenPromise = (async () => {
        await barrier(g);
        if (g.cancelled) throw new Error("gesture.cancelled");
        const raw = await deps.invoke("prod_gesture_begin_intent", {
          req: { intent: g.intent, activation: g.activation },
        });
        const obj = raw && typeof raw === "object" ? (raw as Record<string, unknown>) : {};
        const token: GestureToken = {
          session: numberOrNull(obj.session) ?? 0,
          gesture: numberOrNull(obj.gesture) ?? 0,
        };
        g.token = token;
        deps.trace?.("gesture", { intent: g.intent, phase: "begin", source: g.sourceId });
        if (current === g) notifyGesture();
        return token;
      })();
      // 不让后台 begin 的拒绝变成未处理拒绝；由 sendPatch 的 await 处理。
      g.tokenPromise.catch(() => undefined);
    }
    return g.tokenPromise;
  }

  async function sendPatch(g: GestureState, batch: PatchBatch): Promise<void> {
    await barrier(g);
    if (g.cancelled) return;
    const token = await requestToken(g);
    if (g.cancelled) return;
    const { patches, kinds } = batch;
    const seq = g.seq + 1;
    const contextAtSend = deps.readEditContext();
    let out: Record<string, unknown>;
    try {
      const raw = await deps.invoke("prod_gesture_apply_intent", {
        req: { token, intent: g.intent, seq, patches, activation: g.activation },
      });
      out = raw && typeof raw === "object" ? (raw as Record<string, unknown>) : {};
    } catch (error) {
      deps.trace?.("candidate", {
        intent: g.intent, seq, phase: "rejected", kinds, error: errorText(error),
      });
      if (seq === 1) {
        // 首批非法：Rust 已作废该意图。本地不留草稿，下一次输入重新登记。
        g.rejectedError = error;
        g.cancelled = true;
        g.cancelSignal.resolve();
        g.queue.discard();
        if (current === g) {
          current = null;
          notifyGesture();
        }
      }
      throw error;
    }
    g.seq = seq;
    deps.trace?.("candidate", {
      intent: g.intent, seq, phase: "accepted",
      generation: numberOrNull(out.renderGeneration) ?? 0, kinds,
    });
    if (current === g && !g.sealed) notifyGesture();
    if (g.cancelled || current !== g) return; // 迟到回执不得回填草稿或回显控件
    // 发送后编辑上下文已推进（切工具/选区/取景）：草稿不回填（与旧守卫一致）。
    if (deps.readEditContext() !== contextAtSend) return;
    // 回执对应的是最新输入（此后没有更新的本地输入/松手）才允许回写控件。
    const latest = !g.sealed && g.inputVersion === batch.version;
    deps.onDraft?.({
      intent: g.intent,
      seq,
      draft: out.draft,
      renderGeneration: numberOrNull(out.renderGeneration),
      latest,
    });
  }

  async function querySettlement(g: GestureState): Promise<SettleResult | null> {
    if (!g.token) return null;
    try {
      const raw = await deps.invoke("prod_gesture_settle_status", {
        req: { token: g.token, intent: g.intent, activation: g.activation },
      });
      return interpret(raw, g, "query");
    } catch {
      return null;
    }
  }

  async function commitOnce(g: GestureState): Promise<SettleResult> {
    await barrier(g);
    if (g.cancelled) return makeResult(g, "cancelled");
    let token = g.token;
    if (!token && g.tokenPromise) {
      token = await g.tokenPromise.catch(() => null);
    }
    if (!token) {
      // 封存时还没有登记过意图（从未送入有效输入）：按无变化收尾，不建修订。
      return makeResult(g, "unchanged", { revision: null });
    }
    let result: SettleResult;
    try {
      const req: Record<string, unknown> = { token, intent: g.intent, activation: g.activation };
      const identity = deps.readConfirmIdentity?.();
      if (identity) req.confirm = { ...identity, activation: g.activation };
      const raw = await deps.invoke("prod_gesture_commit_intent", { req });
      result = interpret(raw, g, "commit");
    } catch (error) {
      const queried = await querySettlement(g);
      const reason = errorCode(error);
      if (queried && queried.status !== "unknown") {
        result = queried;
      } else if (reason.startsWith("service.")) {
        // 服务侧明确拒绝（基线/身份过期等）时账本尚未写入；按拒绝收尾并撤销仍持有的意图，
        // 不能让未明闸门永久拦住后续输入。
        void deps.invoke("prod_gesture_cancel_intent", {
          req: { intent: g.intent, activation: g.activation },
        }).catch(() => undefined);
        result = makeResult(g, "rejected", { reason, from: "query" });
      } else {
        result = queried ?? makeResult(g, "unknown", { reason, from: "query" });
      }
    }
    if (result.status === "unsettled") {
      // 账本已推进但快照未发布：再按原身份查一次，可由服务补齐发布。
      const retried = await querySettlement(g);
      if (retried) result = retried;
    }
    return result;
  }

  function finalize(g: GestureState, result: SettleResult): SettleResult {
    if (g.finalized) return g.lastResult ?? result;
    g.finalized = true;
    g.lastResult = result;
    lastSettlement = result;
    deps.trace?.("finish", {
      intent: g.intent, phase: "commit",
      generation: result.renderGeneration ?? 0, revision: result.revision ?? 0,
    });
    if (current === g) {
      current = null;
      notifyGesture();
    }
    const clearFrame = () => {
      void Promise.resolve(deps.requestClearFrame?.()).catch(() => undefined);
    };
    if (result.status === "confirmed" || result.status === "unchanged") {
      deps.onConfirmed?.(result);
      clearFrame();
    } else if (result.status === "cancelled") {
      clearFrame();
    } else if (result.status === "rejected") {
      clearFrame();
    } else {
      // unsettled / unknown：保留为未明，等原身份核对；下一笔待处理输入暂缓登记。
      uncertain = { gesture: g, result };
      if (!uncertainGate) uncertainGate = deferred();
      deps.onUnknown?.(result);
    }
    deps.onSettled?.(result);
    return result;
  }

  function seal(g: GestureState): Promise<SettleResult> {
    if (g.finishPromise) return g.finishPromise;
    g.sealed = true;
    const raw = g.queue.finish();
    const settled = raw.then(
      (result) => finalize(g, g.cancelled ? makeResult(g, "cancelled") : (result ?? makeResult(g, "unknown", { from: "local" }))),
      (error) => finalize(g, makeResult(g, "rejected", {
        reason: g.rejectedError ? errorCode(g.rejectedError) : errorCode(error),
      })),
    );
    g.finishPromise = settled;
    deps.onSealed?.(settled);
    return settled;
  }

  function createGesture(activation: number, prev: Promise<unknown> | null): GestureState {
    intentCounter += 1;
    const g: GestureState = {
      intent: intentCounter,
      activation,
      sourceId: deps.readSourceId(),
      editContext: deps.readEditContext(),
      prev,
      token: null,
      tokenPromise: null,
      seq: 0,
      inputVersion: 0,
      sealed: false,
      cancelled: false,
      finalized: false,
      finishPromise: null,
      lastResult: null,
      rejectedError: null,
      globalOnly: true,
      cancelSignal: deferred(),
      queue: null as unknown as PatchQueue<PatchBatch, SettleResult>,
    };
    g.queue = createPatchQueue<PatchBatch, SettleResult>({
      sendPatch: (batch) => sendPatch(g, batch),
      commit: () => commitOnce(g),
      requestPreview: () => deps.requestPreview(),
    });
    return g;
  }

  function ensureInputGesture(): GestureState {
    const activation = deps.readActivation();
    const existing = current;
    if (existing && !existing.cancelled && !existing.sealed && existing.activation === activation) {
      return existing;
    }
    if (existing && existing.activation !== activation && !existing.sealed) {
      // 激活已换而旧拖动尚未松手：按既有取消规则处理（不阻塞新激活）。
      const stale = existing;
      stale.cancelled = true;
      stale.cancelSignal.resolve();
      stale.queue.discard();
      if (current === stale) current = null;
      void deps.invoke("prod_gesture_cancel_intent", {
        req: { intent: stale.intent, activation: stale.activation },
      }).catch(() => undefined);
      const promise = finalize(stale, makeResult(stale, "cancelled"));
      stale.finishPromise = Promise.resolve(promise);
    }
    const previous = existing && existing.finishPromise ? existing.finishPromise : null;
    const g = createGesture(activation, previous);
    current = g;
    notifyGesture();
    return g;
  }

  async function retryUncertainInternal(): Promise<SettleResult | null> {
    const pending = uncertain;
    if (!pending) return null;
    const { gesture: g } = pending;
    if (g.activation !== deps.readActivation()) {
      // 已离开原激活：无法再归属原记录，放行后续，允许回原片核对。
      uncertain = null;
      resolveGate();
      return pending.result;
    }
    const queried = await querySettlement(g);
    if (!queried) {
      deps.onUnknown?.(pending.result);
      return null;
    }
    if (queried.status === "unknown" || queried.status === "unsettled") {
      uncertain = { gesture: g, result: queried };
      deps.onUnknown?.(queried);
      return null;
    }
    uncertain = null;
    resolveGate();
    lastSettlement = queried;
    if (queried.status === "confirmed" || queried.status === "unchanged") {
      deps.onConfirmed?.(queried);
      void Promise.resolve(deps.requestClearFrame?.()).catch(() => undefined);
    }
    deps.onSettled?.(queried);
    return queried;
  }

  function apply(
    patches: GesturePatch[] | null | undefined,
    options: { commit?: boolean } = {},
  ): Promise<unknown> {
    if (!patches || patches.length === 0) return Promise.resolve();
    const g = ensureInputGesture();
    inputVersionCounter += 1;
    g.inputVersion = inputVersionCounter;
    // 光色视图里的全局参数、曲线、混色、光色段与 HDR 高光都是全图逐像素项；
    // 它们沿用同一手势候选接纳，避免拖动中间补丁推进编辑代次把在途帧全部作废。
    if (!patches.every((patch) => GLOBAL_GESTURE_KINDS.has(patch.kind))) g.globalOnly = false;
    const kinds = patches.map((patch) => patch.kind).join(",");
    deps.trace?.("candidate", {
      intent: g.intent, seq: g.seq + 1, phase: "enqueued", kinds,
    });
    const batch: PatchBatch = { patches, version: inputVersionCounter, kinds };
    if (uncertain) void retryUncertainInternal();
    if (options.commit) {
      g.sealed = true;
      g.queue.apply(batch, { commit: true });
      const settled = seal(g);
      return settled.then((result) => {
        if (result.status === "rejected" || result.status === "unsettled" || result.status === "unknown") {
          throw new Error(result.reason || `gesture.${result.status}`);
        }
        return result;
      });
    }
    return g.queue.apply(batch);
  }

  function finish(): Promise<SettleResult | null> {
    const g = current;
    if (!g) {
      // 重复结束事件：复用本次/最近结算。
      if (uncertain) return retryUncertainInternal().then((resolved) => resolved ?? uncertain?.result ?? null);
      return Promise.resolve(lastSettlement);
    }
    if (g.finishPromise) return g.finishPromise;
    deps.trace?.("finish", { intent: g.intent, phase: "release" });
    const settled = seal(g);
    if (uncertain) void retryUncertainInternal();
    return settled;
  }

  async function cancel(): Promise<void> {
    const g = current;
    if (!g) return;
    if (g.sealed) {
      // 已松手的确认在途：不撤销确认，等它结算；但处于挂起（前一未明）时允许取消。
      if (g.finalized) return;
      if (!uncertainGate) {
        await g.finishPromise;
        return;
      }
    }
    if (g.cancelled) return;
    g.cancelled = true;
    g.cancelSignal.resolve();
    deps.trace?.("cancel", { intent: g.intent, phase: "begin" });
    g.queue.discard();
    if (current === g) {
      current = null;
      notifyGesture();
    }
    // 取消可早于 begin 抵达（墓碑），迟到 begin 被拒；命令按既有串行语义发送。
    const cancelInvoke = (async () => {
      if (g.tokenPromise) await g.tokenPromise.catch(() => undefined);
      try {
        await deps.invoke("prod_gesture_cancel_intent", {
          req: { intent: g.intent, activation: g.activation },
        });
      } catch {
        // 激活已变或命令失败：本地仍恢复确认值。
      }
    })();
    if (g.finishPromise) {
      await g.finishPromise;
      await cancelInvoke;
      return;
    }
    const settled = cancelInvoke.then(() => finalize(g, makeResult(g, "cancelled")));
    g.finishPromise = settled;
    await settled;
  }

  async function awaitSettleDecision(): Promise<SettleResult | null> {
    // 有未明结算时先按原身份核对一次；仍不可判别就直接返回未明，不无限等待挂起的下一次手势。
    if (uncertain) {
      const retried = await retryUncertainInternal();
      if (!retried) return uncertain?.result ?? null;
    }
    for (let guard = 0; guard < 8; guard += 1) {
      if (uncertain) {
        const retried = await retryUncertainInternal();
        if (!retried) return uncertain?.result ?? null;
        continue;
      }
      const pending = current;
      if (!pending || pending.finalized) break;
      if (!pending.sealed) {
        if (pending.cancelled) {
          current = null;
          notifyGesture();
          continue;
        }
        await cancel();
        continue;
      }
      await pending.finishPromise;
    }
    if (uncertain) {
      const retried = await retryUncertainInternal();
      return retried ?? uncertain?.result ?? null;
    }
    return lastSettlement;
  }

  async function ensure(): Promise<GestureView> {
    const g = ensureInputGesture();
    await requestToken(g).catch(() => undefined);
    return viewOf(g);
  }

  function resetLocal(): void {
    if (current) {
      current.cancelled = true;
      current.cancelSignal.resolve();
      current.queue.discard();
      current = null;
    }
    if (uncertain && uncertain.gesture.activation !== deps.readActivation()) {
      uncertain = null;
      resolveGate();
    }
    if (!uncertain) resolveGate();
    notifyGesture();
  }

  return {
    apply,
    ensure,
    finish,
    cancel,
    awaitSettleDecision,
    retryUncertain: retryUncertainInternal,
    resetLocal,
    get activeGesture(): GestureView | null {
      return current ? viewOf(current) : null;
    },
    get pendingPromise(): Promise<unknown> | null {
      if (!current || current.token) return null;
      return current.tokenPromise;
    },
    get hasUnsealed(): boolean {
      return Boolean(current && !current.sealed);
    },
    get uncertainResult(): SettleResult | null {
      return uncertain?.result ?? null;
    },
    get lastSettlement(): SettleResult | null {
      return lastSettlement;
    },
  };
}
