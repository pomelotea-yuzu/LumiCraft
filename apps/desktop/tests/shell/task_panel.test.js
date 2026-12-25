import test from "node:test";
import assert from "node:assert/strict";
import { acceptsResult, canRetrySync, projectBatch, projectSync, statusLabel } from "../../src/shell/task_panel.js";

test("status labels keep waiting/running distinct from published", () => {
  assert.equal(statusLabel({ status: "pending" }), "排队中");
  assert.equal(statusLabel({ status: "running" }), "进行中");
  assert.equal(statusLabel({ status: "published", fileName: "a.png" }), "已发布 · a.png");
  assert.equal(statusLabel({ status: "failed", reason: "io.publish" }), "失败（io.publish）");
  assert.equal(statusLabel({ status: "cancelled" }), "停止未交付");
});

test("project batch uses authoritative retryable and readable names", () => {
  const batch = {
    batchId: 9,
    done: false,
    stopped: false,
    items: [
      { photoId: "p1", status: "published", fileName: "A.png" },
      { photoId: "p2", status: "failed", reason: "io.publish.enospc", retryable: true, attempt: 2 },
      { photoId: "p3", status: "failed", reason: "source.changed", retryable: false, attempt: 1 },
    ],
  };
  const view = projectBatch(batch, { kind: "export", nameOf: (id) => ({ p1: "A", p2: "B", p3: "C" })[id] });
  assert.equal(view.rows[0].name, "A");
  assert.equal(view.rows[0].retryable, false);
  assert.equal(view.rows[1].retryable, true);
  assert.equal(view.rows[1].attempt, 2);
  assert.equal(view.rows[2].retryable, false);
  assert.equal(view.stoppable, true);
});

test("late/empty results cannot replace the in-flight batch", () => {
  assert.equal(acceptsResult(null, { batchId: 9 }), false);
  assert.equal(acceptsResult({ batchId: 8 }, { batchId: 9 }), false);
  assert.equal(acceptsResult({ batchId: 9, generation: 1 }, { batchId: 9, generation: 2 }), false);
  assert.equal(acceptsResult({ batchId: 9, generation: 2 }, { batchId: 9, generation: 2 }), true);
});

test("sync outcomes are separated and not reported as saved", () => {
  const batch = {
    id: 3,
    done: true,
    items: [
      { photoId: "p1", outcome: { kind: "saved" } },
      { photoId: "p2", outcome: { kind: "unchanged" } },
      { photoId: "p3", outcome: { kind: "skipped", reason: "sync.target_stale" } },
      { photoId: "p4", outcome: { kind: "failed", reason: "archive.write" } },
    ],
  };
  const view = projectSync(batch);
  assert.deepEqual(view.rows.map((r) => r.status), ["saved", "unchanged", "skipped", "failed"]);
  assert.equal(view.rows[2].label.includes("跳过"), true);
  assert.equal(view.rows[1].label, "无变化");
});

test("V4-10/11 同步任务投影保留实际落盘版本、逐项与下一步，处理中与停止未执行分开", () => {
  const processing = projectSync({
    id: 5,
    done: false,
    stopped: false,
    items: [{ photoId: "p1", outcome: { kind: "notRun" } }],
  });
  assert.equal(processing.rows[0].status, "processing");
  assert.equal(processing.rows[0].label, "处理中");
  const stopped = projectSync({
    id: 6,
    done: true,
    stopped: true,
    items: [{ photoId: "p1", outcome: { kind: "notRun" }, nextStep: "retry" }],
  });
  assert.equal(stopped.rows[0].status, "stopped");
  assert.equal(stopped.rows[0].label, "停止未执行");
  const saved = projectSync({
    id: 7,
    done: true,
    items: [{
      photoId: "p1",
      variantId: "old",
      outcome: { kind: "saved", revision: 1 },
      saved: { variantId: "copy", variantName: "同步副本 1", revision: 1, action: "newVersion" },
      applied: [{ key: "exposure.ev", status: "add" }],
      nextStep: null,
    }],
  }, { nameOf: (id, variant) => `${id}:${variant}` });
  assert.equal(saved.rows[0].status, "saved");
  assert.equal(saved.rows[0].saved.variantId, "copy");
  assert.equal(saved.rows[0].applied.length, 1);
});

test("V4-10/12 只有失败、停止未执行或目标变化行提供同批重试", () => {
  const batch = { id: 8, done: true, stopped: true };
  const projected = projectSync({
    id: 8, done: true, stopped: true,
    items: [
      { photoId: "p1", outcome: { kind: "saved" } },
      { photoId: "p2", outcome: { kind: "unchanged" } },
      { photoId: "p3", outcome: { kind: "skipped", reason: "sync.ordinary_conflict" } },
      { photoId: "p4", outcome: { kind: "notRun" } },
    ],
  });
  assert.equal(canRetrySync(batch, projected), true, "停止未执行行可重试");
  const finished = projectSync({
    id: 9, done: true, stopped: false,
    items: [
      { photoId: "p1", outcome: { kind: "saved" } },
      { photoId: "p2", outcome: { kind: "unchanged" } },
      { photoId: "p3", outcome: { kind: "skipped", reason: "sync.ordinary_conflict" } },
    ],
  });
  assert.equal(canRetrySync({ id: 9, done: true }, finished), false, "已写、无变化与显式跳过不重跑");
  const stale = projectSync({
    id: 10, done: true, stopped: false,
    items: [{ photoId: "p1", outcome: { kind: "skipped", reason: "sync.target_stale" } }],
  });
  assert.equal(canRetrySync({ id: 10, done: true }, stale), true, "目标变化行可重核重试");
});
