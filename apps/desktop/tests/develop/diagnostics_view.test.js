// V4-12/10–11 · 诊断包解码、接纳、独立开关叠层与标签投影。
import test from "node:test";
import assert from "node:assert/strict";
import {
  DIAGNOSTIC_COLORS,
  acceptExportDiagnostics,
  acceptWorkDiagnostics,
  decodeDiagnosticsPacket,
  formatTargetSample,
  formatTargetStats,
  formatWorkSample,
  formatWorkStats,
  legendItems,
  maskBits,
  overlayPixels,
  pixelCategory,
  selectionKey,
} from "../../src/shared/diagnostics_view.js";

function packet(meta, mask) {
  const metaBytes = new TextEncoder().encode(JSON.stringify(meta));
  const out = new Uint8Array(4 + metaBytes.length + mask.length);
  new DataView(out.buffer).setUint32(0, metaBytes.length, true);
  out.set(metaBytes, 4);
  out.set(mask, 4 + metaBytes.length);
  return out;
}

test("解码诊断包并取回 nibble 警示位", () => {
  const decoded = decodeDiagnosticsPacket(packet({ seq: 3, stats: { width: 4, height: 1 } }, [0x46, 0x00]));
  assert.equal(decoded.meta.seq, 3);
  // 低 nibble 偶数 x、高 nibble 奇数 x：x0=6,x1=4,x2=0,x3=0
  assert.equal(maskBits(decoded.mask, 0), 6);
  assert.equal(maskBits(decoded.mask, 1), 4);
  assert.equal(maskBits(decoded.mask, 2), 0);
  assert.equal(decodeDiagnosticsPacket(new Uint8Array(2)), null);
  assert.equal(decodeDiagnosticsPacket(new Uint8Array([255, 255, 255, 255, 1])), null);
});

test("迟到的诊断/叠层按帧身份、版本与显示代次拒收", () => {
  const work = { seq: 5, sourceId: "s1", viewGeneration: 2, editGeneration: 9, displayGeneration: 4 };
  const meta = { seq: 5, sourceId: "s1", viewGeneration: 2, editGeneration: 9, displayGeneration: 4 };
  assert.equal(acceptWorkDiagnostics(meta, work), true);
  assert.equal(acceptWorkDiagnostics({ ...meta, seq: 4 }, work), false);
  assert.equal(acceptWorkDiagnostics({ ...meta, sourceId: "other" }, work), false);
  assert.equal(acceptWorkDiagnostics({ ...meta, viewGeneration: 1 }, work), false);
  assert.equal(acceptWorkDiagnostics({ ...meta, editGeneration: 8 }, work), false);
  assert.equal(acceptWorkDiagnostics({ ...meta, displayGeneration: 3 }, work), false);

  const exp = {
    tag: "t1", photoId: "p1", revision: 7, view: "region",
    region: [10, 20, 30, 40], clip: false, displayGeneration: 2,
  };
  const em = {
    tag: "t1", photoId: "p1", revision: 7, view: "region",
    region: [10, 20, 30, 40], clip: false, displayGeneration: 2,
  };
  assert.equal(acceptExportDiagnostics(em, exp), true);
  assert.equal(acceptExportDiagnostics({ ...em, tag: "t0" }, exp), false);
  assert.equal(acceptExportDiagnostics({ ...em, photoId: "p2" }, exp), false);
  assert.equal(acceptExportDiagnostics({ ...em, revision: 6 }, exp), false);
  assert.equal(acceptExportDiagnostics({ ...em, view: "fit" }, exp), false);
  assert.equal(acceptExportDiagnostics({ ...em, region: [10, 20, 30, 41] }, exp), false);
  assert.equal(acceptExportDiagnostics({ ...em, displayGeneration: 1 }, exp), false);
});

