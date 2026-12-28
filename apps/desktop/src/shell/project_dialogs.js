import {
  projectListModel,
  relocationModel,
  relocationOutcomeLabel,
  reconnectListModel,
} from "./project_controller.js";
import { photoDialogFilter } from "../shared/open_formats.js";

export function bindProjectDialogs({ document, invoke, openTopLayer, closeTopLayer, status, fail,
  readWorkspace, mayLeave, adoptOpened, adoptProject, keepCurrentSession, }) {
  // ---- C27 项目与原片重连 ----
  const projectEls = {
    dialog: document.getElementById("project-dialog"),
    list: document.getElementById("project-list"),
    note: document.getElementById("project-note"),
    nameDialog: document.getElementById("project-name-dialog"),
    nameInput: document.getElementById("project-name-input"),
    nameNote: document.getElementById("project-name-note"),
    relocateDialog: document.getElementById("project-relocate-dialog"),
    relocateRows: document.getElementById("project-relocate-rows"),
    relocateNote: document.getElementById("project-relocate-note"),
    reconnectDialog: document.getElementById("reconnect-dialog"),
    reconnectList: document.getElementById("reconnect-list"),
    reconnectNote: document.getElementById("reconnect-note"),
    saveBtn: document.getElementById("project-save"),
  };
  let pendingRelocation = null;

  function projectDialogOpen(el, initial) {
    el.hidden = false;
    openTopLayer(el, initial ?? el.querySelector("button, input"),
      () => el.querySelector("[data-dialog-cancel]")?.click());
  }
  function projectDialogClose(el) {
    el.hidden = true;
    closeTopLayer(el);
  }

  async function showProjectList() {
    try {
      const payload = await invoke("prod_project_list");
      const rows = projectListModel(payload);
      projectEls.list.replaceChildren();
      if (!rows.length) {
        const empty = document.createElement("p");
        empty.className = "dlg-note";
        empty.textContent = "还没有项目。可把当前组另存为项目。";
        projectEls.list.append(empty);
      }
      for (const p of rows) {
        const card = document.createElement("div");
        card.className = "project-card";
        card.setAttribute("role", "listitem");
        const label = document.createElement("span");
        label.setAttribute("aria-label", `项目 ${p.displayName}`);
        label.textContent = `${p.displayName} · ${p.memberCount} 张`;
        const open = document.createElement("button");
        open.textContent = "打开";
        open.setAttribute("aria-label", `打开项目 ${p.displayName}`);
        open.addEventListener("click", () => void openProjectById(p.projectId));
        card.append(label, open);
        if (p.hasRoot) {
          const locate = document.createElement("button");
          locate.textContent = "定位项目文件夹…";
          locate.setAttribute("aria-label", `定位项目文件夹 ${p.displayName}`);
          locate.addEventListener("click", () => void beginRelocation(p.projectId));
          card.append(locate);
        }
        projectEls.list.append(card);
      }
      projectEls.note.textContent = rows.length ? `共 ${rows.length} 个项目` : "";
      projectDialogOpen(projectEls.dialog);
    } catch (error) {
      fail(`${error?.message || error}：项目列表未加载`);
    }
  }

  async function openProjectById(projectId) {
    if (!(await mayLeave("switch", () => openProjectById(projectId)))) {
      status("已留在当前照片：请先处理未保存的编辑");
      return;
    }
    try {
      projectDialogClose(projectEls.dialog);
      projectDialogClose(projectEls.relocateDialog);
      const info = await invoke("prod_project_open", { projectId });
      await adoptOpened(info, info.sourceDir && info.fileName
        ? `${info.sourceDir}/${info.fileName}` : "");
      status(`已打开项目 ${info.workspace?.projectId ?? ""}`);
    } catch (error) {
      fail(`${error?.message || error}：项目未打开`);
      await keepCurrentSession();
    }
  }

  async function showSaveProject() {
    if (!readWorkspace()?.workspaceId || readWorkspace().projectId) {
      status("当前没有可另存的临时组");
      return;
    }
    try {
      const name = await invoke("prod_project_default_name");
      projectEls.nameInput.value = name || "";
    } catch {
      projectEls.nameInput.value = "";
    }
    projectEls.nameNote.textContent = "";
    projectDialogClose(projectEls.dialog);
    projectDialogOpen(projectEls.nameDialog, projectEls.nameInput);
  }

  async function confirmSaveProject() {
    const name = projectEls.nameInput.value.trim();
    if (!name) {
      projectEls.nameNote.textContent = "名称不能为空";
      return;
    }
    try {
      const receipt = await invoke("prod_project_save", { displayName: name });
      projectDialogClose(projectEls.nameDialog);
      adoptProject(receipt);
      projectEls.saveBtn.hidden = true;
      status(`已保存项目 ${receipt.displayName}`);
    } catch (error) {
      projectEls.nameNote.textContent = `${error?.message || error}`;
    }
  }

  function renderRelocationRows(rows, { projectId, withLocate }) {
    projectEls.relocateRows.replaceChildren();
    for (const row of rows) {
      const line = document.createElement("div");
      line.className = "relocate-row";
      line.dataset.outcome = row.outcome;
      line.setAttribute("role", "listitem");
      const text = document.createElement("span");
      const reason = row.reason ? `（${row.reason}）` : "";
      text.textContent = `${row.displayName}：${relocationOutcomeLabel(row.outcome)}${reason}`;
      line.append(text);
      if (withLocate && row.outcome !== "match" && row.outcome !== "moved") {
        const locateOne = document.createElement("button");
        locateOne.textContent = "定位原片…";
        locateOne.setAttribute("aria-label", `定位原片 ${row.displayName}`);
        locateOne.addEventListener("click", () => void beginMemberRelocation(projectId, row.memberId));
        line.append(locateOne);
      }
      projectEls.relocateRows.append(line);
    }
  }

  function relocationSummaryNote(rows) {
    const count = (outcome) => rows.filter((row) => row.outcome === outcome).length;
    const parts = [`${count("match") + count("moved")} 张可重连`];
    if (count("needs_identity")) parts.push(`${count("needs_identity")} 张需建立身份`);
    if (count("mismatch")) parts.push(`${count("mismatch")} 张内容不符`);
    if (count("no_candidate")) parts.push(`${count("no_candidate")} 张未匹配`);
    return parts.join("，");
  }

  async function beginRelocation(projectId) {
    try {
      const chosen = await invoke("plugin:dialog|open", { options: { multiple: false, directory: true } });
      if (!chosen) return;
      const root = Array.isArray(chosen) ? chosen[0] : chosen;
      const plan = await invoke("prod_project_relocate_plan", { projectId, newRoot: root });
      pendingRelocation = { projectId, root, ...relocationModel(plan) };
      renderRelocationRows(pendingRelocation.rows, { projectId, withLocate: true });
      projectEls.relocateNote.textContent = relocationSummaryNote(pendingRelocation.rows);
      projectDialogClose(projectEls.dialog);
      projectDialogOpen(projectEls.relocateDialog);
    } catch (error) {
      fail(`${error?.message || error}：定位预检失败`);
    }
  }

  async function confirmRelocation() {
    if (!pendingRelocation) return;
    try {
      const receipt = await invoke("prod_project_relocate_commit", {
        projectId: pendingRelocation.projectId,
        newRoot: pendingRelocation.root,
        memberIds: pendingRelocation.matchedIds,
      });
      const rows = Array.isArray(receipt?.results) && receipt.results.length
        ? receipt.results.map((row) => ({
          memberId: row.memberId,
          displayName: row.displayName,
          outcome: row.outcome,
          reason: row.reason ?? null,
        }))
        : pendingRelocation.rows;
      renderRelocationRows(rows, { projectId: pendingRelocation.projectId, withLocate: true });
      const pending = (receipt?.pending ?? []).length;
      projectEls.relocateNote.textContent = pending
        ? `已重连 ${receipt?.moved ?? 0} 张，仍有 ${pending} 张需核验`
        : "定位已保存，可打开项目";
      // 提交后未迁移的匹配项不能再次提交同一旧绑定。
      pendingRelocation = { ...pendingRelocation, rows, matchedIds: [] };
    } catch (error) {
      fail(`${error?.message || error}：定位未保存`);
    }
  }

  async function beginMemberRelocation(projectId, memberId) {
    try {
      const chosen = await invoke("plugin:dialog|open", {
        options: { multiple: false, filters: photoDialogFilter() },
      });
      if (!chosen) return;
      const path = Array.isArray(chosen) ? chosen[0] : chosen;
      await invoke("prod_project_relocate_member", { projectId, memberId, newPath: path });
      projectEls.relocateNote.textContent = "单张定位已保存";
    } catch (error) {
      fail(`${error?.message || error}：单张定位失败`);
    }
  }

  async function showReconnect() {
    try {
      const payload = await invoke("prod_project_known_sources", { limit: 50, offset: 0, nameContains: null });
      const rows = reconnectListModel(payload);
      projectEls.reconnectList.replaceChildren();
      if (!rows.length) {
        const empty = document.createElement("p");
        empty.className = "dlg-note";
        empty.textContent = "本机没有可重连的旧编辑记录";
        projectEls.reconnectList.append(empty);
      }
      for (const s of rows) {
        const card = document.createElement("div");
        card.className = "project-card";
        card.setAttribute("role", "listitem");
        const label = document.createElement("span");
        label.setAttribute("aria-label", `旧记录 ${s.fileName}`);
        label.textContent = `${s.fileName} · ${s.oldLocation}`;
        const pick = document.createElement("button");
        pick.textContent = "重连此原片…";
        pick.setAttribute("aria-label", `重连 ${s.fileName}`);
        pick.addEventListener("click", () => void reconnectPicked(s));
        card.append(label, pick);
        projectEls.reconnectList.append(card);
      }
      projectEls.reconnectNote.textContent = "";
      projectDialogOpen(projectEls.reconnectDialog);
    } catch (error) {
      fail(`${error?.message || error}：旧记录未加载`);
    }
  }

  async function reconnectPicked(source) {
    try {
      const hint = await invoke("prod_boot_hint").catch(() => ({}));
      let chosen = hint?.v402ReconnectFile;
      if (!chosen) {
        chosen = await invoke("plugin:dialog|open", {
          options: { multiple: false, filters: photoDialogFilter() },
        });
      }
      if (!chosen) return;
      const newPath = Array.isArray(chosen) ? chosen[0] : chosen;
      const oldPath = source.oldLocation && source.fileName
        ? `${source.oldLocation}/${source.fileName}` : source.fileName;
      await invoke("prod_project_reconnect", {
        oldSha256: source.sha256,
        oldPath,
        newPath,
      });
      projectEls.reconnectNote.textContent = "已核验并重连，正在打开…";
      projectDialogClose(projectEls.reconnectDialog);
      const info = await invoke("prod_project_open_source", { path: newPath });
      await adoptOpened(info, newPath);
      status("已重连原片（未创建项目）");
    } catch (error) {
      fail(`${error?.message || error}：重连失败`);
    }
  }

  /** V3-02：异常退出后从档库列出最近一次完整保存，选一项按规范路径重开。 */
  async function showRecentSaved() {
    const dialog = document.getElementById("recent-dialog");
    const list = document.getElementById("recent-list");
    const note = document.getElementById("recent-note");
    note.textContent = "";
    try {
      const entries = await invoke("prod_recent_saved");
      list.replaceChildren();
      if (!Array.isArray(entries) || !entries.length) {
        const empty = document.createElement("p");
        empty.textContent = "本机还没有已保存的编辑";
        list.append(empty);
      } else {
        for (const entry of entries) {
          const card = document.createElement("div");
          const label = document.createElement("span");
          const when = entry.updatedAt
            ? new Date(entry.updatedAt * 1000).toLocaleString()
            : "时间未知";
          label.textContent = `${entry.fileName} · ${entry.variantName || "默认"} · 修订 ${entry.revision} · ${when}`;
          const open = document.createElement("button");
          open.textContent = "继续";
          open.setAttribute("aria-label", `打开 ${entry.fileName}`);
          open.addEventListener("click", () => void continueRecent(entry));
          card.append(label, open);
          list.append(card);
        }
      }
      projectDialogOpen(dialog);
    } catch (error) {
      fail(`${error?.message || error}：读取最近保存失败`);
    }
  }

  async function continueRecent(entry) {
    if (!(await mayLeave("switch", () => continueRecent(entry)))) return;
    const dialog = document.getElementById("recent-dialog");
    if (!entry.sourcePath) {
      document.getElementById("recent-note").textContent = "该记录没有可用的原片路径，请用「重连原片」定位";
      return;
    }
    try {
      const info = await invoke("prod_open", { path: entry.sourcePath });
      await adoptOpened(info, entry.sourcePath);
      projectDialogClose(dialog);
      status(`已从最近保存继续：${entry.fileName}`);
    } catch (error) {
      document.getElementById("recent-note").textContent =
        `原片可能已离线，请用「重连原片」定位：${error?.message || error}`;
    }
  }

  document.getElementById("save-copy").addEventListener("click", () => void saveEditCopy());
  async function saveEditCopy() {
    try {
      const hint = await invoke("prod_boot_hint").catch(() => ({}));
      let chosen = hint?.lceditSave;
      if (!chosen) {
        chosen = await invoke("plugin:dialog|save", {
          options: {
            title: "另存编辑副本",
            defaultPath: "edit-copy.lcedit",
            filters: [{ name: "LumiCraft 编辑副本", extensions: ["lcedit"] }],
          },
        }).catch(() => null);
      }
      if (!chosen) return;
      const summary = await invoke("prod_edit_copy_save", { path: chosen });
      status(`已另存编辑副本：${summary.sourceFileName}（副本不含历史与原片本体）`);
    } catch (error) {
      fail(`${error?.message || error}：另存副本失败，原编辑仍在`);
    }
  }

  document.getElementById("project-open").addEventListener("click", () => void showProjectList());
  document.getElementById("menu-reconnect").addEventListener("click", () => void showReconnect());
  document.getElementById("menu-recent-saved").addEventListener("click", () => void showRecentSaved());
  document.getElementById("recent-cancel").addEventListener("click", () => {
    projectDialogClose(document.getElementById("recent-dialog"));
  });
  projectEls.saveBtn.addEventListener("click", () => void showSaveProject());
  projectEls.nameInput.addEventListener("input", () => { projectEls.nameNote.textContent = ""; });
  document.getElementById("project-name-cancel").addEventListener("click", () => projectDialogClose(projectEls.nameDialog));
  document.getElementById("project-name-confirm").addEventListener("click", () => void confirmSaveProject());
  document.getElementById("project-dialog-close").addEventListener("click", () => projectDialogClose(projectEls.dialog));
  document.getElementById("project-save-here").addEventListener("click", () => void showSaveProject());
  document.getElementById("project-relocate-cancel").addEventListener("click", () => {
    projectDialogClose(projectEls.relocateDialog);
    pendingRelocation = null;
  });
  document.getElementById("project-relocate-confirm").addEventListener("click", () => void confirmRelocation());
  document.getElementById("project-relocate-open").addEventListener("click", () => {
    if (pendingRelocation) void openProjectById(pendingRelocation.projectId);
  });
  document.getElementById("reconnect-cancel").addEventListener("click", () => projectDialogClose(projectEls.reconnectDialog));
}
