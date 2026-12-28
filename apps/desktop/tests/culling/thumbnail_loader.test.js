import test from "node:test";
import assert from "node:assert/strict";
import { classifyThumbnailError, createThumbnailLoader, isRawFileName } from "../../src/culling/thumbnail_loader.js";

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

function createHarness({ maxConcurrent = 2, maxCache = 64 } = {}) {
  const calls = [];
  const created = [];
  const revoked = [];
  const events = [];
  const gates = new Map();
  let source = { workspaceId: "w1", bindingGeneration: 0 };
  let urlSeq = 0;
  const loader = createThumbnailLoader({
    invoke: (cmd, args) => {
      calls.push({ cmd, ...args });
      const gate = deferred();
      const list = gates.get(args.photoId) ?? [];
      list.push(gate);
      gates.set(args.photoId, list);
      return gate.promise;
    },
    createObjectUrl: (bytes) => {
      created.push(bytes);
      urlSeq += 1;
      return `blob:${urlSeq}`;
    },
    revokeObjectUrl: (url) => { revoked.push(url); },
    onState: (photoId, state) => { events.push({ photoId, state }); },
    readSource: () => source,
    isRaw: (photoId) => photoId.endsWith(".NEF"),
    maxConcurrent,
    maxCache,
  });
  const resolve = (photoId, bytes = new Uint8Array([1])) => {
    const gate = gates.get(photoId)?.shift();
    gate?.resolve(bytes);
  };
  const reject = (photoId, error) => {
    const gate = gates.get(photoId)?.shift();
    gate?.reject(error);
  };
  const flush = () => new Promise((resolvePromise) => setTimeout(resolvePromise, 0));
  return {
    loader, calls, created, revoked, events, resolve, reject, flush,
    setSource(next) { source = next; },
  };
}

test("限制在途数量、合并重复请求，完成后继续调度剩余可见项", async () => {
  const h = createHarness({ maxConcurrent: 2 });
  h.loader.setNeeds(["a", "b", "c", "d"], ["e"]);
  assert.deepEqual(h.calls.map((c) => c.photoId), ["a", "b"], "同时最多两个在途");
  assert.equal(h.calls[0].cmd, "prod_workspace_thumbnail");
  assert.equal(h.calls[0].workspaceId, "w1");
  // 重复 setNeeds 合并已在途请求，不新增调用。
  h.loader.setNeeds(["a", "b", "c", "d"], ["e"]);
  assert.equal(h.calls.length, 2);
  assert.ok(h.loader.stats().deduped >= 2);
  h.resolve("a");
  await h.flush();
  assert.deepEqual(h.calls.map((c) => c.photoId), ["a", "b", "c"]);
  h.resolve("b");
  await h.flush();
  assert.deepEqual(h.calls.map((c) => c.photoId), ["a", "b", "c", "d"]);
  for (const id of ["c", "d", "e"]) {
    h.resolve(id);
    await h.flush();
  }
  assert.deepEqual(h.calls.map((c) => c.photoId), ["a", "b", "c", "d", "e"], "预读邻项在可见项之后");
  const stats = h.loader.stats();
  assert.equal(stats.completed, 5);
  assert.equal(stats.cacheSize, 5);
  assert.equal(stats.inflight, 0);
  assert.equal(h.loader.stateOf("a").status, "ready");
  assert.equal(h.loader.stateOf("a").url, "blob:1");
});

test("移除固定首 32 张范围：超过 32 张可见继续调度，滚动后只请求新可见项", async () => {
  const ids = Array.from({ length: 40 }, (_, i) => `p${i}`);
  const all = createHarness({ maxConcurrent: 4 });
  all.loader.setNeeds(ids);
  for (let step = 0; step < 12; step += 1) {
    for (const id of [...new Set(all.calls.map((c) => c.photoId))]) all.resolve(id);
    await all.flush();
  }
  assert.equal(all.calls.length, 40, "40 张可见都获得调度，不截断在 32");
  assert.equal(new Set(all.calls.map((c) => c.photoId)).size, 40);

  const scrolled = createHarness({ maxConcurrent: 4 });
  scrolled.loader.setNeeds(ids.slice(0, 10));
  for (let step = 0; step < 4; step += 1) {
    for (const id of [...new Set(scrolled.calls.map((c) => c.photoId))]) scrolled.resolve(id);
    await scrolled.flush();
  }
  scrolled.loader.setNeeds(ids.slice(30));
  for (let step = 0; step < 4; step += 1) {
    for (const id of [...new Set(scrolled.calls.map((c) => c.photoId))]) scrolled.resolve(id);
    await scrolled.flush();
  }
  const requested = new Set(scrolled.calls.map((c) => c.photoId));
  assert.equal(requested.size, 20, "只请求两次可见区的 20 张");
  assert.ok(requested.has("p39"), "滚过首批后的末端照常加载");
  for (let i = 10; i < 30; i += 1) {
    assert.equal(requested.has(`p${i}`), false, "未显示区域不请求");
  }
});

