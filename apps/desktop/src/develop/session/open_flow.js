// FIX10 · 任务26：开图回执路由（单张开图与组图开图共用序号、路径接替与失败保留）。
export function createOpenFlow({
  state,
  invoke,
  openSequence,
  settleBeforeContextChange,
  adoptOpenInfo,
  keepCurrentSession,
  fail,
  status,
  sourcePathAfterOpen,
}) {
  async function openPath(path, opts = {}) {
    const hadSession = Boolean(state.sourceId);
    const previousPath = state.sourcePath;
    const seq = openSequence.next();
    try {
      await settleBeforeContextChange();
      const info = opts.variantId
        ? await invoke("prod_recent_open_variant", {
          path,
          variantId: opts.variantId,
          revisionToken: opts.revisionToken ?? null,
          expectedSha256: opts.expectedSha256 ?? null,
        })
        : await invoke("prod_open", { path });
      if (!openSequence.isCurrent(seq)) return;
      state.sourcePath = sourcePathAfterOpen(previousPath, { ok: true, path });
      await adoptOpenInfo(info, path);
    } catch (error) {
      if (!openSequence.isCurrent(seq)) return;
      state.sourcePath = sourcePathAfterOpen(previousPath, { ok: false });
      if (opts.rethrow) throw error;
      fail(`${error?.message || error}：开图失败${hadSession ? "，仍在使用原来的照片" : ""}`);
      await keepCurrentSession();
    }
  }

  async function openWorkspacePaths(paths, source = "directory") {
    await settleBeforeContextChange();
    const info = await invoke("prod_workspace_open", { paths, source });
    state.sourcePath = info.sourceDir && info.fileName
      ? `${info.sourceDir}/${info.fileName}`
      : paths[0];
    await adoptOpenInfo(info, state.sourcePath);
    status(`已打开组图 ${info.workspace.entries.length} 张`);
  }

  return { openPath, openWorkspacePaths };
}
