// V3-04 · 显影面板纯逻辑回归。
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  buildDevelopSpec, developRequest, developValues, limitationText, lensSupported,
} from "../../src/develop/raw_develop_panel.js";

function developInfo(overrides = {}) {
  return {
    decoder: "com.nikon.raw-image|8",
    wbBasis: "as_shot",
    neutralTemperatureK: 5000,
    highlightRecoverySupported: true,
    luminanceDenoiseSupported: true,
    colorDenoiseSupported: true,
    sharpenSupported: true,
    lensCorrectionSupported: false,
    luminanceDenoiseDefault: 30,
    colorDenoiseDefault: 50,
    sharpenDefault: 100,
    ...overrides,
  };
}

test("无 developInfo（普通图）不建显影面板", () => {
  assert.equal(buildDevelopSpec(null, null), null);
});

test("规格逐文件反映能力与初值，风格恒为无", () => {
  const spec = buildDevelopSpec(developInfo({ lensCorrectionSupported: false }), null);
  assert.equal(spec.decoder, "com.nikon.raw-image|8");
  assert.equal(spec.wbText, "拍摄值");
  assert.equal(spec.style, "无");
  const sharpen = spec.knobs.find((k) => k.key === "sharpen");
  assert.equal(sharpen.supported, true);
  // 初值 100（满）——显式关闭语义必须存在，不能把"无覆盖"当 0
  assert.equal(sharpen.initial, 100);
  // 镜头校正不支持时，畸变/色差给受限控件；暗角/紫边自研恒可调
  assert.equal(spec.lens.find((l) => l.key === "distortionCorrection").supported, false);
  assert.equal(spec.lens.find((l) => l.key === "vignette").supported, true);
  assert.equal(spec.lens.find((l) => l.key === "defringe").supported, true);
});

test("估算白平衡显示估算值", () => {
  const spec = buildDevelopSpec(developInfo({ wbBasis: "estimated" }), null);
  assert.equal(spec.wbText, "估算值");
});

test("用户覆盖优先于本片初值", () => {
  const doc = {
    raw_develop: {
      overrides: { colorDenoise: 0 },
      lens: { vignette: 35 },
    },
  };
  const spec = buildDevelopSpec(developInfo(), doc);
  assert.equal(spec.knobs.find((k) => k.key === "colorDenoise").initial, 0);
  assert.equal(spec.lens.find((l) => l.key === "vignette").initial, 35);
});

test("受限项给稳定说明，可调项无说明", () => {
  const info = developInfo({ colorDenoiseSupported: false, lensCorrectionSupported: false });
  assert.ok(limitationText("colorDenoise", info));
  assert.ok(limitationText("distortionCorrection", info));
  assert.equal(limitationText("sharpen", info), null);
  assert.equal(limitationText("vignette", info), null);
  assert.equal(lensSupported("defringe", info), true);
  // 横向色差：即使 lensCorrectionSupported=true 也不自动套用（无可靠分通道数据）
  const withLens = developInfo({ lensCorrectionSupported: true });
  assert.equal(lensSupported("lateralCa", withLens), false);
  assert.ok(limitationText("lateralCa", withLens));
  assert.equal(lensSupported("distortionCorrection", withLens), true);
});

test("请求体：null=继承，显式 0/false=关闭", () => {
  const req = developRequest(
    { colorDenoise: 0, highlightRecovery: false, vignette: 35 },
    42,
  );
  assert.equal(req.colorDenoise, 0, "显式关闭");
  assert.equal(req.highlightRecovery, false, "显式关闭");
  assert.equal(req.vignette, 35);
  assert.equal(req.sharpen, null, "未给 = 继承初值");
  assert.equal(req.activation, 42);
});

test("developValues 与 developRequest 互逆（重开回填）", () => {
  const doc = {
    raw_develop: {
      overrides: { colorDenoise: 0, sharpen: 20 },
      lens: { lateralCa: false, defringe: 0 },
    },
  };
  const values = developValues(doc);
  assert.deepEqual(values, {
    colorDenoise: 0, sharpen: 20, lateralCa: false, defringe: 0,
  });
  const req = developRequest(values);
  assert.equal(req.colorDenoise, 0);
  assert.equal(req.lateralCa, false);
  assert.equal(req.luminanceDenoise, null, "未覆盖项继承初值");
});

test("存档 snake_case 文档重开也回填覆盖值", () => {
  // 真实 Tauri/core 文档是 snake_case：覆盖与镜头项都必须按同一份回显。
  const doc = {
    raw_develop: {
      overrides: { color_denoise: 0, highlight_recovery: false },
      lens: { distortion_correction: true, vignette: 40 },
    },
  };
  const values = developValues(doc);
  assert.deepEqual(values, {
    highlightRecovery: false, colorDenoise: 0, distortionCorrection: true, vignette: 40,
  });
  const spec = buildDevelopSpec(developInfo({ lensCorrectionSupported: true }), doc);
  assert.equal(spec.knobs.find((k) => k.key === "colorDenoise").initial, 0);
  assert.equal(spec.knobs.find((k) => k.key === "highlightRecovery").initial, false);
  assert.equal(spec.lens.find((l) => l.key === "distortionCorrection").initial, true);
  assert.equal(spec.lens.find((l) => l.key === "vignette").initial, 40);
});
