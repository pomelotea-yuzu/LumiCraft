import test from "node:test";
import assert from "node:assert/strict";
import { adoptExitIntent, canChoose, createExitState, exitPrompt } from "../../src/shell/exit_controller.js";

test("C22-05 重复退出不重建确认，换代才更新", () => {
  let s = createExitState();
  s = adoptExitIntent(s, { status: "need-choice", generation: 3, kind: "app", activeTask: 9 });
  assert.equal(s.generation, 3);
  const again = adoptExitIntent(s, { status: "need-choice", generation: 3, kind: "app", activeTask: 9 });
  assert.equal(again, s, "同一代原样返回");
  const newer = adoptExitIntent(s, { status: "need-choice", generation: 4, kind: "window", activeTask: 9 });
  assert.equal(newer.generation, 4);
  assert.equal(newer.kind, "window");
});

test("C22-05 过期代次选择无效，文案区分应用退出与关窗", () => {
  const s = adoptExitIntent(createExitState(), {
    status: "need-choice", generation: 5, kind: "app", activeTask: 12,
  });
  assert.equal(canChoose(s, 4), false);
  assert.equal(canChoose(s, 5), true);
  assert.match(exitPrompt(s.kind, s.activeTask), /退出应用/);
  assert.match(exitPrompt("window", 12), /关闭窗口/);
});
