// FIX10 · 任务25：最近工作会话（刷新、打开、重定位与记录）。
import { createRecentWork } from "./recent_work.js";
import { ZH, errorContextZh } from "./i18n_zh.js";
import { photoDialogFilter } from "../shared/open_formats.js";

export function createRecentSession({
  document,
  invoke,
  openTopLayer,
  closeTopLayer,
  status,
  fail,
  startPage,
  getBoot,
  canLeave,
  openBrowse,
  openPath,
  openNamedSet,
  openLayoutWork,
  readVariant,
}) {
  let view = null;
  let disposed = false;

  async function recordObject(entry) {
    try {
      const now = Math.floor(Date.now() / 1000);
      await invoke("prod_recent_record_work", {
        entry: {
          sourceSha256: "",
          sourceId: 0,
          variantId: "",
          revisionToken: "",
          ...entry,
          openedAt: now,
          activityAt: now,
        },
      });
    } catch {
      // 最近记录失败不影响当前工作区。
    }
  }

  async function recordRecent(path, kind, name, lastPhotoId = null) {
    if (!path) return;
    try {
      await invoke("prod_recent_record", {
        path,
        kind,
        name: name || String(path).split("/").pop() || String(path),
        lastPhotoId,
        members: null,
      });
    } catch {
      // 最近使用是辅助信息，失败不打断主流程。
    }
    if (kind === "folder") {
      void invoke("prod_folder_fingerprint", { path })
        .then((members) => invoke("prod_recent_update_fingerprint", { path, members }))
        .catch(() => {});
    }
  }

  async function recordWork(path, name, info, opts = {}) {
    if (!path) return;
    try {
      const now = Math.floor(Date.now() / 1000);
      const sourceId = Number(info?.sourceId);
      const variant = info?.variant ?? readVariant?.() ?? {};
      await invoke("prod_recent_record_work", {
        entry: {
          path,
          kind: "photo",
          name: name || info?.fileName || String(path).split("/").pop() || String(path),
          lastPhotoId: info?.currentPhotoId || "",
          openedAt: now,
          activityAt: now,
          sourceSha256: info?.sourceSha256 || "",
          sourceId: Number.isFinite(sourceId) ? sourceId : 0,
          variantId: opts.variantId || variant.variantId || "",
          revisionToken: opts.revisionToken || variant.revisionToken || "",
          displayPath: opts.displayPath || String(path),
        },
      });
    } catch {
      // 最近记录写入失败不影响当前会话。
    }
  }

  async function refresh() {
    return view?.refresh();
  }

  function confirmRecentAction(title, message) {
    return new Promise((resolve) => {
      const dialog = document.getElementById("recent-confirm-dialog");
      if (!dialog) {
        resolve(false);
        return;
      }
      const titleEl = document.getElementById("recent-confirm-title");
      const msgEl = document.getElementById("recent-confirm-message");
      const cancelBtn = document.getElementById("recent-confirm-cancel");
      const okBtn = document.getElementById("recent-confirm-ok");
      let settled = false;
      const finish = (ok) => {
        if (settled) return;
        settled = true;
        dialog.hidden = true;
        closeTopLayer?.(dialog);
        cancelBtn.removeEventListener("click", onCancel);
        okBtn.removeEventListener("click", onOk);
        resolve(ok);
      };
      const onCancel = () => finish(false);
      const onOk = () => finish(true);
      cancelBtn.addEventListener("click", onCancel);
      okBtn.addEventListener("click", onOk);
      if (titleEl) titleEl.textContent = title;
      if (msgEl) msgEl.textContent = message;
      dialog.hidden = false;
      openTopLayer(dialog, okBtn, onCancel);
    });
  }

  async function relinkPhoto(card) {
    const req = {
      key: card.key,
      path: card.primaryPath,
      expectedSha256: card.sourceSha256 || "",
      sourceId: card.sourceId || 0,
      variantId: card.primaryVariantId || "",
      candidate: "",
    };
    try {
      const chosen = getBoot?.()?.relinkPhoto
        || await invoke("plugin:dialog|open", { options: { multiple: false, filters: photoDialogFilter() } });
      if (!chosen) return;
      req.candidate = String(chosen);
      const plan = await invoke("prod_recent_relocate_photo_plan", { req });
      const kind = plan?.kind || "";
      const newPath = plan?.newPath || req.candidate;
      const impact = kind === "relink"
        ? ZH.relocate.photoDifferent
        : kind === "sync_only"
          ? ZH.relocate.photoSyncOnly
          : ZH.relocate.photoLocalOnly;
      const ok = await confirmRecentAction(
        `${ZH.relocate.photoConfirmTitle}：${newPath}`,
        `${impact}\n${ZH.relocate.photoConfirmNext}`,
      );
      if (!ok) return;
      const receipt = await invoke("prod_recent_relocate_photo_commit", { req });
      await refresh();
      status(receipt?.kind === "relink"
        ? `${ZH.relocate.photoUpdated}：${receipt.newPath}`
        : `${ZH.relocate.photoLocalUpdated}：${receipt?.newPath || newPath}`);
    } catch (err) {
      status(errorContextZh(String(err?.message || err), ZH.relocate.photoConfirmTitle));
    }
  }

  async function relinkFolder(entry) {
    try {
      const chosen = getBoot?.()?.relinkRoot
        || await invoke("plugin:dialog|open", { options: { multiple: false, directory: true } });
      if (!chosen) return;
      const members = entry.members ?? [];
      if (!members.length) {
        status(ZH.relocate.folderNoMembers);
        return;
      }
      const plan = await invoke("prod_folder_reconnect_plan", { members, newRoot: chosen });
      const total = plan.total ?? 0;
      const matched = plan.matched ?? 0;
      if (total <= 0 || matched !== total) {
        const detail = (plan.results ?? [])
          .filter((r) => r.outcome !== "match")
          .map((r) => `${r.rel}:${r.outcome}`)
          .slice(0, 5)
          .join("，");
        status(`${ZH.relocate.folderRejected}（${matched}/${total}，${detail || "无可用成员"}）`);
        return;
      }
      const ok = await confirmRecentAction(
        `${ZH.relocate.photoConfirmTitle}：${chosen}`,
        `${matched}/${total}。\n${ZH.relocate.folderImpact}\n${ZH.relocate.folderConfirmNext}`,
      );
      if (!ok) return;
      const recheck = await invoke("prod_folder_reconnect_plan", { members, newRoot: chosen });
      if ((recheck.total ?? 0) <= 0 || recheck.matched !== recheck.total) {
        status(ZH.relocate.folderRecheckFailed);
        return;
      }
      await invoke("prod_recent_relink", { oldPath: entry.path, newPath: chosen });
      await refresh();
      status(`${ZH.relocate.folderUpdated}（${matched}/${total}）`);
    } catch (err) {
      fail(`${err?.message || err}：${ZH.relocate.folderFailed}`);
    }
  }

  view = createRecentWork({
    document,
    invoke,
    status,
    fail,
    canLeave,
    onStartPageChange: (hasRecent, showEmpty) => startPage?.setHasRecent(hasRecent, showEmpty),
    onOpen: async (action) => {
      if (action.kind === "folder") {
        await openBrowse([action.path], "directory", { browse: action.card.browse });
        return;
      }
      if (action.kind === "set") {
        const detail = await openNamedSet(action.setId);
        const name = detail?.displayName || detail?.name || action.card.name;
        await recordObject({
          path: `set:${action.setId}`,
          kind: "set",
          name,
          setId: action.setId,
          displayPath: `命名组图 · ${name}`,
        });
        return;
      }
      if (action.kind === "layout") {
        const opened = await openLayoutWork(action.assetId);
        const name = opened?.name || action.card.name;
        await recordObject({
          path: `layout:${action.assetId}`,
          kind: "layout",
          name,
          assetId: action.assetId,
          displayPath: `排版作品 · ${name}`,
        });
        return;
      }
      try {
        await openPath(action.path, {
          variantId: action.variantId,
          revisionToken: action.revisionToken,
          expectedSha256: action.sourceSha256,
          rethrow: true,
        });
      } catch (e) {
        const code = String(e?.message || e);
        if (code.includes("recent.variant_updated")) {
          void view?.refresh();
          status(ZH.errors.variantUpdated);
          return;
        }
        throw e;
      }
    },
    onRelocatePhoto: (card) => relinkPhoto(card),
    onRelocateFolder: (card) => relinkFolder({
      path: card.primaryPath,
      name: card.name,
      members: card.members,
    }),
  });

  function dispose() {
    if (disposed) return;
    disposed = true;
    view?.dispose?.();
    view = null;
  }

  return {
    get view() {
      return view;
    },
    refresh,
    recordRecent,
    recordWork,
    relinkPhoto,
    relinkFolder,
    thumbStats: () => view?.thumbStats?.() ?? { inflight: 0, cached: 0, generation: 0 },
    dispose,
  };
}
