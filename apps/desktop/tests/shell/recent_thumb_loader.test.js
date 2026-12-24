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
