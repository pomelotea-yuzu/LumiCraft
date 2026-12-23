import test from "node:test";
import assert from "node:assert/strict";
import { cycleFocus, focusables, gridInitialFocus, isInsideTop, topLayerKey } from "../../src/shared/focus_scope.js";

function node(tag, extra = {}) {
  const children = [];
  const el = {
    tagName: tag.toUpperCase(),
    hidden: false,
    disabled: false,
    dataset: {},
    children,
    parentElement: null,
    querySelectorAll(sel) {
      if (sel.startsWith("[data-")) {
        const key = sel.slice(6, -1).replace(/-([a-z])/g, (_m, ch) => ch.toUpperCase());
        return children.filter((c) => Object.hasOwn(c.dataset, key));
      }
      return children.filter((c) => sel.includes(c.tagName.toLowerCase()));
    },
    querySelector(sel) {
      return children.find((c) => `#${c.id}` === sel || c.tagName.toLowerCase() === sel.replace("#", "")) ?? null;
    },
    add(child) {
      children.push(child);
      child.parentElement = el;
    },
    contains(other) {
      let n = other;
      while (n) {
        if (n === el) return true;
        n = n.parentElement;
      }
      return false;
    },
    ...extra,
  };
  for (const child of children) child.parentElement = el;
  return el;
}

test("top layer tab cycles forward and backward within visible controls", () => {
  const a = node("button", { id: "a" });
  const b = node("input", { id: "b" });
  const c = node("button", { id: "c", hidden: true });
  const top = node("div");
  top.add(a); top.add(b); top.add(c);
  const doc = { activeElement: a };
  assert.deepEqual(focusables(top, doc).map((n) => n.id), ["a", "b"]);
  assert.equal(cycleFocus(top, doc, a, false).id, "b");
  assert.equal(cycleFocus(top, doc, b, false).id, "a");
  assert.equal(cycleFocus(top, doc, a, true).id, "b");
  assert.equal(isInsideTop(c, top), false);
  assert.equal(isInsideTop(a, top), true);
});

test("collapsed options expose the summary while omitting their fields from Tab", () => {
  const top = node("div");
  const summary = node("summary");
  const field = node("input");
  const cancel = node("button");
  const details = node("details", {
    open: false,
    querySelector: (sel) => sel === ":scope > summary" ? summary : null,
  });
  details.add(summary);
  details.add(field);
  top.add(details);
  top.add(cancel);
  top.querySelectorAll = () => [summary, field, cancel];
  const doc = { activeElement: summary };
  assert.equal(cycleFocus(top, doc, summary, false), cancel);
  assert.equal(cycleFocus(top, doc, cancel, true), summary);
  details.open = true;
  assert.equal(cycleFocus(top, doc, summary, false), field);
});

test("top layer consumes tab/escape and swallows background keys", () => {
  const a = node("button", { id: "a" });
  const top = node("div");
  top.children.push(a);
  const doc = { activeElement: a };
  assert.equal(topLayerKey(top, doc, { key: "Tab", shiftKey: false }).kind, "focus");
  assert.equal(topLayerKey(top, doc, { key: "Escape" }).kind, "escape");
  assert.equal(topLayerKey(top, doc, { key: "z", metaKey: true }).kind, "swallow");
  top.hidden = true;
  assert.equal(topLayerKey(top, doc, { key: "Escape" }), null);
});

test("grid initial focus is current open button then back button", () => {
  const back = node("button", { id: "grid-back" });
  const openA = node("button", { dataset: { openPhoto: "A" } });
  const openB = node("button", { dataset: { openPhoto: "B" } });
  const grid = node("div");
  grid.add(back); grid.add(openA); grid.add(openB);
  assert.equal(gridInitialFocus(grid, "B", null), openB);
  openB.disabled = true;
  assert.equal(gridInitialFocus(grid, "B", null), back);
});
