// V3-20 · 参考匹配面板纯逻辑回归。
import assert from "node:assert/strict";
import test from "node:test";
import { anyAvailable, matchRows, selectionOf } from "../../src/develop/match_panel.js";

test("可用项默认勾选，不可用项带原因且禁用", () => {
  const rows = matchRows({
    luminanceAvailable: "available",
    hueAvailable: "noHueDirection",
    saturationAvailable: "noSaturation",
    luminance: { component: { enabled: true, strength_percent: 100 } },
  });
  assert.equal(rows[0].available, true);
  assert.equal(rows[0].checked, true);
  assert.equal(rows[1].available, false);
  assert.equal(rows[1].checked, false);
  assert.match(rows[1].reason, /灰阶/);
  assert.match(rows[2].reason, /噪声/);
  assert.ok(anyAvailable(rows));
});

test("选择表只含可用且勾选的项", () => {
  const rows = matchRows({
    luminanceAvailable: "available",
    hueAvailable: "available",
    saturationAvailable: "noData",
  });
  rows[1].checked = false;
  const selected = selectionOf(rows);
  assert.deepEqual(selected, { luminance: true, hue: false, saturation: false });
});

test("全不可用时禁用采用", () => {
  const rows = matchRows({
    luminanceAvailable: "noTonalRange",
    hueAvailable: "noHueDirection",
    saturationAvailable: "noSaturation",
  });
  assert.equal(anyAvailable(rows), false);
  assert.deepEqual(selectionOf(rows), { luminance: false, hue: false, saturation: false });
});
