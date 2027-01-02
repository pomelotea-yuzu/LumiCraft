// V4-24/3.1 · 生成候选原位复核控制器：呈现装配 → 实际帧凭据 → 修边/采用门。
// 纯逻辑与命令边界集中在此，画布与面板只消费状态，不自行拼采用凭据。

export interface GenerativeRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface GenerativePresentCoverage {
  frameWidth: number;
  frameHeight: number;
  originalRect: GenerativeRect;
  sentRect: GenerativeRect | null;
  editableRect: GenerativeRect | null;
}

export interface GenerativePresentAck {
  generation: number;
  draftId: number;
  candidateRevision: number;
  operation: string;
  baselineRevision: number;
  coverage: GenerativePresentCoverage;
}

export interface GenerativeDraftStatus {
  phase: string;
  candidateReady?: boolean;
  candidateRevision: number;
  note?: string;
}

export interface GenerativeDraftViewLike {
  draftId: number;
  operation: string;
  status: GenerativeDraftStatus;
}

export interface GenerativeTrimInput {
  blendRadius?: number | null;
  edgeFeather?: number | null;
  innerSeam?: number | null;
}

export interface PresentFrameClaim {
  planId: string;
  frameSeq: number;
  frameRevision: number;
  editGeneration: number;
  activation: number;
  generation: number;
}

export interface AdoptPresentPayload {
  draftId: number;
  candidateRevision: number;
  presentGeneration: number;
  framePlanId: string;
  frameSeq: number;
  frameRevision: number;
  frameEditGeneration: number;
  frameActivation: number;
}

export interface ReviewControllerOptions {
  invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
  onPresentGeneration: (generation: number) => void;
  onReviewChanged?: () => void;
}

export interface GenerativeReviewController {
  readonly ack: GenerativePresentAck | null;
  readonly claim: PresentFrameClaim | null;
  readonly failed: boolean;
  readonly busy: boolean;
  present: (draft: GenerativeDraftViewLike | null | undefined) => Promise<GenerativePresentAck | null>;
  setFrameAccepted: (accepted: Record<string, unknown> | null | undefined) => void;
  setFrameError: (info: Record<string, unknown> | null | undefined) => void;
  adoptPayload: (draft: GenerativeDraftViewLike | null | undefined) => AdoptPresentPayload | null;
  trim: (draftId: number, input: GenerativeTrimInput) => Promise<GenerativeDraftViewLike | null>;
  clear: () => void;
}

/** 采用凭据只在实际呈现帧与当前候选代次一致时成立。 */
export function buildAdoptPresent(
  ack: GenerativePresentAck | null,
  claim: PresentFrameClaim | null,
  draft: GenerativeDraftViewLike | null | undefined,
): AdoptPresentPayload | null {
  if (!ack || !claim || !draft) return null;
  if (draft.draftId !== ack.draftId || draft.status.phase !== "candidate") return null;
  if (draft.status.candidateRevision !== ack.candidateRevision) return null;
  if (claim.generation !== ack.generation) return null;
  return {
    draftId: ack.draftId,
    candidateRevision: ack.candidateRevision,
    presentGeneration: ack.generation,
    framePlanId: claim.planId,
    frameSeq: claim.frameSeq,
    frameRevision: claim.frameRevision,
    frameEditGeneration: claim.editGeneration,
    frameActivation: claim.activation,
  };
}

/** 面板文案：把"未装配/渲染失败/等待呈现/可对照采用/候选已变更"分成明确状态。 */
export function reviewStatusText(
  ack: GenerativePresentAck | null,
  claim: PresentFrameClaim | null,
  failed: boolean,
  draft: GenerativeDraftViewLike | null | undefined,
): string {
  if (!draft || draft.status.phase !== "candidate" || !draft.status.candidateReady) {
    return "候选未就绪。";
  }
  if (!ack) return "候选尚未呈现，正在装配画布…";
  if (failed) return "候选帧渲染失败：暂不可采用，可重试呈现或放弃候选。";
  if (ack.candidateRevision !== draft.status.candidateRevision) {
    return "修边已改变候选代次：请等待新帧呈现后再采用。";
  }
  if (!claim) return "等待画布呈现当前候选帧…";
  return `候选已呈现（代次 ${ack.candidateRevision}）：可按「操作前」原位对照、修边或采用。`;
}

export function createGenerativeReviewController(
  options: ReviewControllerOptions,
): GenerativeReviewController {
  let ack: GenerativePresentAck | null = null;
  let claim: PresentFrameClaim | null = null;
  let failed = false;
  let busy = false;

  const changed = () => options.onReviewChanged?.();
  const clear = () => {
    const had = Boolean(ack);
    ack = null;
    claim = null;
    failed = false;
    busy = false;
    if (had) options.onPresentGeneration(0);
    changed();
  };

  return {
    get ack() { return ack; },
    get claim() { return claim; },
    get failed() { return failed; },
    get busy() { return busy; },
    async present(draft) {
      if (!draft || draft.status.phase !== "candidate" || !draft.status.candidateReady) {
        clear();
        return null;
      }
      busy = true;
      changed();
      try {
        const next = await options.invoke("prod_generative_candidate_present", {
          draftId: draft.draftId,
        }) as GenerativePresentAck | null;
        if (!next || next.draftId !== draft.draftId
          || next.candidateRevision !== draft.status.candidateRevision) {
          clear();
          return null;
        }
        ack = next;
        claim = null;
        failed = false;
        options.onPresentGeneration(next.generation);
        changed();
        return next;
      } finally {
        busy = false;
        changed();
      }
    },
    setFrameAccepted(accepted) {
      const generation = Number(accepted?.generativeCandidateGeneration ?? 0);
      if (!ack || generation <= 0 || generation !== ack.generation) return;
      claim = {
        planId: String(accepted?.planId ?? ""),
        frameSeq: Number(accepted?.frameSeq ?? 0),
        frameRevision: Number(accepted?.frameRevision ?? 0),
        editGeneration: Number(accepted?.editGeneration ?? 0),
        activation: Number(accepted?.activation ?? 0),
        generation,
      };
      failed = false;
      changed();
    },
    setFrameError(info) {
      const generation = Number(info?.generativeCandidateGeneration ?? 0);
      if (!ack || generation <= 0 || generation !== ack.generation) return;
      failed = true;
      claim = null;
      changed();
    },
    adoptPayload(draft) {
      return buildAdoptPresent(ack, claim, draft);
    },
    async trim(draftId, input) {
      busy = true;
      // 修边推进候选代次：旧呈现代次与帧凭据立即失效，须等待新帧呈现。
      ack = null;
      claim = null;
      failed = false;
      options.onPresentGeneration(0);
      changed();
      try {
        return await options.invoke("prod_generative_draft_trim", {
          draftId,
          trim: input,
        }) as GenerativeDraftViewLike | null;
      } finally {
        busy = false;
        changed();
      }
    },
    clear,
  };
}
