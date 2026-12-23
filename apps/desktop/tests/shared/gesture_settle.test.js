// V3-01 / review R1：松手确认先于上下文清理的守卫。
import assert from "node:assert/strict";
import { test } from "node:test";
import { createSettleGuard } from "../../src/shared/gesture_settle.js";

test("松手确认在途时，上下文切换等待它结算后再继续", async () => {
  const guard = createSettleGuard();
  let resolveCommit;
  let committed = false;
  const finishing = new Promise((resolve) => {
    resolveCommit = () => {
      committed = true;
      resolve("末值已确认");
    };
  });

  guard.track(finishing);
  assert.equal(guard.active, true, "松手后确认在途");

  let contextCleared = false;
  const contextChange = guard.beforeContextChange().then(() => {
    contextCleared = true;
  });
  // 微任务一轮后仍未清理：确认还没结束。
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(contextCleared, false, "确认未结算前不得清理上下文");

  resolveCommit();
  await contextChange;
  assert.equal(committed, true);
  assert.equal(contextCleared, true, "确认结算后才清理");
  assert.equal(guard.active, false, "结算后守卫复位");
});

test("确认失败不阻断上下文切换", async () => {
  const guard = createSettleGuard();
  const failing = Promise.reject(new Error("末值写入失败"));
  guard.track(failing);
  // beforeContextChange 吞掉错误，不向外抛。
  await guard.beforeContextChange();
  assert.equal(guard.active, false);
});

test("没有在途确认时立即返回（拖动中被打断走即时取消）", async () => {
  const guard = createSettleGuard();
  assert.equal(guard.active, false);
  let done = false;
  guard.beforeContextChange().then(() => {
    done = true;
  });
  await Promise.resolve();
  assert.equal(done, true, "无确认在途时守卫不引入等待");
});

test("只等待最后一个登记的确认（连续两次拖动）", async () => {
  const guard = createSettleGuard();
  let resolveFirst;
  let resolveSecond;
  const first = new Promise((r) => { resolveFirst = r; });
  const second = new Promise((r) => { resolveSecond = r; });
  guard.track(first);
  guard.track(second);

  let done = false;
  guard.beforeContextChange().then(() => { done = true; });
  resolveFirst();
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(done, false, "第一次确认结算不代表第二次完成");
  resolveSecond();
  await guard.beforeContextChange();
  assert.equal(done, true);
});
