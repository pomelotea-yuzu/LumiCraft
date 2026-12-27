const homeModes = new Set(["style", "layers"]);
const portraitTools = new Set(["person", "skin", "portrait", "makeup", "warp", "liquify", "bodyShape"]);
// V4-17/1：正式「人像」八类入口直接落在专用页；旧「局部」子工具名映射到同一类别。
const portraitCategories = new Set([
  "texture", "tone", "blemish", "facial", "hair", "makeup", "faceShape", "bodyShape",
]);
const legacyPortraitCategory = {
  skin: "texture",
  portrait: "texture",
  makeup: "makeup",
  warp: "faceShape",
  bodyShape: "bodyShape",
};
// V4-08/1.1：基础工具的项目标题显示作用对象；专业面板仍用各自的对象与操作。
const panelObjects = { view: "整张照片", crop: "当前版本", portrait: "当前人物" };

export function createToolNavigation({
  document: doc, readLocalTool, confirmCrop, expandPanel, setTool, setLocalTool, setPanelMode, fail, openFold,
}) {
  const get = (id) => doc.getElementById(id);
  const buttons = [...get("tool-tabs").querySelectorAll("button")];
  const categoryOf = (button) => button.dataset.toolAction ?? button.dataset.toolTab;
  let pending = Promise.resolve();

  function show(category) {
    for (const button of buttons) {
      const active = categoryOf(button) === category;
      button.dataset.active = active ? "1" : "0";
      button.setAttribute("aria-pressed", String(active));
      if (active) {
        const label = button.dataset.label ?? "";
        const object = panelObjects[category];
        get("panel-title").textContent = object ? `${label} · ${object}` : label;
      }
    }
    get("panel").dataset.category = category;
    get("panel-dock").hidden = category !== "view";
  }

  let queued = null;
  let activeRun = null;

  function targetOf(category, localTool) {
    if (localTool === "refineLiquify") return "gradient";
    if (category === "portrait") return "portrait";
    return homeModes.has(category) || category === "develop" ? "view" : category;
  }

  function portraitCategoryOf(localTool) {
    if (portraitCategories.has(localTool)) return localTool;
    return legacyPortraitCategory[localTool] ?? "texture";
  }

  /**
   * V4-08/5.2：导航与预览分离；等待守门期间新选择只替换尚未开始的目标，
   * 过期的待处理目标不执行，草稿决定只处理一次。
   */
  function select(category, localTool) {
    queued = { category, localTool };
    if (activeRun) return activeRun;
    activeRun = (async () => {
      try {
        while (queued) {
          let request = queued;
          queued = null;
          let target = targetOf(request.category, request.localTool);
          if (target !== "crop" && !(await confirmCrop())) {
            queued = null;
            return false;
          }
          if (queued) {
            request = queued;
            queued = null;
            const nextTarget = targetOf(request.category, request.localTool);
            if (nextTarget !== "crop" && target === "crop" && !(await confirmCrop())) {
              queued = null;
              return false;
            }
            target = nextTarget;
          }
          expandPanel();
          await setTool(target);
          if (target === "view") {
            setPanelMode(homeModes.has(request.category) ? request.category : "adjust");
            const develop = request.category === "develop";
            get("panel-home").hidden = develop;
            get("panel-develop").hidden = !develop;
            get("develop-unavailable").hidden = !get("raw-develop-box").hidden;
          } else if (target === "gradient") {
            const current = readLocalTool();
            const portrait = portraitTools.has(current);
            const fallback = request.category === "portrait" ? "skin" : "linear";
            await setLocalTool(request.localTool ?? (current !== "refineLiquify" && portrait === (request.category === "portrait") ? current : fallback));
          } else if (target === "portrait") {
            await setLocalTool(portraitCategoryOf(request.localTool));
          }
          show(request.category);
          get("panel-body").scrollTop = 0;
        }
        return true;
      } finally {
        activeRun = null;
      }
    })();
    return activeRun;
  }

  function bind() {
    for (const button of buttons) {
      button.addEventListener("click", () => select(categoryOf(button)).catch(fail));
    }
    for (const button of doc.querySelectorAll("[data-shaping-tool]")) {
      button.addEventListener("click", () => {
        const tool = button.dataset.shapingTool;
        const category = tool === "bodyShape" ? "portrait" : "crop";
        select(category, tool === "crop" ? undefined : tool).catch(fail);
      });
    }
    for (const [shortcut, id] of [["dock-curve", "curve-fold"], ["dock-mix", "mix-fold"]]) {
      get(shortcut).addEventListener("click", () => {
        if (openFold) {
          openFold(id);
          return;
        }
        const fold = get(id);
        fold.open = true;
        fold.scrollIntoView({ block: "nearest" });
      });
    }
  }

  return { bind, select, show };
}
