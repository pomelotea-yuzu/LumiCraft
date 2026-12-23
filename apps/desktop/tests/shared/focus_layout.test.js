// V3-03/1.2：窄窗收纳与专注查看布局状态逐项可命中。
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  NARROW_WIDTH, VERY_NARROW_WIDTH, initialLayout, enterFocus, exitFocus,
  togglePanel, toggleStrip, applyNarrowRules, isConsistent,
} from "../../src/shared/focus_layout.js";

test("初始布局全展开且一致", () => {
  const l = initialLayout();
  assert.deepEqual(l, {
    focus: false, panelCollapsed: false, stripCollapsed: false, saved: null,
  });
  assert.equal(isConsistent(l), true);
});

test("进入专注保存展开态并收起右栏与照片带；幂等不覆盖快照", () => {
  const open = initialLayout();
  const stripHidden = toggleStrip(open); // 进入前照片带是收起的
  assert.equal(stripHidden.stripCollapsed, true);
  const focused = enterFocus(stripHidden);
  assert.equal(focused.focus, true);
  assert.equal(focused.panelCollapsed, true);
  assert.equal(focused.stripCollapsed, true);
  assert.deepEqual(focused.saved, { panelCollapsed: false, stripCollapsed: true });
  assert.equal(isConsistent(focused), true);
  // 二次进入幂等，快照不丢
  assert.deepEqual(enterFocus(focused), focused);
  // 专注下不能展开栏
  assert.deepEqual(togglePanel(focused), focused);
  assert.deepEqual(toggleStrip(focused), focused);
});

test("退出专注按进入前状态恢复，清除快照", () => {
  const before = toggleStrip(initialLayout());
  const focused = enterFocus(before);
  const restored = exitFocus(focused, false);
  assert.deepEqual(restored, {
    focus: false, panelCollapsed: false, stripCollapsed: true, saved: null,
  });
  // 非专注下再退出幂等
  assert.deepEqual(exitFocus(restored), restored);
});

test("退出时窗口已变窄则套收纳规则", () => {
  const focused = enterFocus(initialLayout()); // 进入前全展开
  // 退出时窗口很窄：照片带与右栏都收起（覆盖恢复的展开态）
  const narrow = exitFocus(focused, VERY_NARROW_WIDTH - 1);
  assert.equal(narrow.panelCollapsed, true);
  assert.equal(narrow.stripCollapsed, true);
  // 退出时只是普通窄窗：只收照片带
  const mid = exitFocus(focused, NARROW_WIDTH - 1);
  assert.equal(mid.stripCollapsed, true);
  assert.equal(mid.panelCollapsed, false);
  // 宽窗退出：完全恢复
  const wide = exitFocus(focused, NARROW_WIDTH);
  assert.equal(wide.stripCollapsed, false);
  assert.equal(wide.panelCollapsed, false);
});

test("窗口 resize 收纳：先收照片带，很窄再收右栏，可文字入口再展开", () => {
  let l = initialLayout();
  l = applyNarrowRules(l, NARROW_WIDTH - 10);
  assert.equal(l.stripCollapsed, true);
  assert.equal(l.panelCollapsed, false);
  l = applyNarrowRules(l, VERY_NARROW_WIDTH - 10);
  assert.equal(l.panelCollapsed, true);
  // 窗口变宽不自动展开（尊重用户收起意图），但提供入口（toggle 可展开）
  l = applyNarrowRules(l, NARROW_WIDTH + 100);
  assert.equal(l.panelCollapsed, true);
  l = togglePanel(l);
  assert.equal(l.panelCollapsed, false);
  // 专注查看下 resize 不影响
  const focused = enterFocus(initialLayout());
  assert.deepEqual(applyNarrowRules(focused, 100), focused);
});
