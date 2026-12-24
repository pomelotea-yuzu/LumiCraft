// V4-08/1.3：本机工作区偏好默认值、尺寸夹取、坏数据与存储失败回退。
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  HISTORY_WIDTH_MAX,
  HISTORY_WIDTH_MIN,
  HISTOGRAM_HEIGHT_MAX,
  PANEL_WIDTH_MAX,
  PANEL_WIDTH_MIN,
  WORKSPACE_PREFS_KEY,
  defaultWorkspacePrefs,
  loadWorkspacePrefs,
  normalizeWorkspacePrefs,
  saveWorkspacePrefs,
} from "../../src/shell/workspace_prefs.js";

function memoryStorage(initial = {}) {
  const data = { ...initial };
  return {
    data,
    getItem: (key) => (key in data ? data[key] : null),
    setItem: (key, value) => { data[key] = String(value); },
  };
}

test("缺省偏好与读取异常回到默认值", () => {
  const defaults = defaultWorkspacePrefs();
  assert.equal(defaults.panelWidth, 0);
  assert.equal(defaults.historyWidth, 0);
  assert.equal(defaults.histogramHeight, 0);
  assert.equal(defaults.histogramVisible, true);
  assert.equal(defaults.endpointsVisible, false);
  assert.equal(defaults.panelCollapsed, false);
  assert.equal(defaults.historyOpen, false);
  assert.deepEqual(defaults.pinnedProjects, []);

  assert.deepEqual(loadWorkspacePrefs(null), defaults);

  const broken = memoryStorage({ [WORKSPACE_PREFS_KEY]: "{not json" });
  assert.deepEqual(loadWorkspacePrefs(broken), defaults);

  const throwing = {
    getItem() { throw new Error("denied"); },
    setItem() { throw new Error("denied"); },
  };
  assert.deepEqual(loadWorkspacePrefs(throwing), defaults);
  assert.equal(saveWorkspacePrefs(throwing, defaults), false);
});

test("尺寸按范围夹取，未知项目被过滤，布尔字段只接受真值", () => {
  const prefs = normalizeWorkspacePrefs({
    panelWidth: 9999,
    historyWidth: 50,
    histogramHeight: -10,
    panelCollapsed: "yes",
    historyOpen: true,
    stripCollapsed: 1,
    pinnedProjects: ["mix", "mix", "unknown", 3, "curve"],
  });
  assert.equal(prefs.panelWidth, PANEL_WIDTH_MAX);
  assert.equal(prefs.historyWidth, HISTORY_WIDTH_MIN);
  assert.equal(prefs.histogramHeight, 0);
  assert.equal(prefs.histogramVisible, true);
  assert.equal(prefs.endpointsVisible, false);
  assert.equal(prefs.panelCollapsed, false);
  assert.equal(prefs.historyOpen, true);
  assert.equal(prefs.stripCollapsed, false);
  assert.deepEqual(prefs.pinnedProjects, ["mix", "curve"]);
  assert.equal(normalizeWorkspacePrefs({ panelWidth: 100 }).panelWidth, PANEL_WIDTH_MIN);
  assert.equal(normalizeWorkspacePrefs({ historyWidth: 9999 }).historyWidth, HISTORY_WIDTH_MAX);
  assert.equal(normalizeWorkspacePrefs({ histogramHeight: 9999 }).histogramHeight, HISTOGRAM_HEIGHT_MAX);
});

test("保存后可完整读回，固定项目一并保留", () => {
  const storage = memoryStorage();
  const prefs = normalizeWorkspacePrefs({
    panelWidth: 340,
    historyWidth: 260,
    panelCollapsed: true,
    historyOpen: true,
    stripCollapsed: true,
    histogramHeight: 120,
    pinnedProjects: ["hdr", "mix"],
  });
  assert.equal(saveWorkspacePrefs(storage, prefs), true);
  const loaded = loadWorkspacePrefs(storage);
  assert.deepEqual(loaded, prefs);
});
