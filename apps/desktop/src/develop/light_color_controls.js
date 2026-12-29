// V3-08 · 光色进阶控件：分级四区、自定义分色与黑白混色的 DOM 控件。
// 只负责建控件与转发事件；数值读写与归一走 light_color_panel.js，补丁由生产页发。

import { validateInput, displayText, stepValue, parseInput } from "../shared/numeric_input.js";
import {
  ZONE_KEYS,
  AXIS_KEYS,
  HUE_BANDS,
  gradingZone,
  gradingBalance,
  gradingMix,
  splitParams,
  monoEnabled,
  monoWeights,
} from "./light_color_panel.js";

const ZONE_LABELS = {
  total: "总体",
  shadows: "阴影",
  midtones: "中间调",
  highlights: "高光",
};
const AXIS_LABELS = {
  hue_shift: "色相",
  saturation: "饱和度",
  lightness: "明度",
};
const MONO_BAND_LABELS = {
  red: "红",
  orange: "橙",
  yellow: "黄",
  green: "绿",
  cyan: "青",
  blue: "蓝",
  purple: "紫",
  magenta: "洋红",
};

function el(doc, tag, className) {
  const node = doc.createElement(tag);
  if (className) node.className = className;
  return node;
}

function sliderRow(doc, label, spec, value, onInput, onReset) {
  const row = el(doc, "label", "param-row");
  row.dataset.lc = label;
  const name = el(doc, "span", "param-name");
  name.textContent = label;

  const input = doc.createElement("input");
  input.type = "range";
  input.min = String(spec.min);
  input.max = String(spec.max);
  input.step = String(spec.step);
  input.value = String(value);
  input.setAttribute("aria-label", label);

  const item = {
    min: spec.min,
    max: spec.max,
    step: spec.step,
    default: spec.default ?? 0,
    unit: spec.unit ?? "offset",
  };
  // 数值框常驻显示并可直接修改：回车/失焦确认一次，Esc 还原，越界不替用户提交。
  const number = doc.createElement("input");
  number.type = "text";
  number.className = "param-number";
  number.inputMode = "decimal";
  number.value = String(Math.round(Number(value) || 0));
  number.setAttribute("aria-label", `${label}数值`);

  let invalid = false;
  const clearInvalid = () => {
    invalid = false;
    number.removeAttribute("aria-invalid");
    number.removeAttribute("title");
  };
  const showInvalid = (message) => {
    invalid = true;
    number.setAttribute("aria-invalid", "true");
    number.title = message;
  };
  const revertNumber = () => {
    number.value = String(Math.round(Number(input.value) || 0));
    clearInvalid();
  };
  const commitNumber = () => {
    const check = validateInput(item, number.value);
    if (!check.ok) {
      showInvalid(check.message);
      number.focus?.();
      return false;
    }
    clearInvalid();
    input.value = String(check.value);
    number.value = String(Math.round(check.value));
    onInput(check.value);
    row.dispatchEvent(new Event("change", { bubbles: true }));
    return true;
  };

  number.addEventListener("mousedown", (e) => {
    if (e?.button != null && e.button !== 0) return;
    e?.preventDefault?.();
    number.focus?.();
    number.select?.();
  });
  number.addEventListener("focus", () => number.select?.());
  number.addEventListener("click", () => number.select?.());
  number.addEventListener("input", () => {
    if (invalid) clearInvalid();
  });
  number.addEventListener("keydown", (e) => {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === "Enter") { e.preventDefault(); commitNumber(); }
    else if (e.key === "Escape") { e.preventDefault(); revertNumber(); }
    else if (e.key === "ArrowUp" || e.key === "ArrowDown") {
      e.preventDefault();
      const base = parseInput(item, number.value) ?? Number(input.value);
      number.value = displayText(item, stepValue(item, base, e.key === "ArrowUp" ? 1 : -1), true);
      clearInvalid();
    }
  });
  number.addEventListener("blur", () => {
    if (invalid) {
      revertNumber();
      return;
    }
    const check = validateInput(item, number.value);
    if (!check.ok) {
      revertNumber();
      return;
    }
    clearInvalid();
    number.value = String(Math.round(check.value));
    if (check.value !== Number(input.value)) {
      input.value = String(check.value);
      onInput(check.value);
      row.dispatchEvent(new Event("change", { bubbles: true }));
    }
  });

  input.addEventListener("input", () => {
    if (doc.activeElement !== number) number.value = String(Math.round(Number(input.value)));
    clearInvalid();
    onInput(Number(input.value));
  });

  // 单项复位：只还原本项到规格默认值。
  const reset = el(doc, "button", "param-reset");
  reset.type = "button";
  reset.textContent = "↺";
  reset.setAttribute("aria-label", `${label}复位`);
  reset.addEventListener("click", () => {
    const d = spec.default ?? 0;
    input.value = String(d);
    number.value = String(Math.round(d));
    clearInvalid();
    if (onReset) onReset();
    else {
      onInput(d);
      // 冒泡一个 change 到容器，让手势收尾确认这一步复位（与拖动松手同语义）。
      row.dispatchEvent(new Event("change", { bubbles: true }));
    }
  });

  row.append(name, input, number, reset);
  function setValue(v) {
    const num = Number.isFinite(v) ? v : 0;
    input.value = String(num);
    if (doc.activeElement !== number) number.value = String(Math.round(num));
  }
  return { row, input, out: number, number, reset, setValue };
}

