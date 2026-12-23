// V3-19 · HDR 高光控件：一条滑杆 + 复位 + 开关，只在 HDR 版本出现。
// 数值读写与归一走 hdr_panel.js（纯逻辑），补丁由生产页 sendBatch 发送。
// 手势收尾语义与其余滑杆一致：pointerup/keyup/change 各收尾一次，窗口失焦取消。

import {
  HDR_EV_MAX, HDR_EV_MIN, HDR_EV_STEP, clampCentiEv, formatEv,
  highlightCentiEv, inputLabel, isBlocked, isHighlightEnabled,
} from "./hdr_panel.js";
import { createSliderGesture } from "../shared/slider_gesture.js";

/**
 * 建 HDR 高光控件。handlers:
 *   onHighlight(centiEv) — 拖动/输入的末值
 *   onReset()            — 复位到零 EV（一次确认）
 *   onEnabled(bool)      — 开关
 *   onGestureEnd()       — 松手/抬键确认
 *   onGestureCancel()    — 窗口失焦取消
 * 返回 { root, setDocument(doc), visible }。
 */
export function createHdrControls(doc, handlers = {}, win = globalThis.window) {
  const disposers = [];
  const root = doc.createElement("fieldset");
  root.className = "tool-group hdr-controls";
  root.dataset.testid = "hdr-controls";
  const legend = doc.createElement("legend");
  legend.textContent = "HDR 高光";
  root.appendChild(legend);

  const note = doc.createElement("p");
  note.className = "hdr-note";
  note.dataset.testid = "hdr-input-note";
  root.appendChild(note);

  const toggle = doc.createElement("input");
  toggle.type = "checkbox";
  toggle.id = "hdr-highlight-enabled";
  toggle.setAttribute("aria-label", "启用 HDR 高光");
  const toggleLabel = doc.createElement("label");
  toggleLabel.htmlFor = toggle.id;
  toggleLabel.textContent = "启用";
  const toggleRow = doc.createElement("div");
  toggleRow.className = "hdr-toggle-row";
  toggleRow.append(toggle, toggleLabel);
  root.appendChild(toggleRow);
  toggle.addEventListener("change", () => handlers.onEnabled?.(toggle.checked));

  const row = doc.createElement("label");
  row.className = "param-row";
  row.dataset.lc = "HDR 高光";
  const name = doc.createElement("span");
  name.className = "param-name";
  name.textContent = "高光 EV";
  const input = doc.createElement("input");
  input.type = "range";
  input.id = "hdr-highlight-ev";
  input.min = String(HDR_EV_MIN);
  input.max = String(HDR_EV_MAX);
  input.step = String(HDR_EV_STEP);
  input.setAttribute("aria-label", "HDR 高光 EV");
  const out = doc.createElement("output");
  out.dataset.testid = "hdr-ev-readout";
  out.textContent = formatEv(0);
  const reset = doc.createElement("button");
  reset.type = "button";
  reset.className = "param-reset";
  reset.id = "hdr-highlight-reset";
  reset.textContent = "↺";
  reset.setAttribute("aria-label", "HDR 高光复位");
  row.append(name, input, out, reset);
  root.appendChild(row);

  const gesture = createSliderGesture();
  const settle = (result) => {
    if (result === "finish") handlers.onGestureEnd?.();
    else if (result === "cancel") handlers.onGestureCancel?.();
  };

  input.addEventListener("pointerdown", () => gesture.pointerDown());
  input.addEventListener("keydown", (e) => {
    if (e.key === "ArrowUp" || e.key === "ArrowDown" || e.key === "Home" || e.key === "End") {
      gesture.keyPressed();
    }
  });
  input.addEventListener("keyup", (e) => {
    if (e.key === "ArrowUp" || e.key === "ArrowDown" || e.key === "Home" || e.key === "End") {
      settle(gesture.keyReleased());
    }
  });
  input.addEventListener("change", () => settle(gesture.changed()));
  input.addEventListener("pointerup", () => settle(gesture.pointerUp()));
  input.addEventListener("pointercancel", () => settle(gesture.pointerCancel()));
  input.addEventListener("blur", () => settle(gesture.elementBlur()));
  // 窗口失焦取消优先于元素 blur（与生产页其余滑杆同口径），整段作废不确认。
  const onWindowBlur = () => settle(gesture.windowBlur());
  win?.addEventListener?.("blur", onWindowBlur);
  disposers.push(() => win?.removeEventListener?.("blur", onWindowBlur));

  const emit = () => {
    const value = clampCentiEv(input.value);
    out.textContent = formatEv(value);
    handlers.onHighlight?.(value);
  };
  input.addEventListener("input", emit);
  reset.addEventListener("click", () => {
    input.value = "0";
    out.textContent = formatEv(0);
    handlers.onReset?.();
    row.dispatchEvent(new Event("change", { bubbles: true }));
  });

  function setDocument(currentDoc) {
    const visible = Boolean(currentDoc?.hdr);
    root.hidden = !visible;
    if (!visible) return;
    const value = highlightCentiEv(currentDoc);
    input.value = String(value);
    out.textContent = formatEv(value);
    toggle.checked = isHighlightEnabled(currentDoc);
    const blocked = isBlocked(currentDoc);
    input.disabled = blocked || !toggle.checked;
    reset.disabled = blocked;
    toggle.disabled = blocked;
    note.textContent = blocked
      ? `冻结解释：${inputLabel(currentDoc)} · 输入失联，高光不可用`
      : `冻结解释：${inputLabel(currentDoc)}（本版本固定，不随编辑改变）`;
  }

  let disposed = false;
  function dispose() {
    if (disposed) return;
    disposed = true;
    for (const fn of disposers.reverse()) fn();
    disposers.length = 0;
  }

  return { root, setDocument, get visible() { return !root.hidden; }, dispose };
}
