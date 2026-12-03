// 输入交错：一在途、一可替换待办；最新完整目标与松手确认次序。
import assert from "node:assert/strict";
import { test } from "node:test";
import { createPatchQueue } from "./patch_queue.js";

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
