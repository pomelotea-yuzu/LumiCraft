import test from "node:test";
import assert from "node:assert/strict";
import { sourcePathAfterOpen } from "../../src/shared/session_open.js";

test("V3-04/1.3 打开成功才接替候选路径", () => {
  assert.equal(
    sourcePathAfterOpen("/a/原片.NEF", { ok: true, path: "/b/新片.CR3" }),
    "/b/新片.CR3"
  );
});

test("V3-04/1.3 打开失败保留原路径（R1：坏片不改当前会话路径）", () => {
  assert.equal(
    sourcePathAfterOpen("/a/原片.NEF", { ok: false }),
    "/a/原片.NEF"
  );
  // 空白态失败仍是空白态
  assert.equal(sourcePathAfterOpen(null, { ok: false }), null);
  assert.equal(sourcePathAfterOpen(null, { ok: true, path: "/b/新片.CR3" }), "/b/新片.CR3");
});

test("V3-04/1.3 过期打开回执被丢弃（R1：快速连开只认最新）", async () => {
  const { createOpenSequence } = await import("../../src/shared/session_open.js");
  const seq = createOpenSequence();
  const a = seq.next();
  const b = seq.next();
  assert.equal(seq.isCurrent(b), true, "最新序号有效");
  assert.equal(seq.isCurrent(a), false, "旧序号过期，其回执应被丢弃");
  const c = seq.next();
  assert.equal(seq.isCurrent(b), false, "又发起一次后，前一次也过期");
  assert.equal(seq.isCurrent(c), true);
});
