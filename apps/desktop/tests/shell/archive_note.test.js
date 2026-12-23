import test from "node:test";
import assert from "node:assert/strict";
import { archiveNoteText } from "../../src/shell/archive_note.js";

test("V3-04/1.3 受限配方提示引导选其他版本或从原片另建", () => {
  const inc = archiveNoteText({ kind: "incompatible", reason: "schema_too_new" });
  assert.match(inc, /存档不可用/);
  assert.match(inc, /切换/, "应引导切换方案");
  assert.match(inc, /另建/, "应引导从原片另建");

  const src = archiveNoteText({ kind: "source-changed", records: 2 });
  assert.match(src, /切换/);
  assert.match(src, /另建/);
});

test("V3-04/1.3 其余查档结论文案保持不变", () => {
  assert.equal(archiveNoteText({ kind: "restored", revision: 7 }), "已接回第 7 版编辑");
  assert.equal(archiveNoteText({ kind: "fresh" }), "首次编辑这张照片");
  assert.equal(archiveNoteText({ kind: "detached" }), "未接入存档");
  assert.match(
    archiveNoteText({ kind: "detached", attachError: "no_archive" }),
    /本次编辑不会写入/
  );
  // 未知 kind 安全回退，不抛错
  assert.equal(archiveNoteText({ kind: "bogus" }), "未接入存档");
});
