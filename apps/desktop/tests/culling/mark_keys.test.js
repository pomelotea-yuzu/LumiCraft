import test from "node:test";
import assert from "node:assert/strict";
import {
  DEFAULT_MARK_KEYS,
  MARK_KEYS_STORAGE_KEY,
  loadMarkKeys,
  markKeyBindings,
  normalizeMarkKeys,
  saveMarkKeys,
} from "../../src/culling/mark_keys.js";

test("FIX11 打标键默认值、归一化与读写", () => {
  assert.deepEqual(loadMarkKeys(null), DEFAULT_MARK_KEYS);
  assert.deepEqual(
    normalizeMarkKeys({ "1": "q", "2": "w", "3": "e", "0": "r" }),
    { "1": "q", "2": "w", "3": "e", "0": "r" },
  );
  const normalized = normalizeMarkKeys({ "1": "Q", "2": "Q", "3": "?", "0": "d" });
  assert.equal(normalized["1"], "q");
  assert.equal(normalized["2"], "2", "重复键回退默认且保持唯一");
  assert.equal(normalized["3"], "x", "非法字符回退默认");
  assert.equal(normalized["0"], "d");

  const store = {
    map: new Map(),
    getItem(key) { return this.map.get(key) ?? null; },
    setItem(key, value) { this.map.set(key, String(value)); },
  };
  assert.equal(saveMarkKeys(store, { "1": "q", "2": "w", "3": "e", "0": "r" }), true);
  assert.ok(store.map.has(MARK_KEYS_STORAGE_KEY));
  assert.deepEqual(loadMarkKeys(store), { "1": "q", "2": "w", "3": "e", "0": "r" });
  assert.deepEqual(
    markKeyBindings({ "1": "q", "2": "w", "3": "e", "0": "r" }),
    { q: 1, w: 2, e: 3, r: 0 },
  );
  const broken = {
    getItem: () => { throw new Error("denied"); },
    setItem: () => { throw new Error("denied"); },
  };
  assert.deepEqual(loadMarkKeys(broken), DEFAULT_MARK_KEYS);
  assert.equal(saveMarkKeys(broken, { "1": "q" }), false);
});
