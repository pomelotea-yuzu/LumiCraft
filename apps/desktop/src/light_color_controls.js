// V3-08 · 光色进阶控件：分级四区、自定义分色与黑白混色的 DOM 控件。
// 只负责建控件与转发事件；数值读写与归一走 light_color_panel.js，补丁由生产页发。

import {
  ZONE_KEYS,
  AXIS_KEYS,
  HUE_BANDS,
  groupEnabled,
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

function el(doc, tag, className) {
  const node = doc.createElement(tag);
  if (className) node.className = className;
  return node;
}

function sliderRow(doc, label, spec, value, onInput) {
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
  const out = doc.createElement("output");
  out.textContent = String(Math.round(value));
  input.addEventListener("input", () => {
    out.textContent = String(Math.round(Number(input.value)));
    onInput(Number(input.value));
  });
  row.appendChild(name);
  row.appendChild(input);
  row.appendChild(out);
  return { row, input, out };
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
  root.appendChild(splitBox);

  // 黑白：开关 + 八色域灰度权重。
  const monoBox = el(doc, "fieldset", "tool-group");
  const monoLegend = el(doc, "legend");
  monoLegend.textContent = "黑白混色";
  monoBox.appendChild(monoLegend);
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
    const row = sliderRow(doc, band, { min: -100, max: 100, step: 1 }, 0, (v) =>
      handlers.onMonoWeight?.(index, v),
    );
    monoRows.push(row);
    monoBox.appendChild(row.row);
  });
  root.appendChild(monoBox);

  function setDocument(document) {
    for (const { zone, zoneRows: zr } of gradeRows) {
      const values = gradingZone(document, zone);
      for (const axis of AXIS_KEYS) {
        zr[axis].input.value = String(values[axis]);
        zr[axis].out.textContent = String(Math.round(values[axis]));
      }
    }
    balanceRow.input.value = String(gradingBalance(document));
    balanceRow.out.textContent = String(Math.round(gradingBalance(document)));
    mixRow.input.value = String(gradingMix(document));
    mixRow.out.textContent = String(Math.round(gradingMix(document)));
    const split = splitParams(document);
    for (const field of Object.keys(splitSpecs)) {
      splitRows[field].input.value = String(split[field]);
      splitRows[field].out.textContent = String(Math.round(split[field]));
    }
    monoSwitch.checked = monoEnabled(document);
    const weights = monoWeights(document);
    monoRows.forEach((row, index) => {
      row.input.value = String(weights[index]);
      row.out.textContent = String(Math.round(weights[index]));
    });
  }

  // 手势收尾统一在容器上监听：任何滑杆松手/键盘 change 都确认一步。
  root.addEventListener("pointerup", () => handlers.onGestureEnd?.());
  root.addEventListener("pointercancel", () => handlers.onGestureEnd?.());
  root.addEventListener("change", () => handlers.onGestureEnd?.());

  function setDisabled(flag) {
    for (const input of root.querySelectorAll("input")) input.disabled = Boolean(flag);
  }

  return { root, setDocument, setDisabled };
}
