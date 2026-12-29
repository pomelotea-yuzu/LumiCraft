import test from "node:test";
import assert from "node:assert/strict";
import {
  THUMB_DEFAULT,
  THUMB_MAX,
  THUMB_MIN,
  THUMB_SIZE_KEY,
  clampThumbSize,
  loadThumbSize,
  pinchThumbSize,
  saveThumbSize,
  wheelZoomThumbSize,
} from "../../src/culling/thumb_size_prefs.js";

test("V4-06/3.2 缩略图大小共享偏好沿用原取值范围与默认值", () => {
  const map = new Map();
  const store = {
    getItem: (k) => map.get(k) ?? null,
    setItem: (k, v) => map.set(k, String(v)),
  };
  assert.equal(loadThumbSize(store), THUMB_DEFAULT);
  assert.equal(saveThumbSize(store, 240), true);
  assert.equal(map.get(THUMB_SIZE_KEY), "240");
  assert.equal(loadThumbSize(store), 240);
  assert.equal(clampThumbSize(999), THUMB_MAX);
  assert.equal(clampThumbSize(10), THUMB_MIN);
  assert.equal(clampThumbSize(Number.NaN), THUMB_DEFAULT);
  assert.equal(clampThumbSize(195), 200);
});

test("选片网格双指捏合/滚轮缩放换算缩略图大小并落在上下限内", () => {
  assert.equal(pinchThumbSize(180, 1.25), 220);
  assert.equal(pinchThumbSize(180, 0.75), 140);
  assert.equal(pinchThumbSize(320, 2), THUMB_MAX);
  assert.equal(pinchThumbSize(120, 0.1), THUMB_MIN);
  assert.equal(pinchThumbSize(180, 0), 180);
  assert.equal(pinchThumbSize(180, Number.NaN), 180);

  assert.ok(wheelZoomThumbSize(180, 12) > 180, "正向缩放增量放大缩略图");
  assert.ok(wheelZoomThumbSize(180, -12) < 180, "反向缩放增量缩小缩略图");
  assert.equal(wheelZoomThumbSize(180, 0), 180);
  assert.equal(wheelZoomThumbSize(180, 1000), wheelZoomThumbSize(180, 40), "异常大增量按上限截断");
  assert.equal(wheelZoomThumbSize(180, -1000), wheelZoomThumbSize(180, -40));
  assert.ok(wheelZoomThumbSize(180, 1000) <= THUMB_MAX);
  assert.ok(wheelZoomThumbSize(180, -1000) >= THUMB_MIN);
  assert.equal(wheelZoomThumbSize(320, 40), THUMB_MAX);
  assert.equal(wheelZoomThumbSize(120, -40), THUMB_MIN);
});
