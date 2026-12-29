// V4-12/9 · 紧凑色彩状态、显示环境代次与导出目标投影。
import test from "node:test";
import assert from "node:assert/strict";
import {
  chooseDisplayTargetSafe,
  displayEnvironmentSignature,
  editorColorStatus,
  exportColorStatus,
  exportTargetSummary,
  sourceLabel,
} from "../../src/develop/color_status.js";

const snapshot = (over = {}) => ({
  valid: true, displayId: 1, width: 1512, height: 982, scaleMilli: 2000,
  potentialHeadroom: 4, currentHeadroom: 2, colorSpace: "Display P3",
  ...over,
});

test("同倍率同 headroom 的屏幕/配置变化仍有不同显示签名", () => {
  const base = snapshot();
  assert.equal(displayEnvironmentSignature(base), displayEnvironmentSignature({ ...base }));
  assert.equal(
    displayEnvironmentSignature(base),
    displayEnvironmentSignature({ ...base, currentHeadroom: 1.15 }),
    "当前 headroom 动态波动不改显示签名",
  );
  assert.notEqual(
    displayEnvironmentSignature(base),
    displayEnvironmentSignature({ ...base, displayId: 2 }),
  );
  assert.notEqual(
    displayEnvironmentSignature(base),
    displayEnvironmentSignature({ ...base, colorSpace: "sRGB IEC61966-2.1" }),
  );
  assert.notEqual(
    displayEnvironmentSignature(base),
    displayEnvironmentSignature({ ...base, width: 1728, height: 1117 }),
  );
  assert.notEqual(
    displayEnvironmentSignature(base),
    displayEnvironmentSignature({ ...base, potentialHeadroom: 16 }),
  );
  assert.equal(displayEnvironmentSignature(null), "unknown");
  assert.equal(displayEnvironmentSignature({ valid: false }), "unknown");
});

test("显示能力未知或 P3 探测失败时回退 sRGB SDR 并给出原因", () => {
  const p3 = { p3ContextUsable: true, p3RoundTripOk: true };
  assert.deepEqual(chooseDisplayTargetSafe(p3, snapshot()), { target: "display-p3", reason: null });
  assert.equal(chooseDisplayTargetSafe(p3, null).target, "srgb");
  assert.match(chooseDisplayTargetSafe(p3, null).reason, /尚未就绪/);
  assert.equal(chooseDisplayTargetSafe(p3, { valid: false }).target, "srgb");
  assert.match(chooseDisplayTargetSafe(p3, { valid: false }).reason, /显示配置未知/);
  const noContext = chooseDisplayTargetSafe({ p3ContextUsable: false, p3RoundTripOk: true }, snapshot());
  assert.equal(noContext.target, "srgb");
  assert.match(noContext.reason, /不支持 Display P3/);
  const badRoundTrip = chooseDisplayTargetSafe({ p3ContextUsable: true, p3RoundTripOk: false }, snapshot());
  assert.equal(badRoundTrip.target, "srgb");
  assert.match(badRoundTrip.reason, /往返不可靠/);
});

test("来源标签区分 RAW、JPEG 与普通图像", () => {
  assert.equal(sourceLabel({ sourceKind: "raw", container: "NEF" }), "RAW 显影");
  assert.equal(sourceLabel({ sourceKind: "ordinary", container: "JPEG" }), "JPEG");
  assert.equal(sourceLabel({ sourceKind: "ordinary", fileName: "a.JPG" }), "JPEG");
  assert.equal(sourceLabel({ sourceKind: "ordinary", container: "PNG" }), "PNG");
  assert.equal(sourceLabel({ sourceKind: "ordinary" }), "图像");
});

