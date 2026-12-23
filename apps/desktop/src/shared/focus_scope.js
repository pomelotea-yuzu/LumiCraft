// UI03 D1/D3 · 最上层焦点与背景输入隔离的纯逻辑。
// 网格与确认窗打开时，Tab/Shift+Tab 只停在可见最上层；Esc 只由该层消费；
// 背景撤销、画布手势与编辑键不绕过。可被 node:test 直接复跑，不碰 DOM。

/** 可见且可聚焦的控件选择器。disabled 与 hidden 祖先由调用方过滤。 */
const FOCUSABLE = 'button:not([disabled]), input:not([disabled]), select:not([disabled]), details > summary:first-of-type, [tabindex]:not([tabindex="-1"])';

/** 判断元素是否位于 top 容器内且实际可见（逐级 hidden 检查）。 */
export function isInsideTop(el, top) {
  if (!el || !top) return false;
  if (!top.contains(el)) return false;
  for (let node = el; node && node !== top.parentElement; node = node.parentElement) {
    if (node.hidden || node.dataset?.hidden === "1") return false;
  }
  return true;
}

/** 取最上层里按 DOM 顺序的可聚焦控件列表。 */
export function focusables(top, doc) {
  if (!top) return [];
  const root = doc ?? top.ownerDocument;
  return Array.from(top.querySelectorAll(FOCUSABLE)).filter((el) => {
    for (let node = el; node && node !== top.parentElement; node = node.parentElement) {
      if (node.hidden || node.getAttribute?.("aria-hidden") === "true") return false;
      if (node.tagName === "DETAILS" && !node.open) {
        const summary = node.querySelector(":scope > summary");
        if (!summary?.contains(el)) return false;
      }
    }
    return Boolean(root);
  });
}

/**
 * Tab/Shift+Tab 在 top 层内循环；返回被聚焦的元素（调用方 .focus()）或 null。
 * top 为空时返回 null，表示交回默认处理。
 */
export function cycleFocus(top, doc, current, backwards) {
  const items = focusables(top, doc);
  if (!items.length) return null;
  const index = current ? items.indexOf(current) : -1;
  let next;
  if (backwards) {
    next = index <= 0 ? items.length - 1 : index - 1;
  } else {
    next = index < 0 ? 0 : (index + 1) % items.length;
  }
  return items[next];
}

/**
 * 该键是否应由最上层独占。
 * - Tab/Shift+Tab：层内循环；
 * - Escape：层消费（返回 "escape"）；
 * - 其余键（含 ⌘Z、画布快捷键）：若焦点或事件来自背景则吞掉。
 */
export function topLayerKey(top, doc, event) {
  if (!top || top.hidden) return null;
  if (event.key === "Tab") {
    return { kind: "focus", node: cycleFocus(top, doc, doc?.activeElement, event.shiftKey) };
  }
  if (event.key === "Escape") return { kind: "escape" };
  return { kind: "swallow" };
}

/** UI03 D1：网格打开后首个焦点——当前图打开按钮，不可用则回退"返回大图"。 */
export function gridInitialFocus(gridRoot, currentPhotoId, doc) {
  const buttons = Array.from(gridRoot.querySelectorAll("[data-open-photo]"));
  const current = buttons.find((node) => node.dataset.openPhoto === currentPhotoId);
  if (current && !current.disabled) return current;
  const back = gridRoot.querySelector("#grid-back");
  return back ?? null;
}
