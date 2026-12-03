// 帧接纳：服务状态机之外的最后一层判定逐项可命中。
import assert from "node:assert/strict";
import { test } from "node:test";
import { frameRejection } from "./frame_gate.js";

const meta = {
  accepted: true,
  sourceId: "src-1",
  viewGeneration: 4,
  editGeneration: 9,
  seq: 12,
};
const expect = { sourceId: "src-1", viewGeneration: 4, editGeneration: 9 };

test("合格帧放行，各类过期/错源逐项拒绝", () => {
  assert.equal(frameRejection(meta, expect, 11), null);
  assert.equal(frameRejection({ ...meta, accepted: false }, expect, 11), "not_accepted");
  assert.equal(frameRejection({ ...meta, sourceId: "src-2" }, expect, 11), "wrong_source");
  assert.equal(frameRejection({ ...meta, viewGeneration: 3 }, expect, 11), "stale_view");
  assert.equal(frameRejection({ ...meta, editGeneration: 8 }, expect, 11), "stale_edit");
  assert.equal(frameRejection({ ...meta, seq: 11 }, expect, 11), "stale_seq");
  assert.equal(frameRejection({ ...meta, seq: 10 }, expect, 11), "stale_seq");
});
