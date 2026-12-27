// V4-18/3 · 图层行小图加载器：按 key 请求、旧结果隔离、失败占位与释放。
import test from "node:test";
import assert from "node:assert/strict";
import { createLayerThumbLoader, thumbKeyOf } from "../../src/develop/layer_tree_thumbs.js";

const PNG = "iVBORw0KGgo=";

test("thumbKeyOf 随来源、不透明度、蒙版与组成员变化", () => {
  const node = { id: 2, content: { kind: "photo", source: "A" }, opacity: 100, mask: { object_id: "m1" }, children: [] };
  const base = thumbKeyOf(node, 1);
  assert.equal(thumbKeyOf(node, 1), base);
  assert.notEqual(thumbKeyOf(node, 2), base, "换版换修订");
  assert.notEqual(thumbKeyOf({ ...node, opacity: 50 }, 1), base, "改不透明度");
  assert.notEqual(thumbKeyOf({ ...node, mask: { object_id: "m2" } }, 1), base, "改蒙版");
  assert.notEqual(thumbKeyOf({ ...node, children: [{ id: 3, visible: false }] }, 1), base, "改组成员");
});

test("按可见行请求并回填内容与蒙版小图，同 key 不重复请求", async () => {
  const calls = [];
  const updates = [];
  const loader = createLayerThumbLoader({
    invoke: async (cmd, args) => {
      calls.push({ cmd, args });
      return { thumbs: args.req.nodes.map((n) => ({ id: n.id, contentPngBase64: PNG, maskPngBase64: PNG })) };
    },
    readContext: () => ({ activationId: 7, revision: 3 }),
    onUpdate: (id, entry) => updates.push([id, entry]),
  });
  const key = "k1";
  loader.request([{ id: 2, key }]);
  loader.request([{ id: 2, key }]);
  await new Promise(setImmediate);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].cmd, "prod_layer_thumbnails");
  assert.equal(calls[0].args.req.activation, 7);
  assert.equal(calls[0].args.req.revision, 3);
  const entry = loader.get(2, key);
  assert.equal(entry.contentUrl, `data:image/png;base64,${PNG}`);
  assert.equal(entry.maskUrl, `data:image/png;base64,${PNG}`);
  assert.equal(entry.loading, false);
});

test("快速换版：旧响应迟到不覆盖新 key", async () => {
  let releaseOld;
  const calls = [];
  const loader = createLayerThumbLoader({
    invoke: (cmd, args) => {
      calls.push(args.req.nodes[0].key);
      if (calls.length === 1) return new Promise((resolve) => { releaseOld = () => resolve({ thumbs: [{ id: 2, contentPngBase64: "OLD" }] }); });
      return Promise.resolve({ thumbs: [{ id: 2, contentPngBase64: "NEW" }] });
    },
    readContext: () => ({ activationId: 7, revision: 4 }),
    onUpdate: () => {},
  });
  loader.request([{ id: 2, key: "old" }]);
  loader.request([{ id: 2, key: "new" }]);
  await new Promise(setImmediate);
  assert.equal(loader.get(2, "new").contentUrl, "data:image/png;base64,NEW");
  releaseOld();
  await new Promise(setImmediate);
  assert.equal(loader.get(2, "new").contentUrl, "data:image/png;base64,NEW", "旧响应不覆盖新结果");
  assert.equal(loader.get(2, "old").contentUrl, undefined, "旧 key 保持未就绪");
});

test("加载失败显示占位原因，invalidate 后释放缓存", async () => {
  const loader = createLayerThumbLoader({
    invoke: async () => { throw "layer_thumb.asset_missing"; },
    readContext: () => ({ activationId: 7, revision: 1 }),
    onUpdate: () => {},
  });
  loader.request([{ id: 3, key: "k-fail" }]);
  await new Promise(setImmediate);
  assert.equal(loader.get(3, "k-fail").error, "layer_thumb.asset_missing");
  assert.equal(loader.get(3, "k-fail").loading, false);
  loader.invalidate();
  assert.equal(loader.get(3, "k-fail").error, undefined);
  loader.dispose();
});
