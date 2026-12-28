import test from "node:test";
import assert from "node:assert/strict";
import {
  createPhotoSetPreviewLoader,
  decodePreviewReply,
  classifyPreviewError,
} from "../../src/culling/photo_set_preview_loader.js";

const meta = (over = {}) => ({
  source: "saved_version",
  variantId: "v1",
  variantName: "暖调",
  revision: 2,
  revisionToken: "tok-2",
  displayName: "a.jpg",
  sha256: "sha-a",
  effectiveWidth: 2000,
  effectiveHeight: 1000,
  outputWidth: 384,
  outputHeight: 192,
  previewCenter: null,
  rawEmbedded: false,
  limitedReason: null,
  ...over,
});

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

function reply(metaObj, png = [1, 2, 3]) {
  const json = new TextEncoder().encode(JSON.stringify(metaObj));
  const out = new Uint8Array(4 + json.length + png.length);
  new DataView(out.buffer).setUint32(0, json.length, true);
  out.set(json, 4);
  out.set(png, 4 + json.length);
  return out;
}

test("回包解码与错误分类区分临时失败、缺件与版本更新", () => {
  const decoded = decodePreviewReply(reply(meta(), [9, 8]));
  assert.equal(decoded.meta.revisionToken, "tok-2");
  assert.deepEqual([...decoded.bytes], [9, 8]);
  assert.equal(classifyPreviewError("service.stale.photo_set.variant_updated").status, "stale");
  assert.equal(classifyPreviewError("service.budget.photo_set.x").status, "temporary");
  assert.equal(classifyPreviewError("service.fault.photo_set.source_missing").status, "missing");
  assert.equal(classifyPreviewError("service.fault.photo_set.member_unverified").status, "missing");
});

test("可见优先、并发合并、重排复用缓存且迟到旧回执丢弃", async () => {
  const calls = [];
  const urls = [];
  let seq = 0;
  const states = new Map();
  const gates = [];
  const loader = createPhotoSetPreviewLoader({
    fetchFrame: (payload) => {
      calls.push(payload);
      const gate = deferred();
      gates.push(gate);
      return gate.promise;
    },
    createObjectUrl: (bytes) => { const url = `blob:${++seq}:${bytes.length}`; urls.push(url); return url; },
    revokeObjectUrl: (url) => { urls.splice(urls.indexOf(url), 1); },
    onState: (key, state) => { states.set(key, state); },
    maxConcurrent: 1,
    maxCache: 8,
  });
  const reqA = { key: "m1", requestKey: "set:s1:m1:sha-a|v:|t:|e:384", payload: { setId: "s1", memberId: "m1", maxEdge: 384 } };
  const reqB = { key: "m2", requestKey: "set:s1:m2:sha-b|v:|t:|e:384", payload: { setId: "s1", memberId: "m2", maxEdge: 384 } };
  loader.setNeeds([reqA, reqB]);
  assert.equal(calls.length, 1, "并发上限 1 只先发可见首个");
  assert.equal(states.get("m1").status, "loading");
  gates[0].resolve({ meta: meta({ sha256: "sha-a" }), bytes: new Uint8Array([1]) });
  await Promise.resolve(); await Promise.resolve();
  assert.equal(states.get("m1").status, "ready");
  assert.equal(calls.length, 2, "首个完成才发下一个");
  // 重排：同一个成员键/请求身份复用缓存，不再发请求
  loader.setNeeds([reqA]);
  assert.equal(calls.length, 2);
  assert.equal(states.get("m1").status, "ready");
  gates[1].resolve({ meta: meta({ sha256: "sha-b" }), bytes: new Uint8Array([2]) });
  await Promise.resolve(); await Promise.resolve();
  assert.equal(loader.stats().completed, 2);
  assert.equal(loader.stats().releases, 0);
  // 换版：请求身份变化后旧状态清空，旧请求迟到不回拨
  const reqA2 = { key: "m1", requestKey: "set:s1:m1:sha-a|v:v2|t:tok-2|e:384", payload: { setId: "s1", memberId: "m1", variantId: "v2", maxEdge: 384 } };
  loader.setNeeds([reqA2]);
  assert.equal(calls.length, 3);
  gates[2].resolve({ meta: meta({ sha256: "sha-a", revisionToken: "tok-3" }), bytes: new Uint8Array([3]) });
  await Promise.resolve(); await Promise.resolve();
  assert.equal(states.get("m1").status, "ready");
  assert.equal(states.get("m1").meta.revisionToken, "tok-3");
  loader.releaseAll();
  assert.equal(urls.length, 0, "关闭释放全部对象 URL");
  assert.equal(loader.stats().releases, 3);
});

