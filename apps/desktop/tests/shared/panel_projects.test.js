// V4-08/1.2：右栏项目默认仅展开当前项；固定项靠前且切换时保持展开。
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

test("默认没有展开项目；选择项目后仅当前项目展开", () => {
  let state = emptyProjectState();
  assert.deepEqual(projectOpenMap(state), { curve: false, mix: false, lightColor: false, hdr: false });
  state = activateProject(state, "curve");
  assert.deepEqual(projectOpenMap(state), { curve: true, mix: false, lightColor: false, hdr: false });
  state = setProjectOpen(state, "mix", true);
  assert.deepEqual(projectOpenMap(state), { curve: false, mix: true, lightColor: false, hdr: false });
  state = closeProject(state, "mix");
  assert.equal(state.active, null);
  assert.deepEqual(projectOpenMap(state), { curve: false, mix: false, lightColor: false, hdr: false });
});

test("固定项目保持展开并靠前，取消固定恢复默认顺序", () => {
  let state = activateProject(emptyProjectState(), "curve");
  state = togglePinnedProject(state, "mix");
  state = activateProject(state, "lightColor");
  assert.deepEqual(state.pinned, ["mix"]);
  assert.deepEqual(projectOpenMap(state), { curve: false, mix: true, lightColor: true, hdr: false });
  assert.deepEqual(projectOrder(state), ["mix", "curve", "lightColor", "hdr"]);
  state = togglePinnedProject(state, "mix");
  assert.deepEqual(state.pinned, []);
  assert.deepEqual(projectOrder(state), PANEL_PROJECTS);
  assert.deepEqual(projectOpenMap(state), { curve: false, mix: false, lightColor: true, hdr: false });
});

test("持久化读回过滤未知/重复项目；折叠组 id 可反查项目", () => {
  const loaded = loadProjectState({ active: "nope", pinned: ["hdr", "hdr", "bad", "curve"] });
  assert.equal(loaded.active, null);
  assert.deepEqual(loaded.pinned, ["hdr", "curve"]);
  assert.equal(projectForFold(PROJECT_FOLDS.curve), "curve");
  assert.equal(projectForFold("unknown"), null);
  const ignored = setProjectOpen(emptyProjectState(), "unknown", true);
  assert.equal(ignored.active, null);
  const badPin = togglePinnedProject(emptyProjectState(), "unknown");
  assert.deepEqual(badPin.pinned, []);
});
