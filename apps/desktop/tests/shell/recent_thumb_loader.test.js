import test from "node:test";
import assert from "node:assert/strict";
import { createRecentThumbLoader } from "../../src/shell/recent_thumb_loader.js";

const originalCreate = URL.createObjectURL;
const originalRevoke = URL.revokeObjectURL;

function stubUrls() {
  let seq = 0;
  const revoked = [];
  URL.createObjectURL = () => `blob:recent-${++seq}`;
  URL.revokeObjectURL = (url) => revoked.push(url);
  return {
    revoked,
    restore() {
      URL.createObjectURL = originalCreate;
      URL.revokeObjectURL = originalRevoke;
    },
  };
}

test("V4-06/1.4 小图合并重复请求、按代次丢弃迟到回执并释放缓存", async () => {
  const urls = stubUrls();
  try {
    let calls = 0;
    let release;
    const gate = new Promise((resolve) => { release = resolve; });
    const loader = createRecentThumbLoader({
      maxConcurrent: 2,
      maxCached: 2,
      initialGeneration: 1,
      invoke: async () => {
        calls += 1;
        await gate;
        return new Uint8Array([137, 80, 78, 71]);
      },
    });
    const first = loader.load("a", "/a.jpg", "sha-a", 1);
    const second = loader.load("a", "/a.jpg", "sha-a", 1);
    assert.equal(calls, 1, "同一键只应发一次取图请求");
    loader.setGeneration(2);
    release();
    assert.equal(await first, null);
    assert.equal(await second, null);
    assert.equal(loader.cached("a"), null);
    assert.equal(urls.revoked.length, 0, "迟到结果不应创建或缓存 URL");
  } finally {
    urls.restore();
  }
});

test("V4-06/1.4 切代释放已缓存的小图 URL", async () => {
  const urls = stubUrls();
  try {
    const loader = createRecentThumbLoader({
      invoke: async () => new Uint8Array([137, 80, 78, 71]),
    });
    assert.ok(await loader.load("a", "/a.jpg", "", 0));
    assert.equal(loader.stats().cached, 1);
    loader.setGeneration(1);
    assert.equal(loader.stats().cached, 0);
    assert.equal(urls.revoked.length, 1);
  } finally {
    urls.restore();
  }
});

test("V4-06/1.4 小图按有限并发与 LRU 释放", async () => {
  const urls = stubUrls();
  try {
    let active = 0;
    let peak = 0;
    const loader = createRecentThumbLoader({
      maxConcurrent: 2,
      maxCached: 2,
      invoke: async () => {
        active += 1;
        peak = Math.max(peak, active);
        await Promise.resolve();
        active -= 1;
        return new Uint8Array([1, 2, 3]);
      },
    });
    const results = await Promise.all([
      loader.load("a", "/a.jpg", "", 0),
      loader.load("b", "/b.jpg", "", 0),
      loader.load("c", "/c.jpg", "", 0),
      loader.load("d", "/d.jpg", "", 0),
    ]);
    assert.ok(results.every(Boolean));
    assert.ok(peak <= 2, `并发上限应生效，实际峰值 ${peak}`);
    assert.equal(loader.stats().cached, 2);
    assert.equal(urls.revoked.length, 2);
    loader.release();
    assert.equal(loader.stats().cached, 0);
    assert.equal(urls.revoked.length, 4);
  } finally {
    urls.restore();
  }
});

