import {
  READINESS_TEXT, SOURCE_TEXT, filterCapabilities,
  offlineSummary, sizeText, versionText, formatModelBytes,
} from "./local_models_view.js";

export function createModelDialogController({ document, invoke, openTopLayer, closeTopLayer, taskController, onSkyChanged, fail }) {
  // ---- V3-13 · 本机模型页 ----
  const modelDialog = {
    root: document.getElementById("model-dialog"),
    list: document.getElementById("model-list"),
    note: document.getElementById("model-note"),
    search: document.getElementById("model-search"),
    ready: document.getElementById("model-filter-ready"),
    missing: document.getElementById("model-filter-missing"),
  };
  let modelCaps = [];
  let modelDownload = null;
  let modelTaskWatch = null;
  const modelTaskNote = document.getElementById("model-task-note");
  const modelDownloadControls = document.getElementById("model-downloads");
  const modelPrepareButton = document.getElementById("model-sky-prepare");
  const modelImportButton = document.getElementById("model-sky-import");
  const modelRemoveButton = document.getElementById("model-sky-remove");

  async function refreshModelCatalog() {
    if (!modelDialog.root || modelDialog.root.hidden) return;
    try {
      const result = await invoke("prod_local_model_catalog");
      modelCaps = result?.capabilities ?? [];
      modelDownload = result?.download ?? null;
      renderModelList();
      renderModelActions(result?.task);
      if (result?.task && modelRunning(result.task) && modelTaskWatch !== result.task.id) {
        void watchModelTask(result.task);
      }
    } catch (error) {
      if (modelDialog.note) modelDialog.note.textContent = `能力目录读取失败：${error?.message || error}`;
    }
  }

  function renderModelList() {
    if (!modelDialog.list) return;
    const only = modelDialog.ready?.getAttribute("aria-pressed") === "true" ? "ready"
      : modelDialog.missing?.getAttribute("aria-pressed") === "true" ? "missing" : null;
    const shown = filterCapabilities(modelCaps, modelDialog.search?.value ?? "", only);
    modelDialog.list.replaceChildren();
    const descriptions = {
      "model.vision.unsupported": "当前系统不支持闭眼检测。",
      "model.sky.bundled_missing": "准备天空模型后可离线识别。",
      "model.sky.load": "无法加载随包天空模型，可尝试重新准备。",
      "model.depth.bundled_missing": "此版本的应用未附带深度模型。",
      "model.depth.load": "当前系统无法加载随包深度模型。",
    };
    for (const cap of shown) {
      const row = document.createElement("div");
      row.className = "model-row";
      row.setAttribute("role", "listitem");
      const title = document.createElement("span");
      title.className = "model-purpose";
      title.textContent = cap.purpose.replace(/^选片 · /, "");
      const badge = document.createElement("span");
      badge.className = "model-badge";
      badge.dataset.state = cap.readiness;
      badge.textContent = READINESS_TEXT[cap.readiness] ?? cap.readiness;
      row.append(title, badge);
      const detail = document.createElement("span");
      detail.className = "model-detail";
      const details = [SOURCE_TEXT[cap.source]];

      if (cap.version) {
        row.title = `实际版本 ${versionText(cap)}`;
        if (cap.source === "downloadable" || cap.source === "bundled") details.push(`版本 ${versionText(cap)}`);
      }
      if (cap.bytesOnDisk > 0) details.push(sizeText(cap));
      if (descriptions[cap.reason]) details.push(descriptions[cap.reason]);
      detail.textContent = details.filter(Boolean).join(" · ");
      row.append(detail);
      if (cap.id === "mask.sky") row.append(modelDownloadControls);
      modelDialog.list.append(row);
    }
    if (!shown.length) {
      const empty = document.createElement("p");
      empty.className = "model-detail";
      empty.textContent = "没有符合条件的能力。";
      modelDialog.list.append(empty);
    }
    const summary = offlineSummary(modelCaps);
    if (modelDialog.note) {
      const cullingReady = offlineSummary(modelCaps.filter((cap) => cap.id.startsWith("culling."))).allReady;
      const missing = summary.missing ? ` · ${summary.missing} 项待准备` : "";
      modelDialog.note.textContent = cullingReady ? `选片能力可离线使用${missing}` : `${summary.ready} 项已就绪${missing}`;
    }
  }

  function openModelDialog() {
    if (!modelDialog.root) return;
    modelDialog.root.hidden = false;
    openTopLayer(modelDialog.root, modelDialog.search, closeModelDialog);
    void refreshModelCatalog();
  }
  function closeModelDialog() {
    if (modelDialog.root) modelDialog.root.hidden = true;
    closeTopLayer(modelDialog.root);
  }

  document.getElementById("model-open")?.addEventListener("click", openModelDialog);
  document.getElementById("model-dialog-close")?.addEventListener("click", closeModelDialog);

  const MODEL_PHASE = {
    queued: "正在准备天空模型",
    downloading: "正在读取天空模型",
    verifying: "正在核验天空模型",
    compiling: "正在编译并试算天空模型",
    ready: "天空模型已就绪，可离线使用",
    cancelled: "已停止准备天空模型",
    failed: "天空模型准备失败",
  };

  function modelErrorText(error) {
    const code = String(error ?? "");
    if (code.includes("model.download")) return "天空模型准备失败。无法连接下载源，可重试或从本机安装。";
    if (code.includes("model.remove.in_use")) return "模型仍在识别，完成后可以移除。";
    if (code.includes("model.import") || code.includes("model.install.digest") || code.includes("model.install.size")) {
      return "模型包不完整或版本不匹配，请选择登记版本的完整文件夹。";
    }
    if (code.includes("model.compile")) return "系统无法编译或运行这个模型，请重试或使用现有版本。";
    return "模型操作未完成，请检查本机空间后重试。";
  }

  function modelRunning(task) {
    return ["queued", "downloading", "verifying", "compiling"].includes(task?.phase);
  }

  function renderModelActions(task) {
    const res = modelDownload;
    const source = document.getElementById("model-sky-source");
    source.textContent = res?.canPrepare
      ? `下载 ${formatModelBytes(res.downloadBytes)} · ${res.source} · ${res.license}`
      : "";
    modelDownloadControls.hidden = !res?.canPrepare && !res?.installedVersion && !modelRunning(task);
    for (const button of [modelPrepareButton, modelImportButton]) {
      button.hidden = !res?.canPrepare;
      button.disabled = modelRunning(task);
    }
    modelPrepareButton.textContent = res?.isUpdate ? "更新天空模型…" : "备齐离线资源…";
    modelRemoveButton.hidden = !res?.installedVersion;
    modelRemoveButton.disabled = modelRunning(task);
    const message = task && (task.cancelled && modelRunning(task) ? "正在停止天空模型准备" : MODEL_PHASE[task.phase]);
    modelTaskNote.textContent = task?.phase === "failed" ? modelErrorText(task.reason) : message ?? "";
  }

  async function watchModelTask(initial, packagePath = null) {
    modelTaskWatch = initial.id;
    let task = initial;
    while (task?.id === modelTaskWatch) {
      renderModelActions(task);
      const running = modelRunning(task);
      taskController.showAux("model", "sky-seg-small", {
        label: task.cancelled && running ? "正在停止" : MODEL_PHASE[task.phase],
        stoppable: running && !task.cancelled,
        retryable: ["failed", "cancelled"].includes(task.phase),
      }, {
        view: openModelDialog,
        stop: () => invoke("prod_local_model_stop", { id: task.id }).catch(fail),
        retry: () => { void prepareSkyModel(packagePath); },
      });
      if (!running) {
        modelTaskWatch = null;
        if (task.phase === "ready") {
          onSkyChanged();
        }
        await refreshModelCatalog();
        return;
      }
      await new Promise((resolve) => setTimeout(resolve, 350));
      try {
        task = await invoke("prod_local_model_status");
      } catch (error) {
        modelTaskWatch = null;
        fail(error?.message ?? String(error));
        return;
      }
    }
  }

  async function confirmModelChange(title, message) {
    const result = await invoke("plugin:dialog|message", { title, message, buttons: "OkCancel" });
    return result === "Ok";
  }

  async function prepareSkyModel(packagePath = null) {
    const res = modelDownload;
    if (!res?.canPrepare) return;
    if (packagePath === null) {
      const message = `下载「选择天空」模型 ${res.version}？来源 ${res.source}。下载量 ${formatModelBytes(res.downloadBytes)}，安装时还需空间存放编译产物。`;
      try {
        if (!await confirmModelChange("准备离线资源", message)) return;
      } catch (error) {
        fail(error?.message ?? String(error));
        return;
      }
    }
    modelPrepareButton.disabled = true;
    modelImportButton.disabled = true;
    try {
      const task = await invoke("prod_local_model_prepare", {
        resourceId: res.resourceId, version: res.version, package: packagePath,
      });
      if (modelTaskWatch !== task.id) void watchModelTask(task, packagePath);
    } catch (error) {
      renderModelActions(null);
      modelTaskNote.textContent = modelErrorText(error?.message ?? error);
    }
  }

  async function importSkyModel() {
    try {
      const path = await invoke("plugin:dialog|open", {
        options: {
          title: "选择已下载的 SkySegSmall.mlpackage 或其所在文件夹",
          directory: true, multiple: false,
        },
      });
      if (typeof path === "string") await prepareSkyModel(path);
    } catch (error) {
      fail(error?.message ?? String(error));
    }
  }

  async function removeSkyModel() {
    const res = modelDownload;
    if (!res?.installedVersion) return;
    const footprint = modelCaps.find((cap) => cap.id === "mask.sky");
    const effect = res.fallback ? "之后将使用随包模型。" : "之后需重新准备模型才能识别新的天空选区。";
    const message = `移除天空模型 ${res.installedVersion}？占用 ${sizeText(footprint)}。${effect}已应用的选区仍可使用。`;
    try {
      if (!await confirmModelChange("移除下载副本", message)) return;
      await invoke("prod_local_model_remove", { resourceId: res.resourceId, version: res.installedVersion });
      onSkyChanged();
      await refreshModelCatalog();
    } catch (error) {
      modelTaskNote.textContent = modelErrorText(error?.message ?? error);
    }
  }

  modelPrepareButton?.addEventListener("click", () => { void prepareSkyModel(); });
  modelImportButton?.addEventListener("click", () => { void importSkyModel(); });
  modelRemoveButton?.addEventListener("click", () => { void removeSkyModel(); });
  modelDialog.search?.addEventListener("input", renderModelList);
  modelDialog.ready?.addEventListener("click", () => {
    const on = modelDialog.ready.getAttribute("aria-pressed") !== "true";
    modelDialog.ready.setAttribute("aria-pressed", on ? "true" : "false");
    modelDialog.missing?.setAttribute("aria-pressed", "false");
    renderModelList();
  });
  modelDialog.missing?.addEventListener("click", () => {
    const on = modelDialog.missing.getAttribute("aria-pressed") !== "true";
    modelDialog.missing.setAttribute("aria-pressed", on ? "true" : "false");
    modelDialog.ready?.setAttribute("aria-pressed", "false");
    renderModelList();
  });

  return { open: openModelDialog };
}