test("小范围 LRU 缓存：淘汰与释放时回收对象 URL；换来源清空旧缓存", async () => {
  const h = createHarness({ maxConcurrent: 1, maxCache: 2 });
  for (const id of ["a", "b", "c"]) {
    h.loader.setNeeds([id]);
    h.resolve(id);
    await h.flush();
  }
  assert.equal(h.loader.stats().cacheSize, 2, "只保留小范围缓存");
  assert.deepEqual(h.revoked, ["blob:1"], "淘汰最久未用项并释放其对象 URL");
  assert.equal(h.loader.stateOf("a"), undefined);
  h.loader.releaseAll();
  assert.equal(h.loader.stats().releases, 3, "换来源/销毁释放剩余对象 URL");
  assert.equal(h.loader.stateOf("b"), undefined);
  assert.equal(h.loader.stats().cacheSize, 0);
});

test("换来源后迟到的慢回执不接管：不创建对象 URL、不计入新来源", async () => {
  const h = createHarness({ maxConcurrent: 1 });
  h.loader.setNeeds(["a"]);
  assert.equal(h.calls.length, 1);
  assert.equal(h.calls[0].workspaceId, "w1");
  h.setSource({ workspaceId: "w2", bindingGeneration: 0 });
  h.loader.setNeeds(["a"]);
  // 旧来源请求仍真实在途，继续占并发槽；新来源等待而不是同时超发。
  assert.equal(h.calls.length, 1, "实际并发不因换来源突破上限");
  assert.equal(h.loader.stats().inflight, 1, "统计反映真实在途");
  assert.equal(h.loader.stateOf("a"), undefined, "新代不继承旧显示身份");
  // 旧来源慢回执先到：丢弃并释放真实槽位，随后才调度新来源。
  h.resolve("a", new Uint8Array([9]));
  await h.flush();
  assert.equal(h.loader.stats().superseded, 1);
  assert.equal(h.created.length, 0, "旧回执不创建对象 URL");
  assert.equal(h.calls.length, 2, "槽位释放后新来源发起请求");
  assert.equal(h.calls[1].workspaceId, "w2");
  assert.equal(h.loader.stateOf("a")?.status, "loading", "新来源正在等待自己的结果");
  // 新来源回执被接纳。
  h.resolve("a", new Uint8Array([7]));
  await h.flush();
  assert.equal(h.created.length, 1);
  assert.equal(h.loader.stateOf("a").status, "ready");
  assert.equal(h.loader.stats().inflight, 0);
});

test("反复换区只保留当前可见项，关窗后旧在途仍按真实槽位结算", async () => {
  const h = createHarness({ maxConcurrent: 1 });
  h.loader.setNeeds(["a", "b"]);
  assert.deepEqual(h.calls.map((c) => c.photoId), ["a"]);
  // 未开始的队列随换区取消，不调用旧项。
  h.setSource({ workspaceId: "w2", bindingGeneration: 3 });
  h.loader.setNeeds(["c"]);
  for (let i = 0; i < 4; i += 1) {
    h.setSource({ workspaceId: `w${i + 3}`, bindingGeneration: i + 4 });
    h.loader.setNeeds([`p${i}`]);
  }
  assert.equal(h.calls.length, 1, "多次换区仍只有真实在途一单");
  assert.equal(h.loader.stats().inflight, 1);
  h.resolve("a");
  await h.flush();
  assert.equal(h.calls.length, 2, "旧请求结算后才开始最新一代");
  assert.equal(h.calls[1].workspaceId, "w6");
  assert.equal(h.calls[1].photoId, "p3");
  h.resolve("p3");
  await h.flush();
  assert.equal(h.loader.stateOf("p3").status, "ready");
  assert.equal(h.calls.some((c) => c.photoId === "b"), false, "未开始旧队列不发出");

  // 关窗释放：在途真实槽位保留到返回，新回调不写资源。
  const closing = createHarness({ maxConcurrent: 1 });
  closing.loader.setNeeds(["x", "y"]);
  closing.loader.releaseAll();
  assert.equal(closing.loader.stats().inflight, 1);
  closing.loader.setNeeds(["z"]);
  assert.equal(closing.calls.length, 1, "关窗后新请求仍等真实在途结束");
  closing.resolve("x", new Uint8Array([5]));
  await closing.flush();
  assert.equal(closing.created.length, 0, "迟到旧回执不创建对象 URL");
  assert.equal(closing.calls.length, 2);
  assert.equal(closing.loader.stats().superseded, 1);
  closing.resolve("z");
  await closing.flush();
  assert.equal(closing.created.length, 1);
  assert.equal(closing.loader.stateOf("z").status, "ready");
});

