// 帧接纳：服务状态机之外的最后一层判定逐项可命中。
import assert from "node:assert/strict";
import { test } from "node:test";
import { frameRejection } from "../../src/shared/frame_gate.js";

const composition = { compositionId: "comp-1" };
const meta = {
  version: 4,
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

test("V3-03/3.4：旧显示代次与错标色域的帧一律拒绝", () => {
  const withDisplay = { ...expect, displayGeneration: 5, colorSpace: "display-p3" };
  const displayMeta = {
    ...meta,
    displayGeneration: 5,
    colorSpace: "display-p3",
  };
  assert.equal(frameRejection(displayMeta, withDisplay, 11), null);
  // 换屏后环境代次推进，旧环境那帧即使身份全对也要丢弃。
  assert.equal(frameRejection(displayMeta, { ...withDisplay, displayGeneration: 6 }, 11), "stale_display");
  // 色域错标：发起时要 P3，回来的帧声称 sRGB → 拒。
  assert.equal(frameRejection({ ...displayMeta, colorSpace: "srgb" }, withDisplay, 11), "wrong_color_space");
  // 缺省视为 0/不检查，兼容未带显示字段的旧帧。
  assert.equal(frameRejection(meta, expect, 11), null);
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
