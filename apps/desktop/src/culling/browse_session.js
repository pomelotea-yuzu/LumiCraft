// FIX10 · 任务26：选片浏览会话（打开浏览清单、保存/恢复查询与位置）。
export function createBrowseSession({
  document,
  invoke,
  state,
  openSequence,
  gridSlotEl,
  readCuration,
  readWorkspaceView,
  readComparison,
  readRecentSession,
  workspaceNavigation,
  setBlank,
  syncWorkspaceNavigation,
  status,
  fail,
  createWorkspaceState,
  createPairView,
  bumpEpoch,
  clearActivationQueue,
}) {
  async function saveBrowseState() {
    const path = state.browsePath;
    if (!path || !state.browseMode || !state.gridOpen) return;
    const curation = readCuration();
    try {
      const q = curation.queryView();
      await invoke("prod_recent_browse_state", {
        update: {
          path,
          name: String(path).split("/").filter(Boolean).pop() || path,
          query: JSON.stringify(q),
          sort: q.sort,
          reverse: q.reverse,
          filter: q.starredOnly ? "starred" : null,
          scrollTop: gridSlotEl?.scrollTop ?? 0,
          anchorPhotoId: readWorkspaceView()?.focusedPhotoId?.() || state.workspaceState?.currentId || "",
          anchorRelPath: "",
        },
      });
    } catch {
      // 浏览状态是辅助信息，失败不打断当前浏览。
    }
  }

  function restoreBrowseQuery(browse) {
    if (!browse) return;
    const curation = readCuration();
    try {
      const q = typeof browse.query === "string" ? JSON.parse(browse.query) : null;
      if (q && typeof q === "object") curation.restoreQuery(q);
      else if (browse.sort) curation.restoreQuery({ sort: browse.sort, reverse: browse.reverse });
    } catch {
      // 旧记录或坏查询一律回退默认浏览状态。
    }
  }

  function restoreBrowsePosition(browse) {
    if (!browse) return;
    const workspaceView = readWorkspaceView();
    requestAnimationFrame(() => {
      if (gridSlotEl && Number.isFinite(browse.scrollTop)) {
        gridSlotEl.scrollTop = browse.scrollTop;
      }
      const anchor = browse.anchorPhotoId;
      const card = anchor && state.gridOpen
        ? gridSlotEl?.querySelector(`[data-photo-card="${CSS.escape(anchor)}"] [data-open-photo]`)
        : null;
      if (card) card.focus?.({ preventScroll: true });
      else workspaceView.focusFirstResult();
    });
  }

  async function expandCurrentFolder() {
    const path = state.sourcePath;
    if (!path) return;
    const idx = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
    if (idx <= 0) return;
    const dir = path.slice(0, idx);
    try {
      await openBrowse([dir], "directory");
    } catch (error) {
      fail(`${error?.message || error}：无法展开所在文件夹`);
    }
  }

  async function openBrowse(paths, source, opts = {}) {
    const seq = openSequence.next();
    const info = await invoke("prod_browse_open", { paths, source });
    if (!openSequence.isCurrent(seq)) return;
    state.browseMode = true;
    state.editSides = {};
    bumpEpoch();
    clearActivationQueue();
    state.browseScanGeneration = info.scanGeneration ?? 0;
    state.workspaceState = createWorkspaceState(info.workspace);
    const curation = readCuration();
    const workspaceView = readWorkspaceView();
    curation.reset();
    try {
      const pairInfo = await invoke("prod_browse_pairs", { workspaceId: info.workspace.workspaceId });
      if (openSequence.isCurrent(seq)) {
        state.browsePairs = createPairView(pairInfo, info.workspace.entries);
      }
    } catch {
      state.browsePairs = createPairView({ pairs: [] }, info.workspace.entries);
    }
    state.sourceId = null;
    state.currentPhotoId = null;
    state.workspaceExportId = info.workspace?.workspaceId ?? "";
    state.gridOpen = true;
    workspaceNavigation.setScrollTop(0);
    setBlank(true);
    workspaceView.reset();
    workspaceView.render();
    workspaceView.setGridEnabled(false);
    curation.setVisible(true);
    const browsePath = source === "directory" && paths.length === 1 ? paths[0] : "";
    state.browsePath = browsePath;
    restoreBrowseQuery(opts.browse);
    curation.refresh();
    void curation.loadMarks();
    syncWorkspaceNavigation();
    const sourceName = browsePath
      ? String(browsePath).split("/").filter(Boolean).pop() : "所打开的照片";
    const gridSource = document.getElementById("grid-source");
    if (gridSource) {
      gridSource.textContent = sourceName;
      gridSource.title = sourceName;
    }
    if (browsePath && opts.browse) restoreBrowsePosition(opts.browse);
    else workspaceView.focusFirstResult();
    void curation.refreshSets();
    status(`选片：${info.fileCount ?? info.workspace?.entries?.length ?? 0} 张照片`);
    readComparison()?.syncViewDirectButton();
    if (browsePath) {
      readRecentSession()?.recordRecent(browsePath, "folder", sourceName);
      void saveBrowseState();
    }
  }

  return { saveBrowseState, restoreBrowseQuery, restoreBrowsePosition, expandCurrentFolder, openBrowse };
}
