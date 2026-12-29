import test from "node:test";
import assert from "node:assert/strict";
import {
  MARK_KEY_FLAGS,
  classifyCullingKey,
  gridColumnsFromTops,
  gridFocusStep,
  isTypingTarget,
  setMarkKeys,
  singleReviewStep,
} from "../../src/culling/culling_keys.js";
import { DEFAULT_MARK_KEYS } from "../../src/culling/mark_keys.js";

test("键位：1 初选、2 精选、X 淘汰、D 清除；移除旧的 0 清除", () => {
  assert.deepEqual(MARK_KEY_FLAGS, { "1": 1, "2": 2, x: 3, d: 0 });
  assert.deepEqual(classifyCullingKey({ key: "1" }), { kind: "mark", flag: 1 });
  assert.deepEqual(classifyCullingKey({ key: "2" }), { kind: "mark", flag: 2 });
  assert.deepEqual(classifyCullingKey({ key: "x" }), { kind: "mark", flag: 3 });
  assert.deepEqual(classifyCullingKey({ key: "X" }), { kind: "mark", flag: 3 });
  assert.deepEqual(classifyCullingKey({ key: "D" }), { kind: "mark", flag: 0 });
  assert.equal(classifyCullingKey({ key: "0" }), null, "0 不再清除");
});

test("打标键忽略长按重复与组合修饰键，⌘Z 撤回走同一入口", () => {
  assert.equal(classifyCullingKey({ key: "1", repeat: true }), null);
  assert.equal(classifyCullingKey({ key: "x", repeat: true }), null);
  assert.equal(classifyCullingKey({ key: "1", metaKey: true }), null);
  assert.equal(classifyCullingKey({ key: "2", ctrlKey: true }), null);
  assert.equal(classifyCullingKey({ key: "d", altKey: true }), null);
  assert.deepEqual(classifyCullingKey({ key: "z", metaKey: true }), { kind: "undo" });
  assert.deepEqual(classifyCullingKey({ key: "Z", ctrlKey: true }), { kind: "undo" });
  assert.equal(classifyCullingKey({ key: "z", metaKey: true, shiftKey: true }), null, "⇧⌘Z 不是选片撤回");
  assert.equal(classifyCullingKey({ key: "z" }), null, "无修饰的 Z 不改标也不撤回");
});

test("文本、搜索、输入法、弹窗与已消费事件由所属控件处理", () => {
  assert.equal(classifyCullingKey({ key: "1", target: { tagName: "INPUT" } }), null);
  assert.equal(classifyCullingKey({ key: "1", target: { tagName: "TEXTAREA" } }), null);
  assert.equal(classifyCullingKey({ key: "1", target: { tagName: "SELECT" } }), null);
  assert.equal(classifyCullingKey({ key: "1", target: { tagName: "DIV", isContentEditable: true } }), null);
  assert.equal(classifyCullingKey({
    key: "1",
    target: { tagName: "SPAN", closest: (selector) => (selector.includes("contenteditable") ? {} : null) },
  }), null, "可编辑区域的子节点");
  assert.equal(classifyCullingKey({ key: "1", isComposing: true }), null);
  assert.equal(classifyCullingKey({ key: "1", keyCode: 229 }), null);
  assert.equal(classifyCullingKey({ key: "1", defaultPrevented: true }), null);
  assert.equal(isTypingTarget({ tagName: "BUTTON" }), false);
  assert.equal(classifyCullingKey({ key: "1", target: { tagName: "BUTTON" } })?.kind, "mark");
});

test("方向键：左侧/右侧/上下导航映射，组合修饰键不导航", () => {
  assert.deepEqual(classifyCullingKey({ key: "ArrowLeft" }), { kind: "focus", direction: "left" });
  assert.deepEqual(classifyCullingKey({ key: "ArrowRight" }), { kind: "focus", direction: "right" });
  assert.deepEqual(classifyCullingKey({ key: "ArrowUp" }), { kind: "focus", direction: "up" });
  assert.deepEqual(classifyCullingKey({ key: "ArrowDown" }), { kind: "focus", direction: "down" });
  assert.equal(classifyCullingKey({ key: "ArrowLeft", metaKey: true }), null);
  assert.equal(classifyCullingKey({ key: "ArrowRight", target: { tagName: "INPUT" } }), null);
});

test("网格按布局移动：左右逐项、上下整行，末端停在当前项", () => {
  const ids = ["a", "b", "c", "d", "e"];
  assert.equal(gridFocusStep(ids, "b", "left", 3), "a");
  assert.equal(gridFocusStep(ids, "b", "right", 3), "c");
  assert.equal(gridFocusStep(ids, "a", "left", 3), "a", "首项左键停在当前项");
  assert.equal(gridFocusStep(ids, "e", "right", 3), "e", "末项右键停在当前项");
  assert.equal(gridFocusStep(ids, "a", "down", 3), "d");
  assert.equal(gridFocusStep(ids, "e", "up", 3), "b");
  assert.equal(gridFocusStep(ids, "a", "up", 3), "a", "首行上键停在当前项");
  assert.equal(gridFocusStep(ids, "d", "up", 3), "a");
  assert.equal(gridFocusStep(ids, "e", "down", 3), "e", "末行部分列无下方项时停在当前项");
  assert.equal(gridFocusStep(ids, "b", "down", 3), "e");
  assert.equal(gridFocusStep(ids, "c", "down", 3), "c", "部分末行无同列项时停在当前项");
  assert.equal(gridFocusStep(ids, null, "left", 3), "a", "无焦点时落到首项");
  assert.equal(gridFocusStep([], "a", "right", 3), null);
});

test("从实际布局估算列数；单张复核左右浏览首尾停在当前项", () => {
  assert.equal(gridColumnsFromTops([10, 10, 10, 120, 120]), 3);
  assert.equal(gridColumnsFromTops([10, 10, 10.8, 120]), 3, "同排 2px 容差");
  assert.equal(gridColumnsFromTops([]), 1);
  const ids = ["a", "b", "c"];
  assert.equal(singleReviewStep(ids, "a", 1), "b");
  assert.equal(singleReviewStep(ids, "a", -1), "a", "首项上一张停在当前");
  assert.equal(singleReviewStep(ids, "c", 1), "c", "末项下一张停在当前");
  assert.equal(singleReviewStep(ids, "b", -1), "a");
  assert.equal(singleReviewStep(ids, "c", 1), "c");
});

test("FIX11 自定义打标键覆盖默认键位并可复位", () => {
  setMarkKeys({ "1": "q", "2": "w", "3": "e", "0": "r" });
  assert.deepEqual(classifyCullingKey({ key: "q" }), { kind: "mark", flag: 1 });
  assert.deepEqual(classifyCullingKey({ key: "W" }), { kind: "mark", flag: 2 });
  assert.deepEqual(classifyCullingKey({ key: "r" }), { kind: "mark", flag: 0 });
  assert.equal(classifyCullingKey({ key: "1" }), null, "旧默认键不再生效");
  assert.deepEqual(classifyCullingKey({ key: "ArrowLeft" }), { kind: "focus", direction: "left" });
  setMarkKeys(DEFAULT_MARK_KEYS);
  assert.deepEqual(classifyCullingKey({ key: "1" }), { kind: "mark", flag: 1 });
  assert.equal(classifyCullingKey({ key: "q" }), null);
});
