import test from "node:test";
import assert from "node:assert/strict";
import {
  THUMB_DEFAULT,
  THUMB_MAX,
  THUMB_MIN,
  THUMB_SIZE_KEY,
  clampThumbSize,
  loadThumbSize,
  saveThumbSize,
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
