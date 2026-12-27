// V3-20 · 创意风格纯数据模型回归。
import assert from "node:assert/strict";
import test from "node:test";
import {
  DEFAULT_COLOR_ORDER,
  EFFECT_DEFINITIONS,
  SUGGESTED_STRENGTH,
  adoptMatch,
  clampStrength,
  createComponent,
  initialSegment,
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
        luminance: { spec: { component: { enabled: true, strength_percent: 40 }, range: { mask_id: "" }, protection: 1000 }, points: [] },
        hue: { spec: { component: { enabled: true, strength_percent: 70 }, range: { mask_id: "" }, protection: 1000 }, shadow: {}, mid: {}, high: {} },
        saturation: null,
        protect_neutral: true,
        protect_skin_range_id: "skin-1",
      },
    },
  });
  const spec = () => ({ component: { enabled: true, strength_percent: 100 }, range: { mask_id: "" }, protection: 1000 });
  const analysis = {
    interpretation: 2,
    luminance: { spec: spec(), points: [] },
    hue: { spec: spec(), shadow: {}, mid: {}, high: {} },
    saturation: { spec: spec(), gain: 1000 },
  };
  const out = adoptMatch(base, analysis, { luminance: true, hue: false, saturation: true });
  const match = out.color.reference_match;
  assert.equal(match.interpretation, 2);
  assert.equal(match.luminance.spec.component.strength_percent, 100);
  assert.equal(match.luminance.component, undefined, "分量只能位于 spec 下");
  assert.equal(match.hue.spec.component.strength_percent, 70, "未勾选的色调保持原值");
  assert.equal(match.saturation.spec.component.strength_percent, 100);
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

test("V4-14/7 默认新建为 v2，已确认 v1 段原样保留版本", () => {
  assert.equal(initialSegment().version, 2);
  const v1 = segmentFromConfirmed({ version: 1, color_order: DEFAULT_COLOR_ORDER });
  assert.equal(v1.version, 1);
  const v2 = segmentFromConfirmed({ version: 2, color_order: DEFAULT_COLOR_ORDER });
  assert.equal(v2.version, 2);
});

test("V4-14/2 空白首次开启 13 项均构造完整合法参数", () => {
  assert.equal(EFFECT_DEFINITIONS.length, 13);
  for (const def of EFFECT_DEFINITIONS) {
    const seg = createComponent(segmentFromConfirmed(null), def.group, def.key, true);
    const item = seg[def.group][def.key];
    assert.ok(item, `${def.key} 应实例化完整分项`);
    assert.equal(item.component.enabled, true, `${def.key} 首次开启`);
    assert.equal(item.component.strength_percent, SUGGESTED_STRENGTH, `${def.key} 建议强度 35`);
    const expectRange = ["gradient", "duotone", "selective", "split_tone", "film_tone", "fade"].includes(def.key);
    if (expectRange) assert.deepEqual(item.range, { mask_id: "" }, `${def.key} 默认全图`);
    switch (def.key) {
      case "gradient":
        assert.equal(item.stops.length, 2);
        assert.equal(item.stops[0].position, 0);
        assert.equal(item.stops[1].position, 1000);
        assert.notDeepEqual(item.stops[0].color, item.stops[1].color);
        break;
      case "duotone":
        assert.equal(item.balance, 500);
        assert.ok(item.transition > 0);
        assert.notDeepEqual(item.shadow, item.highlight);
        break;
      case "selective":
        assert.equal(item.hue_center, 0);
        assert.ok(item.width > 0 && item.feather > 0);
        break;
      case "split_tone":
      case "film_tone":
        assert.ok(item.shadow_sat > 0 && item.highlight_sat > 0);
        assert.notEqual(item.shadow_hue, item.highlight_hue);
        break;
      case "vignette":
        assert.ok(item.inner < item.outer && item.inner >= 0 && item.outer <= 1000);
        break;
      case "spot":
      case "leak":
        assert.ok(item.color.some((c) => c > 0));
        assert.ok(item.shape.radius_x > 0 && item.shape.radius_y > 0 && item.shape.feather > 0);
        break;
      case "local_light":
        assert.notEqual(item.ev_tenths, 0);
        assert.ok(item.shape.radius_x > 0 && item.shape.feather > 0);
        break;
      case "soft_focus":
        assert.ok(item.radius >= 1 && item.radius <= 32);
        break;
      case "glow_ext":
        assert.ok(item.threshold >= 0 && item.threshold <= 1000 && item.radius >= 1 && item.radius <= 64);
        break;
      case "grain_size":
        assert.ok(item.coarseness > 1 && item.coarseness <= 8);
        break;
      default:
        break;
    }
    // 关闭保留参数与显式 0；开启维持完整参数；复位恢复建议初值并可撤销。
    const off = setComponent(seg, def.group, def.key, { enabled: false });
    assert.deepEqual(off[def.group][def.key], { ...item, component: { ...item.component, enabled: false } });
    const zero = setComponent(off, def.group, def.key, { strength_percent: 0 });
    assert.equal(zero[def.group][def.key].component.strength_percent, 0);
    assert.equal(zero[def.group][def.key].component.enabled, false);
    const reset = resetComponent(zero, def.group, def.key);
    assert.equal(reset[def.group][def.key].component.enabled, false);
    assert.equal(reset[def.group][def.key].component.strength_percent, def.suggestedStrength);
    assert.deepEqual(reset[def.group][def.key], def.create());
  }
});
