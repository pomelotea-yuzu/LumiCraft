// V3-16 · 五官/头发/妆容控制器的纯函数回归。
import test from "node:test";
import assert from "node:assert/strict";
import {
  PARTS,
  partItem,
  listedParts,
  paramsToSliders,
  slidersToParams,
  hexToLinear,
  linearToHex,
  nextCompare,
} from "../../src/develop/portrait_features_controller.js";

function entryWithFeatures() {
  return {
    entry_id: "e1",
    person_object_id: "p1",
    features: {
      version: 1,
      facial_enabled: true,
      hair_enabled: true,
      cosmetic_enabled: true,
      facial: {
        left_eye: { item_id: "e1-left_eye", enabled: true, params: { whiten: 0.4, reduce_cast: 0.2, iris_detail: 0.1, sparkle: 0 } },
      },
      hair: { hair: { item_id: "e1-hair", enabled: true, params: { tint: 0.3, gloss: 0.5 } } },
      cosmetic: { lipstick: { item_id: "e1-lipstick", enabled: true, params: { color: [1.2, 0.6, 0.7], opacity: 0.6 } } },
    },
  };
}

test("部位定位与枚举稳定", () => {
  const entry = entryWithFeatures();
  assert.equal(partItem(entry, "left_eye").params.whiten, 0.4);
  assert.equal(partItem(entry, "right_eye"), null);
  assert.equal(partItem(entry, "lipstick").params.opacity, 0.6);
  const names = listedParts(entry).map((p) => p.label);
  assert.deepEqual(names, ["left_eye", "hair", "lipstick"]);
  assert.equal(PARTS.length, 9);
});

test("眼部参数与滑杆双向映射", () => {
  const params = { whiten: 0.4, reduce_cast: 0.2, iris_detail: 0.1, sparkle: 0.3 };
  const sliders = paramsToSliders("left_eye", params);
  assert.equal(sliders.primary, 0.4);
  assert.equal(sliders.secondary, 0.2);
  assert.equal(sliders.detail, 0.1);
  assert.equal(sliders.gloss, 0.3);
  const back = slidersToParams("left_eye", params, { primary: 0.7, secondary: 0.1, detail: 0.2, gloss: 0.4 });
  assert.equal(back.whiten, 0.7);
  assert.equal(back.reduce_cast, 0.1);
  assert.equal(back.iris_detail, 0.2);
  assert.equal(back.sparkle, 0.4);
});

test("妆容色往返线性空间且不丢不透明度", () => {
  const params = { color: [1.2, 0.6, 0.7], opacity: 0.6 };
  const sliders = paramsToSliders("lipstick", params);
  assert.ok(sliders.color);
  const hex = linearToHex(sliders.color);
  assert.match(hex, /^#[0-9a-f]{6}$/);
  const color = hexToLinear(hex);
  const back = slidersToParams("lipstick", params, { primary: 0.8, color });
  assert.equal(back.opacity, 0.8);
  assert.equal(back.color.length, 3);
});

test("牙齿与头发映射只写各自字段", () => {
  const teeth = slidersToParams("teeth", { reduce_cast: 0.1, whiten: 0.2 }, { primary: 0.9, secondary: 0.3, detail: 0.5, gloss: 0.7 });
  assert.equal(teeth.whiten, 0.9);
  assert.equal(teeth.reduce_cast, 0.3);
  assert.equal(teeth.detail, undefined, "牙齿不使用 detail 字段");
  const hair = slidersToParams("hair", { tint: 0.1, gloss: 0.2 }, { primary: 0.6, secondary: 0.9, detail: 0.8, gloss: 0.4 });
  assert.equal(hair.tint, 0.6);
  assert.equal(hair.gloss, 0.4);
  assert.equal(hair.secondary, undefined, "头发不写多余字段");
});

test("对照组同组再点取消", () => {
  assert.equal(nextCompare("", "facial"), "facial");
  assert.equal(nextCompare("facial", "facial"), "");
  assert.equal(nextCompare("hair", "facial"), "facial");
});