test("修图紧凑状态覆盖 SDR、HDR 原生、HDR 模拟与更新中", () => {
  const base = {
    sourceKind: "raw", container: "NEF", hdrDoc: false,
    displayTarget: "display-p3", displayGeneration: 3, displaySnapshot: snapshot(),
    hasFrame: true, frameColorSpace: "display-p3", nativePhoto: true,
  };
  const p3 = editorColorStatus(base);
  assert.equal(p3.text, "RAW 显影 · Display P3 SDR");
  assert.equal(p3.presentation, "Display P3 SDR");
  const by = Object.fromEntries(p3.rows.map((r) => [r.label, r.value]));
  assert.equal(by["当前来源"], "RAW 显影");
  assert.equal(by["实际呈现"], "Display P3 SDR");
  assert.match(by["显示配置"], /1512×982 · 2\.00× · Display P3/);
  assert.match(by["呈现回执"], /帧 display-p3 · 代次 3 · 原生照片层/);

  const jpeg = editorColorStatus({
    ...base, sourceKind: "ordinary", container: "JPEG", displayTarget: "srgb",
    fallbackReason: "当前画布不支持 Display P3，已回退 sRGB SDR",
  });
  assert.equal(jpeg.text, "JPEG · sRGB SDR");
  assert.ok(jpeg.rows.some((r) => r.label === "受限原因" && /回退 sRGB SDR/.test(r.value)));

  const simulated = editorColorStatus({
    sourceKind: "ordinary", container: "HEIC", hdrDoc: true, hdrSelected: "hdr",
    hdrView: "hdr.simulated", hdrHeadroom: 1, displayTarget: "display-p3",
    displayGeneration: 4, displaySnapshot: snapshot(), hasFrame: true,
  });
  assert.equal(simulated.text, "HDR 输入 · SDR 模拟");

  const nativeInput = {
    sourceKind: "ordinary", container: "HEIC", hdrDoc: true, hdrSelected: "hdr",
    hdrView: "hdr", nativeEdrActive: true, hdrHeadroom: 4.2,
    displayTarget: "display-p3", displayGeneration: 4, displaySnapshot: snapshot(), hasFrame: true,
  };
  const native = editorColorStatus(nativeInput);
  assert.equal(native.text, "HDR 输入 · 原生 EDR");
  assert.match(native.presentation, /headroom 4\.20×/);

  const hdrSdrView = editorColorStatus({
    ...nativeInput, hdrSelected: "sdr", nativeEdrActive: false,
  });
  assert.equal(hdrSdrView.text, "HDR 输入 · Display P3 SDR");

  const updating = editorColorStatus({ ...base, updating: true, hasFrame: true });
  assert.equal(updating.text, "RAW 显影 · Display P3 SDR · 更新中");
  const preparing = editorColorStatus({ ...base, hasFrame: false, updating: false });
  assert.equal(preparing.text, "RAW 显影 · Display P3 SDR · 准备中");
});

