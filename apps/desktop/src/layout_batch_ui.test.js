import test from "node:test";
import assert from "node:assert/strict";
import {
  allRowIds,
  confirmableRows,
  createBatchDraft,
  excludeRow,
  markUnusable,
  overrideFraming,
  restoreRow,
} from "./layout_batch_ui.js";

const pending = [
  { contentId: "cid-a", variantId: "", revision: 2, displayName: "甲", binding: { content_id: "cid-a" } },
  { contentId: "cid-b", variantId: "v1", revision: 5, displayName: "乙", binding: { content_id: "cid-b" } },
  { contentId: "cid-c", variantId: "", revision: 1, displayName: "丙", binding: null },
];

test("行 ID 与照片身份分离且稳定", () => {
  const d = createBatchDraft("d1", "tpl", "组图A", pending);
  assert.deepEqual(allRowIds(d), ["d1:r0", "d1:r1", "d1:r2"]);
  assert.equal(d.rows[0].contentId, "cid-a");
  // 同照片身份占两行时行 ID 仍不同。
  const d2 = createBatchDraft("d1", "tpl", "组图A", [pending[0], pending[0]]);
  assert.notEqual(d2.rows[0].rowId, d2.rows[1].rowId);
});

test("排除可恢复，重复排除返回 false", () => {
  const d = createBatchDraft("d1", "tpl", "组图A", pending);
  assert.equal(excludeRow(d, "d1:r0"), true);
  assert.equal(excludeRow(d, "d1:r0"), false, "重复排除不改状态");
  assert.equal(excludeRow(d, "missing"), false);
  assert.equal(restoreRow(d, "d1:r0"), true);
  assert.equal(restoreRow(d, "d1:r0"), false);
});

test("逐行取景覆盖只改显式字段", () => {
  const d = createBatchDraft("d1", "tpl", "组图A", pending);
  assert.equal(overrideFraming(d, "d1:r0", { centerX: 320 }), true);
  assert.deepEqual(d.rows[0].framing, {
    fit: "Fill", scalePercent: 100, centerX: 320, centerY: 500,
  });
  overrideFraming(d, "d1:r0", { fit: "Adapt" });
  assert.equal(d.rows[0].framing.fit, "Adapt");
  assert.equal(d.rows[0].framing.centerX, 320, "之前的覆盖保留");
  assert.equal(overrideFraming(d, "missing", { fit: "Fill" }), false);
});

test("确认清单排除无绑定/被排除/不可用行", () => {
  const d = createBatchDraft("d1", "tpl", "组图A", pending);
  let rows = confirmableRows(d);
  assert.deepEqual(rows.map((r) => r.rowId), ["d1:r0", "d1:r1"], "丙无绑定不入清单");
  excludeRow(d, "d1:r0");
  rows = confirmableRows(d);
  assert.deepEqual(rows.map((r) => r.rowId), ["d1:r1"]);
  restoreRow(d, "d1:r0");
  markUnusable(d, "d1:r0", "来源失联");
  rows = confirmableRows(d);
  assert.deepEqual(rows.map((r) => r.rowId), ["d1:r1"]);
  assert.equal(d.rows[0].reason, "来源失联");
  assert.equal(d.rows[0].binding, null, "不可用行清空绑定防误用");
});

test("确认清单携带逐行取景覆盖", () => {
  const d = createBatchDraft("d1", "tpl", "组图A", pending);
  overrideFraming(d, "d1:r1", { centerY: 200 });
  const row = confirmableRows(d).find((r) => r.rowId === "d1:r1");
  assert.equal(row.framing.centerY, 200);
  assert.equal(row.contentId, "cid-b");
});

test("顺序即出片顺序", () => {
  const d = createBatchDraft("d1", "tpl", "组图A", [pending[2], pending[0], pending[1]]);
  const ids = confirmableRows(d).map((r) => r.rowId);
  assert.deepEqual(ids, ["d1:r1", "d1:r2"], "无绑定的 r0 被跳过，其余按加入顺序");
});
