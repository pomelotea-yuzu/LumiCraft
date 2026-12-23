import test from "node:test";
import assert from "node:assert/strict";
import { createNavigationQueue } from "../../src/culling/navigation_queue.js";

function deferred() {
  let resolve;
  const promise = new Promise((res) => { resolve = res; });
  return { promise, resolve };
}

test("顺序导航逐个执行；在途时合并尚未开始的目标，只保留最后一次", async () => {
  const calls = [];
  const gates = [];
  const queue = createNavigationQueue(async (target) => {
    calls.push(target);
    const gate = deferred();
    gates.push(gate);
    return gate.promise;
  });
  const first = queue.request("a");
  await Promise.resolve();
  assert.deepEqual(calls, ["a"]);
  // 在途期间快速点下一张/上一张：尚未开始的目标合并为最后一次。
  queue.request("b");
  queue.request("c");
  assert.equal(queue.pending, "c");
  gates[0].resolve("done");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(calls, ["a", "c"], "合并掉中间目标 b");
  gates[1].resolve("done");
  assert.equal(await first, "done");
  assert.equal(queue.running, false);
});

test("守门取消或打不开（stay）时停留当前并丢弃排队目标", async () => {
  const calls = [];
  const gate = deferred();
  const queue = createNavigationQueue(async (target) => {
    calls.push(target);
    return target === "a" ? gate.promise : "done";
  });
  const first = queue.request("a");
  await Promise.resolve();
  queue.request("b");
  queue.request("c");
  gate.resolve("stay");
  assert.equal(await first, "stay");
  assert.deepEqual(calls, ["a"], "取消离页后不再执行排队目标");
  assert.equal(queue.pending, null);
});

test("换来源 clear 后丢弃旧排队与旧结果，新来源请求仍可继续", async () => {
  const calls = [];
  const gates = new Map();
  const queue = createNavigationQueue(async (target) => {
    calls.push(target);
    const gate = deferred();
    gates.set(target, gate);
    return gate.promise;
  });
  const oldRun = queue.request("old-a");
  await Promise.resolve();
  queue.request("old-b");
  queue.clear();
  queue.request("new-a");
  gates.get("old-a").resolve("done");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(calls, ["old-a", "new-a"], "旧来源的迟到结果不吞掉新来源请求");
  gates.get("new-a").resolve("done");
  assert.equal(await oldRun, "done");
  assert.equal(queue.running, false);
});

test("运行抛错按停留处理，不抛出也不继续排队", async () => {
  const calls = [];
  const queue = createNavigationQueue(async (target) => {
    calls.push(target);
    if (target === "bad") throw new Error("io.open");
    return "done";
  });
  assert.equal(await queue.request("bad"), "stay");
  assert.equal(await queue.request("next"), "done");
  assert.deepEqual(calls, ["bad", "next"]);
});
