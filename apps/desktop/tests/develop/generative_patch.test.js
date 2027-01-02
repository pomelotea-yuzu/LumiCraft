// V4-24/1.2 · 修复生成式草稿纯逻辑回归：套索／画笔／已确认蒙版与文字组装请求，
// 稳定原因码转成可执行的调整提示；不含外发动作。
import test from "node:test";
import assert from "node:assert/strict";

import {
  DEFAULT_GENERATIVE_BLEND,
  GENERATIVE_PATCH_ERROR_HINTS,
  buildPatchRequest,
  draftPromptText,
  normalizeBlend,
  patchErrorHint,
  patchRangeSummary,
  preparedDraftText,
} from "../../src/develop/generative_patch.js";

const lasso = {
  kind: "area",
  components: [
    {
      id: 1,
      enabled: true,
      blend: "add",
      inverted: false,
      geometry: { kind: "lasso", points: [{ x: 10.5, y: 10.5 }], feather: 0.25 },
    },
  ],
  inverted: false,
};
const frame = { width: 480, height: 320, rotationDegrees: 0, includesExpansion: false };

test("erase request carries lasso shape, frame and optional text", () => {
  const built = buildPatchRequest({
    operation: "erase",
    description: "   ",
    blendRadius: 12,
    targetShape: lasso,
    shapeFrame: frame,
  });
  assert.equal(built.error, undefined);
  assert.deepEqual(built.req, {
    operation: "erase",
    description: "",
    blendRadius: 12,
    targetShape: lasso,
    shapeFrame: frame,
  });
});

test("replace requires text and other operations are rejected", () => {
  const missing = buildPatchRequest({
    operation: "replace",
    description: "   ",
    targetShape: lasso,
    shapeFrame: frame,
  });
  assert.equal(missing.error, GENERATIVE_PATCH_ERROR_HINTS.description_required);
  const blank = buildPatchRequest({ operation: "erase", description: "", targetShape: null });
  assert.equal(blank.error, GENERATIVE_PATCH_ERROR_HINTS.mask_required);
  const unknown = buildPatchRequest({ operation: "background", description: "studio" });
  assert.match(unknown.error, /生成式消除或局部替换/);
});

test("confirmed mask selection is sent as targetMaskId without shape frame", () => {
  const built = buildPatchRequest({
    operation: "replace",
    description: "a red apple",
    blendRadius: 8,
    targetMaskId: 7,
    shapeFrame: frame,
  });
  assert.equal(built.req.targetMaskId, 7);
  assert.equal(built.req.targetShape, undefined);
  assert.equal(built.req.shapeFrame, undefined);
  assert.equal(built.req.description, "a red apple");
});

test("protection without target still requires a target range", () => {
  const built = buildPatchRequest({
    operation: "erase",
    targetShape: null,
    protectShape: { kind: "brush", strokes: [] },
  });
  assert.equal(built.error, GENERATIVE_PATCH_ERROR_HINTS.mask_required);
});

test("blend radius is clamped to the documented range", () => {
  assert.equal(normalizeBlend(200), 64);
  assert.equal(normalizeBlend(-5), 0);
  assert.equal(normalizeBlend("12"), 12);
  assert.equal(normalizeBlend("abc"), DEFAULT_GENERATIVE_BLEND);
  assert.equal(normalizeBlend(undefined), DEFAULT_GENERATIVE_BLEND);
});

test("stable service codes map to actionable adjustment hints", () => {
  assert.match(
    patchErrorHint(new Error("service.generative.mask_empty_protected")),
    /全部被保护覆盖/,
  );
  assert.match(
    patchErrorHint(new Error("service.generative.mask_empty_scaled")),
    /缩放到发送尺寸后没有可编辑像素/,
  );
  assert.match(
    patchErrorHint(new Error("service.generative.expand_out_of_bounds")),
    /扩图新增区域/,
  );
  assert.match(
    patchErrorHint(new Error("service.generative.description_required")),
    /需要填写替换描述/,
  );
  assert.equal(patchErrorHint("mask_empty"), GENERATIVE_PATCH_ERROR_HINTS.mask_empty);
  assert.equal(patchErrorHint(new Error("network down")), "network down");
  assert.equal(patchErrorHint(""), "准备发送包失败，请重试。");
});

test("range summary and prepared draft text describe what will be sent", () => {
  assert.match(patchRangeSummary({}), /尚未圈定目标范围/);
  assert.equal(
    patchRangeSummary({ targetShape: lasso, protectShape: { kind: "brush" } }),
    "已圈定目标范围 · 已绘制保护",
  );
  assert.match(
    patchRangeSummary({ targetMaskId: 3, shapeFrame: { includesExpansion: true } }),
    /已确认蒙版 #3/,
  );
  assert.match(
    patchRangeSummary({ targetShape: lasso, shapeFrame: { includesExpansion: true } }),
    /含扩图新增区/,
  );
  const view = {
    prompt: "Remove the content in the transparent mask area...",
    send: { purpose: "生成式消除", scopeNote: "局部区域 60×40" },
  };
  assert.equal(preparedDraftText(view), "生成式消除；局部区域 60×40");
  assert.equal(draftPromptText(view), "实际发送文字：Remove the content in the transparent mask area...");
  assert.equal(draftPromptText(null), "");
});
