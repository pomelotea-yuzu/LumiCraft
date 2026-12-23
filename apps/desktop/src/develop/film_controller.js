// C20 D1 · 胶片效果控制器：三项独立开关／强度／复位，走草稿→预览→放手确认。
// 只持有胶片草稿与手势令牌；当前照片、共享修订、试用仲裁与预览调度由页面与风格控制器保留。
// 模块导入没有 DOM/IPC 副作用，装配与事件绑定全部由页面显式调用。

const PARTS = [
  { key: "texture", label: "胶片质感", suggested: 35 },
  { key: "grain", label: "颗粒", suggested: 25 },
  { key: "glow", label: "辉光", suggested: 30 },
];

function initialStyle() {
  return {
    version: 1,
    texture: { enabled: false, strength_percent: 35 },
    grain: { enabled: false, strength_percent: 25 },
    glow: { enabled: false, strength_percent: 30 },
  };
}

// 按已确认段回填；无段用初值（三项关 + 建议强度）。
function styleFromConfirmed(confirmed) {
  const base = initialStyle();
  if (!confirmed || typeof confirmed !== "object") return base;
  for (const part of PARTS) {
    const value = confirmed[part.key];
    if (value && typeof value === "object") {
      base[part.key] = {
        enabled: Boolean(value.enabled),
        strength_percent: clampStrength(value.strength_percent, part.suggested),
      };
    }
  }
  return base;
}

function clampStrength(value, fallback) {
  const n = Number(value);
  if (!Number.isFinite(n)) return fallback;
  return Math.max(0, Math.min(100, Math.round(n)));
}

export function createFilmController({
  document: doc,
  invoke,
  readContext,
  isTrialActive,
  status,
  fail,
  applyRevision,
  refreshStatus,
  refreshPanel,
  requestPreview,
}) {
  const rows = new Map();
  for (const part of PARTS) {
    const row = doc.querySelector(`.film-row[data-film="${part.key}"]`);
    if (!row) continue;
    rows.set(part.key, {
      part,
      row,
      toggle: row.querySelector(".film-on"),
      slider: row.querySelector(".film-strength"),
      output: row.querySelector("output"),
      reset: row.querySelector(".film-reset"),
    });
  }
  const hint = doc.getElementById("film-trial-hint");
  const statusEl = doc.getElementById("film-status");

  let committed = initialStyle();
  let draft = null;
  let gesture = null;
  let dragging = null;
  let pendingDraft = Promise.resolve();
  let bound = false;

  function trialBlocking() {
    return typeof isTrialActive === "function" && isTrialActive();
  }

  function paint(style) {
    for (const [key, row] of rows) {
      const component = style[key] ?? { enabled: false, strength_percent: row.part.suggested };
      if (doc.activeElement !== row.slider) row.slider.value = String(component.strength_percent);
      row.toggle.checked = Boolean(component.enabled);
      row.output.textContent = String(component.strength_percent);
    }
    const blocked = trialBlocking();
    for (const row of rows.values()) {
      row.toggle.disabled = blocked;
      row.slider.disabled = blocked;
      row.reset.disabled = blocked;
    }
    if (hint) hint.hidden = !blocked;
  }

  function syncFromContext() {
    const context = readContext();
    committed = styleFromConfirmed(context.filmStyle);
    if (!gesture) {
      draft = null;
      paint(committed);
    }
  }

  function currentStyle() {
    return draft ?? committed;
  }

  async function beginGesture() {
    if (gesture) return gesture;
    const token = await invoke("prod_film_gesture_begin");
    gesture = { session: token.session, gesture: token.gesture };
    draft = styleFromConfirmed(currentStyle());
    return gesture;
  }

  function tokenReq() {
    return { token: { session: gesture.session, gesture: gesture.gesture } };
  }

  async function draftChange() {
    if (trialBlocking()) return;
    await beginGesture();
    await invoke("prod_film_gesture_draft", { req: { ...tokenReq(), style: draft, activation: readContext().activationId } });
    await requestPreview();
  }

  async function finishGesture() {
    if (!gesture) return;
    // 先等最后一次 draft IPC 落地，再确认；否则快放手势会把旧草稿提交掉。
    await pendingDraft;
    const out = await invoke("prod_film_gesture_commit", { req: tokenReq() });
    gesture = null;
    draft = null;
    applyRevision(out);
    // 必须同步权威基线：否则下一次开关会用旧的 committed 覆盖刚拖出的强度。
    committed = styleFromConfirmed(out.document?.film_style);
    paint(committed);
    status("胶片效果已确认");
    await refreshStatus();
    await refreshPanel();
    await requestPreview();
  }

  async function cancelGesture() {
    if (!gesture) return;
    await invoke("prod_film_gesture_cancel", { req: tokenReq() }).catch(() => {});
    gesture = null;
    draft = null;
    paint(committed);
    await requestPreview();
  }

  function bind() {
    if (bound) return;
    bound = true;
    for (const [key, row] of rows) {
      row.toggle.addEventListener("change", () => {
        if (trialBlocking()) { paint(currentStyle()); return; }
        const style = styleFromConfirmed(currentStyle());
        style[key].enabled = row.toggle.checked;
        // 开关走一次独立确认，不借草稿手势。
        invoke("prod_film_set", {
          req: { style, activation: readContext().activationId },
        })
          .then(async (out) => {
            applyRevision(out);
            committed = styleFromConfirmed(out.document?.film_style);
            paint(committed);
            status(out.changed ? "胶片开关已更新" : "胶片设置无变化");
            await refreshStatus();
            await refreshPanel();
            await requestPreview();
          })
          .catch((error) => { paint(committed); fail(error?.message || String(error)); });
      });
      row.slider.addEventListener("pointerdown", () => {
        if (trialBlocking()) return;
        dragging = key;
        beginGesture().catch((error) => fail(error?.message || String(error)));
      });
      row.slider.addEventListener("input", () => {
        if (trialBlocking()) { paint(currentStyle()); return; }
        if (!gesture) beginGesture().catch((error) => fail(error?.message || String(error)));
        const style = styleFromConfirmed(currentStyle());
        style[key] = { enabled: style[key].enabled, strength_percent: clampStrength(row.slider.value, row.part.suggested) };
        draft = style;
        row.output.textContent = String(style[key].strength_percent);
        pendingDraft = draftChange().catch((error) => fail(error?.message || String(error)));
      });
      const end = () => {
        if (dragging !== key) return;
        dragging = null;
        if (gesture) finishGesture().catch((error) => { cancelGesture(); fail(error?.message || String(error)); });
      };
      row.slider.addEventListener("pointerup", end);
      row.slider.addEventListener("pointercancel", end);
      row.slider.addEventListener("change", end);
      row.reset.addEventListener("click", () => {
        if (trialBlocking()) return;
        const style = styleFromConfirmed(currentStyle());
        style[key] = { enabled: false, strength_percent: row.part.suggested };
        invoke("prod_film_set", { req: { style, activation: readContext().activationId } })
          .then(async (out) => {
            applyRevision(out);
            committed = styleFromConfirmed(out.document?.film_style);
            paint(committed);
            status("已复位该项");
            await refreshStatus();
            await refreshPanel();
            await requestPreview();
          })
          .catch((error) => fail(error?.message || String(error)));
      });
    }
  }

  return {
    bind,
    syncFromContext,
    get hasPendingDraft() { return Boolean(gesture); },
    async discardDraft() { await cancelGesture(); },
    get style() { return currentStyle(); },
  };
}
