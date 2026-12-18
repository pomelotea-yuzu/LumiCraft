import test from "node:test";
import assert from "node:assert/strict";
import { buildReviewCandidates, reviewSlots } from "./culling_review.js";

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

test("V3-13 比较槽位固定参考在首位，候选按序", () => {
  const plan = { referenceId: "a", candidates: ["b", "c", "d"], single: false };
  assert.deepEqual(reviewSlots(plan, 3), ["a", "b", "c"]);
  assert.deepEqual(reviewSlots({ referenceId: "a", candidates: [], single: true }, 2), ["a", null]);
});
