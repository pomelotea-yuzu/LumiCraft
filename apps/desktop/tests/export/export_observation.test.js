// V4-12/8 · 导出预览观察点交接、按行记忆、目标映射与定位框几何。
import test from "node:test";
import assert from "node:assert/strict";
import {
  clampUnit,
  createExportObservationMemory,
  entryFromMeta,
  framePercent,
  moveRegionBy,
  normalizeHandoff,
  normalizedCenter,
  previewObservationMeta,
  reconcileEntryGeometry,
  regionForCoords,
  regionForTarget,
} from "../../src/export/export_observation.js";

test("修图交接只接受已结算裁后锚点，草稿与越界拒绝", () => {
  const handoff = normalizeHandoff({
    photoId: "p1", bindingSha256: "sha", variantId: "v1", revision: 5,
    compositionId: "c1", crop: [4000, 3000], anchor: [1000, 750],
  });
  assert.deepEqual(handoff.target, [0.25, 0.25]);
  assert.deepEqual(handoff.cropDimensions, [4000, 3000]);
  assert.equal(normalizeHandoff({ ...handoff, crop: [4000, 3000], anchor: [100, 100], draftOpen: true }), null);
  assert.equal(normalizeHandoff({ crop: [0, 100], anchor: [1, 1] }), null);
  assert.equal(normalizeHandoff({ crop: [100, 100], anchor: [101, 50] }), null);
  assert.equal(normalizeHandoff({ crop: [100, 100], anchor: [50, NaN] }), null);
});

test("观察点按输出尺寸映射并只夹紧区域边界", () => {
  assert.deepEqual(regionForTarget([0.25, 0.5], [200, 100], [40, 30]), [30, 35, 40, 30]);
  assert.deepEqual(regionForTarget([0.25, 0.5], [100, 50], [40, 30]), [5, 10, 40, 30]);
  assert.deepEqual(regionForTarget([0.99, 0.99], [100, 50], [40, 30]), [60, 20, 40, 30]);
  assert.deepEqual(regionForTarget([0.5, 0.5], [20, 10], [40, 30]), [0, 0, 20, 10]);
  assert.deepEqual(regionForTarget([0.5, 0.5], [4000, 3000], [2500, 1800]), [1400, 900, 1200, 1200]);
});

test("显式坐标与旧路径按视口和输出边界夹紧", () => {
  assert.deepEqual(regionForCoords(180, 80, [40, 30], [200, 100]), [160, 70, 40, 30]);
  assert.deepEqual(regionForCoords(0, 0, [320, 240], null), [0, 0, 320, 240]);
  assert.deepEqual(regionForCoords(-5, -9, [40, 30], [100, 50]), [0, 0, 40, 30]);
  assert.deepEqual(regionForCoords(0, 0, [40, 30], [20, 10]), [0, 0, 20, 10]);
});

test("目标中心、键盘移动与定位框百分比", () => {
  assert.deepEqual(normalizedCenter([30, 35, 40, 30], [200, 100]), [0.25, 0.5]);
  assert.deepEqual(normalizedCenter([60, 20, 40, 30], [100, 50]), [0.8, 0.7]);
  assert.deepEqual(normalizedCenter([0, 0, 10, 10], [0, 0]), [0.5, 0.5]);
  const moved = moveRegionBy([30, 35, 40, 30], 1, -1, [200, 100]);
  assert.deepEqual(moved, [31, 34, 40, 30]);
  assert.deepEqual(moveRegionBy([160, 70, 40, 30], 99, 99, [200, 100]), [160, 70, 40, 30]);
  assert.deepEqual(framePercent([30, 35, 40, 30], [200, 100]), {
    left: 15, top: 35, width: 20, height: 30,
  });
  assert.equal(framePercent([0, 0, 10, 10], [0, 100]), null);
  assert.equal(clampUnit(2), 1);
  assert.equal(clampUnit(-1), 0);
  assert.equal(clampUnit("x"), 0.5);
});

test("行修订推进后按绑定与几何身份判断能否承接", () => {
  const meta = previewObservationMeta({
    rowKey: "p1", bindingSha256: "sha-a", compositionId: "c1",
    cropDimensions: [1200, 800], dimensions: [600, 400],
  }, "p1");
  assert.deepEqual(meta.cropDimensions, [1200, 800]);
  assert.deepEqual(meta.dimensions, [600, 400]);
  const entry = entryFromMeta(meta, "p1", [0.25, 0.5]);
  assert.equal(reconcileEntryGeometry(entry, meta).compatible, true);
  assert.equal(reconcileEntryGeometry(entry, { ...meta, bindingSha256: "sha-b" }).reason, "binding");
  assert.equal(reconcileEntryGeometry(entry, { ...meta, compositionId: "c2" }).reason, "geometry");
  assert.equal(
    reconcileEntryGeometry(entry, { ...meta, compositionId: "c1", cropDimensions: [1000, 800] }).reason,
    "geometry",
  );
  // 旧回执缺新字段：不误判不兼容。
  const legacy = previewObservationMeta({ rowKey: "p1", bindingSha256: "sha-a", dimensions: [100, 80] }, "p1");
  assert.equal(reconcileEntryGeometry(entry, legacy).compatible, true);
});

test("会话内按行记忆 A→B→A 恢复且条目有界", () => {
  const memory = createExportObservationMemory(3);
  const meta = previewObservationMeta({
    bindingSha256: "sha", compositionId: "c", cropDimensions: [100, 100], dimensions: [100, 100],
  }, "A");
  memory.put(entryFromMeta(meta, "A", [0.2, 0.3]));
  memory.put(entryFromMeta(meta, "B", [0.7, 0.8]));
  assert.deepEqual(memory.get("A").target, [0.2, 0.3]);
  memory.put(entryFromMeta(meta, "C", [0.5, 0.5]));
  memory.put(entryFromMeta(meta, "D", [0.4, 0.4]));
  assert.equal(memory.size, 3);
  assert.equal(memory.get("B"), null, "最久未用行先被淘汰");
  assert.deepEqual(memory.get("A").target, [0.2, 0.3]);
  assert.deepEqual(memory.get("C").target, [0.5, 0.5]);
  memory.clear();
  assert.equal(memory.size, 0);
});
