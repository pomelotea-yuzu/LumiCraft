// V3-20 · 创意风格右栏控制器：调色分项/光效分项的开关、强度、换序与复位，
// 走草稿→预览→放手确认；一次性开关/换序/复位/采用匹配走独立确认。
// 参考图分栏视图与取色由页面单独装配；这里只持有创意风格段与手势令牌。
// 模块导入没有 DOM/IPC 副作用，装配与事件绑定全部由页面显式调用。
import {
  adoptMatch,
  isSegmentEmpty,
  moveColorStep,
  resetComponent,
  segmentFromConfirmed,
  setComponent,
} from "./creative_style_model.js";
import { normalizeStops, moveStop, addStop, removeStop, setStopColor } from "../shared/gradient_stops.js";
import { dragCenter, dragRadius, normalizeShape } from "../shared/effect_handles.js";

const COLOR_KEYS = ["gradient", "duotone", "selective", "split_tone", "film_tone"];
const EFFECT_KEYS = [
  "fade", "vignette", "spot", "leak", "local_light", "soft_focus", "glow_ext", "grain_size",
];

export function createCreativeStyleController({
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
  for (const key of [...COLOR_KEYS, ...EFFECT_KEYS]) {
    const row = doc.querySelector(`.creative-row[data-creative="${key}"]`);
    if (!row) continue;
    rows.set(key, {
      key,
      row,
      group: COLOR_KEYS.includes(key) ? "color" : "effects",
      toggle: row.querySelector(".creative-on"),
      slider: row.querySelector(".creative-strength"),
      output: row.querySelector("output"),
      reset: row.querySelector(".creative-reset"),
      up: row.querySelector(".creative-up"),
      down: row.querySelector(".creative-down"),
    });
  }
  const hint = doc.getElementById("creative-trial-hint");
  const statusEl = doc.getElementById("creative-status");

  let committed = segmentFromConfirmed(null);
  let draft = null;
  let gesture = null;
  let dragging = null;
  let bound = false;

  function trialBlocking() {
    return typeof isTrialActive === "function" && isTrialActive();
  }

  function paint(segment) {
    for (const row of rows.values()) {
      const bag = row.group === "color" ? segment.color : segment.effects;
      const component = bag?.[row.key]?.component ?? { enabled: false, strength_percent: 0 };
      if (row.slider && doc.activeElement !== row.slider) {
        row.slider.value = String(component.strength_percent);
      }
      if (row.toggle) row.toggle.checked = Boolean(component.enabled);
      if (row.output) row.output.textContent = String(component.strength_percent);
      const blocked = trialBlocking();
      for (const el of [row.toggle, row.slider, row.reset, row.up, row.down]) {
        if (el) el.disabled = blocked;
      }
    }
    if (hint) hint.hidden = !trialBlocking();
  }

  function syncFromContext() {
    const context = readContext();
    committed = segmentFromConfirmed(context.creativeStyle);
    if (!gesture) {
      draft = null;
      paint(committed);
    }
  }

  function current() {
    return draft ?? committed;
  }

  async function beginGesture() {
    if (gesture) return gesture;
    const token = await invoke("prod_creative_style_gesture_begin");
    gesture = { session: token.session, gesture: token.gesture };
    draft = segmentFromConfirmed(current());
    return gesture;
  }

  function tokenReq() {
    return { token: { session: gesture.session, gesture: gesture.gesture } };
  }

  function commitOutcome(out) {
    applyRevision(out);
    committed = segmentFromConfirmed(out.document?.creative_style);
    draft = null;
    gesture = null;
    paint(committed);
  }

  async function setOnce(segment, message) {
    if (trialBlocking()) return;
    const out = await invoke("prod_creative_style_set", {
      req: { segment: isSegmentEmpty(segment) ? null : segment, activation: readContext().activationId },
    });
    commitOutcome(out);
    status(out.changed ? message : "创意风格无变化");
    await refreshStatus();
    await refreshPanel();
    await requestPreview();
  }

  async function finishGesture() {
    if (!gesture) return;
    const out = await invoke("prod_creative_style_gesture_commit", { req: tokenReq() });
    commitOutcome(out);
    status("创意风格已确认");
    await refreshStatus();
    await refreshPanel();
    await requestPreview();
  }

  async function cancelGesture() {
    if (!gesture) return;
    await invoke("prod_creative_style_gesture_cancel", { req: tokenReq() }).catch(() => {});
    gesture = null;
    draft = null;
    paint(committed);
    await requestPreview();
  }

  function bind() {
    if (bound) return;
    bound = true;
    for (const row of rows.values()) {
      row.toggle?.addEventListener("change", () => {
        if (trialBlocking()) { paint(current()); return; }
        const next = setComponent(current(), row.group, row.key, { enabled: row.toggle.checked });
        setOnce(next, "创意风格开关已更新").catch((error) => {
          paint(committed); fail(error?.message || String(error));
        });
      });
      row.slider?.addEventListener("pointerdown", () => {
        if (trialBlocking()) return;
        beginGesture().catch((error) => fail(error?.message || String(error)));
      });
      row.slider?.addEventListener("input", () => {
        if (trialBlocking()) { paint(current()); return; }
        if (!gesture) beginGesture().catch((error) => fail(error?.message || String(error)));
        draft = setComponent(draft ?? committed, row.group, row.key, {
          strength_percent: Number(row.slider.value),
        });
        if (row.output) row.output.textContent = row.slider.value;
        const segment = isSegmentEmpty(draft) ? null : draft;
        Promise.resolve(gesture ?? beginGesture())
          .then(() =>
            invoke("prod_creative_style_gesture_draft", {
              req: { ...tokenReq(), segment, activation: readContext().activationId },
            }),
          )
          .then(() => requestPreview())
          .catch((error) => fail(error?.message || String(error)));
      });
      const end = () => {
        if (gesture) finishGesture().catch((error) => { cancelGesture(); fail(error?.message || String(error)); });
      };
      row.slider?.addEventListener("pointerup", end);
      row.slider?.addEventListener("pointercancel", end);
      row.reset?.addEventListener("click", () => {
        const next = resetComponent(current(), row.group, row.key, 0);
        setOnce(next, "已复位该项").catch((error) => fail(error?.message || String(error)));
      });
      row.up?.addEventListener("click", () => {
        const next = segmentFromConfirmed(current());
        next.color_order = moveColorStep(next.color_order, `style.color.${row.key}`, -1);
        setOnce(next, "调色顺序已更新").catch((error) => fail(error?.message || String(error)));
      });
      row.down?.addEventListener("click", () => {
        const next = segmentFromConfirmed(current());
        next.color_order = moveColorStep(next.color_order, `style.color.${row.key}`, 1);
        setOnce(next, "调色顺序已更新").catch((error) => fail(error?.message || String(error)));
      });
    }
  }

  // 采用参考匹配：analysis 为后端 analyze_reference_match 的输出，selected 为勾选项。
  async function adoptReferenceMatch(analysis, selected) {
    const next = adoptMatch(current(), analysis, selected);
    await setOnce(next, "已采用参考匹配");
  }

  // 渐变色标编辑：增量修改某个调色项的 stops，走一次性确认。
  async function setGradientStops(key, stops) {
    const next = segmentFromConfirmed(current());
    const bag = next.color ??= {};
    const item = bag[key];
    if (!item || !Array.isArray(item.stops)) return;
    item.stops = normalizeStops(stops);
    await setOnce(next, "渐变色标已更新");
  }

  function getGradientStops(key) {
    return current().color?.[key]?.stops ?? normalizeStops(null);
  }

  // 光效画布手柄：拖动中心/半径后归一坐标写回形状，走一次性确认。
  async function moveShape(key, shape) {
    const next = segmentFromConfirmed(current());
    const bag = next.effects ??= {};
    const item = bag[key];
    if (!item || !item.shape) return;
    item.shape = normalizeShape(shape);
    await setOnce(next, "光效位置已更新");
  }

  function getShape(key) {
    return normalizeShape(current().effects?.[key]?.shape);
  }

  return {
    bind,
    syncFromContext,
    adoptReferenceMatch,
    setGradientStops,
    getGradientStops,
    moveShape,
    getShape,
    get hasPendingDraft() { return Boolean(gesture); },
    async discardDraft() { await cancelGesture(); },
    get segment() { return current(); },
  };
}
