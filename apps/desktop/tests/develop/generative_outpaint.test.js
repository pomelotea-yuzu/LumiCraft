// V4-24/1.4 · 构图生成式扩图草稿纯逻辑回归：非对称扩展的新尺寸与原画面位置、
// 非法尺寸提示、已有扩图替换说明与取消语义、纯本机请求组装。
import test from "node:test";
import assert from "node:assert/strict";

import {
  MAX_OUTPAINT_EXTEND,
  MAX_OUTPAINT_FINAL_PIXELS,
  MAX_OUTPAINT_INNER_SEAM,
  OUTPAINT_ERROR_HINTS,
  buildOutpaintRequest,
  existingExpansionNotice,
  normalizeExtend,
  normalizeInnerSeam,
  outpaintDraftSummary,
  outpaintErrorHint,
  outpaintPlan,
} from "../../src/develop/generative_outpaint.js";

const base = { width: 1600, height: 1000 };

test("asymmetric expansion reports final size and original position", () => {
  const plan = outpaintPlan({
    base,
    expansion: { left: 120, top: 40, right: 0, bottom: 260 },
    innerSeam: 8,
  });
  assert.equal(plan.ok, true);
  assert.equal(plan.finalWidth, 1720);
  assert.equal(plan.finalHeight, 1300);
  assert.equal(plan.offsetX, 120);
  assert.equal(plan.offsetY, 40);
  assert.match(plan.summary, /新画幅 1720×1300/);
  assert.match(plan.summary, /原画面 1600×1000 位于偏移 \(120, 40\)/);
  assert.match(plan.summary, /左120 上40 右0 下260/);
});

test("empty expansion is rejected before any prepare", () => {
  const plan = outpaintPlan({ base, expansion: {} });
  assert.equal(plan.ok, false);
  assert.equal(plan.code, "expand_empty");
  assert.equal(plan.hint, OUTPAINT_ERROR_HINTS.expand_empty);
});

test("illegal sizes report range, overflow, budget and seam limits", () => {
  const tooWide = outpaintPlan({ base, expansion: { left: MAX_OUTPAINT_EXTEND + 1 } });
  assert.equal(tooWide.code, "expand_range");
  const huge = outpaintPlan({
    base,
    expansion: { left: 10000, right: 10000, top: 10000, bottom: 10000 },
  });
  assert.equal(huge.ok, false);
  assert.equal(huge.code, "expand_too_large");
  const overBudget = outpaintPlan({
    base: { width: 6000, height: 6000 },
    expansion: { left: 5000, right: 0, top: 0, bottom: 0 },
  });
  assert.equal(overBudget.ok, false);
  assert.equal(overBudget.code, "expand_too_large");
  assert.ok(11000 * 6000 > MAX_OUTPAINT_FINAL_PIXELS);
  const seam = outpaintPlan({ base, expansion: { left: 10 }, innerSeam: MAX_OUTPAINT_INNER_SEAM + 1 });
  assert.equal(seam.code, "inner_seam_range");
  const missing = outpaintPlan({ base: null, expansion: { left: 10 } });
  assert.equal(missing.code, "measure_pending");
});

test("extend inputs are clamped to non-negative integers", () => {
  assert.equal(normalizeExtend(-8), 0);
  assert.equal(normalizeExtend("40.6"), 41);
  assert.equal(normalizeExtend(99999), MAX_OUTPAINT_EXTEND);
  assert.equal(normalizeExtend(undefined), 0);
  assert.equal(normalizeInnerSeam(999), MAX_OUTPAINT_INNER_SEAM);
  assert.equal(normalizeInnerSeam(-1), 0);
});

test("existing expansion is described as replaced unless cancelled", () => {
  assert.equal(existingExpansionNotice(null), "");
  assert.equal(existingExpansionNotice({ enabled: false, left: 20 }), "");
  assert.equal(existingExpansionNotice({ enabled: true, left: 0, top: 0, right: 0, bottom: 0 }), "");
  const notice = existingExpansionNotice({ enabled: true, left: 20, top: 6, right: 8, bottom: 0 });
  assert.match(notice, /已有扩图（左20 上6 右8 下0）将被本次扩展替换/);
  assert.match(notice, /取消则保留现有扩图/);
  assert.match(notice, /原画面保持原尺度和比例/);
});

test("prepare request carries four sides, seam, text and nothing else", () => {
  const { req } = buildOutpaintRequest({
    description: "  extend calm sea  ",
    expansion: { left: 120, top: 40, right: 0, bottom: 260 },
    innerSeam: 8,
  });
  assert.deepEqual(req, {
    operation: "outpaint",
    description: "extend calm sea",
    expand: { left: 120, top: 40, right: 0, bottom: 260 },
    innerSeam: 8,
  });
  assert.equal(req.maskPngBase64, undefined);
  assert.equal(req.targetShape, undefined);
});

test("service error codes map to actionable hints and draft summary shows geometry", () => {
  assert.match(outpaintErrorHint(new Error("service.generative.expand_empty")), /至少在一侧/);
  assert.match(outpaintErrorHint("expand_too_large"), /超过像素上限/);
  assert.equal(outpaintErrorHint(""), "准备扩图发送包失败，请重试。");
  const view = {
    prompt: "Extend the image naturally...",
    send: {
      finalWidth: 1720,
      finalHeight: 1300,
      originalWidth: 1600,
      originalHeight: 1000,
      originalOffsetX: 120,
      originalOffsetY: 40,
      size: "1536x1024",
    },
  };
  const summary = outpaintDraftSummary(view);
  assert.match(summary, /新画幅 1720×1300/);
  assert.match(summary, /原画面 1600×1000/);
  assert.match(summary, /原画面位于偏移 \(120, 40\)/);
  assert.match(summary, /输出 1536x1024/);
  assert.equal(outpaintDraftSummary(null), "");
});
