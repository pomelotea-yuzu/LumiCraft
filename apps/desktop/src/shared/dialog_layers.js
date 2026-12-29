import { focusables, topLayerKey } from "./focus_scope.js";

export function createDialogLayers(doc, focusFallback) {
  const layers = [];
  const current = () => layers.at(-1);

  function open(el, initial, dismiss) {
    if (layers.some((layer) => layer.el === el)) return;
    const layer = { el, back: doc.activeElement, dismiss };
    layers.push(layer);
    if (initial) doc.defaultView.requestAnimationFrame(() => {
      if (current() === layer && !el.hidden) initial.focus();
    });
  }

  function close(el) {
    const index = layers.findIndex((layer) => layer.el === el);
    if (index < 0) return;
    const [closed] = layers.splice(index, 1);
    if (index !== layers.length) return;
    const lower = current()?.el;
    const back = closed.back;
    if (back?.isConnected && !back.disabled && back.getClientRects().length
        && (!lower || lower.contains(back))) {
      back.focus();
    } else {
      (focusables(lower, doc)[0] ?? focusFallback())?.focus();
    }
  }

  function handleKey(event) {
    const layer = current();
    const action = topLayerKey(layer?.el, doc, event);
    if (!action) return false;
    if (action.kind === "focus") action.node?.focus();
    else if (action.kind === "escape") layer.dismiss?.();
    else if (layer.el.contains(event.target)) return true;
    event.preventDefault();
    event.stopPropagation();
    return true;
  }

  return { open, close, handleKey, get active() { return layers.length > 0; }, get top() { return current()?.el ?? null; } };
}
