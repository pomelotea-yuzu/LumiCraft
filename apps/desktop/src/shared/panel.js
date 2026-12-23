// C05 右栏：只消费 Rust 返回的规格建控件。
// 范围、步长、单位、源适用性都不在这里另写；本模块只负责分组、显示格式和可访问性。
import { formatForInput, parseInput, validateInput, stepValue, displayText } from "./numeric_input.js";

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
  const numeric = Number.isFinite(value) ? value : 0;
  return item.unit === "ev" ? numeric.toFixed(2) : String(Math.round(numeric * 100));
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
  const disposers = [];
  const root = make(doc, "div", "panel-root");
  const inputs = new Map();
  const outputs = new Map();
  const numbers = new Map();
  const resets = new Map();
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
      const row = make(doc, "label", "param-row");
      row.dataset.param = item.key;
      row.dataset.testid = `param-${item.key}`;

      const name = make(doc, "span", "param-name");
      name.textContent = item.label;
      const input = doc.createElement("input");
      input.type = "range";
      input.min = String(item.min);
      input.max = String(item.max);
      input.step = String(item.step);
      input.value = String(item.default);
      input.dataset.param = item.key;
      input.dataset.defaultValue = String(item.default);
      input.setAttribute("aria-label", item.label);
      input.disabled = !item.applicable;
      const output = doc.createElement("output");
      output.dataset.out = item.key;
      output.textContent = formatValue(item, item.default);
      // V3-03/1.3：数值输入框（点击 output 显示），回车确认一次、Esc 取消、方向键微调。
      // 解析/越界判定只走 numeric_input 纯逻辑；本模块不替用户钳值提交。
      const number = doc.createElement("input");
      number.type = "text";
      number.className = "param-number";
      number.inputMode = "decimal";
      number.hidden = true;
      number.dataset.number = item.key;
      number.setAttribute("aria-label", `${item.label}数值`);
      number.disabled = !item.applicable;
      const range = doc.createElement("div");
      range.className = "param-range";
      range.appendChild(input);
      range.appendChild(output);
      // 点击读数进入数值编辑：显示原值文本（聚焦时保留精度）。
      output.tabIndex = 0;
      output.setAttribute("role", "button");
      output.setAttribute("aria-label", `${item.label}读数，回车输入数值`);
      let editing = false;
      const openNumber = () => {
        if (number.disabled) return;
        editing = true;
        number.value = displayText(item, Number(input.value), false);
        range.hidden = true;
        number.hidden = false;
        number.focus();
        number.select();
      };
      const closeNumber = (commit) => {
        editing = false;
        number.hidden = true;
        range.hidden = false;
        if (!commit) return;
        const check = validateInput(item, number.value);
        if (!check.ok) {
          number.setAttribute("aria-invalid", "true");
          number.title = check.message;
          handlers.onInvalid?.(item.key, check.message);
          // 越界不提交：光标留回输入框，用户自己改（design「不替用户提交」）。
          number.hidden = false;
          range.hidden = true;
          number.focus();
          editing = true;
          return;
        }
        number.removeAttribute("aria-invalid");
        number.removeAttribute("title");
        handlers.onCommit?.(item.key, check.value);
      };
      output.addEventListener("click", openNumber);
      output.addEventListener("keydown", (event) => {
        if (event.key === "Enter" || event.key === " ") { event.preventDefault(); openNumber(); }
      });
      number.addEventListener("keydown", (event) => {
        if (event.isComposing || event.keyCode === 229) return;
        if (event.key === "Enter") { event.preventDefault(); closeNumber(true); }
        else if (event.key === "Escape") { event.preventDefault(); closeNumber(false); }
        else if (event.key === "ArrowUp" || event.key === "ArrowDown") {
          event.preventDefault();
          const base = parseInput(item, number.value) ?? Number(input.value);
          number.value = displayText(item, stepValue(item, base, event.key === "ArrowUp" ? 1 : -1), true);
        }
      });
      number.addEventListener("blur", () => {
        // 失焦不自动提交（design「回车确认一次」），只收起并恢复读数。
        if (editing) closeNumber(false);
      });
      const reset = make(doc, "button", "param-reset");
      reset.type = "button";
      reset.textContent = "↺";
      reset.dataset.reset = item.key;
      reset.disabled = !item.applicable;
      reset.title = `${item.label}复位`;
      reset.setAttribute("aria-label", reset.title);
      reset.addEventListener("click", () => handlers.onReset?.(item.key));

      row.appendChild(name);
      row.appendChild(range);
      row.appendChild(number);
      row.appendChild(reset);
      fieldset.appendChild(row);
      inputs.set(item.key, input);
      outputs.set(item.key, output);
      numbers.set(item.key, number);
      resets.set(item.key, reset);
      const cleanup = handlers.onBind?.(input, item, output);
      if (typeof cleanup === "function") disposers.push(cleanup);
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
        inputs.get(item.key).value = String(value);
        outputs.get(item.key).textContent = formatValue(item, value);
        // 数值框未编辑时同步读数，编辑中不覆盖用户的输入。
        const numEl = numbers.get(item.key);
        const active = typeof document !== "undefined" ? document.activeElement : null;
        if (numEl?.hidden && active !== numEl) {
          numEl.value = formatForInput(item, value);
        }
      }
    }

  }

  function setDisabled(flag) {
    for (const group of model.groups) {
      for (const item of group.items) {
        const disabled = Boolean(flag) || !item.applicable;
        inputs.get(item.key).disabled = disabled;
        numbers.get(item.key).disabled = disabled;
        resets.get(item.key).disabled = disabled;
      }
    }
  }

  let disposed = false;
  function dispose() {
    if (disposed) return;
    disposed = true;
    for (const fn of disposers.reverse()) fn();
    disposers.length = 0;
  }

  return { root, model, inputs, outputs, numbers, setValues, setDisabled, dispose };
}
