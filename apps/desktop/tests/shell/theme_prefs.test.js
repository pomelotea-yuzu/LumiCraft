import test from "node:test";
import assert from "node:assert/strict";
import {
  THEME_KEY,
  createThemeController,
  loadThemeMode,
  saveThemeMode,
  resolveTheme,
} from "../../src/shell/theme_prefs.js";

function storage(initial = {}) {
  const map = new Map(Object.entries(initial));
  return {
    getItem: (k) => map.get(k) ?? null,
    setItem: (k, v) => map.set(k, String(v)),
    raw: map,
  };
}

test("V4-06/3.1 旧外观值保留，新档或无有效值跟随系统", () => {
  assert.equal(loadThemeMode(storage()), "system");
  assert.equal(loadThemeMode(storage({ [THEME_KEY]: "dark" })), "dark");
  assert.equal(loadThemeMode(storage({ [THEME_KEY]: "light" })), "light");
  assert.equal(loadThemeMode(storage({ [THEME_KEY]: "unknown" })), "system");
  assert.equal(resolveTheme("system", true), "dark");
  assert.equal(resolveTheme("system", false), "light");
  assert.equal(resolveTheme("light", true), "light");
  assert.equal(resolveTheme("dark", false), "dark");
});

test("V4-06/3.1 本机存储不可用时仍返回写入失败供界面说明", () => {
  const broken = {
    getItem: () => { throw new Error("denied"); },
    setItem: () => { throw new Error("denied"); },
  };
  assert.equal(loadThemeMode(broken), "system");
  assert.equal(saveThemeMode(broken, "dark"), false);
  const ok = storage();
  assert.equal(saveThemeMode(ok, "system"), true);
  assert.equal(ok.raw.get(THEME_KEY), "system");
});

test("V4-06/3.1 原生窗口主题随界面偏好同步（避免浅色界面配深色标题栏）", () => {
  const store = storage();
  const calls = [];
  const doc = {
    body: { dataset: {} },
    defaultView: {
      localStorage: store,
      matchMedia: () => ({ matches: false, addEventListener: () => {} }),
    },
    getElementById: () => null,
  };
  const theme = createThemeController({
    document: doc,
    onNativeTheme: (mode) => calls.push(mode),
  });
  assert.deepEqual(calls, ["system"]);
  assert.equal(doc.body.dataset.theme, "light");
  theme.setMode("light");
  assert.deepEqual(calls, ["system", "light"]);
  theme.setMode("dark");
  assert.deepEqual(calls, ["system", "light", "dark"]);
  theme.setMode("system");
  assert.equal(calls.at(-1), "system");
  theme.setMode("light");
  const before = calls.length;
  theme.setSystemDark(true);
  assert.equal(calls.at(-1), "light", "系统外观变化后显式浅色仍固定原生标题栏");
  assert.equal(calls.length, before + 1);
  theme.syncNative();
  assert.equal(calls.at(-1), "light");
});
