// FIX10 · 任务26：选片比较会话装配（配对合并视图与比较控制器）。
import { createComparisonController } from "../develop/comparison_controller.js";
import { createPairView } from "./pairing_view.js";

export function createCompareSession({
  document,
  window,
  invoke,
  openTopLayer,
  closeTopLayer,
  displayReqFields,
  activateGroupPhoto,
  adoptVariantReceipt,
  status,
  fail,
  clearError,
  fix02,
  onOverlayChange,
  readState,
  readVersions,
  readCuration,
  readWorkspaceView,
  syncHdrViewPresentation,
  scheduleViewportRefresh,
}) {
  function currentPairView() {
    const state = readState();
    const curation = readCuration();
    const entries = state.workspaceState?.entries ?? [];
    const base = (state.browsePairs?.groups ?? []).map((group) => ({ rawId: group.rawId, jpegId: group.jpegId }));
    const seen = new Set(base.map((pair) => `${pair.rawId}|${pair.jpegId}`));
    let confirmed = [];
    try {
      confirmed = curation.markView?.().confirmedPairs ?? [];
    } catch {
      confirmed = [];
    }
    for (const pair of confirmed) {
      if (!pair.rawId || !pair.jpegId) continue;
      const key = `${pair.rawId}|${pair.jpegId}`;
      if (seen.has(key)) continue;
      seen.add(key);
      base.push({ rawId: pair.rawId, jpegId: pair.jpegId });
    }
    return createPairView({ pairs: base }, entries);
  }

  const comparison = createComparisonController({
    document,
    window,
    invoke,
    openTopLayer,
    closeTopLayer,
    displayReqFields,
    activateGroupPhoto,
    adoptVariantReceipt,
    status,
    fail,
    clearError,
    fix02,
    onOverlayChange,
    readContext: () => {
      const state = readState();
      return {
        view: state.view,
        zoom: state.zoom,
        pan: state.pan,
        region: state.region,
        variant: state.variant,
        workspace: state.workspaceState,
        pairs: currentPairView(),
        photoId: state.currentPhotoId,
        sourceId: state.sourceId,
        gridOpen: state.gridOpen,
        browseMode: state.browseMode,
      };
    },
    readHistory: readVersions().readHistory,
    readMarkLabel: (id) => readCuration().flagLabel(id),
    onMarkPhoto: (id, flag) => readCuration().markPhotoFlag(id, flag),
    onUndoMarks: () => readCuration().undoMarks(),
    returnFromCompare: () => {
      if (readState().gridOpen) readWorkspaceView().returnFromCompareView();
    },
    onViewChange: () => {
      void syncHdrViewPresentation();
      scheduleViewportRefresh();
    },
  });

  return {
    comparison,
    currentPairView,
    dispose() {
      comparison.reset?.();
    },
  };
}
