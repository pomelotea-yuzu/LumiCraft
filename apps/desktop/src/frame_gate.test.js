// 帧接纳：服务状态机之外的最后一层判定逐项可命中。
import assert from "node:assert/strict";
import { test } from "node:test";
import { frameRejection } from "./frame_gate.js";

const composition = { compositionId: "comp-1" };
const meta = {
  version: 2,
  accepted: true,
  sourceId: "src-1",
  viewGeneration: 4,
  editGeneration: 9,
  seq: 12,
  composition,
};
const expect = {
  sourceId: "src-1",
  viewGeneration: 4,
  editGeneration: 9,
  compositionId: "comp-1",
};

test("合格帧放行，各类过期/错源逐项拒绝", () => {
  assert.equal(frameRejection(meta, expect, 11), null);
  assert.equal(frameRejection({ ...meta, accepted: false }, expect, 11), "not_accepted");
  assert.equal(frameRejection({ ...meta, sourceId: "src-2" }, expect, 11), "wrong_source");
  assert.equal(frameRejection({ ...meta, viewGeneration: 3 }, expect, 11), "stale_view");
  assert.equal(frameRejection({ ...meta, editGeneration: 8 }, expect, 11), "stale_edit");
  assert.equal(frameRejection({ ...meta, seq: 11 }, expect, 11), "stale_seq");
  assert.equal(frameRejection({ ...meta, seq: 10 }, expect, 11), "stale_seq");
});

test("帧必须自证构图：旧版本、缺回执、旧构图一律拒绝", () => {
  assert.equal(frameRejection({ ...meta, version: 1 }, expect, 11), "unsupported_version");
  assert.equal(frameRejection({ ...meta, composition: undefined }, expect, 11), "missing_composition");
  // 旋转/裁框变化之后，旧几何的帧不能被当成新画面
  assert.equal(
    frameRejection({ ...meta, composition: { compositionId: "comp-0" } }, expect, 11),
    "stale_composition",
  );
  // 不声明期望构图时不额外拒绝（兼容诊断路径）
  assert.equal(frameRejection(meta, { ...expect, compositionId: null }, 11), null);
});
