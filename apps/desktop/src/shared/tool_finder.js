import { buildCatalog, toolEntries, searchCatalog, locateResult } from "./tool_catalog.js";
import {
  TOOL_PREFS_KEY,
  loadPrefs,
  toggleFavorite,
  pushRecent,
  adjustedKeys,
  bindShortcut,
  clearShortcut,
  toolForShortcut,
} from "./tool_prefs.js";

export function createToolFinder({ document, openTopLayer, closeTopLayer, locateTool, status, fail, readPanelModel, readDocument, canLocate }) {
  // V3-08：工具偏好的本机持久化（失败时退回内存状态，不影响编辑）。
  function safeReadPrefs() {
    try {
      const text = document.defaultView.localStorage.getItem(TOOL_PREFS_KEY);
      return text ? JSON.parse(text) : null;
    } catch { return null; }
  }
  function saveToolPrefs() {
    try { document.defaultView.localStorage.setItem(TOOL_PREFS_KEY, JSON.stringify(toolPrefs)); } catch { /* 存储不可用时仅保留内存态 */ }
  }


  let toolPrefs = loadPrefs(safeReadPrefs());

  // ---- V3-03/1.3：⌘K 工具查找 ----
  let findResults = [];
  let findIndex = 0;

  function ensureFindCatalog() {
    return [...buildCatalog(readPanelModel()), ...toolEntries()];
  }

  function openFind() {
    const dialog = document.getElementById("find-dialog");
    const input = document.getElementById("find-input");
    if (!canLocate() || !dialog || !input || !dialog.hidden) return;
    dialog.hidden = false;
    ensureFindCatalog();
    input.value = "";
    renderFindResults("");
    openTopLayer(dialog, input, closeFind);
  }

  function closeFind() {
    const dialog = document.getElementById("find-dialog");
    if (!dialog) return;
    dialog.hidden = true;
    closeTopLayer(dialog);
  }

  /** V3-08：配置工具定位快捷键。系统保留键与已占用组合拒绝，保留既有命令。 */
  function configureToolShortcut(toolId) {
    const reserved = ["⌘K", "⌘Z", "⌘⇧Z", "⌘Y", "⌘S", "⌘O", "⌘P", "⌘0", "⌘1", "⌘2"];
    const currentCombo = toolPrefs.shortcuts[toolId];
    const occupied = Object.entries(toolPrefs.shortcuts)
      .filter(([id]) => id !== toolId)
      .map(([, combo]) => combo);
    const hint = currentCombo
      ? `当前：${currentCombo}。输入新组合，或输入「清除」解除绑定。`
      : "输入快捷键组合（如 ⌥1）。保留 ⌘K / 撤销等系统命令。";
    const answer = document.defaultView.prompt?.(`${toolId} 定位快捷键\n${hint}`, currentCombo ?? "");
    if (answer === null) return;
    const text = String(answer).trim();
    if (text === "清除" || text === "") {
      toolPrefs = clearShortcut(toolPrefs, toolId);
      saveToolPrefs();
      status("已清除该工具快捷键");
      renderFindResults(document.getElementById("find-input")?.value ?? "");
      return;
    }
    const result = bindShortcut(toolPrefs, toolId, text, [...reserved, ...occupied]);
    if (!result.ok) {
      status(result.reason === "conflict" ? "组合已被占用或属系统命令，请先解除" : "快捷键无效");
      return;
    }
    toolPrefs = result.prefs;
    saveToolPrefs();
    status(`已绑定 ${text}`);
    renderFindResults(document.getElementById("find-input")?.value ?? "");
  }

  // V4-08/1.2：停用组推导出的键映射到对应项目入口（曲线/混色/分色/分级）。
  const ADJUSTED_ENTRY = {
    curves: "light.curve",
    color_mix: "light.mix",
    split: "light.split",
    grading: "light.grading",
  };

  /** 查询为空时按「固定 / 近期 / 已调整 / 全部工具」分段；有查询时仍只做过滤。 */
  function buildFindView(query) {
    const catalog = ensureFindCatalog();
    // V3-08：已调整从当前确认文档推导（只展示，不改文档）。默认值取面板规格。
    const specDefaults = new Map(
      (readPanelModel()?.groups ?? []).flatMap((g) => g.items).map((it) => [it.key, it.default ?? 0]),
    );
    const adjusted = new Map(
      adjustedKeys(readDocument(), (key, value) =>
        Number(value) === Number(specDefaults.get(key) ?? 0),
      ).map((item) => [ADJUSTED_ENTRY[item.key] ?? item.key, item.disabled]),
    );
    const byKey = new Map(catalog.map((entry) => [entry.key, entry]));
    const seen = new Set();
    const take = (ids) => {
      const out = [];
      for (const id of ids) {
        const entry = byKey.get(id);
        if (!entry || seen.has(entry.key)) continue;
        seen.add(entry.key);
        out.push(entry);
      }
      return out;
    };
    if (String(query ?? "").trim()) {
      return { entries: searchCatalog(catalog, query), adjusted, sections: null };
    }
    const sections = [];
    const pinned = take(toolPrefs.favorites);
    if (pinned.length) sections.push({ title: "固定", entries: pinned });
    const recent = take(toolPrefs.recent);
    if (recent.length) sections.push({ title: "近期", entries: recent });
    const adjustedEntries = take([...adjusted.keys()]);
    if (adjustedEntries.length) sections.push({ title: "已调整", entries: adjustedEntries });
    sections.push({ title: "全部工具", entries: catalog });
    return { entries: sections.flatMap((section) => section.entries), adjusted, sections };
  }

  function renderFindResults(query) {
    const list = document.getElementById("find-results");
    if (!list) return;
    const view = buildFindView(query);
    findResults = view.entries;
    findIndex = 0;
    list.replaceChildren();
    const adjusted = view.adjusted;
    let index = 0;
    const renderEntry = (entry) => {
      const i = index;
      index += 1;
      const item = document.createElement("div");
      item.className = "find-result";
      const row = document.createElement("button");
      row.type = "button";
      // 保留 button 原生可访问语义（Android/WebView 下 role=option 会被读成 StaticText），
      // 用 aria-selected 表达选中态，listbox 语义由容器承担。
      row.setAttribute("aria-selected", i === 0 ? "true" : "false");
      row.dataset.findIndex = String(i);
      row.dataset.active = i === 0 ? "1" : "0";
      const scope = entry.scope === "local" ? "局部" : entry.scope === "mask" ? "蒙版" : "全局";
      const toolId = entry.key;
      const isFav = toolPrefs.favorites.includes(toolId);
      const shortcut = toolPrefs.shortcuts[toolId] ? ` [${toolPrefs.shortcuts[toolId]}]` : "";
      const adjustedMark = !adjusted.has(entry.key) ? "" : adjusted.get(entry.key) ? " · 已停用" : " · 已调整";
      row.textContent = `${isFav ? "★ " : ""}${entry.label} · ${scope}${entry.groupTitle ? ` · ${entry.groupTitle}` : ""}${adjustedMark}${shortcut}`;
      row.addEventListener("click", () => {
        choose(findResults[i]);
      });
      // 常用固定按钮（独立小按钮，冒泡阻止，不触发定位）。
      item.append(row);
      const star = document.createElement("button");
      star.type = "button";
      star.className = "find-fav";
      star.textContent = isFav ? "★" : "☆";
      star.setAttribute("aria-label", isFav ? "取消常用" : "固定为常用");
      star.addEventListener("click", (e) => {
        e.stopPropagation();
        toolPrefs = toggleFavorite(toolPrefs, toolId);
        saveToolPrefs();
        renderFindResults(query);
      });
      // 快捷键配置：只给光色类工具开放，冲突请用户先解除已有绑定。
      if (toolId.startsWith("light.") || entry.group === "light") {
        const keyBtn = document.createElement("button");
        keyBtn.type = "button";
        keyBtn.className = "find-key";
        keyBtn.textContent = "⌨";
        keyBtn.setAttribute("aria-label", toolPrefs.shortcuts[toolId] ? "修改快捷键" : "设置快捷键");
        keyBtn.addEventListener("click", (e) => {
          e.stopPropagation();
          configureToolShortcut(toolId);
        });
        item.appendChild(keyBtn);
      }
      item.appendChild(star);
      list.appendChild(item);
    };
    if (view.sections) {
      for (const section of view.sections) {
        if (!section.entries.length) continue;
        const head = document.createElement("div");
        head.className = "find-section";
        head.textContent = section.title;
        list.appendChild(head);
        for (const entry of section.entries) renderEntry(entry);
      }
    } else {
      for (const entry of view.entries) renderEntry(entry);
    }
    if (!findResults.length) {
      const empty = document.createElement("p");
      empty.className = "find-empty";
      empty.textContent = "没有匹配的工具";
      list.appendChild(empty);
    }
  }

  function moveFindSelection(delta) {
    if (!findResults.length) return;
    findIndex = (findIndex + delta + findResults.length) % findResults.length;
    const list = document.getElementById("find-results");
    list?.querySelectorAll("[data-find-index]").forEach((el) => {
      const active = Number(el.dataset.findIndex) === findIndex;
      el.dataset.active = active ? "1" : "0";
      el.setAttribute("aria-selected", active ? "true" : "false");
    });
    list?.querySelector(`[data-find-index="${findIndex}"]`)?.scrollIntoView?.({ block: "nearest" });
  }


  function choose(entry) {
    const location = locateResult(entry);
    if (!location) return;
    closeFind();
    toolPrefs = pushRecent(toolPrefs, entry.key);
    saveToolPrefs();
    void locateTool(location).catch((error) => fail(error?.message || String(error)));
  }

  const input = document.getElementById("find-input");
  document.getElementById("tool-find").addEventListener("click", openFind);
  input.addEventListener("input", () => renderFindResults(input.value));
  input.addEventListener("keydown", (event) => {
    if (event.isComposing || event.keyCode === 229) return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      moveFindSelection(event.key === "ArrowDown" ? 1 : -1);
    } else if (event.key === "Enter") {
      event.preventDefault();
      choose(findResults[findIndex]);
    }
  });

  document.defaultView.addEventListener("keydown", (e) => {
    if (e.isComposing || e.keyCode === 229 || e.repeat || !canLocate()) return;
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
      e.preventDefault();
      openFind();
      return;
    }
    const tag = document.activeElement?.tagName;
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
    if (document.getElementById("find-dialog")?.hidden === false) return;
    if (!e.metaKey && !e.altKey) return;
    const combo = `${e.metaKey ? "⌘" : ""}${e.altKey ? "⌥" : ""}${e.shiftKey ? "⇧" : ""}${e.key.toUpperCase()}`;
    const toolId = toolForShortcut(toolPrefs, combo);
    if (!toolId) return;
    e.preventDefault();
    const entry = ensureFindCatalog().find((item) => item.key === toolId);
    choose(entry);
  });
}
