// V4-05/3.1 · 画布预览请求边界：取景模式、观察配方与手势候选作用域。
import assert from "node:assert/strict";
import { test } from "node:test";
import { buildPreviewRequest, gestureScopeIntent } from "../../src/develop/preview_request.js";

const viewport = { width: 1200, height: 800, dprMilli: 2000, panX: 0, panY: 0 };
const composition = { compositionId: "comp-1" };

function build(plan, extra = {}) {
  return buildPreviewRequest({
    seq: 7,
    viewGeneration: 3,
    viewport,
    plan: { composition, origin: { x: 0, y: 0 }, ...plan },
    editGeneration: 11,
    activation: 5,
    displayTarget: "display-p3",
    displayGeneration: 2,
    gestureIntent: null,
    edrHeadroom: null,
    ...extra,
  });
}

test("适窗/整图工具视图：目标尺寸取画布物理像素", () => {
  for (const mode of ["fit", "cropview"]) {
    const req = build({ mode, observe: mode === "cropview" ? "after" : "after", grid: { width: 4000, height: 3000 } });
    assert.equal(req.width, 1200);
    assert.equal(req.height, 800);
    assert.equal(req.mode, mode);
    assert.equal(req.compositionId, "comp-1");
    assert.equal(req.displayTarget, "display-p3");
    assert.equal(req.displayGeneration, 2);
    assert.equal("regionWidth" in req, false);
    assert.equal("gestureIntent" in req, false, "非手势请求不带 gestureIntent");
  }
});

test("100%：目标尺寸取取样网格并保留原点与观察配方", () => {
  const req = build({
    mode: "full100",
    observe: "before",
    grid: { width: 500, height: 400 },
    origin: { x: 120, y: 80 },
  });
  assert.equal(req.width, 500);
  assert.equal(req.height, 400);
  assert.equal(req.x, 120);
  assert.equal(req.y, 80);
  assert.equal(req.observe, "before");
});

test("自定倍率：带成片取样矩形并缩放到画布物理像素", () => {
  const req = build({
    mode: "scaled",
    observe: "after",
    grid: { width: 150, height: 100 },
    origin: { x: 30, y: 20 },
    region: { width: 150, height: 100 },
  });
  assert.equal(req.width, 1200);
  assert.equal(req.height, 800);
  assert.equal(req.regionWidth, 150);
  assert.equal(req.regionHeight, 100);
  assert.equal(req.x, 30);
  assert.equal(req.y, 20);
});

test("观察配方（肖像/五官/修边）原样冻结进请求", () => {
  for (const observe of ["after", "portrait:all", "features:hair", "refine:liquify", "edge-tool"]) {
    const req = build({ mode: "fit", observe, grid: { width: 10, height: 10 } });
    assert.equal(req.observe, observe);
  }
});

test("手势候选作用域仅限光色视图的全局补丁手势（after、非对照）", () => {
  const gesture = { intent: 3, globalOnly: true };
  assert.equal(gestureScopeIntent(gesture, { tool: "view", observe: "after", compare: false }), 3);
  assert.equal(gestureScopeIntent(gesture, { tool: "view", observe: "before", compare: false }), null);
  assert.equal(gestureScopeIntent(gesture, { tool: "view", observe: "after", compare: true }), null);
  assert.equal(gestureScopeIntent(gesture, { tool: "crop", observe: "crop", compare: false }), null);
  // V4-17/14：逐人精修/形变/局部笔迹的活跃手势同样接纳候选帧（成片观察下）。
  assert.equal(gestureScopeIntent(gesture, { tool: "portrait", observe: "after", compare: false }), 3);
  assert.equal(gestureScopeIntent(gesture, { tool: "gradient", observe: "after", compare: false }), 3);
  assert.equal(gestureScopeIntent({ ...gesture, globalOnly: false }, { tool: "portrait", observe: "after", compare: false }), 3);
  assert.equal(gestureScopeIntent({ ...gesture, globalOnly: false }, { tool: "gradient", observe: "after", compare: false }), 3);
  assert.equal(gestureScopeIntent(gesture, { tool: "portrait", observe: "portrait:all", compare: false }), null);
  assert.equal(gestureScopeIntent(null, { tool: "view", observe: "after", compare: false }), null);
  // 请求携带手势意图
  const req = build({ mode: "fit", observe: "after", grid: { width: 10, height: 10 } }, { gestureIntent: 3 });
  assert.equal(req.gestureIntent, 3);
});

test("工作图诊断开关按需进入请求形状，关闭时不改变主路径请求", () => {
  const plain = build({ mode: "fit", observe: "after", grid: { width: 10, height: 10 } });
  assert.equal("diagnoseExposure" in plain, false);
  assert.equal("diagnoseGamut" in plain, false);
  const off = build({ mode: "fit", observe: "after", grid: { width: 10, height: 10 } }, {
    diagnostics: { exposure: false, gamut: false },
  });
  assert.equal("diagnoseExposure" in off, false);
  const exposure = build({ mode: "fit", observe: "after", grid: { width: 10, height: 10 } }, {
    diagnostics: { exposure: true, gamut: false },
  });
  assert.equal(exposure.diagnoseExposure, true);
  assert.equal(exposure.diagnoseGamut, false);
  const both = build({ mode: "fit", observe: "after", grid: { width: 10, height: 10 } }, {
    diagnostics: { exposure: true, gamut: true },
  });
  assert.equal(both.diagnoseExposure, true);
  assert.equal(both.diagnoseGamut, true);
});

test("FIX10 换底候选预览字段仅携带候选代次", () => {
  const base = {
    seq: 4, viewGeneration: 2,
    viewport: { width: 400, height: 300, dprMilli: 2000, panX: 0, panY: 0 },
    plan: { mode: "fit", observe: "after", composition: { compositionId: "c1" }, grid: { width: 400, height: 300 }, origin: { x: 0, y: 0 } },
    editGeneration: 5, activation: 9, displayTarget: "srgb", displayGeneration: 1,
    gestureIntent: null, edrHeadroom: null, blurCandidate: false,
  };
  const off = buildPreviewRequest({ ...base, backgroundCandidate: false, backgroundCandidateGeneration: 12 });
  assert.equal("backgroundCandidate" in off, false);
  assert.equal("backgroundCandidateGeneration" in off, false);
  const on = buildPreviewRequest({ ...base, backgroundCandidate: true, backgroundCandidateGeneration: 12 });
  assert.equal(on.backgroundCandidate, true);
  assert.equal(on.backgroundCandidateGeneration, 12);
  const zero = buildPreviewRequest({ ...base, backgroundCandidate: true, backgroundCandidateGeneration: 0 });
  assert.equal("backgroundCandidate" in zero, false);
});

test("V4-24 生成候选呈现代次仅按需携带", () => {
  const base = {
    seq: 4, viewGeneration: 2,
    viewport: { width: 400, height: 300, dprMilli: 2000, panX: 0, panY: 0 },
    plan: { mode: "fit", observe: "after", composition: { compositionId: "c1" }, grid: { width: 400, height: 300 }, origin: { x: 0, y: 0 } },
    editGeneration: 5, activation: 9, displayTarget: "srgb", displayGeneration: 1,
    gestureIntent: null, edrHeadroom: null,
  };
  const off = buildPreviewRequest({ ...base, generativeCandidateGeneration: 0 });
  assert.equal("generativeCandidateGeneration" in off, false);
  const on = buildPreviewRequest({ ...base, generativeCandidateGeneration: 7 });
  assert.equal(on.generativeCandidateGeneration, 7);
});
