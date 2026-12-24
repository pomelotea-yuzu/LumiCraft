// V4-08/1.1：构图参数行的内部值回显、单项操作映射与复位范围。
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  CROP_PARAM_ITEMS,
  composeOpForParam,
  cropParamDefault,
  cropParamValues,
  normalizeCropExtras,
} from "../../src/develop/composition_params.js";

test("构图参数覆盖角度、透视、长宽/缩放与位移，比例缩放以百分比显示", () => {
  const byKey = Object.fromEntries(CROP_PARAM_ITEMS.map((item) => [item.key, item]));
  assert.equal(byKey["angle"].unit, "degree");
  assert.equal(byKey["geo-aspect"].unit, "percent");
  assert.equal(byKey["geo-aspect"].default, 1000);
  assert.equal(byKey["geo-aspect"].min, 300);
  assert.equal(byKey["geo-aspect"].max, 3000);
  assert.equal(byKey["geo-zoom"].unit, "percent");
  assert.equal(byKey["geo-zoom"].max, 4000);
  assert.equal(byKey["persp-p"].unit, "raw");
  assert.equal(byKey["geo-offset-x"].min, -1000);
});

test("当前候选回显内部值；缺省构图像素保持默认", () => {
  const neutral = cropParamValues({ angleTenths: 0 }, null);
  assert.deepEqual(neutral, {
    angle: 0,
    "persp-p": 0,
    "persp-q": 0,
    "geo-aspect": 1000,
    "geo-zoom": 1000,
    "geo-offset-x": 0,
    "geo-offset-y": 0,
  });
  const values = cropParamValues(
    { angleTenths: 125 },
    { perspectivePMilli: 40, perspectiveQMilli: -30, aspectMilli: 1200, zoomMilli: 1500, offsetXMilli: 25, offsetYMilli: -50 },
  );
  assert.equal(values.angle, 125);
  assert.equal(values["geo-aspect"], 1200);
  assert.equal(values["geo-zoom"], 1500);
  assert.equal(values["geo-offset-y"], -50);
});

test("单项改动只替换目标轴，同组另一轴沿用当前候选", () => {
  const extras = { perspectivePMilli: 120, perspectiveQMilli: -80, offsetXMilli: 30, offsetYMilli: 40 };
  assert.deepEqual(composeOpForParam("angle", 150, extras), { kind: "angle", tenths: 150 });
  assert.deepEqual(composeOpForParam("persp-p", 200, extras), {
    kind: "perspective", p_milli: 200, q_milli: -80,
  });
  assert.deepEqual(composeOpForParam("persp-q", 90, extras), {
    kind: "perspective", p_milli: 120, q_milli: 90,
  });
  assert.deepEqual(composeOpForParam("geo-aspect", 1500, extras), {
    kind: "aspectScale", aspect_milli: 1500,
  });
  assert.deepEqual(composeOpForParam("geo-zoom", 1200, extras), {
    kind: "zoom", zoom_milli: 1200,
  });
  assert.deepEqual(composeOpForParam("geo-offset-x", -60, extras), {
    kind: "offset", offset_x_milli: -60, offset_y_milli: 40,
  });
  assert.deepEqual(composeOpForParam("geo-offset-y", 0, extras), {
    kind: "offset", offset_x_milli: 30, offset_y_milli: 0,
  });
  assert.equal(composeOpForParam("unknown", 0, extras), null);
});

test("复位目标回到该项默认，不影响另一轴", () => {
  assert.equal(cropParamDefault("geo-aspect"), 1000);
  assert.equal(cropParamDefault("geo-zoom"), 1000);
  assert.equal(cropParamDefault("angle"), 0);
  const extras = { perspectivePMilli: 120, perspectiveQMilli: -80 };
  const resetP = composeOpForParam("persp-p", cropParamDefault("persp-p"), extras);
  assert.deepEqual(resetP, { kind: "perspective", p_milli: 0, q_milli: -80 });
  assert.deepEqual(normalizeCropExtras({ aspectMilli: 1200 }), {
    perspectivePMilli: 0, perspectiveQMilli: 0, aspectMilli: 1200, zoomMilli: 1000,
    offsetXMilli: 0, offsetYMilli: 0,
  });
});
