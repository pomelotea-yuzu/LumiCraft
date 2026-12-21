import test from "node:test";
import assert from "node:assert/strict";
import {
  adopt,
  beginSettle,
  createLayoutPreview,
  invalidateOtherIntents,
  isCurrent,
  keyMatchesWork,
  pendingCount,
  request,
  reset,
  revisionBoundKey,
  useProxy,
  visibleThumbnails,
} from "./layout_preview.js";

test("只有最新序号+代次+key 的回执被采纳", () => {
  const state = createLayoutPreview();
  const t1 = request(state, { key: "canvas", kind: "frame" });
  const t2 = request(state, { key: "canvas", kind: "frame" });
  const stale = { ...t1, seq: t1.seq, generation: t1.generation };
  assert.equal(adopt(state, stale), false, "旧序号被丢弃");
  assert.equal(adopt(state, { ...t2, key: "wrong" }), false, "key 不符被丢弃");
  assert.equal(adopt(state, { ...t2, generation: t2.generation + 1 }), false, "代次不符被丢弃");
  assert.equal(adopt(state, { ...t2 }), true);
  assert.equal(state.lastDrawn, "canvas");
  assert.equal(pendingCount(state), 1, "旧序号仍在 pending（未采纳不清理）");
});

test("reset 作废旧序列全部回执", () => {
  const state = createLayoutPreview();
  const t1 = request(state, { key: "a" });
  reset(state);
  assert.equal(adopt(state, { ...t1 }), false);
  const t2 = request(state, { key: "b" });
  assert.equal(t2.generation, t1.generation + 1);
  assert.equal(adopt(state, { ...t2 }), true);
});

test("切作品后旧代次回执不可覆盖", () => {
  const state = createLayoutPreview();
  const t1 = request(state, { key: "frame", kind: "frame" });
  reset(state); // 切作品
  const t2 = request(state, { key: "frame", kind: "frame" });
  assert.equal(isCurrent(state, { ...t1 }), false);
  assert.equal(adopt(state, { ...t1 }), false);
  assert.equal(adopt(state, { ...t2 }), true);
});

test("invalidateOtherIntents 丢弃改向前的在途请求", () => {
  const state = createLayoutPreview();
  request(state, { key: "a", intent: 1 });
  const t2 = request(state, { key: "b", intent: 2 });
  invalidateOtherIntents(state, 2);
  assert.equal(pendingCount(state), 1);
  assert.equal(adopt(state, { ...t2 }), true);
});

test("可见区缩略图只覆盖可见行且跳过不可用行", () => {
  const rows = [
    { rowId: "r1" },
    { rowId: "r2", reason: "missing" },
    { rowId: "r3" },
    { rowId: "r4", excluded: true },
  ];
  const thumbs = visibleThumbnails(rows, {
    first: 0,
    count: 4,
    thumbKey: (row) => `thumb:${row.rowId}`,
  });
  assert.equal(thumbs.length, 4);
  assert.equal(thumbs[0].key, "thumb:r1");
  assert.equal(thumbs[1].skip, true);
  assert.equal(thumbs[3].skip, true);
});

test("停手补清意图只增不复用", () => {
  const state = createLayoutPreview();
  assert.equal(beginSettle(state, 5), true);
  assert.equal(beginSettle(state, 6), true, "更大意图仍允许");
  assert.equal(beginSettle(state, 6), false, "重复意图不允许");
  assert.equal(beginSettle(state, 3), false, "回退意图不允许");
});

test("手势中使用代理分辨率，补清后按 pending 判断", () => {
  const state = createLayoutPreview();
  assert.equal(useProxy(state), false);
  const t = request(state, { key: "frame" });
  assert.equal(useProxy(state), true);
  adopt(state, { ...t });
  assert.equal(useProxy(state), false);
});

test("revisionBoundKey 绑定作品/修订/意图，切修订后回执被丢弃", () => {
  const s = createLayoutPreview();
  const key1 = revisionBoundKey("w1", 3, 1);
  const t = request(s, { key: key1, intent: 1 });
  // 切到新修订：新 key 不同，旧 key 的回执不匹配。
  const key2 = revisionBoundKey("w1", 4, 1);
  assert.notEqual(key1, key2);
  assert.equal(keyMatchesWork(s, { seq: t.seq, key: key1 }, key2), false);
  assert.equal(keyMatchesWork(s, { seq: t.seq, key: key1 }, key1), true);
  assert.equal(adopt(s, { seq: t.seq, generation: t.generation, key: key1, kind: "frame" }), true);
});

test("代理与停手补清：手势中用代理，停手后新意图触发高分辨率补齐", () => {
  const s = createLayoutPreview();
  assert.equal(useProxy(s), false);
  request(s, { key: "proxy", kind: "frame", intent: 1 });
  assert.equal(useProxy(s), true, "有在途请求时用代理");
  assert.equal(beginSettle(s, 1), true, "停手意图推进触发补清");
  assert.equal(beginSettle(s, 1), false, "同一补清意图不重复");
});
