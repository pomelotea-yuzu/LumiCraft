// FIX10 · 任务26：修图手势会话（在途手势归属、草稿回执、末值确认与结算守卫）。
import { createGestureController } from "../gesture_controller.js";
import { createSettleGuard } from "../../shared/gesture_settle.js";

export function createGestureSession({
  invoke,
  state,
  confirmContextFrom,
  readEditorContext,
  requestPreview,
  requestPreviewFinal,
  fix02,
  syncControlsFrom,
  refreshStatus,
  refreshVariantIdentity,
  recordEditSideForPhoto,
  saveStatus,
  clearError,
  fail,
}) {
  const settleGuard = createSettleGuard();
  const gestureController = createGestureController({
    invoke,
    readActivation: () => state.activationId,
    readSourceId: () => state.sourceId,
    readEditContext: () => state.editContext,
    readConfirmIdentity: () => confirmContextFrom(readEditorContext()),
    requestPreview: () => requestPreview(),
    requestClearFrame: () => requestPreviewFinal(),
    trace: (event, fields = {}) => fix02(event, fields),
    onGestureChange: (view) => {
      state.gesture = view;
      state.gesturePending = view && view.session == null ? gestureController.pendingPromise : null;
      if (view) state.intent = Math.max(state.intent ?? 0, view.intent);
    },
    onDraft: (receipt) => {
      if (receipt.draft != null) state.draft = receipt.draft;
      if (receipt.renderGeneration != null) state.editGeneration = receipt.renderGeneration;
      if (receipt.latest) syncControlsFrom(state.draft);
      void refreshStatus();
    },
    onConfirmed: (result) => {
      if (result.activation !== state.activationId) return;
      if (result.revision != null) state.revision = result.revision;
      if (result.imagingId != null) state.imagingId = result.imagingId;
      void refreshVariantIdentity();
      if (result.document != null) state.doc = result.document;
      state.draft = null;
      state.editGeneration = result.renderGeneration ?? state.editGeneration + 1;
      saveStatus.invalidate("confirmation");
      if (!gestureController.activeGesture) syncControlsFrom(state.doc);
      void refreshStatus();
      clearError();
      void recordEditSideForPhoto(state.currentPhotoId);
    },
    onSettled: (result) => {
      if (result.status === "cancelled" || result.status === "rejected") {
        state.draft = null;
        syncControlsFrom(state.doc);
      }
    },
    onUnknown: (result) => {
      fail(result.status === "unsettled"
        ? "末值已写入但确认快照尚未完成；请核对当前版本后再继续"
        : "末值确认状态未明；请回到原片核对当前版本后再继续");
    },
    onSealed: (promise) => {
      settleGuard.track(promise);
    },
  });
  return { gestureController, settleGuard };
}