/**
 * 建光色进阶控件。handlers:
 *   onGrading(zone, axis, value) / onGradingField(field, value)
 *   onSplit(field, value) / onMono(enabled) / onMonoWeight(index, value)
 *   onDisableGroup(group, disabled) — 组开关（暂由面板统一提供）
 * 返回 { root, setDocument(doc, spec) }。
 */
export function createLightColorControls(doc, handlers = {}) {
  const root = el(doc, "div", "light-color-root");

  // 分级：四区折叠 + 三轴滑杆。
  const gradeBox = el(doc, "fieldset", "tool-group");
  const gradeLegend = el(doc, "legend");
  gradeLegend.textContent = "色彩分级";
  gradeBox.appendChild(gradeLegend);
  const gradeReset = el(doc, "button", "group-reset");
  gradeReset.type = "button";
  gradeReset.textContent = "重置分级组";
  gradeReset.setAttribute("aria-label", "重置分级组");
  gradeReset.addEventListener("click", () => handlers.onResetGroup?.("grading"));
  gradeBox.appendChild(gradeReset);
  const gradeRows = [];
  for (const zone of ZONE_KEYS) {
    const zoneBox = el(doc, "div", "lc-zone");
    zoneBox.dataset.zone = zone;
    const title = el(doc, "h4", "lc-zone-title");
    title.textContent = ZONE_LABELS[zone];
    zoneBox.appendChild(title);
    const zoneRows = {};
    for (const axis of AXIS_KEYS) {
      const spec = { min: axis === "hue_shift" ? -180 : -100, max: axis === "hue_shift" ? 180 : 100, step: 1 };
      const row = sliderRow(doc, AXIS_LABELS[axis], spec, 0, (v) => handlers.onGrading?.(zone, axis, v));
      zoneRows[axis] = row;
      zoneBox.appendChild(row.row);
    }
    gradeRows.push({ zone, zoneRows });
    gradeBox.appendChild(zoneBox);
  }
  const balanceRow = sliderRow(doc, "平衡", { min: -1000, max: 1000, step: 10 }, 0, (v) =>
    handlers.onGradingField?.("balance_milli", v),
  );
  const mixRow = sliderRow(doc, "混合", { min: 0, max: 1000, step: 10 }, 500, (v) =>
    handlers.onGradingField?.("mix_milli", v),
  );
  gradeBox.appendChild(balanceRow.row);
  gradeBox.appendChild(mixRow.row);
  root.appendChild(gradeBox);

  // 分色：中心色相/宽度/软过渡 + 三轴。
  const splitBox = el(doc, "fieldset", "tool-group");
  const splitLegend = el(doc, "legend");
  splitLegend.textContent = "自定义分色";
  splitBox.appendChild(splitLegend);
  const splitReset = el(doc, "button", "group-reset");
  splitReset.type = "button";
  splitReset.textContent = "重置分色组";
  splitReset.setAttribute("aria-label", "重置分色组");
  splitReset.addEventListener("click", () => handlers.onResetGroup?.("split"));
  splitBox.appendChild(splitReset);
  const splitSpecs = {
    center_hue_deg: { label: "中心色相", min: 0, max: 360, step: 1 },
    width_deg: { label: "范围宽度", min: 0, max: 180, step: 1 },
    softness_deg: { label: "软过渡", min: 0, max: 180, step: 1 },
    hue_shift: { label: "色相", min: -180, max: 180, step: 1 },
    saturation: { label: "饱和度", min: -100, max: 100, step: 1 },
    lightness: { label: "明度", min: -100, max: 100, step: 1 },
  };
  const splitRows = {};
  for (const [field, spec] of Object.entries(splitSpecs)) {
    const row = sliderRow(doc, spec.label, spec, 0, (v) => handlers.onSplit?.(field, v));
    splitRows[field] = row;
    splitBox.appendChild(row.row);
  }
  // V3-08：取色候选与采用/取消——取样只在画面标范围，采用整组一次确认。
  const splitBar = el(doc, "div", "sampling-bar");
  const pickBtn = el(doc, "button");
  pickBtn.type = "button";
  pickBtn.id = "split-sample-pick";
  pickBtn.textContent = "点画面取色";
  pickBtn.setAttribute("aria-pressed", "false");
  pickBtn.addEventListener("click", () => handlers.onSamplePick?.(pickBtn));
  const adoptBtn = el(doc, "button");
  adoptBtn.type = "button";
  adoptBtn.id = "split-sample-adopt";
  adoptBtn.textContent = "采用范围";
  adoptBtn.disabled = true;
  adoptBtn.addEventListener("click", () => handlers.onSampleAdopt?.());
  const cancelBtn = el(doc, "button");
  cancelBtn.type = "button";
  cancelBtn.id = "split-sample-cancel";
  cancelBtn.textContent = "取消取样";
  cancelBtn.disabled = true;
  cancelBtn.addEventListener("click", () => handlers.onSampleCancel?.());
  splitBar.append(pickBtn, adoptBtn, cancelBtn);
  const splitHint = el(doc, "span", "tool-hint");
  splitHint.id = "split-sample-hint";
  splitHint.textContent = "点画面取色标出范围；采用后一次确认，取消可重新取样";
  splitBox.appendChild(splitBar);
  splitBox.appendChild(splitHint);
  root.appendChild(splitBox);

  // 黑白：开关 + 八色域灰度权重。
  const monoBox = el(doc, "fieldset", "tool-group");
  const monoLegend = el(doc, "legend");
  monoLegend.textContent = "黑白混色";
  monoBox.appendChild(monoLegend);
  const monoReset = el(doc, "button", "group-reset");
  monoReset.type = "button";
  monoReset.textContent = "重置灰度权重";
  monoReset.setAttribute("aria-label", "重置灰度权重");
  monoReset.addEventListener("click", () => handlers.onResetGroup?.("mono"));
  monoBox.appendChild(monoReset);
  const monoSwitch = doc.createElement("input");
  monoSwitch.type = "checkbox";
  monoSwitch.id = "lc-mono-switch";
  monoSwitch.setAttribute("aria-label", "开启黑白");
  monoSwitch.addEventListener("change", () => handlers.onMono?.(monoSwitch.checked));
  const monoLabel = el(doc, "label", "param-row");
  monoLabel.appendChild(monoSwitch);
  const monoText = el(doc, "span", "param-name");
  monoText.textContent = "开启黑白（暂停分级）";
  monoLabel.appendChild(monoText);
  monoBox.appendChild(monoLabel);
  const monoRows = [];
  HUE_BANDS.forEach((band, index) => {
    const row = sliderRow(doc, MONO_BAND_LABELS[band] ?? band, { min: -100, max: 100, step: 1 }, 0, (v) =>
      handlers.onMonoWeight?.(index, v),
    );
    monoRows.push(row);
    monoBox.appendChild(row.row);
  });
  root.appendChild(monoBox);

  function setDocument(document) {
    for (const { zone, zoneRows: zr } of gradeRows) {
      const values = gradingZone(document, zone);
      for (const axis of AXIS_KEYS) zr[axis].setValue(values[axis]);
    }
    balanceRow.setValue(gradingBalance(document));
    mixRow.setValue(gradingMix(document));
    const split = splitParams(document);
    for (const field of Object.keys(splitSpecs)) splitRows[field].setValue(split[field]);
    monoSwitch.checked = monoEnabled(document);
    const weights = monoWeights(document);
    monoRows.forEach((row, index) => row.setValue(weights[index]));
  }

  // 手势收尾统一在容器上监听：任何滑杆松手/键盘 change 都确认一步。
  root.addEventListener("pointerup", () => handlers.onGestureEnd?.());
  root.addEventListener("pointercancel", () => handlers.onGestureEnd?.());
  root.addEventListener("change", () => handlers.onGestureEnd?.());

  /** 取样候选变化时更新采用/取消按钮（候选来自查看状态，不是文档值）。 */
  let locked = false;
  let hasCandidate = false;
  let picking = false;
  function refreshSampleButtons() {
    if (pickBtn) {
      pickBtn.disabled = locked;
      pickBtn.setAttribute("aria-pressed", picking ? "true" : "false");
      pickBtn.textContent = picking ? "取色中…点画面" : "点画面取色";
    }
    if (adoptBtn) adoptBtn.disabled = locked || !hasCandidate;
    if (cancelBtn) cancelBtn.disabled = locked || (!hasCandidate && !picking);
  }

  function setSampleCandidate(candidate, isPicking) {
    hasCandidate = Boolean(candidate);
    picking = Boolean(isPicking);
    refreshSampleButtons();
  }

  function setDisabled(flag) {
    locked = Boolean(flag);
    for (const input of root.querySelectorAll("input")) input.disabled = locked;
    for (const btn of root.querySelectorAll("button.group-reset, button.param-reset")) btn.disabled = locked;
    refreshSampleButtons();
  }

  return { root, setDocument, setDisabled, setSampleCandidate };
}
