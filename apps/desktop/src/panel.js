// C05 右栏：只消费 Rust 返回的规格建控件。
// 范围、步长、单位、源适用性都不在这里另写；本模块只负责分组、显示格式和可访问性。
import { markerPosition } from "./disc.js";
import { formatForInput, parseInput, validateInput, stepValue, displayText } from "./numeric_input.js";

export function panelModel(spec) {
  if (!spec || !Array.isArray(spec.groups) || !Array.isArray(spec.discs)) {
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
  const discs = spec.discs.map((disc) => ({
    id: String(disc.id),
    title: String(disc.title ?? ""),
    x: {
      key: String(disc.x.key),
      negative: String(disc.x.negative ?? ""),
      positive: String(disc.x.positive ?? ""),
    },
    y: {
      key: String(disc.y.key),
      negative: String(disc.y.negative ?? ""),
      positive: String(disc.y.positive ?? ""),
    },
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
  return { sourceKind: String(spec.sourceKind ?? "unknown"), groups, discs, local };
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
  const root = make(doc, "div", "panel-root");
  const inputs = new Map();
  const outputs = new Map();
  const numbers = new Map();
  const discs = new Map();
  const discSections = new Map();

  const groupOf = (key) =>
    model.groups.find((group) => group.items.some((item) => item.key === key))?.id ?? null;

  // 圆盘先建好，再插进 x 轴参数所属分组的图例之后（滑块上方）——C05 规范：圆盘与
  // 对应滑块同组，圆盘在上。质感组没有圆盘。
  for (const disc of model.discs) {
    const section = make(doc, "section", "disc");
    section.dataset.disc = disc.id;
    section.dataset.testid = `disc-${disc.id}`;
    const title = make(doc, "h4", "disc-title");
    title.textContent = disc.title;
    const xItem = itemOf(model, disc.x.key);
    const yItem = itemOf(model, disc.y.key);
    const body = make(doc, "div", "disc-body");
    const face = make(doc, "div", "disc-face");
    face.dataset.testid = `disc-face-${disc.id}`;
    face.setAttribute("role", "slider");
    face.setAttribute("aria-label", `${disc.title}圆盘`);
    face.setAttribute("aria-valuetext", `${disc.x.key} 0；${disc.y.key} 0`);
    // 四边方向标：上=正向 y、下=负向 y，与标记投影（y 向上为正）一致
    for (const [edge, text] of [
      ["left", disc.x.negative],
      ["right", disc.x.positive],
      ["top", disc.y.positive],
      ["bottom", disc.y.negative],
    ]) {
      const label = make(doc, "span", "disc-edge");
      label.dataset.edge = edge;
      label.textContent = text;
      face.appendChild(label);
    }
    const marker = make(doc, "div", "disc-marker");
    face.appendChild(marker);
    const readout = make(doc, "div", "disc-readout");
    const rowOf = (axis, item, suffix) => {
      const row = make(doc, "div", "disc-readout-row");
      const name = make(doc, "span", "disc-readout-name");
      name.textContent = item?.label ?? axis.key;
      const out = doc.createElement("output");
      out.dataset.discAxis = `${disc.id}-${suffix}`;
      out.textContent = item ? formatValue(item, 0) : "0";
      row.appendChild(name);
      row.appendChild(out);
      readout.appendChild(row);
      return out;
    };
    const xOut = rowOf(disc.x, xItem, "x");
    const yOut = rowOf(disc.y, yItem, "y");
    body.appendChild(face);
    body.appendChild(readout);
    section.appendChild(title);
    section.appendChild(body);
    discSections.set(disc.id, { section, groupId: groupOf(disc.x.key) });
    discs.set(disc.id, { face, marker, xOut, yOut, xItem, yItem });
    handlers.onDisc?.(disc, face);
  }

  for (const group of model.groups) {
    const fieldset = make(doc, "fieldset", "panel-group");
    fieldset.dataset.group = group.id;
    fieldset.dataset.testid = `group-${group.id}`;
    const legend = make(doc, "legend");
    legend.textContent = group.title;
    fieldset.appendChild(legend);
    for (const disc of model.discs) {
      const placed = discSections.get(disc.id);
      if (placed.groupId === group.id) fieldset.appendChild(placed.section);
    }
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
      input.value = "0";
      input.dataset.param = item.key;
      input.setAttribute("aria-label", item.label);
      input.disabled = !item.applicable;
      const output = doc.createElement("output");
      output.dataset.out = item.key;
      output.textContent = formatValue(item, 0);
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
      reset.setAttribute("aria-label", `${item.label}复位`);
      reset.addEventListener("click", () => handlers.onReset?.(item.key));

      row.appendChild(name);
      row.appendChild(range);
      row.appendChild(number);
      row.appendChild(reset);
      fieldset.appendChild(row);
      inputs.set(item.key, input);
      outputs.set(item.key, output);
      numbers.set(item.key, number);
      handlers.onBind?.(input, item, output);
    }
    root.appendChild(fieldset);
  }

  function setValues(values) {
    for (const group of model.groups) {
      for (const item of group.items) {
        const value = Number(values?.[item.key] ?? 0);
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
    for (const disc of model.discs) {
      const { marker, xOut, yOut, xItem, yItem } = discs.get(disc.id);
      const xValue = Number(values?.[xItem.key] ?? 0);
      const yValue = Number(values?.[yItem.key] ?? 0);
      xOut.textContent = formatValue(xItem, xValue);
      yOut.textContent = formatValue(yItem, yValue);
      // 标记只是文档派生状态：从候选／确认值回填，不参与参数反算
      const position = markerPosition(xValue, xItem, yValue, yItem);
      marker.style.left = `${50 + position.x * 46}%`;
      marker.style.top = `${50 - position.y * 46}%`;
      // 读数同步到可访问名称：外部（AX）只读这里，不能只在创建时写一次
      discs.get(disc.id).face.setAttribute(
        "aria-valuetext",
        `${disc.x.key} ${xOut.textContent}；${disc.y.key} ${yOut.textContent}`,
      );
    }
  }

  function setDisabled(flag) {
    for (const group of model.groups) {
      for (const item of group.items) {
        inputs.get(item.key).disabled = Boolean(flag) || !item.applicable;
        numbers.get(item.key).disabled = Boolean(flag) || !item.applicable;
      }
    }
  }

  return { root, model, inputs, outputs, numbers, discs, setValues, setDisabled };
}
