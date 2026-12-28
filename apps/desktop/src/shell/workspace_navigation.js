// FIX10 · 任务25：跨工作区导航（选片网格 / 修图 / 排版入口与网格状态切换）。
export function createWorkspaceNavigation({
  document,
  invoke,
  state,
  workspaceView,
  gridSlotEl,
  readCuration,
  activateGroupPhoto,
  editorLayerOwner,
  currentDisplayGeneration,
  setWorkspaceView,
  isGroup,
  syncHdrViewPresentation,
  scheduleViewportRefresh,
  applyLayout,
}) {
  let gridScrollTop = 0;

  function sync() {
    document.getElementById("ws-cull").setAttribute("aria-pressed", String(state.gridOpen));
    document.getElementById("ws-edit").setAttribute("aria-pressed", String(!state.gridOpen && Boolean(state.sourceId)));
    applyLayout();
  }

  function returnToEditor() {
    const curation = readCuration();
    if (curation?.comparing) curation.exitCompare();
    if (!state.browseMode) {
      setGridOpen(false);
      return;
    }
    const candidate = curation?.entries?.find((entry) => !entry.failed);
    if (candidate) void activateGroupPhoto(candidate.photoId);
  }

  function setGridOpen(on) {
    if (!isGroup(state.workspaceState)) return;
    if (state.gridOpen === on) return;
    const curation = readCuration();
    if (!on && gridSlotEl) gridScrollTop = gridSlotEl.scrollTop;
    state.gridOpen = on;
    sync();
    void syncHdrViewPresentation();
    state.workspaceState = setWorkspaceView(state.workspaceState, on ? "grid" : "strip");
    if (state.nativePhoto) {
      void invoke("prod_photo_hide", {
        owner: editorLayerOwner(),
        displayGeneration: currentDisplayGeneration(),
      }).catch(() => {});
    }
    workspaceView.render();
    void workspaceView.refreshThumbs();
    curation?.setVisible(on);
    if (on) {
      curation?.refresh();
      void curation?.loadMarks();
      if (gridSlotEl) gridSlotEl.scrollTop = gridScrollTop;
      void curation?.refreshSets();
    } else {
      document.getElementById("ws-edit").focus();
      scheduleViewportRefresh();
    }
  }

  return {
    sync,
    setGridOpen,
    returnToEditor,
    captureScroll() {
      gridScrollTop = gridSlotEl?.scrollTop ?? 0;
    },
    setScrollTop(value) {
      gridScrollTop = Number.isFinite(value) ? value : 0;
    },
    scrollTop() {
      return gridScrollTop;
    },
  };
}