test("曝光与色域开关独立，重叠区单独辨认", () => {
  // mask nibble: x0=highlight(1), x1=shadow(2), x2=gamut(4), x3=overlap(5)
  const mask = new Uint8Array([0x21, 0x54]);
  assert.equal(pixelCategory(1, { exposure: true, gamut: false }), "highlight");
  assert.equal(pixelCategory(5, { exposure: true, gamut: false }), "highlight", "仅曝光开关时重叠区归高光");
  assert.equal(pixelCategory(5, { exposure: false, gamut: true }), "gamut", "仅色域开关时重叠区归色域");
  assert.equal(pixelCategory(5, { exposure: true, gamut: true }), "overlap");
  assert.equal(pixelCategory(2, { exposure: true, gamut: true }), "shadow");

  const both = overlayPixels(mask, 4, 1, { exposure: true, gamut: true });
  assert.deepEqual([...both.slice(0, 4)], [255, 82, 82, 148]);
  assert.deepEqual([...both.slice(4, 8)], [64, 156, 255, 148]);
  assert.deepEqual([...both.slice(8, 12)], [255, 196, 64, 148]);
  assert.deepEqual([...both.slice(12, 16)], [190, 92, 255, 168]);

  const exposureOnly = overlayPixels(mask, 4, 1, { exposure: true, gamut: false });
  assert.deepEqual([...exposureOnly.slice(8, 12)], [0, 0, 0, 0], "关闭色域后色域单独像素不着色");
  assert.deepEqual([...exposureOnly.slice(12, 16)], [255, 82, 82, 148]);
  const gamutOnly = overlayPixels(mask, 4, 1, { exposure: false, gamut: true });
  assert.deepEqual([...gamutOnly.slice(0, 4)], [0, 0, 0, 0], "关闭曝光后高光不着色");
  assert.deepEqual([...gamutOnly.slice(12, 16)], [255, 196, 64, 148]);
  assert.equal(selectionKey({ exposure: true, gamut: false }), "10");
});

test("图例只列当前开关对应的高光、暗部、色域及双开关时的重叠区", () => {
  assert.deepEqual(legendItems({ exposure: true, gamut: false }).map((i) => i.kind), ["highlight", "shadow"]);
  assert.deepEqual(legendItems({ exposure: false, gamut: true }).map((i) => i.kind), ["gamut"]);
  const both = legendItems({ exposure: true, gamut: true });
  assert.deepEqual(both.map((i) => i.kind), ["highlight", "shadow", "gamut", "overlap"]);
  assert.equal(both.find((i) => i.kind === "overlap").color, DIAGNOSTIC_COLORS.overlap);
});

test("工作图与目标统计/取样标签注明依据、色彩含义与覆盖范围", () => {
  const stats = { width: 10, height: 10, valid: 100, highlight: 10, shadow: 5, gamut: 20, overlap: 4, ceiling: 4.926 };
  const work = formatWorkStats(stats, { exposure: true, gamut: true }, "100% 实际区域");
  assert.match(work, /工作图 · 100% 实际区域/);
  assert.match(work, /高光 10\.0%/);
  assert.match(work, /色域 20\.0%/);
  assert.match(work, /重叠 4\.0%/);
  assert.match(work, /上界 4\.926/);

  const target = formatTargetStats(
    {
      width: 12, height: 8, colorSpace: "BT.2020", transfer: "PQ", valid: 96,
      lumaMin: 0, lumaMax: 4.5, lumaMean: 1.2, codeMean: [0.5, 0.4, 0.3],
    },
    stats, { exposure: true, gamut: true }, "100% 局部",
  );
  assert.match(target, /目标 · BT\.2020 PQ/);
  assert.match(target, /码值均值 128 \/ 102 \/ 77/);
  assert.match(target, /映射前.*高光 10\.0%.*色域 20\.0%.*重叠 4\.0%/);
  assert.match(target, /100% 局部/);

  const sample = formatTargetSample({
    x: 4, y: 5, colorSpace: "BT.2020", transfer: "PQ",
    code: [0.6, 0.5, 0.4], linear: [2, 1.5, 1], inRange: true, alpha: 0.5,
  }, "100% 局部");
  assert.match(sample, /目标取样 \(4, 5\)/);
  assert.match(sample, /BT\.2020 PQ/);
  assert.match(sample, /码值 153 \/ 128 \/ 102/);
  assert.match(sample, /线性 2\.000 \/ 1\.500 \/ 1\.000/);
  assert.match(sample, /alpha 50%/);
  assert.match(formatWorkSample([10, 20, 30, 128], { x: 1, y: 2 }, "Display P3"), /工作图取样 · Display P3 码值 10 \/ 20 \/ 30 · alpha 50% · 源\(1, 2\)/);
});