test("导出状态分开显示正在看的画面、实际呈现与计划文件目标", () => {
  const tiff = exportColorStatus({
    format: "tiff", color: "displayP3", depth: "sixteen", background: "linearWhite",
    dimensions: [4000, 3000], previewReady: true, previewActual: true,
    region: [1000, 800, 320, 240], displayTarget: "srgb", displayGeneration: 5,
  });
  assert.match(tiff.viewing, /正在看的画面：100% 局部 320×240 @ \(1000, 800\)/);
  assert.match(tiff.viewing, /Display P3 成片 · 屏幕按 sRGB 观看/);
  assert.match(tiff.presentation, /实际呈现：sRGB SDR（Display P3 成片按 sRGB 屏幕观看）/);
  assert.equal(
    tiff.target,
    "计划文件目标：TIFF · Display P3 · SDR · 16 位 · 白底 · 4000 × 3000",
  );
  assert.equal(
    exportTargetSummary({ format: "tiff", color: "displayP3", depth: "sixteen", background: "linearWhite", dimensions: [4000, 3000] }),
    "TIFF · Display P3 · SDR · 16 位 · 白底 · 4000 × 3000",
  );

  const hdrNative = exportColorStatus({
    format: "heif10", dimensions: [4000, 3000], previewReady: true, hdrDoc: true,
    nativeEdrAccepted: true, hdrHeadroom: 3.5, hdrAvailable: true,
    displayTarget: "display-p3", displayGeneration: 5,
  });
  assert.match(hdrNative.viewing, /HDR 成片 · 原生 EDR/);
  assert.match(hdrNative.presentation, /实际呈现：原生 EDR（headroom 3\.50×）/);
  assert.equal(hdrNative.target, "计划文件目标：HEIF · BT.2020 · PQ · 10 位 · 4000 × 3000");

  const hdrSim = exportColorStatus({
    format: "heif10", dimensions: [4000, 3000], previewReady: true, hdrDoc: true,
    nativeEdrAccepted: false, hdrAvailable: true, displayTarget: "srgb", displayGeneration: 5,
  });
  assert.match(hdrSim.viewing, /HDR 成片 · SDR 模拟/);
  assert.match(hdrSim.presentation, /实际呈现：SDR 模拟/);

  const hdrUnavailable = exportColorStatus({
    format: "heif10", dimensions: [4000, 3000], previewReady: false, hdrDoc: true,
    hdrAvailable: false, capabilityReason: "此主机无法编码该格式", displayTarget: "srgb", displayGeneration: 5,
  });
  assert.match(hdrUnavailable.presentation, /SDR 模拟（此主机无法编码该格式）/);
  assert.equal(hdrUnavailable.target, "计划文件目标：HEIF · BT.2020 · PQ · 10 位 · 4000 × 3000", "编码受限不改写 HDR 计划目标");

  const updating = exportColorStatus({
    format: "png", color: "srgb", depth: "eight", dimensions: [100, 80],
    previewReady: true, updating: true, displayTarget: "srgb", displayGeneration: 6,
    displayFallbackReason: "屏幕显示配置未知，已回退 sRGB SDR",
  });
  assert.match(updating.presentation, /更新中/);
  assert.ok(updating.rows.some((r) => /回退 sRGB SDR/.test(r.value)));
});

test("原生叠加受限时标注 SDR 检查，关闭后恢复所选呈现", () => {
  const editor = editorColorStatus({
    sourceKind: "ordinary", container: "HEIC", hdrDoc: true, hdrSelected: "hdr",
    hdrView: "hdr.simulated", nativeEdrActive: false, checkView: true,
    hdrHeadroom: 1, displayTarget: "display-p3", displayGeneration: 7,
    displaySnapshot: snapshot(), hasFrame: true,
    hdrCapabilityReason: "原生 EDR 不可叠加警示，已切到 SDR 检查视图",
  });
  assert.equal(editor.text, "HDR 输入 · SDR 检查");
  assert.equal(editor.presentation, "SDR 检查");
  assert.ok(editor.rows.some((r) => r.label === "HDR 呈现说明" && /SDR 检查视图/.test(r.value)));
  const restored = editorColorStatus({
    sourceKind: "ordinary", container: "HEIC", hdrDoc: true, hdrSelected: "hdr",
    hdrView: "hdr", nativeEdrActive: true, hdrHeadroom: 3.2,
    displayTarget: "display-p3", displayGeneration: 8,
    displaySnapshot: snapshot(), hasFrame: true,
  });
  assert.equal(restored.text, "HDR 输入 · 原生 EDR");

  const check = exportColorStatus({
    format: "heif10", dimensions: [4000, 3000], previewReady: true, hdrDoc: true,
    nativeEdrAccepted: false, hdrHeadroom: null, hdrAvailable: true,
    checkView: true, displayTarget: "display-p3", displayGeneration: 8,
  });
  assert.match(check.viewing, /HDR 成片 · SDR 检查/);
  assert.match(check.presentation, /实际呈现：SDR 检查（原生 EDR 不可叠加警示）/);
  assert.ok(check.rows.some((r) => r.label === "实际呈现" && /SDR 检查/.test(r.value)));
  const exportRestored = exportColorStatus({
    format: "heif10", dimensions: [4000, 3000], previewReady: true, hdrDoc: true,
    nativeEdrAccepted: true, hdrHeadroom: 4, hdrAvailable: true,
    checkView: false, displayTarget: "display-p3", displayGeneration: 9,
  });
  assert.match(exportRestored.viewing, /HDR 成片 · 原生 EDR/);
  assert.match(exportRestored.presentation, /原生 EDR（headroom 4\.00×）/);
});
