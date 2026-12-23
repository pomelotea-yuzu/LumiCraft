// V3-20 · 创意风格纯数据模型回归。
import assert from "node:assert/strict";
import test from "node:test";
import {
  DEFAULT_COLOR_ORDER,
  adoptMatch,
  clampStrength,
  isSegmentEmpty,
  isValidOrder,
  moveColorStep,
  resetComponent,
  segmentFromConfirmed,
  setComponent,
} from "../../src/develop/creative_style_model.js";

test("默认顺序是合法全排列，可上移下移且不越界", () => {
  assert.ok(isValidOrder(DEFAULT_COLOR_ORDER));
  const moved = moveColorStep(DEFAULT_COLOR_ORDER, "style.color.gradient", -1);
  assert.equal(moved[1], "style.color.gradient");
  assert.equal(moved[2], "style.color.match");
  assert.deepEqual(moveColorStep(DEFAULT_COLOR_ORDER, DEFAULT_COLOR_ORDER[0], -1), DEFAULT_COLOR_ORDER);
  assert.deepEqual(moveColorStep(DEFAULT_COLOR_ORDER, DEFAULT_COLOR_ORDER.at(-1), 1), DEFAULT_COLOR_ORDER);
  assert.ok(!isValidOrder(["a", "a"]));
  assert.ok(!isValidOrder(DEFAULT_COLOR_ORDER.slice(0, 3)));
});

test("已确认段回填只保留认识字段并夹紧强度", () => {
  const seg = segmentFromConfirmed({
    color_order: DEFAULT_COLOR_ORDER,
    color: { gradient: { component: { enabled: true, strength_percent: 500 }, stops: [[0, [0, 0, 0]], [1000, [255, 255, 255]]] } },
    effects: { fade: { component: { enabled: true, strength_percent: -3 } }, bogus: {} },
  });
  assert.equal(seg.color.gradient.component.strength_percent, 100);
  assert.equal(seg.effects.fade.component.strength_percent, 0);
  assert.equal(seg.effects.bogus, undefined);
  assert.deepEqual(seg.color.gradient.stops, [[0, [0, 0, 0]], [1000, [255, 255, 255]]]);
});

test("开关与强度修改互不覆盖，复位只关该项", () => {
  let seg = segmentFromConfirmed(null);
  seg = setComponent(seg, "color", "duotone", { enabled: true, strength_percent: 60 });
  assert.equal(seg.color.duotone.component.enabled, true);
  seg = setComponent(seg, "color", "duotone", { strength_percent: 30 });
  assert.equal(seg.color.duotone.component.enabled, true);
  assert.equal(seg.color.duotone.component.strength_percent, 30);
  seg = resetComponent(seg, "color", "duotone", 50);
  assert.equal(seg.color.duotone.component.enabled, false);
  assert.equal(seg.color.duotone.component.strength_percent, 50);
});

test("采用匹配只替换勾选分项，未选项与其他手调原样保留", () => {
  const base = segmentFromConfirmed({
    color_order: DEFAULT_COLOR_ORDER,
    color: {
      reference_match: {
        interpretation: 1,
        luminance: { component: { enabled: true, strength_percent: 40 } },
        hue: { component: { enabled: true, strength_percent: 70 } },
        saturation: null,
        protect_neutral: true,
        protect_skin_range_id: "skin-1",
      },
    },
  });
  const analysis = {
    interpretation: 2,
    luminance: { component: { enabled: true, strength_percent: 100 } },
    hue: { component: { enabled: true, strength_percent: 100 } },
    saturation: { component: { enabled: true, strength_percent: 100 } },
  };
  const out = adoptMatch(base, analysis, { luminance: true, hue: false, saturation: true });
  const match = out.color.reference_match;
  assert.equal(match.interpretation, 2);
  assert.equal(match.luminance.component.strength_percent, 100);
  assert.equal(match.hue.component.strength_percent, 70, "未勾选的色调保持原值");
  assert.equal(match.saturation.component.strength_percent, 100);
  assert.equal(match.protect_neutral, true);
  assert.equal(match.protect_skin_range_id, "skin-1");
});

test("空段判定用于 clear 回落", () => {
  assert.ok(isSegmentEmpty(segmentFromConfirmed(null)));
  const seg = setComponent(segmentFromConfirmed(null), "effects", "vignette", { enabled: true, strength_percent: 20 });
  assert.ok(!isSegmentEmpty(seg));
});

test("强度与刻度夹紧", () => {
  assert.equal(clampStrength(200), 100);
  assert.equal(clampStrength(-1), 0);
  assert.equal(clampStrength("abc", 25), 25);
});
