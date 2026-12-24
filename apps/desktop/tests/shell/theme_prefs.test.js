import test from "node:test";
import assert from "node:assert/strict";
import {
  THEME_KEY,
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
