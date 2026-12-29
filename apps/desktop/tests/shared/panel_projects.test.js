// V4-08/1.2：右栏项目可同时展开；固定项靠前且保持展开。
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  PANEL_PROJECTS,
  PROJECT_FOLDS,
  activateProject,
  closeProject,
  emptyProjectState,
  loadProjectState,
  projectForFold,
  projectOpenMap,
  projectOrder,
  setProjectOpen,
  togglePinnedProject,
} from "../../src/shared/panel_projects.js";

test("默认没有展开项目；可同时展开多个项目，收起其一不影响其余", () => {
  let state = emptyProjectState();
  assert.deepEqual(projectOpenMap(state), { curve: false, mix: false, lightColor: false, hdr: false });
  state = activateProject(state, "curve");
  assert.deepEqual(projectOpenMap(state), { curve: true, mix: false, lightColor: false, hdr: false });
  state = setProjectOpen(state, "mix", true);
  state = setProjectOpen(state, "lightColor", true);
  assert.deepEqual(projectOpenMap(state), { curve: true, mix: true, lightColor: true, hdr: false });
  state = closeProject(state, "mix");
  assert.deepEqual(state.open, ["curve", "lightColor"]);
  assert.deepEqual(projectOpenMap(state), { curve: true, mix: false, lightColor: true, hdr: false });
  state = setProjectOpen(state, "curve", false);
  assert.deepEqual(state.open, ["lightColor"]);
});

test("固定项目保持展开并靠前，取消固定恢复默认顺序", () => {
  let state = activateProject(emptyProjectState(), "curve");
  state = togglePinnedProject(state, "mix");
  state = activateProject(state, "lightColor");
  assert.deepEqual(state.pinned, ["mix"]);
  assert.deepEqual(projectOpenMap(state), { curve: true, mix: true, lightColor: true, hdr: false });
  assert.deepEqual(projectOrder(state), ["mix", "curve", "lightColor", "hdr"]);
  state = closeProject(state, "mix");
  assert.equal(projectOpenMap(state).mix, true, "固定项收起后仍保持展开");
  state = togglePinnedProject(state, "mix");
  assert.deepEqual(state.pinned, []);
  assert.deepEqual(projectOrder(state), PANEL_PROJECTS);
  assert.deepEqual(projectOpenMap(state), { curve: true, mix: false, lightColor: true, hdr: false });
  state = closeProject(state, "curve");
  state = closeProject(state, "lightColor");
  assert.deepEqual(projectOpenMap(state), { curve: false, mix: false, lightColor: false, hdr: false });
});

test("持久化读回过滤未知/重复项目；旧版 active 读作展开；折叠组 id 可反查项目", () => {
  const loaded = loadProjectState({
    open: ["hdr", "hdr", "bad"],
    pinned: ["hdr", "hdr", "bad", "curve"],
  });
  assert.deepEqual(loaded.open, ["hdr"]);
  assert.deepEqual(loaded.pinned, ["hdr", "curve"]);
  const legacy = loadProjectState({ active: "mix", pinned: [] });
  assert.deepEqual(legacy.open, ["mix"]);
  assert.equal(projectForFold(PROJECT_FOLDS.curve), "curve");
  assert.equal(projectForFold("unknown"), null);
  const ignored = setProjectOpen(emptyProjectState(), "unknown", true);
  assert.deepEqual(ignored.open, []);
  const badPin = togglePinnedProject(emptyProjectState(), "unknown");
  assert.deepEqual(badPin.pinned, []);
});
