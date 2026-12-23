import test from "node:test";
import assert from "node:assert/strict";
import { acceptsResult, projectBatch, projectSync, statusLabel } from "../../src/shell/task_panel.js";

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
