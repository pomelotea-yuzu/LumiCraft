// C31/T08 · 帧消费回执的受控顺序回归（D3/R02）。
// 不接真实 Tauri，只控制原始 invoke Promise 何时 settle 与 ack 何时成功。
import test from "node:test";
import assert from "node:assert/strict";
import { hasPendingFrame, withFrameAck } from "./frame_ack.js";

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

test("收全包即 ack，且不等解码或绘制", async () => {
  const frame = deferred();
  const acks = [];
  const result = withFrameAck(frame.promise, async (key) => acks.push(key), "preview:7");
  assert.strictEqual(result, frame.promise, "返回同一帧 Promise，交付顺序不变");

  frame.resolve(new ArrayBuffer(8));
  await frame.promise;
  await Promise.resolve(); // 让 then 里的 ack 微任务跑完
  assert.deepEqual(acks, ["preview:7"], "收包即确认，按请求身份归还");
});

test("外层超时后迟到成功仍确认并释放对应租约", async () => {
  const frame = deferred();
  const acks = [];
  withFrameAck(frame.promise, async (key) => acks.push(key), "preview:12");

  // 模拟外层 Promise.race 到期：外层失败，但原始 Promise 仍在途。
  const outer = Promise.race([
    frame.promise,
    new Promise((_, reject) => setTimeout(() => reject(new Error("timeout")), 5)),
  ]).catch((error) => error.message);
  assert.equal(await outer, "timeout", "外层先超时");
  assert.deepEqual(acks, [], "超时本身不发 ack、不提前退租");

  // 原始响应迟到成功：仍必须确认。
  frame.resolve(new ArrayBuffer(4));
  await frame.promise;
  await Promise.resolve();
  assert.deepEqual(acks, ["preview:12"], "迟到成功仍确认对应租约");
});

test("完全不应答时不发 ack，不提前释放", async () => {
  const frame = deferred();
  const acks = [];
  withFrameAck(frame.promise, async (key) => acks.push(key), "compare:9:1:4");
  // 原始 Promise 永不清算：ack 不应发生。
  await new Promise((resolve) => setTimeout(resolve, 10));
  assert.deepEqual(acks, [], "未应答不发 ack，租约留给实例隔离/进程退出回收");
});

test("ack 失败不阻断帧交付，但上报以便幂等补发", async () => {
  const frame = deferred();
  const errors = [];
  withFrameAck(
    frame.promise,
    async () => {
      throw new Error("ack lost");
    },
    "preview:3",
    (error) => errors.push(error.message),
  );

  const payload = new ArrayBuffer(2);
  frame.resolve(payload);
  assert.strictEqual(await frame.promise, payload, "帧交付不被 ack 失败阻断");
  await Promise.resolve();
  await Promise.resolve();
  assert.deepEqual(errors, ["ack lost"], "ack 失败上报，供按原身份幂等补发");
});

test("未应答保持 pending 可判隔离，收包后按前缀清除", async () => {
  const frame = deferred();
  withFrameAck(frame.promise, async () => {}, "preview:21");
  assert.equal(hasPendingFrame("preview:"), true, "原始 Promise 未 settle");
  assert.equal(hasPendingFrame("compare:"), false, "前缀隔离，不误判并排帧");
  await new Promise((resolve) => setTimeout(resolve, 5));
  assert.equal(hasPendingFrame("preview:"), true, "未应答不靠超时清除");

  frame.resolve(new ArrayBuffer(4));
  await frame.promise;
  await Promise.resolve();
  assert.equal(hasPendingFrame("preview:"), false, "迟到收包仍清除 pending 并 ack");
});

test("被拒请求也归还，避免拒绝路径泄漏租约", async () => {
  const frame = deferred();
  const acks = [];
  withFrameAck(frame.promise, async (key) => acks.push(key), "compare:9:0:2");
  frame.reject(new Error("stale"));
  await frame.promise.catch(() => {});
  await Promise.resolve();
  assert.deepEqual(acks, ["compare:9:0:2"], "拒绝路径同样归还对应租约");
});
