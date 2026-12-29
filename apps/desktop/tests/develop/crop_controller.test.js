import test from "node:test";
import assert from "node:assert/strict";
import {
  applyComposeResult,
  commitPatches,
  composeRequest,
  createCropDraft,
  draftChanged,
  isNeutralExtras,
  sameComposition,
} from "../../src/develop/crop_controller.js";

const baseDoc = {
  framing: { quarter_turns: 0, angle_tenths: 0 },
  crop: null,
  frame_extras: null,
};

test("进入工具取基线，未改时完成不产生补丁", () => {
  const draft = createCropDraft(baseDoc);
  assert.equal(draftChanged(draft), false);
  assert.deepEqual(commitPatches(draft), []);
});

test("构图和裁框作为一批补丁落地，取消恢复基线", () => {
  const draft = createCropDraft(baseDoc);
  const updated = applyComposeResult(draft, {
    framing: { quarterTurns: 0, angleTenths: 150 },
    crop: { x: 10, y: 20, width: 100, height: 80 },
    frameExtras: null,
  });
  assert.equal(draftChanged(updated), true);
  const patches = commitPatches(updated);
  assert.deepEqual(patches.map((p) => p.kind), ["framing", "crop", "frameExtras"]);
  assert.equal(patches[2].clear, true);
  // 基线原封不动：取消就是回到它。
  assert.deepEqual(draft.baseline, createCropDraft(baseDoc).baseline);
});

test("扩展段同批提交且能从 snake_case 文档读出", () => {
  // 文档用 snake_case（存档形态）进来也要正确读出。
  const loaded = createCropDraft({
    framing: { quarter_turns: 0, angle_tenths: 0 },
    crop: null,
    frame_extras: { version: 1, flip_h: true, perspective_p_milli: 120, blank: "keep" },
  });
  assert.equal(loaded.candidate.frameExtras.flipH, true, "应读出 snake_case flip_h");
  assert.equal(loaded.candidate.frameExtras.perspectivePMilli, 120);
  assert.equal(loaded.candidate.frameExtras.blank, "keep");
  const req = composeRequest(loaded, "perspective", { p_milli: 200, q_milli: -80 });
  assert.equal(req.op, "perspective");
  assert.equal(req.frameExtras.flipH, true);
  assert.equal(req.frameExtras.blank, "keep");

  // 从中性基线出发，回执带扩展段 → 完成时同批提交。
  const draft = createCropDraft(baseDoc);
  const updated = applyComposeResult(draft, {
    framing: { quarterTurns: 0, angleTenths: 0 },
    crop: null,
    frameExtras: { flipH: true, perspectivePMilli: 120, blank: "keep" },
  });
  const patches = commitPatches(updated);
  assert.deepEqual(patches.map((p) => p.kind), ["framing", "crop", "frameExtras"]);
  assert.equal(patches[2].frameExtras.perspectivePMilli, 120);
  assert.equal(patches[2].frameExtras.blank, "keep");
});

test("中性段与缺段等价，不制造假修订", () => {
  const neutral = {
    version: 1, flipH: false, flipV: false,
    perspectivePMilli: 0, perspectiveQMilli: 0,
    aspectMilli: 1000, zoomMilli: 1000,
    offsetXMilli: 0, offsetYMilli: 0, blank: "crop",
  };
  assert.equal(isNeutralExtras(neutral), true);
  const a = createCropDraft(baseDoc);
  const b = applyComposeResult(a, {
    framing: { quarterTurns: 0, angleTenths: 0 },
    crop: null,
    frameExtras: neutral,
  });
  assert.equal(draftChanged(b), false);
  assert.equal(sameComposition(a.candidate, b.candidate), true);
});

test("透视与缩放的数值按线上 camelCase 字段随请求带上", () => {
  const draft = createCropDraft(baseDoc);
  const perspective = composeRequest(draft, "perspective", { p_milli: 150, q_milli: -90 });
  assert.equal(perspective.pMilli, 150);
  assert.equal(perspective.qMilli, -90);
  assert.equal("p_milli" in perspective, false, "线上字段不发送 snake_case");
  const zoom = composeRequest(draft, "zoom", { zoom_milli: 1300, offset_x_milli: 200 });
  assert.equal(zoom.zoomMilli, 1300);
  assert.equal(zoom.offsetXMilli, 200);
  const aspect = composeRequest(draft, "aspectScale", { aspect_milli: 1200, offset_y_milli: -60 });
  assert.equal(aspect.aspectMilli, 1200);
  assert.equal(aspect.offsetYMilli, -60);
});


test("存档 snake_case blank 归一到 wire 口径", () => {
  const draft = createCropDraft({
    framing: { quarter_turns: 0, angle_tenths: 0 },
    crop: null,
    frame_extras: { version: 1, flip_h: true, blank: "keep_blank" },
  });
  assert.equal(draft.candidate.frameExtras.blank, "keep");
  const neutral = createCropDraft({
    framing: { quarter_turns: 0, angle_tenths: 0 },
    crop: null,
    frame_extras: { version: 1, blank: "crop_blank" },
  });
  assert.equal(neutral.candidate.frameExtras.blank, "crop");
});
