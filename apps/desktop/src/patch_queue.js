// 编辑输入交错：最多一个在途补丁、一个可替换的待办目标；松手优先冲刷最新目标再确认。
export function createPatchQueue({ sendPatch, commit, requestPreview }) {
  let inFlight = null;
  let pending = null;
  let pendingCommit = false;

  function apply(patches, { commit: wantCommit = false } = {}) {
    if (!patches || patches.length === 0) return Promise.resolve();
    if (inFlight) {
      // 最新完整目标替换待办；确认意图一旦出现就保持到冲刷完成
      pending = patches;
      pendingCommit = pendingCommit || wantCommit;
      return inFlight;
    }
    inFlight = (async () => {
      let next = patches;
      let doCommit = wantCommit;
      while (next) {
        await sendPatch(next);
        next = pending;
        pending = null;
        doCommit = doCommit || pendingCommit;
        pendingCommit = false;
      }
      if (doCommit) {
        await commit();
      } else {
        await requestPreview();
      }
    })().finally(() => {
      inFlight = null;
    });
    return inFlight;
  }

  function finish() {
    if (inFlight) {
      pendingCommit = true;
      return inFlight;
    }
    return commit();
  }

  function discard() {
    pending = null;
    pendingCommit = false;
  }

  return { apply, finish, discard };
}
