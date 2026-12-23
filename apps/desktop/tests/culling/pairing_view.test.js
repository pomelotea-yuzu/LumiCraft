import assert from "node:assert/strict";
import { test } from "node:test";
import {
  createPairView,
  isMergedMember,
  memberCount,
  resolveEditTarget,
  visibleEntryIds,
  directJpegFor,
} from "../../src/culling/pairing_view.js";

const entries = [{ photoId: "r1" }, { photoId: "j1" }, { photoId: "solo" }];
const pairs = { pairs: [{ rawId: "r1", jpegId: "j1" }] };

test("配对合并视图以 RAW 为锚点，成员归属双向可查", () => {
  const view = createPairView(pairs, entries);
  assert.equal(view.groups.length, 1);
  assert.equal(view.groups[0].anchorId, "r1");
  assert.equal(memberCount(view, "r1"), 2);
  assert.ok(isMergedMember(view, "r1"));
  assert.ok(isMergedMember(view, "j1"));
  assert.equal(view.anchorOf.get("j1"), "r1");
});

test("不在当前清单的配对被忽略", () => {
  const view = createPairView({ pairs: [{ rawId: "r1", jpegId: "gone" }] }, entries);
  assert.equal(view.groups.length, 0);
});

test("修图目标默认 RAW，有续修来源或明确指定时按之", () => {
  const view = createPairView(pairs, entries);
  const g = view.groups[0];
  assert.equal(resolveEditTarget(g), "r1", "默认修 RAW");
  assert.equal(resolveEditTarget(g, { editSource: "jpeg" }), "j1", "续修 JPEG");
  assert.equal(resolveEditTarget(g, { memberId: "j1" }), "j1", "明确指定 JPEG");
  assert.equal(resolveEditTarget(g, { editSource: "jpeg", memberId: "r1" }), "r1", "指定优先");
});

test("可见条目只保留合并锚点与独立项", () => {
  const view = createPairView(pairs, entries);
  assert.deepEqual(visibleEntryIds(entries, view), ["r1", "solo"]);
});

test("查看直出只在修 RAW 时给出配对 JPEG", () => {
  const view = createPairView(pairs, entries);
  assert.equal(directJpegFor(view, "r1"), "j1", "修 RAW → 可看配对 JPEG");
  assert.equal(directJpegFor(view, "j1"), null, "修 JPEG 无直出可看");
  assert.equal(directJpegFor(view, "solo"), null, "独立项无直出");
  assert.equal(directJpegFor(null, "r1"), null);
});
