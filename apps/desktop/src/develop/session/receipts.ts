// FIX10 · 修图会话回执接纳：同一激活、同一版本只接受可证实的单调确认头。
// 修订令牌按不透明值处理；请求序号只作同修订与迟到结果的次序判定，较旧服务修订不得覆盖新头。
// 开图、换版或换图显式换代会推进 generation，旧代次回执一律丢弃。

export interface SessionHead {
  generation: number;
  activation: number;
  workspaceId: string;
  photoId: string;
  sourceId: string;
  sourceSha256: string;
  variantId: string;
  revision: number;
  revisionToken: string;
  appliedSeq: number;
}

export interface SessionSeed {
  activationId?: number | null;
  workspaceId?: string | null;
  photoId?: string | null;
  sourceId?: string | null;
  sourceSha256?: string | null;
  revision?: number | null;
  variant?: { variantId?: string | null; revisionToken?: string | null } | null;
}

export interface IdentityReceipt {
  activationId?: number | null;
  workspaceId?: string | null;
  photoId?: string | null;
  currentPhotoId?: string | null;
  sourceId?: string | null;
  sourceSha256?: string | null;
  variantId?: string | null;
  revision?: number | null;
  revisionToken?: string | null;
}

export type RejectReason =
  | "activation"
  | "generation"
  | "workspace"
  | "photo"
  | "source"
  | "variant"
  | "revision"
  | "order"
  | "empty";

export type AdmissionResult =
  | { ok: true; changed: boolean; backfilled: boolean; head: SessionHead }
  | { ok: false; reason: RejectReason };

function text(value: unknown): string {
  if (typeof value === "string") return value;
  if (value == null) return "";
  return String(value);
}

function revisionOf(value: unknown): number | null {
  if (value == null || value === "") return null;
  const parsed = Number(value);
  return Number.isFinite(parsed) && parsed >= 0 ? Math.trunc(parsed) : null;
}

function headOf(seed: SessionSeed, generation: number): SessionHead {
  const variant = seed.variant ?? null;
  return {
    generation,
    activation: revisionOf(seed.activationId) ?? 0,
    workspaceId: text(seed.workspaceId),
    photoId: text(seed.photoId),
    sourceId: text(seed.sourceId),
    sourceSha256: text(seed.sourceSha256).toLowerCase(),
    variantId: text(variant?.variantId),
    revision: revisionOf(seed.revision) ?? 0,
    revisionToken: text(variant?.revisionToken),
    appliedSeq: 0,
  };
}

export function createSessionAdmission() {
  let head = headOf({}, 0);
  let seqCounter = 0;

  return {
    nextRequest(): number {
      seqCounter += 1;
      return seqCounter;
    },

    generation(): number {
      return head.generation;
    },

    snapshot(): SessionHead {
      return { ...head };
    },

    /** 新开图、换版或显式切代：重置头并推进 generation，丢弃在途旧回执。 */
    reset(seed: SessionSeed): SessionHead {
      head = headOf(seed ?? {}, head.generation + 1);
      return { ...head };
    },

    /** 已由确认/撤销/重做推进到的新修订：只抬高已知修订，不提前改版本或令牌。 */
    observeHead(activationId: number | null | undefined, revision: number | null | undefined): boolean {
      const activation = revisionOf(activationId);
      const next = revisionOf(revision);
      if (activation == null || next == null || activation !== head.activation) return false;
      if (next <= head.revision) return false;
      head = { ...head, revision: next };
      return true;
    },

    admit(
      receipt: IdentityReceipt | null | undefined,
      request: { seq: number; generation?: number },
    ): AdmissionResult {
      if (request.generation != null && request.generation !== head.generation) {
        return { ok: false, reason: "generation" };
      }
      const seq = revisionOf(request.seq) ?? 0;
      const activation = revisionOf(receipt?.activationId);
      if (activation == null || activation !== head.activation) {
        return { ok: false, reason: "activation" };
      }
      const workspaceId = text(receipt?.workspaceId);
      if (workspaceId && head.workspaceId && workspaceId !== head.workspaceId) {
        return { ok: false, reason: "workspace" };
      }
      const photoId = text(receipt?.photoId ?? receipt?.currentPhotoId);
      if (photoId && head.photoId && photoId !== head.photoId) {
        return { ok: false, reason: "photo" };
      }
      const sourceId = text(receipt?.sourceId);
      if (sourceId && head.sourceId && sourceId !== head.sourceId) {
        return { ok: false, reason: "source" };
      }
      const sourceSha = text(receipt?.sourceSha256).toLowerCase();
      if (sourceSha && head.sourceSha256 && sourceSha !== head.sourceSha256) {
        return { ok: false, reason: "source" };
      }
      const variantId = text(receipt?.variantId);
      if (!variantId) {
        return { ok: false, reason: "empty" };
      }
      const variantChanged = variantId !== head.variantId;
      if (variantChanged && head.variantId) {
        return { ok: false, reason: "variant" };
      }
      const revision = revisionOf(receipt?.revision);
      if (revision == null) {
        return { ok: false, reason: "revision" };
      }
      if (revision < head.revision) {
        return { ok: false, reason: "revision" };
      }
      if (revision === head.revision && seq < head.appliedSeq) {
        return { ok: false, reason: "order" };
      }
      const token = text(receipt?.revisionToken);
      const nextToken = token || (revision === head.revision ? head.revisionToken : "");
      const backfilled = variantChanged && !head.variantId;
      const next: SessionHead = {
        ...head,
        workspaceId: workspaceId || head.workspaceId,
        photoId: photoId || head.photoId,
        sourceId: sourceId || head.sourceId,
        sourceSha256: sourceSha || head.sourceSha256,
        variantId,
        revision,
        revisionToken: nextToken,
        appliedSeq: Math.max(head.appliedSeq, seq),
      };
      const changed =
        variantChanged
        || next.revision !== head.revision
        || next.revisionToken !== head.revisionToken
        || next.workspaceId !== head.workspaceId
        || next.photoId !== head.photoId
        || next.sourceId !== head.sourceId
        || next.sourceSha256 !== head.sourceSha256;
      head = next;
      return { ok: true, changed, backfilled, head: { ...head } };
    },
  };
}

/** 用已接纳的头覆盖状态中的版本对象；保留服务附加字段供界面显示。 */
export function mergeVariantHead<T extends Record<string, unknown> | null | undefined>(
  previous: T,
  receipt: Record<string, unknown> | null | undefined,
  head: SessionHead,
): Record<string, unknown> {
  return {
    ...(previous ?? {}),
    ...(receipt ?? {}),
    variantId: head.variantId,
    revision: head.revision,
    revisionToken: head.revisionToken,
  };
}

export type SessionAdmission = ReturnType<typeof createSessionAdmission>;
