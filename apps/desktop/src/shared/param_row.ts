// V4-08/1.1 · 共用参数行：名称、滑杆、可编辑读数、单位与单项复位。
// 显示换算只在前端边界完成（EV / 百分比 / 角度）；内部值与成像单位沿用。
// 基础光色与构图参数共用本模块，窄窗布局与键盘规则见 production.css。

import {
  displayText,
  formatForInput,
  parseInput,
  stepValue,
  unitLabel,
  validateInput,
} from "./numeric_input.js";

export type ParamUnit = "ev" | "offset" | "percent" | "degree" | "raw" | "float";

export interface ParamItem {
  key: string;
  label: string;
  min: number;
  max: number;
  step: number;
  default?: number;
  unit?: ParamUnit;
  applicable?: boolean;
  /** 保留既有 DOM id（例如构图的 persp-p、geo-aspect 等）。 */
  id?: string;
}

export interface ParamRowHandlers {
  /** 交给生产页在滑杆上绑手势；返回清理函数由本行 dispose 持有。 */
  onBind?: (input: unknown, item: ParamItem, output: unknown) => void | (() => void);
  onReset?: (key: string) => void;
  onCommit?: (key: string, value: number) => void;
  onInvalid?: (key: string, message: string) => void;
  /** 滑杆即时输入（构图草稿等自己管理预览的生命周期用）。 */
  onInput?: (key: string, value: number) => void;
}

export interface ParamRow {
  row: unknown;
  input: unknown;
  output: unknown;
  number: unknown;
  unit: unknown;
  reset: unknown;
  item: ParamItem;
  setValue(value: number): void;
  setDisabled(flag: boolean): void;
  dispose(): void;
}

interface DocLike {
  createElement(tag: string): any;
  activeElement?: unknown;
}

function make(doc: DocLike, tag: string, className?: string): any {
  const element = doc.createElement(tag);
  if (className) element.className = className;
  return element;
}

function safeFocus(element: any): void {
  if (typeof element?.focus === "function") element.focus();
}

