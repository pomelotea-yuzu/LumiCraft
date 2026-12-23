// V3-12 审阅 R1：连续两笔按序保留、逐笔基线、迟到结果不补回放弃笔。
import test from "node:test";
import assert from "node:assert/strict";

import { createSampledRepairQueue } from "../../src/develop/sampled_repair_queue.js";

function deferred() {
  let resolve;
  const promise = new Promise((r) => { resolve = r; });
  return { promise, resolve };
}

test("两笔按落笔顺序处理，各自取基线", async () => {
  const gate = deferred();
  const processed = [];
  const bases = [];
  let seq = 0;
  const q = createSampledRepairQueue({
    process: async (stroke, baseline) => {
      processed.push(stroke);
      bases.push(baseline);
      if (stroke === "甲") await gate.promise;
      return { ok: true };
    },
    baseline: () => ({ revision: seq++ }),
  });
  q.enqueue("甲");
  q.enqueue("乙");
  await new Promise((r) => setImmediate(r));
  assert.deepEqual(processed, ["甲"], "甲处理中被门控，乙不抢跑");
  assert.equal(bases.length, 1, "乙尚未取基线");
  gate.resolve({ ok: true });
  await new Promise((r) => setImmediate(r));
  await new Promise((r) => setImmediate(r));
  assert.deepEqual(processed, ["甲", "乙"], "甲完成后乙按序处理");
  assert.equal(bases.length, 2);
  assert.equal(q.pending(), 0);
});

test("首笔失败后第二笔仍处理", async () => {
  const processed = [];
  const q = createSampledRepairQueue({
    process: async (stroke) => {
      processed.push(stroke);
      return stroke === "甲" ? { ok: false, error: "no_source" } : { ok: true };
    },
    baseline: () => ({}),
  });
  q.enqueue("甲");
  q.enqueue("乙");
  await new Promise((r) => setImmediate(r));
  await new Promise((r) => setImmediate(r));
  assert.deepEqual(processed, ["甲", "乙"]);
});

test("放弃首笔：迟到成功不补回，乙继续", async () => {
  const gate = deferred();
  const settled = [];
  const q = createSampledRepairQueue({
    process: async (stroke) => {
      if (stroke === "甲") await gate.promise;
      return { ok: true };
    },
    baseline: () => ({}),
    onSettled: (entry, outcome) => settled.push([entry.stroke, outcome.ok]),
  });
  q.enqueue("甲");
  q.enqueue("乙");
  await new Promise((r) => setImmediate(r));
  assert.equal(q.abandon(1), true, "放弃首笔");
  gate.resolve({ ok: true });
  await new Promise((r) => setImmediate(r));
  await new Promise((r) => setImmediate(r));
  assert.deepEqual(settled, [["乙", true]], "甲的结果不结算，乙正常完成");
});

test("改源重试：原 ID 作废，新笔按序入队", async () => {
  const processed = [];
  const q = createSampledRepairQueue({
    process: async (stroke) => {
      processed.push(stroke);
      return stroke === "old" ? { ok: false } : { ok: true };
    },
    baseline: () => ({}),
  });
  q.enqueue("old");
  q.enqueue("乙");
  await new Promise((r) => setImmediate(r));
  await new Promise((r) => setImmediate(r));
  const newId = q.retry(1, "new");
  assert.ok(newId > 2, "重试得到新 ID");
  await new Promise((r) => setImmediate(r));
  assert.deepEqual(processed, ["old", "乙", "new"]);
});

test("clear 放弃全部在途", async () => {
  const gate = deferred();
  let settled = 0;
  const q = createSampledRepairQueue({
    process: async () => { await gate.promise; return { ok: true }; },
    baseline: () => ({}),
    onSettled: () => { settled++; },
  });
  q.enqueue("甲");
  q.enqueue("乙");
  await new Promise((r) => setImmediate(r));
  q.clear();
  assert.equal(q.pending(), 0);
  gate.resolve({ ok: true });
  await new Promise((r) => setImmediate(r));
  await new Promise((r) => setImmediate(r));
  assert.equal(settled, 0, "清队后没有结算");
});
