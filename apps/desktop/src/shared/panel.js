// C05 右栏：只消费 Rust 返回的规格建控件。
// 范围、步长、单位、源适用性都不在这里另写；本模块只负责分组、显示格式和可访问性。
// V4-08/1.1：参数行本体提取到 param_row.js，与构图参数共用标题、滑杆、读数、单位与复位。
import { formatForInput } from "./numeric_input.js";
import { createParamRow } from "./param_row.js";

export function panelModel(spec) {
  if (!spec || !Array.isArray(spec.groups)) {
    throw new Error("检测到无效的面板规格");
  }
  const groups = spec.groups.map((group) => ({
    id: String(group.id),
    title: String(group.title ?? ""),
    items: group.items.map((item) => ({
      key: String(item.key),
      label: String(item.label ?? ""),
      min: Number(item.min),
      max: Number(item.max),
      step: Number(item.step),
      // V3-03/1.3：默认值来自同一份规格；缺省 0 保持旧行为（本地 LUT 等自造规格无此字段）。
      default: Number.isFinite(Number(item.default)) ? Number(item.default) : 0,
      unit: item.unit === "ev" ? "ev" : "offset",
      applicable: item.applicable !== false,
    })),
  }));
  // 局部作用域（C07）：三项白名单按同一份规格透传，前端不另抄值域。
  const local = (spec.local ?? []).map((item) => ({
    key: String(item.key),
    label: String(item.label ?? ""),
    min: Number(item.min),
    max: Number(item.max),
    step: Number(item.step),
    unit: item.unit === "ev" ? "ev" : "offset",
  }));
  // V3-14/3.1：命名蒙版六项，与旧选区三项分开，按蒙版 ID 读写。
  const maskParams = (spec.maskParams ?? []).map((item) => ({
    key: String(item.key),
    label: String(item.label ?? ""),
    min: Number(item.min),
    max: Number(item.max),
    step: Number(item.step),
    unit: item.unit === "ev" ? "ev" : "offset",
  }));
  return { sourceKind: String(spec.sourceKind ?? "unknown"), groups, local, maskParams };
}

export function itemOf(model, key) {
  for (const group of model.groups) {
    const hit = group.items.find((item) => item.key === key);
    if (hit) return hit;
  }
  return null;
}

/** EV 显示两位小数；偏移显示为 -100…+100 的无量纲整数。 */
export function formatValue(item, value) {
  return formatForInput(item, value);
}

function make(doc, tag, className) {
  const element = doc.createElement(tag);
  if (className) element.className = className;
  return element;
}

/**
 * 按规格建出右栏。`handlers.onBind(input, item, output)` 交给生产页绑手势；
 * `handlers.onReset(key)` 处理单项复位。
 */
export function createPanel(doc, model, handlers = {}) {
  const root = make(doc, "div", "panel-root");
  const inputs = new Map();
  const outputs = new Map();
  const numbers = new Map();
  const resets = new Map();
  const rows = new Map();
  const details = make(doc, "details", "fold adjust-advanced");
  const summary = make(doc, "summary");
  summary.textContent = "质感与画质";
  details.appendChild(summary);
  for (const group of model.groups) {
    const fieldset = make(doc, "fieldset", "panel-group");
    fieldset.dataset.group = group.id;
    fieldset.dataset.testid = `group-${group.id}`;
    const legend = make(doc, "legend");
    legend.textContent = group.title;
    fieldset.appendChild(legend);
    for (const item of group.items) {
      const created = createParamRow(doc, item, {
        onBind: handlers.onBind,
        onReset: handlers.onReset,
        onCommit: handlers.onCommit,
        onInvalid: handlers.onInvalid,
      });
      rows.set(item.key, created);
      inputs.set(item.key, created.input);
      outputs.set(item.key, created.output);
      numbers.set(item.key, created.number);
      resets.set(item.key, created.reset);
      fieldset.appendChild(created.row);
    }
    // 光色规格的质感和画质组仍使用各自的标题、顺序和参数。
    const advanced = group.id === "4" || group.id === "5";
    (advanced ? details : root).appendChild(fieldset);
  }
  if (details.children.length > 1) root.appendChild(details);

  function setValues(values) {
    for (const group of model.groups) {
      for (const item of group.items) {
        const value = Number(values?.[item.key] ?? item.default);
        rows.get(item.key).setValue(value);
      }
    }
  }

  function setDisabled(flag) {
    for (const group of model.groups) {
      for (const item of group.items) {
        rows.get(item.key).setDisabled(Boolean(flag));
      }
    }
  }

  let disposed = false;
  function dispose() {
    if (disposed) return;
    disposed = true;
    for (const row of rows.values()) row.dispose();
  }

  return { root, model, inputs, outputs, numbers, setValues, setDisabled, dispose };
}