test("过期回执在关闭或换身份后作废，RAW 内嵌参考保留单独标记", async () => {
  const gates = [];
  const states = new Map();
  let seq = 0;
  const loader = createPhotoSetPreviewLoader({
    fetchFrame: () => { const g = deferred(); gates.push(g); return g.promise; },
    createObjectUrl: () => `blob:${++seq}`,
    revokeObjectUrl: () => {},
    onState: (key, state) => states.set(key, state),
    maxConcurrent: 2,
  });
  const req = { key: "m1", requestKey: "k1", payload: {} };
  loader.setNeeds([req]);
  loader.releaseAll();
  gates[0].resolve({ meta: meta(), bytes: new Uint8Array([1]) });
  await Promise.resolve(); await Promise.resolve();
  assert.equal(loader.stats().superseded, 1);
  assert.equal(states.get("m1")?.status ?? "idle", "idle");
  // RAW 内嵌参考
  const gates2 = [];
  const states2 = new Map();
  const loader2 = createPhotoSetPreviewLoader({
    fetchFrame: () => { const g = deferred(); gates2.push(g); return g.promise; },
    createObjectUrl: () => "blob:raw",
    revokeObjectUrl: () => {},
    onState: (key, state) => states2.set(key, state),
  });
  loader2.setNeeds([{ key: "r1", requestKey: "kraw", payload: {} }]);
  gates2[0].resolve({
    meta: meta({ source: "embedded_preview", rawEmbedded: true, limitedReason: "内嵌" }),
    bytes: new Uint8Array([1]),
  });
  await Promise.resolve(); await Promise.resolve();
  assert.equal(states2.get("r1").status, "ready");
  assert.equal(states2.get("r1").meta.rawEmbedded, true);
  assert.equal(states2.get("r1").meta.source, "embedded_preview");
});

test("预算压力先暂停预读并允许临时失败重试", async () => {
  const calls = [];
  let attempt = 0;
  const states = new Map();
  const loader = createPhotoSetPreviewLoader({
    fetchFrame: (payload) => {
      calls.push(payload);
      attempt += 1;
      if (payload.memberId === "m1" && attempt === 1) return Promise.reject(new Error("service.budget.photo_set"));
      return Promise.resolve({ meta: meta(), bytes: new Uint8Array([1]) });
    },
    createObjectUrl: () => `blob:${attempt}`,
    revokeObjectUrl: () => {},
    onState: (key, state) => states.set(key, state),
    maxConcurrent: 1,
  });
  const req1 = { key: "m1", requestKey: "k1", payload: { memberId: "m1" } };
  const req2 = { key: "m2", requestKey: "k2", payload: { memberId: "m2" } };
  const pre = { key: "m3", requestKey: "k3", payload: { memberId: "m3" } };
  loader.setNeeds([req1], [pre]);
  await Promise.resolve(); await Promise.resolve(); await Promise.resolve();
  assert.equal(states.get("m1").status, "temporary");
  assert.equal(loader.stats().prefetchPaused, true);
  assert.equal(calls.length, 1, "预算压力时停止预读");
  loader.retry("m1");
  await Promise.resolve(); await Promise.resolve(); await Promise.resolve();
  await Promise.resolve();
  assert.equal(states.get("m1").status, "ready");
});