export function createParamRow(
  doc: DocLike,
  item: ParamItem,
  handlers: ParamRowHandlers = {},
): ParamRow {
  const normalized: ParamItem = {
    ...item,
    default: Number.isFinite(Number(item.default)) ? Number(item.default) : 0,
    applicable: item.applicable !== false,
  };
  const range = make(doc, "div", "param-range");
  const row = make(doc, "label", "param-row");
  row.dataset.param = normalized.key;
  row.dataset.testid = `param-${normalized.key}`;

  const name = make(doc, "span", "param-name");
  name.textContent = normalized.label;

  const input = doc.createElement("input");
  input.type = "range";
  input.min = String(normalized.min);
  input.max = String(normalized.max);
  input.step = String(normalized.step);
  input.value = String(normalized.default);
  input.dataset.param = normalized.key;
  input.dataset.defaultValue = String(normalized.default);
  input.setAttribute("aria-label", normalized.label);
  input.disabled = !normalized.applicable;
  if (normalized.id) input.id = normalized.id;

  const output = doc.createElement("output");
  output.dataset.out = normalized.key;
  output.textContent = formatForInput(normalized, normalized.default);
  output.tabIndex = 0;
  output.setAttribute("role", "button");
  output.setAttribute("aria-label", `${normalized.label}读数，回车输入数值`);

  const unit = make(doc, "span", "param-unit");
  const unitText = unitLabel(normalized);
  unit.textContent = unitText;
  if (!unitText) unit.hidden = true;

  const number = doc.createElement("input");
  number.type = "text";
  number.className = "param-number";
  number.inputMode = "decimal";
  number.hidden = true;
  number.dataset.number = normalized.key;
  number.setAttribute("aria-label", `${normalized.label}数值`);
  number.disabled = !normalized.applicable;
  if (normalized.id) number.id = `${normalized.id}-number`;

  range.appendChild(input);
  range.appendChild(output);
  range.appendChild(unit);

  let editing = false;
  const openNumber = (): void => {
    if (number.disabled) return;
    editing = true;
    number.value = displayText(normalized, Number(input.value), false);
    range.hidden = true;
    number.hidden = false;
    safeFocus(number);
    if (typeof number.select === "function") number.select();
  };
  const closeNumber = (commit: boolean): void => {
    editing = false;
    number.hidden = true;
    range.hidden = false;
    if (!commit) return;
    const check = validateInput(normalized, number.value);
    const value = check.ok ? check.value : null;
    if (value === null) {
      // 无效数字保留上次有效值并就地提示；光标留回输入框由用户自己改。
      number.setAttribute("aria-invalid", "true");
      number.title = check.message;
      handlers.onInvalid?.(normalized.key, check.message);
      number.hidden = false;
      range.hidden = true;
      safeFocus(number);
      editing = true;
      return;
    }
    number.removeAttribute("aria-invalid");
    number.removeAttribute("title");
    input.value = String(value);
    output.textContent = formatForInput(normalized, value);
    handlers.onCommit?.(normalized.key, value);
  };
  output.addEventListener("click", openNumber);
  output.addEventListener("keydown", (event: any) => {
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      openNumber();
    }
  });
  number.addEventListener("keydown", (event: any) => {
    if (event.isComposing || event.keyCode === 229) return;
    if (event.key === "Enter") {
      event.preventDefault();
      closeNumber(true);
    } else if (event.key === "Escape") {
      event.preventDefault();
      closeNumber(false);
    } else if (event.key === "ArrowUp" || event.key === "ArrowDown") {
      event.preventDefault();
      const base = parseInput(normalized, number.value) ?? Number(input.value);
      number.value = displayText(
        normalized,
        stepValue(normalized, base, event.key === "ArrowUp" ? 1 : -1),
        true,
      );
    }
  });
  number.addEventListener("blur", () => {
    // 失焦不自动提交，只收起并恢复读数。
    if (editing) closeNumber(false);
  });

  const reset = make(doc, "button", "param-reset");
  reset.type = "button";
  reset.textContent = "↺";
  reset.dataset.reset = normalized.key;
  reset.disabled = !normalized.applicable;
  reset.title = `${normalized.label}复位`;
  reset.setAttribute("aria-label", reset.title);
  reset.addEventListener("click", () => handlers.onReset?.(normalized.key));

  if (typeof handlers.onInput === "function") {
    input.addEventListener("input", () => {
      const value = Number(input.value);
      output.textContent = formatForInput(normalized, value);
      handlers.onInput?.(normalized.key, value);
    });
  }

  row.appendChild(name);
  row.appendChild(range);
  row.appendChild(number);
  row.appendChild(reset);

  const cleanup = handlers.onBind?.(input, normalized, output);
  const disposers: Array<() => void> = [];
  if (typeof cleanup === "function") disposers.push(cleanup);

  function setValue(value: number): void {
    const numeric = Number.isFinite(value) ? value : (normalized.default ?? 0);
    input.value = String(numeric);
    output.textContent = formatForInput(normalized, numeric);
    const active = doc.activeElement ?? null;
    if (number.hidden && active !== number) {
      number.value = formatForInput(normalized, numeric);
    }
  }

  function setDisabled(flag: boolean): void {
    const disabled = Boolean(flag) || !normalized.applicable;
    input.disabled = disabled;
    number.disabled = disabled;
    reset.disabled = disabled;
  }

  let disposed = false;
  function dispose(): void {
    if (disposed) return;
    disposed = true;
    for (const fn of disposers.reverse()) {
      try {
        fn();
      } catch {
        // 单个清理失败不阻断其余清理
      }
    }
    disposers.length = 0;
  }

  return { row, input, output, number, unit, reset, item: normalized, setValue, setDisabled, dispose };
}
