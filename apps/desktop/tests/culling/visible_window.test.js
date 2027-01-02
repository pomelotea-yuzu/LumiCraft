import test from "node:test";
import assert from "node:assert/strict";
import {
  buildPhotoIndex,
  buildRowWindow,
  buildStripWindow,
  estimateGridCardHeight,
  gridColumns,
  scrollOffsetForIndex,
} from "../../src/culling/visible_window.js";

test("照片索引一次建立，星标与勾选不再逐卡重复扫描", () => {
  const entries = Array.from({ length: 400 }, (_, i) => ({ photoId: `p${i}`, name: `p${i}.png` }));
  const index = buildPhotoIndex({ entries, stars: entries.map((e) => e.photoId), selected: ["p7", "p399"] });
  assert.equal(index.byId.size, 400);
  assert.equal(index.byId.get("p17").name, "p17.png");
  assert.equal(index.starred.size, 400);
  assert.equal(index.selected.has("p399"), true);
  assert.equal(buildPhotoIndex(null).byId.size, 0);
});

test("网格按可见行挂载、上下占位保留全长，实测行高校正偏移", () => {
  const win = buildRowWindow({
    count: 160, columns: 4, scrollTop: 1800, viewportHeight: 600,
    gap: 8, measuredHeights: new Map(), estimateHeight: 200, overscan: 2,
  });
  assert.equal(win.rowCount, 40);
  assert.equal(win.totalHeight, 40 * 200 + 39 * 8);
  assert.ok(win.endIndex - win.startIndex < 160, "只挂载可见行附近的卡片");
  assert.equal(win.topSpacer, win.offsets[win.startRow]);
  assert.ok(win.topSpacer + win.bottomSpacer + (win.endRow - win.startRow) * 200 > 0);
  assert.equal(scrollOffsetForIndex(win, 40), win.offsets[10]);

  const measured = new Map([[0, 260], [1, 260], [2, 260], [3, 260]]);
  const corrected = buildRowWindow({
    count: 160, columns: 4, scrollTop: 0, viewportHeight: 600,
    gap: 8, measuredHeights: measured, estimateHeight: 200,
  });
  assert.equal(corrected.offsets[1], 260 + 8, "实测行高覆盖估算值");
  assert.equal(corrected.totalHeight, 4 * 260 + 36 * 200 + 39 * 8);
});

test("照片带按横向视口挂载并保留全长占位", () => {
  const win = buildStripWindow({
    count: 160, scrollLeft: 2400, viewportWidth: 400, gap: 6,
    measuredWidths: new Map([[0, 118], [1, 150]]), estimateWidth: 118, overscan: 3,
  });
  assert.equal(win.offsets[1], 124);
  assert.equal(win.offsets[2], 124 + 150 + 6);
  assert.ok(win.start >= 15 && win.end < 160, "只挂载横向可见项及预读");
  assert.equal(win.leftSpacer, win.offsets[win.start]);
  assert.ok(win.rightSpacer > 0);
  assert.equal(buildStripWindow({ count: 0, scrollLeft: 0, viewportWidth: 400, gap: 6, measuredWidths: new Map(), estimateWidth: 118 }).totalWidth, 0);
});

test("列数随缩略图大小与窗口宽度变化", () => {
  assert.equal(gridColumns(800, 180), 4);
  assert.equal(gridColumns(800, 240), 3);
  assert.equal(gridColumns(0, 180), 1);
});

test("网格行高估算按列宽与信息栏计算", () => {
  // 800 - 4 内边距 = 796，4 列减 3 个 8px 间隔后每列 193px，4:3 缩略图 144.75，加信息栏 24。
  assert.ok(Math.abs(estimateGridCardHeight(800, 4) - 168.75) < 0.01);
  assert.ok(estimateGridCardHeight(0, 1) > 0);
});