test("V4-06/1.4 换代立即结算等待者，真实在途仍占并发槽", async () => {
  const urls = stubUrls();
  try {
    let active = 0;
    let peak = 0;
    let calls = 0;
    const gates = [];
    const loader = createRecentThumbLoader({
      maxConcurrent: 1,
      initialGeneration: 1,
      invoke: () => {
        calls += 1;
        active += 1;
        peak = Math.max(peak, active);
        return new Promise((resolve) => {
          gates.push({
            resolve: () => {
              active -= 1;
              resolve(new Uint8Array([137, 80, 78, 71]));
            },
          });
        });
      },
    });
    const a1 = loader.load("a", "/a.jpg", "sha-a", 1);
    const a1b = loader.load("a", "/a.jpg", "sha-a", 1);
    assert.equal(calls, 1, "同代同身份只发一次");
    const b1 = loader.load("b", "/b.jpg", "sha-b", 1);
    assert.equal(calls, 1, "超额请求排队");
    assert.equal(loader.stats().inflight, 1);
    loader.setGeneration(2);
    assert.equal(await a1, null);
    assert.equal(await a1b, null);
    assert.equal(await b1, null, "排队等待者在换代时立即结算");
    assert.equal(loader.stats().inflight, 1, "真实在途仍占并发槽");
    const a2 = loader.load("a", "/a.jpg", "sha-a", 2);
    assert.equal(calls, 1, "新代请求等待真实槽位");
    gates[0].resolve();
    await new Promise((resolve) => setTimeout(resolve, 0));
    assert.equal(calls, 2, "旧请求结束才调度新代");
    assert.equal(loader.stats().inflight, 1);
    gates[1].resolve();
    assert.ok(await a2);
    assert.equal(urls.revoked.length, 0, "旧请求结果不创建 URL");
    assert.ok(peak <= 1, `实际峰值并发应不超过 1，实际 ${peak}`);
  } finally {
    urls.restore();
  }
});

test("V4-06/1.4 文件移动与内容变化按身份重取，旧身份迟到不覆盖新身份", async () => {
  const urls = stubUrls();
  try {
    const gates = [];
    let calls = 0;
    const loader = createRecentThumbLoader({
      maxConcurrent: 2,
      maxCached: 4,
      invoke: () => {
        calls += 1;
        return new Promise((resolve) => {
          gates.push({ resolve: (bytes) => resolve(bytes ?? new Uint8Array([1])) });
        });
      },
    });
    const p1 = loader.load("photo:s7", "/old/a.jpg", "sha-a", 0);
    gates[0].resolve();
    const url1 = await p1;
    assert.ok(url1);
    assert.equal(loader.cached("photo:s7", "/old/a.jpg", "sha-a"), url1);
    assert.equal(loader.cached("photo:s7", "/new/a.jpg", "sha-a"), null);
    // 文件移动：同卡片键、新路径 → 不命中旧身份并释放旧 URL。
    const p2 = loader.load("photo:s7", "/new/a.jpg", "sha-a", 0);
    assert.equal(calls, 2, "新身份重新请求");
    assert.equal(urls.revoked.length, 1, "旧身份缓存释放");
    // 同路径内容又变化：更早身份的迟到回执不覆盖当前身份。
    const p3 = loader.load("photo:s7", "/new/a.jpg", "sha-b", 0);
    assert.equal(calls, 3);
    gates[2].resolve(new Uint8Array([2, 2]));
    const url3 = await p3;
    assert.ok(url3);
    assert.equal(loader.cached("photo:s7", "/new/a.jpg", "sha-b"), url3);
    gates[1].resolve(new Uint8Array([1, 1]));
    assert.equal(await p2, null, "被更新身份取代的旧请求结算空");
    assert.equal(loader.cached("photo:s7", "/new/a.jpg", "sha-a"), null);
    assert.equal(loader.cached("photo:s7", "/new/a.jpg", "sha-b"), url3);
  } finally {
    urls.restore();
  }
});

test("V4-06/1.4 移除卡片或关窗立即结算排队等待者并释放缓存", async () => {
  const urls = stubUrls();
  try {
    let calls = 0;
    const gates = [];
    const loader = createRecentThumbLoader({
      maxConcurrent: 1,
      invoke: () => {
        calls += 1;
        return new Promise((resolve) => {
          gates.push(() => resolve(new Uint8Array([1])));
        });
      },
    });
    const pa = loader.load("a", "/a.jpg", "", 0);
    const pb = loader.load("b", "/b.jpg", "", 0);
    const pc = loader.load("c", "/c.jpg", "", 0);
    assert.equal(calls, 1);
    loader.release("b");
    assert.equal(await pb, null, "移除卡片立即结算其排队等待者");
    loader.release();
    assert.equal(await pa, null, "关窗立即结算在途等待者");
    assert.equal(await pc, null, "关窗结算全部排队等待者");
    assert.equal(loader.stats().inflight, 1, "真实在途保留到返回");
    gates[0]();
    await new Promise((resolve) => setTimeout(resolve, 0));
    assert.equal(urls.revoked.length, 0, "取消后的迟到结果不创建 URL");
    assert.equal(loader.stats().inflight, 0);
  } finally {
    urls.restore();
  }
});
