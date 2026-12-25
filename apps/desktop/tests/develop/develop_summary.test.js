// V4-12/3 · 逐片显影摘要与文件详情投影。
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  developDetailRows,
  developSummary,
  lensBasisLabel,
  normalizeLensBasis,
} from "../../src/develop/develop_summary.js";

function info(overrides = {}) {
  return {
    decoder: "com.nikon.raw-image|8",
    wbBasis: "estimated",
    neutralTemperatureK: 7121,
    highlightRecoverySupported: true,
    luminanceDenoiseSupported: true,
    colorDenoiseSupported: true,
    sharpenSupported: true,
    lensCorrectionSupported: true,
    lensCorrectionBasis: "unknown",
    lateralCaSupported: false,
    highlightRecoveryDefault: false,
    luminanceDenoiseDefault: 0,
    colorDenoiseDefault: 50,
    sharpenDefault: 100,
    camera: "NIKON CORPORATION NIKON Z fc",
    lensModel: "NIKKOR Z 50mm f/1.8 S",
    shooting: { exposureSeconds: 0.004, fNumber: 2.8, iso: 400, focalLengthMm: 50 },
    ...overrides,
  };
}

test("普通图没有显影摘要与文件详情", () => {
  assert.equal(developSummary(null, null), null);
  assert.deepEqual(developDetailRows(null, null), []);
});

test("白平衡依据与本片初值/手动覆盖进入摘要", () => {
  const spec = developSummary(info({ wbBasis: "as_shot", neutralTemperatureK: 5000 }), {
    raw_develop: { overrides: { colorDenoise: 0, highlightRecovery: true }, lens: { vignette: 35 } },
  });
  assert.equal(spec.wb.label, "拍摄值");
  assert.equal(spec.wb.temperatureK, 5000);
  assert.equal(spec.wb.entry, "前往光色");
  assert.equal(spec.style, "无");
  assert.equal(spec.base.find((i) => i.key === "colorDenoise").initial, 0, "覆盖优先于初值");
  assert.equal(spec.base.find((i) => i.key === "highlightRecovery").initial, true);
  assert.equal(spec.base.find((i) => i.key === "sharpen").initial, 100, "未覆盖保留本片初值");
  assert.equal(spec.lens.find((i) => i.key === "vignette").initial, 35);
  assert.match(spec.baseSummary, /本片基础：高光恢复开 · 亮度降噪 0 · 彩色降噪 0 · 基础锐化 100/);
});

test("能力位为 false 给出已知限制并禁用对应控件", () => {
  const spec = developSummary(info({
    colorDenoiseSupported: false,
    sharpenSupported: false,
    lensCorrectionSupported: false,
  }), null);
  const color = spec.base.find((i) => i.key === "colorDenoise");
  assert.equal(color.supported, false);
  assert.match(color.limit, /彩色降噪/);
  const sharpen = spec.base.find((i) => i.key === "sharpen");
  assert.equal(sharpen.supported, false);
  const distortion = spec.lens.find((i) => i.key === "distortionCorrection");
  assert.equal(distortion.supported, false);
  assert.match(distortion.limit, /未提供镜头校正/);
  assert.ok(spec.limits.some((line) => /彩色降噪/.test(line)));
  assert.ok(spec.limits.some((line) => /色差/.test(line)));
});

test("镜头校正依据按契约区分独立、联动、已处理、缺依据与未知", () => {
  assert.equal(lensBasisLabel("independent"), "独立校正");
  assert.equal(lensBasisLabel("systemLinked"), "系统联动校正");
  assert.equal(lensBasisLabel("alreadyApplied"), "已处理（不重复施加）");
  assert.equal(lensBasisLabel("missingData"), "缺少校正依据");
  assert.equal(lensBasisLabel("unknown"), "未知（证据不足）");
  assert.equal(normalizeLensBasis(null), "unknown");
  assert.equal(normalizeLensBasis("weird"), "unknown");

  const independent = developSummary(info({ lensCorrectionBasis: "independent" }), null);
  const ind = independent.lens.find((i) => i.key === "distortionCorrection");
  assert.equal(ind.supported, true);
  assert.equal(ind.note, "可独立应用的镜头校正");

  const linked = developSummary(info({ lensCorrectionBasis: "systemLinked" }), null);
  assert.match(linked.lens.find((i) => i.key === "distortionCorrection").note, /联动/);

  const applied = developSummary(info({ lensCorrectionBasis: "alreadyApplied" }), null);
  const app = applied.lens.find((i) => i.key === "distortionCorrection");
  assert.equal(app.supported, false);
  assert.match(app.limit, /已处理/);

  const missing = developSummary(info({ lensCorrectionBasis: "missingData" }), null);
  const mis = missing.lens.find((i) => i.key === "distortionCorrection");
  assert.equal(mis.supported, false);
  assert.match(mis.limit, /缺少可靠/);

  const unknown = developSummary(info({ lensCorrectionBasis: "unknown" }), null);
  const unk = unknown.lens.find((i) => i.key === "distortionCorrection");
  assert.equal(unk.supported, true, "未知依据只按能力位开放开关");
  assert.match(unk.note, /未知/);
  assert.equal(unknown.lensBasis.code, "unknown");
});

