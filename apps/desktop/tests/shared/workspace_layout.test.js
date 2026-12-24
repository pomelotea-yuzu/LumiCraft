// V4-08/1.3：栏宽按窗口留出可操作画布，窗口放宽后回到首选尺寸。
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  MIN_CANVAS_WIDTH,
  clampHistoryWidth,
  clampPanelWidth,
  effectiveHistoryWidth,
  effectivePanelWidth,
  maxPanelWidth,
} from "../../src/shared/workspace_layout.js";

test("首选宽度在窄窗被夹到留出画布，放宽后恢复首选", () => {
  assert.equal(effectivePanelWidth(360, 1440, 250, true), 360);
  const narrow = effectivePanelWidth(360, 900, 250, true);
  assert.equal(narrow, 900 - 250 - MIN_CANVAS_WIDTH);
  assert.equal(effectivePanelWidth(360, 1440, 250, true), 360, "窗口放宽后回到首选宽度");
  // 历史区关闭时不占画布预算
  assert.equal(maxPanelWidth(760, 250, false), 760 - MIN_CANVAS_WIDTH);
  assert.equal(effectivePanelWidth(0, 900, 250, true), 0, "0 表示沿用 CSS 默认宽度");
});

test("历史区宽度同样受限，拖柄夹取落在合法范围", () => {
  const wide = effectiveHistoryWidth(300, 1600, 360, false);
  assert.equal(wide, 300);
  const narrow = effectiveHistoryWidth(300, 900, 360, false);
  assert.equal(narrow, 900 - 360 - MIN_CANVAS_WIDTH);
  assert.equal(effectiveHistoryWidth(300, 760, 360, false), 180, "最小不低于 180");
  assert.equal(clampPanelWidth(9999, 900, 250, true), 900 - 250 - MIN_CANVAS_WIDTH);
  assert.equal(clampPanelWidth(9999, 1600, 250, false), 520, "最大不超过 520");
  assert.equal(clampPanelWidth(10, 1200, 250, false), 240);
  assert.equal(clampHistoryWidth(9999, 900, 360, false), 900 - 360 - MIN_CANVAS_WIDTH);
  assert.equal(clampHistoryWidth(9999, 1600, 360, false), 420, "最大不超过 420");
  assert.equal(clampHistoryWidth(10, 1200, 360, false), 180);
});
