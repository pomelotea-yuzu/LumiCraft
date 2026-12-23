import test from "node:test";
import assert from "node:assert/strict";

import { phaseLabel, retryNote, shouldPollStatus, statusActions } from "./generative_status.js";

const view = (status) => ({ draftId: 1, status: { canConfirm: false, canCancel: false, canQuery: false, canRetry: false, candidateReady: false, note: "", requestId: "", errorCode: null, ...status } });

test("phase labels cover all known phases", () => {
  assert.equal(phaseLabel("prepared"), "待确认");
  assert.equal(phaseLabel("submitting"), "等待服务返回");
  assert.equal(phaseLabel("unknown"), "接单状态未知");
  assert.equal(phaseLabel("waiting"), "服务处理中");
  assert.equal(phaseLabel("failed"), "生成失败");
  assert.equal(phaseLabel("cancelled"), "已取消本机等待");
  assert.equal(phaseLabel("candidate"), "候选已取回");
  assert.equal(phaseLabel("other"), "状态未知");
});

test("status actions expose phase, note and available operations", () => {
  const actions = statusActions(view({ phase: "unknown", canQuery: true, canCancel: true, canRetry: true, requestId: "req-1", errorCode: "provider_timeout", note: "可能已受理并计费", candidateRevision: 3 }));
  assert.equal(actions.label, "接单状态未知");
  assert.equal(actions.requestId, "req-1");
  assert.equal(actions.errorCode, "provider_timeout");
  assert.equal(actions.canQuery, true);
  assert.equal(actions.canCancel, true);
  assert.equal(actions.canRetry, true);
  assert.equal(actions.candidateReady, false);
  assert.equal(actions.candidateRevision, 3);
  assert.deepEqual(statusActions(null).phase, "prepared");
});

test("retry notes warn about possible billing and new requests", () => {
  assert.match(retryNote(view({ phase: "unknown" })), /可能已受理/);
  assert.match(retryNote(view({ phase: "cancelled" })), /不保证已取消/);
  assert.match(retryNote(view({ phase: "failed" })), /重试/);
  assert.equal(retryNote(view({ phase: "prepared" })), "");
});

test("polling applies to submitting and waiting phases only", () => {
  assert.equal(shouldPollStatus(view({ phase: "submitting" })), true);
  assert.equal(shouldPollStatus(view({ phase: "waiting" })), true);
  assert.equal(shouldPollStatus(view({ phase: "candidate" })), false);
  assert.equal(shouldPollStatus(null), false);
});
