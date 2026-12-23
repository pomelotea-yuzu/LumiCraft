import test from "node:test";
import assert from "node:assert/strict";
import { buildReviewCandidates, faceBoxOverlay, reviewSlots } from "../../src/culling/culling_review.js";

test("V3-13 相似候选按浏览顺序，排除隐藏对端但不改筛选", () => {
  const item = {
    suggestions: [
      { kind: "similar", reason: "group_pair.burst_like", counterpart: "d" },
      { kind: "similar", reason: "group_pair.low_distance", counterpart: "b" },
      { kind: "similar", reason: "group_pair.low_distance", counterpart: "x" }, // 被筛掉
      { kind: "maybe_blurry", reason: "textured_blocks.detail_weak", counterpart: null },
    ],
  };
  const plan = buildReviewCandidates("a", item, ["b", "c", "d", "a"]);
  assert.deepEqual(plan.candidates, ["b", "d"]); // 按 visible 顺序：b 在 d 之前
  assert.equal(plan.single, false);
  assert.equal(plan.hiddenCount, 1);
});

test("V3-13 没有可比较对象时转单张复核", () => {
  const item = { suggestions: [{ kind: "similar", counterpart: "hidden" }] };
  const plan = buildReviewCandidates("a", item, ["a", "b"]);
  assert.equal(plan.single, true);
  assert.deepEqual(plan.candidates, []);
  assert.equal(plan.hiddenCount, 1);
});

test("V3-13 脸部框从 Vision 左下原点换算到显示左上原点", () => {
  const item = {
    suggestions: [{
      kind: "maybe_eyes_closed",
      reason: "face.both_eyes.aperture_low",
      face_box: [0.2, 0.3, 0.4, 0.5], // x,y,w,h（原点左下）
    }],
  };
  const box = faceBoxOverlay(item);
  assert.equal(box.left, "20.00%");
  assert.equal(box.top, "20.00%"); // 1 - 0.3 - 0.5 = 0.2
  assert.equal(box.width, "40.00%");
  assert.equal(box.height, "50.00%");
  assert.equal(faceBoxOverlay({ suggestions: [] }), null);
  assert.equal(faceBoxOverlay({ suggestions: [{ kind: "similar", face_box: [1, 2, 3, 4] }] }), null);
});

test("V3-13 比较槽位固定参考在首位，候选按序", () => {
  const plan = { referenceId: "a", candidates: ["b", "c", "d"], single: false };
  assert.deepEqual(reviewSlots(plan, 3), ["a", "b", "c"]);
  assert.deepEqual(reviewSlots({ referenceId: "a", candidates: [], single: true }, 2), ["a", null]);
});