test("临时读失败可重试，先暂停预读；坏图与 RAW 缺图用占位继续使用", async () => {
  const h = createHarness({ maxConcurrent: 1 });
  h.loader.setNeeds(["a"], ["b"]);
  assert.deepEqual(h.calls.map((c) => c.photoId), ["a"]);
  h.reject("a", new Error("service.budget.over_limit"));
  await h.flush();
  const temporary = h.loader.stateOf("a");
  assert.equal(temporary.status, "temporary");
  assert.equal(temporary.retry, true);
  assert.match(temporary.label, /点击重试/);
  assert.equal(h.loader.stats().failedTemporary, 1);
  assert.equal(h.loader.stats().prefetchPaused, true, "预算压力时暂停预读");
  assert.equal(h.calls.length, 1, "暂停期间不调度预读邻项 b");
  // 重试：重新请求 a，成功后恢复预读 b。
  h.loader.retry("a");
  assert.equal(h.calls.length, 2);
  assert.equal(h.calls[1].photoId, "a");
  h.resolve("a");
  await h.flush();
  assert.equal(h.loader.stateOf("a").status, "ready");
  assert.equal(h.calls.length, 3);
  assert.equal(h.calls[2].photoId, "b");
  h.resolve("b");
  await h.flush();
  assert.equal(h.loader.stats().prefetchPaused, false);

  const missing = createHarness({ maxConcurrent: 2 });
  missing.loader.setNeeds(["raw.NEF", "bad.jpg"]);
  missing.reject("raw.NEF", new Error("io.thumbnail.unsupported"));
  missing.reject("bad.jpg", new Error("io.decode.failed"));
  await missing.flush();
  const raw = missing.loader.stateOf("raw.NEF");
  assert.equal(raw.status, "missing");
  assert.equal(raw.label, "RAW · 暂无缩略图");
  assert.equal(missing.loader.stateOf("bad.jpg").label, "预览不可用");
  assert.equal(missing.loader.stats().failedMissing, 2);
  assert.equal(missing.loader.stateOf("raw.NEF").retry, undefined, "缺图占位不再反复重试");
  // 已缓存项不再请求。
  const hit = createHarness({ maxConcurrent: 1 });
  hit.loader.setNeeds(["x"]);
  hit.resolve("x");
  await hit.flush();
  hit.loader.setNeeds(["x"]);
  assert.equal(hit.calls.length, 1, "缓存命中不增加请求");
  assert.equal(hit.loader.stateOf("x").status, "ready");
});

test("错误分类与 RAW 扩展名判断", () => {
  assert.equal(isRawFileName("shot.NEF"), true);
  assert.equal(isRawFileName("shot.ARW"), true);
  assert.equal(isRawFileName("shot.jpg"), false);
  assert.equal(classifyThumbnailError("service.budget.exceeded", false).status, "temporary");
  assert.equal(classifyThumbnailError("service.busy.thumbnail", false).status, "temporary");
  assert.equal(classifyThumbnailError("io.read.failed", true).status, "temporary");
  assert.equal(classifyThumbnailError("io.thumbnail.unsupported", true).label, "RAW · 暂无缩略图");
  assert.equal(classifyThumbnailError("source.identity_mismatch", false).label, "预览不可用");
});
