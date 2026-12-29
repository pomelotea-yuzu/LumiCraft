// V4-08/1.1 · 共用参数行：名称、滑杆、可编辑数值框与单项复位。
// 显示换算只在前端边界完成（EV / 百分比 / 角度）；内部值与成像单位沿用。
// 数值框常驻显示并可直接修改；基础光色与构图参数共用本模块，窄窗布局与键盘规则见 production.css。

import {
  displayText,
  formatForInput,
  parseInput,
  stepValue,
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
  onBind?: (input: unknown, item: ParamItem, readout: unknown) => void | (() => void);
  onReset?: (key: string) => void;
  onCommit?: (key: string, value: number) => void;
  onInvalid?: (key: string, message: string) => void;
  /** 滑杆即时输入（构图草稿等自己管理预览的生命周期用）。 */
  onInput?: (key: string, value: number) => void;
}

export interface ParamRow {
  row: unknown;
  input: unknown;
  number: unknown;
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

  const number = doc.createElement("input");
  number.type = "text";
  number.className = "param-number";
  number.inputMode = "decimal";
  number.dataset.number = normalized.key;
  number.value = formatForInput(normalized, normalized.default ?? 0);
  number.setAttribute("aria-label", `${normalized.label}数值`);
  number.disabled = !normalized.applicable;
  if (normalized.id) number.id = `${normalized.id}-number`;

  let invalid = false;
  function clearInvalid(): void {
    invalid = false;
    number.removeAttribute?.("aria-invalid");
    number.removeAttribute?.("title");
  }
  function showInvalid(message: string): void {
    invalid = true;
    number.setAttribute("aria-invalid", "true");
    number.title = message;
    handlers.onInvalid?.(normalized.key, message);
  }
  function revertNumber(): void {
    number.value = formatForInput(normalized, Number(input.value));
    clearInvalid();
  }
  function commitNumber(): boolean {
    const check = validateInput(normalized, number.value);
    if (!check.ok) {
      showInvalid(check.message);
      safeFocus(number);
      return false;
    }
    clearInvalid();
    const next = Number(check.value);
    input.value = String(next);
    number.value = formatForInput(normalized, next);
    handlers.onCommit?.(normalized.key, next);
    return true;
  }

  input.addEventListener("input", () => {
    const value = Number(input.value);
    if (doc.activeElement !== number) number.value = formatForInput(normalized, value);
    clearInvalid();
    handlers.onInput?.(normalized.key, value);
  });

  number.addEventListener("mousedown", (event: any) => {
    if (event?.button != null && event.button !== 0) return;
    event?.preventDefault?.();
    safeFocus(number);
    number.select?.();
  });
  number.addEventListener("focus", () => {
    number.select?.();
  });
  number.addEventListener("click", () => {
    number.select?.();
  });
  number.addEventListener("input", () => {
    if (invalid) clearInvalid();
  });
  number.addEventListener("keydown", (event: any) => {
    if (event.isComposing || event.keyCode === 229) return;
    if (event.key === "Enter") {
      event.preventDefault();
      commitNumber();
    } else if (event.key === "Escape") {
      event.preventDefault();
      revertNumber();
    } else if (event.key === "ArrowUp" || event.key === "ArrowDown") {
      event.preventDefault();
      const base = parseInput(normalized, number.value) ?? Number(input.value);
      number.value = displayText(
        normalized,
        stepValue(normalized, base, event.key === "ArrowUp" ? 1 : -1),
        true,
      );
      clearInvalid();
    }
  });
  number.addEventListener("blur", () => {
    if (invalid) {
      revertNumber();
      return;
    }
    const check = validateInput(normalized, number.value);
    if (!check.ok) {
      revertNumber();
      return;
    }
    clearInvalid();
    const next = Number(check.value);
    number.value = formatForInput(normalized, next);
    if (next !== Number(input.value)) {
      input.value = String(next);
      handlers.onCommit?.(normalized.key, next);
    }
  });

  const reset = make(doc, "button", "param-reset");
  reset.type = "button";
  reset.textContent = "↺";
  reset.dataset.reset = normalized.key;
  reset.disabled = !normalized.applicable;
  reset.title = `${normalized.label}复位`;
  reset.setAttribute("aria-label", reset.title);
  reset.addEventListener("click", () => handlers.onReset?.(normalized.key));

  row.appendChild(name);
  row.appendChild(input);
  row.appendChild(number);
  row.appendChild(reset);

  const cleanup = handlers.onBind?.(input, normalized, number);
  const disposers: Array<() => void> = [];
  if (typeof cleanup === "function") disposers.push(cleanup);

  function setValue(value: number): void {
    const numeric = Number.isFinite(value) ? value : (normalized.default ?? 0);
    input.value = String(numeric);
    if (doc.activeElement !== number) {
      number.value = formatForInput(normalized, numeric);
      clearInvalid();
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

  return { row, input, number, reset, item: normalized, setValue, setDisabled, dispose };
}