test("横向色差在缺独立算子时给限制，暗角与去紫边为独立算子", () => {
  const spec = developSummary(info(), null);
  const ca = spec.lens.find((i) => i.key === "lateralCa");
  assert.equal(ca.supported, false);
  assert.match(ca.limit, /分通道/);
  assert.equal(spec.lateralCa.supported, false);
  assert.equal(spec.lens.find((i) => i.key === "vignette").supported, true);
  assert.equal(spec.lens.find((i) => i.key === "vignette").note, "LumiCraft 独立算子");
  assert.equal(spec.lens.find((i) => i.key === "defringe").supported, true);
  const contract = developSummary(info({ lateralCaSupported: true }), null);
  assert.equal(contract.lens.find((i) => i.key === "lateralCa").supported, true);
  assert.equal(contract.lateralCa.limit, null);
});

test("额外细节与基础显影分开汇总", () => {
  const none = developSummary(info(), { global: {} });
  assert.equal(none.extra.items.length, 0);
  assert.match(none.extra.summary, /未启用/);
  const withExtra = developSummary(info(), {
    global: { "detail.sharpen": 0.3, "detail.denoise": -0.2, "other": 1 },
  });
  assert.deepEqual(withExtra.extra.items.map((i) => i.key), ["detail.sharpen", "detail.denoise"]);
  assert.match(withExtra.extra.summary, /额外锐化 0\.3 · 额外降噪 -0\.2/);
});

test("文件与色彩详情包含解码器、镜头、拍摄数据与已知限制", () => {
  const rows = developDetailRows(info(), null);
  const by = Object.fromEntries(rows.map((r) => [r.label, r.value]));
  assert.equal(by["显影来源（解码器）"], "com.nikon.raw-image|8");
  assert.equal(by["白平衡依据"], "估算值 · 7121K");
  assert.equal(by["拍摄设备"], "NIKON CORPORATION NIKON Z fc");
  assert.equal(by["镜头型号"], "NIKKOR Z 50mm f/1.8 S");
  assert.equal(by["拍摄数据"], "1/250 s · f/2.8 · ISO 400 · 50 mm");
  assert.equal(by["镜头校正依据"], "未知（证据不足）");
  assert.match(by["已知限制"], /色差/);
});

test("缺失拍摄字段标未知而不猜测", () => {
  const rows = developDetailRows(info({
    camera: null, lensModel: null, shooting: { exposureSeconds: null, iso: null },
  }), null);
  const by = Object.fromEntries(rows.map((r) => [r.label, r.value]));
  assert.equal(by["拍摄设备"], "未知");
  assert.equal(by["镜头型号"], "未知");
  assert.equal(by["拍摄数据"], "未知");
});

test("存档 snake_case 文档的显影覆盖也进入摘要", () => {
  const spec = developSummary(info(), {
    raw_develop: {
      overrides: { color_denoise: 0, highlight_recovery: true },
      lens: { vignette: 35, distortion_correction: true },
    },
  });
  assert.equal(spec.base.find((i) => i.key === "colorDenoise").initial, 0);
  assert.equal(spec.base.find((i) => i.key === "highlightRecovery").initial, true);
  assert.equal(spec.lens.find((i) => i.key === "vignette").initial, 35);
  assert.equal(spec.lens.find((i) => i.key === "distortionCorrection").initial, true);
});
