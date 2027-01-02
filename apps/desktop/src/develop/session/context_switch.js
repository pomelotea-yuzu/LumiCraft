// FIX10 · 任务26：切图/切版/上下文推进清场（取消未采用候选、画布意图、在途手势与联系上下文代次）。
export function createContextSwitch({
  state,
  invoke,
  canvas,
  canvasModes,
  syncCanvasCursor,
  rangeFlow,
  resetRangeFlow,
  setBlurHoldNote,
  photoBlurController,
  refineController,
  styleController,
  completeCropDraft,
  settleBeforeContextChange,
  cancelGesture,
  syncControlsFrom,
}) {
  async function invalidateContext() {
    if (!state.sourceId) return;
    if (state.cropDraft) {
      await completeCropDraft();
      if (state.cropDraft) return;
    }
    state.paintedEdit = null;
    canvasModes.resetTransient();
    syncCanvasCursor();
    if (rangeFlow.requestId || rangeFlow.candidate || rangeFlow.sample || rangeFlow.busy) {
      resetRangeFlow({ clearSample: true });
    }
    state.repairProtectPaint = null;
    // V4-24/1.2：上下文切换中止未完成的生成式圈定笔迹（已准备的草稿由服务按修订判过期）。
    if (state.generativePatch) state.generativePatch.paint = null;
    // V4-24/2.1：切图／切版／新编辑会作废发送确认；打开中的确认框据此立即禁用确认。
    if (typeof globalThis.document?.dispatchEvent === "function"
      && typeof globalThis.CustomEvent === "function") {
      globalThis.document.dispatchEvent(new globalThis.CustomEvent("lumicraft:generative-context-changed"));
    }
    state.portraitPaint = null;
    state.portraitOverlay = null;
    state.portraitOverlayTarget = null;
    if (state.sampledRepair.pendingCandidate) {
      state.sampledRepair.pendingCandidate = null;
      state.sampledRepair.candidateBusy = false;
      canvasModes.setStatus("idle");
    }
    state.sampledRepair.relocateRequest = null;
    if (state.canvasPointerId != null) {
      try { canvas.releasePointerCapture?.(state.canvasPointerId); } catch { /* 已释放/无捕获 */ }
      state.canvasPointerId = null;
    }
    state.blurCandidateActive = false;
    state.blurCanvasOp = null;
    state.blurPaint = null;
    state.blurCenterDrag = null;
    state.blurPreviewCenter = null;
    state.blurDepthOverlay = null;
    photoBlurController?.clearCanvasOp?.();
    if (state.blurCompare) {
      const held = state.blurCompare;
      state.blurCompare = null;
      setBlurHoldNote(held, "");
    }
    if (state.refineStroke) state.refineStroke.cancelled = true;
    state.warpStroke = null;
    state.refineStroke = null;
    state.refineMarking = null;
    refineController.cancelStroke();
    state.liquifyHover = null;
    state.sampleGuard.reset();
    state.splitDraft = null;
    state.curveSampleTick = null;
    state.curveEditor?.setSampleTick(null);
    state.splitOverlay = null;
    state.sampleMark = null;
    state.sampleMode = null;
    state.lightColorControls?.setSampleCandidate(null, false);
    await styleController.notifyTrialInvalidated();
    state.localDrag = null;
    state.pendingPointer = null;
    await settleBeforeContextChange();
    await cancelGesture().catch(() => {});
    try {
      const out = await invoke("prod_edit_context_bump");
      state.editContext = out.context ?? state.editContext;
      state.editGeneration = out.renderGeneration ?? state.editGeneration;
    } catch {
      // 没有会话或服务不可用时只影响失效判据的严格度，不阻断界面。
    }
    state.draft = null;
    syncControlsFrom(state.doc);
  }

  return { invalidateContext };
}