test("快速换页换版换组与关闭：过期帧不落盘、缓存有界释放、在途归零", async () => {
  const gates = [];
  const urls = new Set();
  const states = new Map();
  let seq = 0;
  const loader = createPhotoSetPreviewLoader({
    fetchFrame: (payload) => {
      const gate = deferred();
      gates.push({ payload, gate });
      return gate.promise;
    },
    createObjectUrl: (bytes) => { const url = `blob:${++seq}`; urls.add(url); return url; },
    revokeObjectUrl: (url) => { urls.delete(url); },
    onState: (key, state) => { states.set(key, state); },
    maxConcurrent: 3,
    maxCache: 2,
  });
  const req = (key, rk, memberId = key) => ({ key, requestKey: rk, payload: { setId: "s1", memberId } });
  // 第 1 页：a/b/c 三个在途
  loader.setNeeds([req("a", "ka"), req("b", "kb"), req("c", "kc")]);
  assert.equal(gates.length, 3);
  // 第 1 页全部回来；可见项优先保留，切页后旧页退为非可见触发有界淘汰。
  for (const g of gates) g.gate.resolve({ meta: meta(), bytes: new Uint8Array([1]) });
  await Promise.resolve(); await Promise.resolve(); await Promise.resolve();
  assert.equal(states.get("a").status, "ready");
  assert.equal(states.get("b").status, "ready");
  loader.setNeeds([req("b")]);
  assert.equal(loader.stats().cacheSize, 2, "切页后缓存重新限到上限");
  assert.equal(loader.stats().releases >= 1, true, "有界缓存淘汰并释放 URL");
  // 换版：同一格变体改变，旧缓存不命中；旧请求在途时立即换版
  const before = gates.length;
  loader.setNeeds([req("a", "ka-v2")]);
  assert.equal(gates.length, before + 1);
  assert.equal(states.get("a").status, "loading", "切版后旧图不占位");
  // 载入新版本前快速关闭：迟到的旧请求/新请求都作废，不创建对象 URL
  loader.releaseAll();
  const createdBefore = urls.size;
  for (const g of gates) g.gate.resolve({ meta: meta(), bytes: new Uint8Array([2]) });
  await Promise.resolve(); await Promise.resolve(); await Promise.resolve();
  assert.equal(urls.size, 0, "关闭后迟到回执不占对象 URL");
  assert.equal(loader.stats().cacheSize, 0);
  assert.equal(loader.stats().inflight, 0);
  assert.ok(loader.stats().superseded >= 1);
  void createdBefore;
});

test("同请求身份并发合并，重复页复用同一对象 URL", async () => {
  const gates = [];
  let created = 0;
  const states = new Map();
  const loader = createPhotoSetPreviewLoader({
    fetchFrame: (payload) => { const gate = deferred(); gates.push({ payload, gate }); return gate.promise; },
    createObjectUrl: () => `blob:${++created}`,
    revokeObjectUrl: () => {},
    onState: (key, state) => states.set(key, state),
    maxConcurrent: 2,
  });
  const shared = "set:s1:m1:sha|v:|t:|e:384";
  loader.setNeeds([
    { key: "card:m1", requestKey: shared, payload: { setId: "s1", memberId: "m1" } },
    { key: "other:m1", requestKey: shared, payload: { setId: "s1", memberId: "m1" } },
  ]);
  assert.equal(gates.length, 1, "相同请求身份只发一次");
  gates[0].gate.resolve({ meta: meta(), bytes: new Uint8Array([1]) });
  await Promise.resolve(); await Promise.resolve();
  assert.equal(created, 1);
  assert.equal(states.get("card:m1").url, states.get("other:m1").url);
  assert.equal(loader.stats().completed, 1);
  loader.setNeeds([{ key: "card:m1", requestKey: shared, payload: {} }]);
  assert.equal(gates.length, 1, "重排/换页仍复用缓存");
});

test("失效立即结算旧等待者且旧在途仍占真实并发槽", async () => {
  let active = 0;
  let peak = 0;
  let urls = 0;
  const gates = [];
  const states = new Map();
  const loader = createPhotoSetPreviewLoader({
    fetchFrame: (payload) => {
      active += 1;
      peak = Math.max(peak, active);
      const gate = deferred();
      gates.push({ payload, gate });
      return gate.promise.finally(() => { active -= 1; });
    },
    createObjectUrl: () => `blob:${++urls}`,
    revokeObjectUrl: () => {},
    onState: (key, state) => states.set(key, state),
    maxConcurrent: 1,
  });
  const req = (key, rk) => ({ key, requestKey: rk, payload: { setId: "s1", memberId: key } });
  loader.setNeeds([req("a", "ka"), req("b", "kb")]);
  assert.equal(gates.length, 1);
  assert.equal(states.get("a").status, "loading");
  loader.invalidateAll();
  assert.equal(states.get("a").status, "idle", "旧等待者立即结算");
  assert.equal(loader.stats().inflight, 1, "统计仍反映真实在途");
  loader.setNeeds([req("c", "kc")]);
  assert.equal(gates.length, 1, "旧请求未结束不超发");
  assert.equal(states.get("c")?.status ?? "idle", "idle");
  gates[0].gate.resolve({ meta: meta(), bytes: new Uint8Array([1]) });
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(loader.stats().superseded, 1);
  assert.equal(urls, 0, "旧页迟到结果不创建对象 URL");
  assert.equal(gates.length, 2, "真实槽位释放后才发新页");
  gates[1].gate.resolve({ meta: meta({ sha256: "sha-c" }), bytes: new Uint8Array([2]) });
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(states.get("c").status, "ready");
  assert.equal(urls, 1);
  assert.ok(peak <= 1, `实际峰值并发应为 1，实际 ${peak}`);
});
