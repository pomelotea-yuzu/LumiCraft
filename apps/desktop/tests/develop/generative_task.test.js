// V4-24/2.4 · 已接纳任务横幅纯投影回归：阶段文案、中断标注、可查询与不可查询
// 两种状态的按钮可见性，以及来源路径缺失时回到来源的可用性。
import test from "node:test";
import assert from "node:assert/strict";

import { taskButtons, taskPhaseText } from "../../src/develop/generative_task_banner.js";

test("phase text keeps billing note for unknown and cancelled states", () => {
  assert.match(taskPhaseText({ phase: "unknown" }), /可能已受理并计费/);
  assert.match(taskPhaseText({ phase: "cancelled" }), /可能已受理并计费/);
  assert.match(taskPhaseText({ phase: "waiting" }), /仍在处理同一请求/);
  assert.equal(taskPhaseText(null), "");
});

test("interrupted task states that the candidate was not saved", () => {
  const text = taskPhaseText({ phase: "candidate", candidateReady: false, interrupted: true });
  assert.match(text, /应用中断前发起/);
  assert.match(text, /候选未随应用保存/);
  assert.match(text, /可能已计费/);
  // 未中断的候选缺失不出「中断」前缀，只说明需重新生成。
  const plain = taskPhaseText({ phase: "candidate", candidateReady: false, interrupted: false });
  assert.doesNotMatch(plain, /应用中断前发起/);
  assert.match(plain, /候选未随应用保存/);
  // 已就绪候选不提重新生成。
  assert.doesNotMatch(
    taskPhaseText({ phase: "candidate", candidateReady: true, interrupted: false }),
    /重新生成/,
  );
});

test("interrupted failed task shows definite failure evidence", () => {
  const text = taskPhaseText({ phase: "failed", errorCode: "provider_rejected", interrupted: true });
  assert.match(text, /应用中断前发起/);
  assert.match(text, /provider_rejected/);
});

test("buttons follow query and cancel abilities", () => {
  // 可查询状态：请求编号已知、传输支持查询。
  const queryable = taskButtons(
    { canCancel: true, canQuery: true, sourceMatches: false, sourcePath: "" },
    { path: "/tmp/a.png" },
  );
  assert.equal(queryable.cancelHidden, false);
  assert.equal(queryable.queryHidden, false);
  assert.equal(queryable.returnHidden, false);
  assert.equal(queryable.returnDisabled, false);
  // 不可查询状态：无请求编号或传输不支持。
  const notQueryable = taskButtons(
    { canCancel: true, canQuery: false, sourceMatches: false, sourcePath: "" },
    { path: "/tmp/a.png" },
  );
  assert.equal(notQueryable.cancelHidden, false);
  assert.equal(notQueryable.queryHidden, true);
  // 中断任务按档库解析的来源路径放行回到来源。
  const restored = taskButtons(
    { canCancel: false, canQuery: false, sourceMatches: false, sourcePath: "/lib/b.png" },
    null,
  );
  assert.equal(restored.returnHidden, false);
  assert.equal(restored.returnDisabled, false);
  // 来源仍在当前画面时隐藏回到来源。
  const matched = taskButtons(
    { canCancel: false, canQuery: false, sourceMatches: true, sourcePath: "" },
    null,
  );
  assert.equal(matched.returnHidden, true);
});
