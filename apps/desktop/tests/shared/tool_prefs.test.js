import test from "node:test";
import assert from "node:assert/strict";
import {
  emptyPrefs, loadPrefs, toggleFavorite, pushRecent, adjustedKeys,
  bindShortcut, clearShortcut, toolForShortcut,
} from "../../src/shared/tool_prefs.js";

test("常用固定与取消固定", () => {
  let p = emptyPrefs();
  p = toggleFavorite(p, "exposure.ev");
  assert.deepEqual(p.favorites, ["exposure.ev"]);
  p = toggleFavorite(p, "exposure.ev");
  assert.deepEqual(p.favorites, []);
});

test("最近去重、最近在前、有上限", () => {
  let p = emptyPrefs();
  p = pushRecent(p, "a");
  p = pushRecent(p, "b");
  p = pushRecent(p, "a");
  assert.deepEqual(p.recent, ["a", "b"]);
  for (let i = 0; i < 20; i++) p = pushRecent(p, `t${i}`);
  assert.equal(p.recent.length, 12);
});

test("从文档推导已调整与停用项", () => {
  const doc = {
    global: { "exposure.ev": 0.5, "tone.contrast": 0 },
    light_color: { groups: { curves: false } },
  };
  const isDefault = (key, value) => value === 0;
  const out = adjustedKeys(doc, isDefault);
  assert.ok(out.some((e) => e.key === "exposure.ev" && !e.disabled));
  assert.ok(!out.some((e) => e.key === "tone.contrast"), "默认值不列出");
  assert.ok(out.some((e) => e.key === "curves" && e.disabled), "停用组标明停用");
});

test("快捷键冲突拒绝、系统保留键拒绝、清除与反查", () => {
  let p = emptyPrefs();
  const r1 = bindShortcut(p, "light.split", "⌘1");
  assert.equal(r1.ok, true);
  p = r1.prefs;
  const conflict = bindShortcut(p, "light.mono", "⌘1");
  assert.equal(conflict.ok, false);
  assert.equal(conflict.reason, "conflict");
  const reserved = bindShortcut(p, "light.mono", "⌘K", ["⌘K"]);
  assert.equal(reserved.reason, "conflict");
  assert.equal(toolForShortcut(p, "⌘1"), "light.split");
  p = bindShortcut(p, "light.split", "⌘2").prefs;
  p = clearShortcut(p, "light.split");
  assert.equal(toolForShortcut(p, "⌘2"), null);
});

test("持久化读回夹住坏字段", () => {
  const p = loadPrefs({ favorites: ["a", 3], recent: null, shortcuts: { x: 5 } });
  assert.deepEqual(p.favorites, ["a"]);
  assert.deepEqual(p.recent, []);
  assert.deepEqual(p.shortcuts, {});
});
