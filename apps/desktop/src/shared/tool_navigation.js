const homeModes = new Set(["style", "layers"]);
const portraitTools = new Set(["person", "skin", "portrait", "makeup", "warp", "liquify", "bodyShape"]);

export function createToolNavigation({
  document: doc, readLocalTool, confirmCrop, expandPanel, setTool, setLocalTool, setPanelMode, fail,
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
      if (active) get("panel-title").textContent = button.dataset.label;
    }
    get("panel").dataset.category = category;
    get("panel-dock").hidden = category !== "view";
  }

  function select(category, localTool) {
    pending = pending.catch(() => {}).then(async () => {
      const target = category === "portrait" || localTool === "refineLiquify" ? "gradient"
        : homeModes.has(category) || category === "develop" ? "view" : category;
      if (target !== "crop" && !(await confirmCrop())) return false;
      expandPanel();
      await setTool(target);
      if (target === "view") {
        setPanelMode(homeModes.has(category) ? category : "adjust");
        const develop = category === "develop";
        get("panel-home").hidden = develop;
        get("panel-develop").hidden = !develop;
        get("develop-unavailable").hidden = !get("raw-develop-box").hidden;
      } else if (target === "gradient") {
        const current = readLocalTool();
        const portrait = portraitTools.has(current);
        const fallback = category === "portrait" ? "skin" : "linear";
        await setLocalTool(localTool ?? (current !== "refineLiquify" && portrait === (category === "portrait") ? current : fallback));
      }
      show(category);
      get("panel-body").scrollTop = 0;
      return true;
    });
    return pending;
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
        const fold = get(id);
        fold.open = true;
        fold.scrollIntoView({ block: "nearest" });
      });
    }
  }

  return { bind, select, show };
}
