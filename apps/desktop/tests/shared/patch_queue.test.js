// 输入交错：一在途、一可替换待办；最新完整目标与松手确认次序。
import assert from "node:assert/strict";
import { test } from "node:test";
import { createPatchQueue } from "../../src/shared/patch_queue.js";

test("在途期间只保留最新完整目标，松手先冲刷再确认", async () => {
  const sent = [];
  const events = [];
  let active = 0;
  let peak = 0;
  const queue = createPatchQueue({
    sendPatch: async (batch) => {
      active += 1;
      peak = Math.max(peak, active);
      events.push(`send:${batch.join("")}`);
      await new Promise((resolve) => setTimeout(resolve, 5));
      active -= 1;
      sent.push(batch);
    },
    commit: async () => events.push("commit"),
    requestPreview: async () => events.push("preview"),
  });

  const first = queue.apply(["A"]);
  const second = queue.apply(["B"]);
  const third = queue.apply(["C"]);
  assert.equal(first, second, "在途期间返回同一请求");
  assert.equal(second, third);
  // 松手发生在冲刷之前：只登记待确认
  const finished = queue.finish();
  await Promise.all([first, finished]);
  assert.deepEqual(sent, [["A"], ["C"]], "B 被 C 最新完整目标取代");
  assert.equal(peak, 1, "最多一个在途补丁");
  assert.equal(events.at(-1), "commit", "先冲刷最新目标再确认");
  assert.equal(events.filter((e) => e === "commit").length, 1, "恰一次确认");
});

test("无待办时确认立即执行；空批不发请求；取消清空待办", async () => {
  const events = [];
  const queue = createPatchQueue({
    sendPatch: async () => events.push("send"),
    commit: async () => events.push("commit"),
    requestPreview: async () => events.push("preview"),
  });
  await queue.apply([]);
  assert.deepEqual(events, [], "空批不触发");
  await queue.finish();
  assert.deepEqual(events, ["commit"]);

  const pending = [];
  const q2 = createPatchQueue({
    sendPatch: async (batch) => {
      pending.push(batch);
      await new Promise((resolve) => setTimeout(resolve, 5));
    },
    commit: async () => events.push("commit2"),
    requestPreview: async () => events.push("preview2"),
  });
  const run = q2.apply(["A"]);
  q2.apply(["B"]);
  q2.discard();
  await run;
  assert.deepEqual(pending, [["A"]], "取消后待办不再冲刷");
});

test("review P1：预览等待期间的松手仍被消费，恰一次确认", async () => {
  const events = [];
  const queue = createPatchQueue({
    sendPatch: async (batch) => {
      events.push(`send:${batch.join("")}`);
      await new Promise((resolve) => setTimeout(resolve, 5));
    },
    commit: async () => {
      events.push("commit");
      await new Promise((resolve) => setTimeout(resolve, 5));
    },
    requestPreview: async () => {
      events.push("preview");
      await new Promise((resolve) => setTimeout(resolve, 8));
    },
  });
  const run = queue.apply(["A"]);
  // 松手发生在 send 完成后、预览等待中：确认意图必须被消费，不能只剩登记
  setTimeout(() => queue.finish(), 2);
  await run;
  assert.ok(events.includes("commit"), "预览等待期间的松手仍确认");
  assert.equal(events.filter((e) => e === "commit").length, 1, "恰一次确认");
});

test("review P1：预览等待期间的新输入不丢失", async () => {
  const sent = [];
  const queue = createPatchQueue({
    sendPatch: async (batch) => {
      sent.push(batch.join(""));
      await new Promise((resolve) => setTimeout(resolve, 5));
    },
    commit: async () => {},
    requestPreview: async () => {
      await new Promise((resolve) => setTimeout(resolve, 8));
    },
  });
  const run = queue.apply(["A"]);
  // 预览等待期间拖动继续：新补丁必须被送出，不能被丢弃
  setTimeout(() => queue.apply(["B"]), 2);
  await run;
  assert.deepEqual(sent, ["A", "B"], "预览等待期间排队的新补丁仍发送");
});

test("review P1：补丁在途时松手，最终有效值只确认一次", async () => {
  const sent = [];
  let commits = 0;
  const queue = createPatchQueue({
    sendPatch: async (batch) => {
      sent.push(batch.join(""));
      await new Promise((resolve) => setTimeout(resolve, 5));
    },
    commit: async () => {
      commits += 1;
    },
    requestPreview: async () => {},
  });
  const run = queue.apply(["A"]);
  queue.apply(["B"]);
  const finished = queue.finish();
  await Promise.all([run, finished]);
  assert.deepEqual(sent, ["A", "B"], "冲刷最新候选");
  assert.equal(commits, 1, "最后有效值只产生一次确认");
});

test("FIX02：慢预览在途时松手立即冲刷并确认，不等旧帧画完", async () => {
  const events = [];
  let releasePreview;
  const previewGate = new Promise((resolve) => { releasePreview = resolve; });
  const queue = createPatchQueue({
    sendPatch: async (batch) => { events.push(`send:${batch.join("")}`); },
    commit: async () => { events.push("commit"); },
    requestPreview: async () => {
      events.push("preview");
      await previewGate;
    },
  });
  const run = queue.apply(["A"]);
  await new Promise((resolve) => setTimeout(resolve, 10));
  const finished = queue.finish();
  const timeout = new Promise((_, reject) =>
    setTimeout(() => reject(new Error("确认被旧预览拖住")), 300));
  await Promise.race([finished, timeout]);
  assert.equal(events.filter((e) => e === "commit").length, 1, "松手只确认一次");
  releasePreview();
  await run;
});

test("FIX02：取消立刻打断旧预览等待，且不产生确认", async () => {
  const events = [];
  let releasePreview;
  const previewGate = new Promise((resolve) => { releasePreview = resolve; });
  const queue = createPatchQueue({
    sendPatch: async () => { events.push("send"); },
    commit: async () => { events.push("commit"); },
    requestPreview: async () => {
      events.push("preview");
      await previewGate;
    },
  });
  const run = queue.apply(["A"]);
  await new Promise((resolve) => setTimeout(resolve, 10));
  queue.discard();
  const timeout = new Promise((_, reject) =>
    setTimeout(() => reject(new Error("取消被旧预览拖住")), 300));
  await Promise.race([run, timeout]);
  assert.ok(!events.includes("commit"), "取消不确认");
  releasePreview();
});

test("review P2：取消后不确认，迟到 finish 不再触发确认", async () => {
  const events = [];
  let releaseSend;
  const gate = new Promise((resolve) => { releaseSend = resolve; });
  const queue = createPatchQueue({
    sendPatch: async () => {
      events.push("send");
      await gate;
    },
    commit: async () => events.push("commit"),
    requestPreview: async () => events.push("preview"),
  });
  const run = queue.apply(["A"]);
  queue.discard();
  queue.finish();
  releaseSend();
  await run;
  assert.deepEqual(events, ["send", "preview"], "取消优先：不确认，回预览");
});
