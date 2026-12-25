// V4-11/1 · 导出入口的末值结算闸口（严格 TS，纯逻辑，可单测）。
// 修图顶栏按钮与 ⌘E 共用：等待确认结算后再捕获当前照片与版本；
// 等待期间换片/换版/新请求作废原意图，末值被拒或未明时保留原工作区并说明。

export interface EditorExportEntryIdentity {
  activation: unknown;
  sourceId: string | null;
  currentPhotoId: string | null;
  variantId: string | null;
}

export interface SettleDecisionView {
  activation?: unknown;
  status?: string | null;
}

export interface ExportEntryVerdict {
  proceed: boolean;
  message?: string;
}

export interface EditorExportGuardDeps {
  readIdentity: () => EditorExportEntryIdentity;
  awaitSettleDecision: () => Promise<SettleDecisionView | null | undefined>;
}

function sameIdentity(a: EditorExportEntryIdentity, b: EditorExportEntryIdentity): boolean {
  return a.activation === b.activation
    && a.sourceId === b.sourceId
    && a.currentPhotoId === b.currentPhotoId
    && a.variantId === b.variantId;
}

export function createEditorExportGuard(deps: EditorExportGuardDeps): () => Promise<ExportEntryVerdict> {
  let entrySeq = 0;
  return async () => {
    const entry = ++entrySeq;
    const identity = deps.readIdentity();
    const decision = await deps.awaitSettleDecision();
    if (entry !== entrySeq || !sameIdentity(identity, deps.readIdentity())) {
      return { proceed: false };
    }
    if (
      decision
      && decision.activation === identity.activation
      && (decision.status === "rejected" || decision.status === "unknown" || decision.status === "unsettled")
    ) {
      return {
        proceed: false,
        message: decision.status === "rejected"
          ? "末值确认被拒绝，请先核对当前确认值后再导出"
          : "末值确认状态未明，请回到原片核对当前确认值后再导出",
      };
    }
    return { proceed: true };
  };
}
