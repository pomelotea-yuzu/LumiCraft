// V4-24/3.1 · 候选复核控制器回归：装配→实际帧凭据→条件采用；修边/渲染失败/旧帧不可采用。
import test from "node:test";
import assert from "node:assert/strict";

import {
  buildAdoptPresent,
  createGenerativeReviewController,
  reviewStatusText,
} from "../../src/develop/generative_review_controller.js";

function draft(revision = 3, phase = "candidate") {
  return {
    draftId: 17,
    operation: "erase",
    status: { phase, candidateReady: phase === "candidate", candidateRevision: revision },
  };
}

const ACK = {
  generation: 9,
  draftId: 17,
  candidateRevision: 3,
  operation: "erase",
  baselineRevision: 2,
  coverage: {
    frameWidth: 60,
    frameHeight: 60,
    originalRect: { x: 0, y: 0, width: 60, height: 60 },
    sentRect: { x: 10, y: 10, width: 20, height: 20 },
    editableRect: { x: 12, y: 12, width: 16, height: 16 },
  },
};

const FRAME = {
  planId: "plan-1",
  frameSeq: 42,
  frameRevision: 2,
  editGeneration: 11,
  activation: 4,
  generativeCandidateGeneration: 9,
};

function setup() {
  let generation = 0;
  const calls = [];
  const controller = createGenerativeReviewController({
    invoke: async (cmd, args) => {
      calls.push({ cmd, args });
      if (cmd === "prod_generative_candidate_present") return { ...ACK };
      if (cmd === "prod_generative_draft_trim") {
        return draft(4);
      }
      return null;
    },
    onPresentGeneration: (value) => { generation = value; },
  });
  return { controller, calls, generation: () => generation };
}

test("未装配、未呈现与渲染失败都不产生采用凭据", () => {
  const { controller } = setup();
  assert.equal(buildAdoptPresent(null, null, draft()), null);
  assert.equal(controller.adoptPayload(draft()), null);
  assert.match(reviewStatusText(null, null, false, draft()), /尚未呈现/);
});

test("只有实际呈现帧与最新候选代次一致时才可生成采用凭据", async () => {
  const { controller, generation } = setup();
  await controller.present(draft());
  assert.equal(generation(), 9);
  assert.equal(controller.adoptPayload(draft()), null);
  assert.match(reviewStatusText(controller.ack, controller.claim, false, draft()), /等待画布呈现/);

  controller.setFrameAccepted({ ...FRAME, generativeCandidateGeneration: 8 });
  assert.equal(controller.adoptPayload(draft()), null);
  controller.setFrameAccepted(FRAME);
  assert.deepEqual(controller.adoptPayload(draft()), {
    draftId: 17,
    candidateRevision: 3,
    presentGeneration: 9,
    framePlanId: "plan-1",
    frameSeq: 42,
    frameRevision: 2,
    frameEditGeneration: 11,
    frameActivation: 4,
  });
  assert.match(reviewStatusText(controller.ack, controller.claim, false, draft()), /已呈现/);
});

test("渲染失败清掉呈现凭据，重试成功后恢复", async () => {
  const { controller } = setup();
  await controller.present(draft());
  controller.setFrameAccepted(FRAME);
  controller.setFrameError({ generativeCandidateGeneration: 9 });
  assert.equal(controller.failed, true);
  assert.equal(controller.adoptPayload(draft()), null);
  assert.match(reviewStatusText(controller.ack, controller.claim, controller.failed, draft()), /渲染失败/);
  controller.setFrameAccepted(FRAME);
  assert.ok(controller.adoptPayload(draft()));
});

test("修边推进候选代次并作废旧呈现凭据", async () => {
  const { controller, calls, generation } = setup();
  await controller.present(draft());
  controller.setFrameAccepted(FRAME);
  const next = await controller.trim(17, { blendRadius: 6 });
  assert.equal(next.status.candidateRevision, 4);
  assert.equal(generation(), 0);
  assert.equal(controller.ack, null);
  assert.equal(controller.adoptPayload(next), null);
  assert.equal(calls.at(-1).cmd, "prod_generative_draft_trim");
});

test("候选代次变化时旧呈现凭据不得采用", async () => {
  const { controller } = setup();
  await controller.present(draft());
  controller.setFrameAccepted(FRAME);
  assert.equal(controller.adoptPayload(draft(4)), null);
  assert.match(reviewStatusText(controller.ack, controller.claim, false, draft(4)), /修边已改变/);
});
