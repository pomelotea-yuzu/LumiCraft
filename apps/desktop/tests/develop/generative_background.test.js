// V4-24/1.3 · 图层生成背景入口纯逻辑回归：主体覆盖、锁层、已有背景、剪贴插入位置、
// 纯文字请求与错误提示；不含外发动作。
import test from "node:test";
import assert from "node:assert/strict";

import {
  GENERATIVE_BACKGROUND_ERROR_HINTS,
  backgroundDraftSummary,
  backgroundEntryState,
  backgroundErrorHint,
  buildBackgroundRequest,
  isContentLayer,
} from "../../src/develop/generative_background.js";

const mask = { enabled: true, object_id: "obj-1", content_id: "cnt-1" };

function treeOf(children, extra = {}) {
  return {
    root: {
      id: 0,
      name: "root",
      content: { kind: "root" },
      children,
      ...extra,
    },
  };
}

function node(id, patch = {}) {
  return {
    id,
    name: `层 ${id}`,
    content: { kind: "photo" },
    locked: false,
    mask: { ...mask },
    children: [],
    ...patch,
  };
}

test("content layer kinds are recognized", () => {
  assert.equal(isContentLayer({ content: { kind: "photo" } }), true);
  assert.equal(isContentLayer({ content: { kind: "group" } }), true);
  assert.equal(isContentLayer({ content: { kind: "adjustment" } }), false);
  assert.equal(isContentLayer({ kind: { Photo: {} } }), true);
});

test("missing selection, non-content node or missing subject coverage is blocked locally", () => {
  const tree = treeOf([node(1, { content: { kind: "adjustment" } }), node(2, { mask: null })]);
  assert.equal(backgroundEntryState(tree, null).code, "background_subject");
  assert.equal(backgroundEntryState(tree, 0).code, "background_subject");
  const effect = backgroundEntryState(tree, 1);
  assert.equal(effect.ok, false);
  assert.equal(effect.code, "background_subject");
  const noMask = backgroundEntryState(tree, 2);
  assert.equal(noMask.ok, false);
  assert.equal(noMask.code, "background_subject_mask");
  assert.match(noMask.hint, /识别主体/);
});

test("locked subject or ancestor is blocked before any request", () => {
  const lockedSelf = treeOf([node(5, { locked: true })]);
  assert.equal(backgroundEntryState(lockedSelf, 5).code, "subject_locked");
  const group = node(4, { content: { kind: "group" }, locked: true, children: [node(5)] });
  const tree = treeOf([group]);
  assert.equal(backgroundEntryState(tree, 5).code, "subject_locked");
});

test("existing background is reported as replacement at the subject's position", () => {
  const background = node(9, {
    content: { kind: "photo" },
    background_for: 3,
    mask: null,
  });
  const subject = node(3);
  const state = backgroundEntryState(treeOf([background, subject]), 3);
  assert.equal(state.ok, true);
  assert.equal(state.replacesExisting, true);
  assert.match(state.locationText, /替换现有背景层「层 9」/);
  assert.match(state.locationText, /层 3/);

  background.locked = true;
  assert.equal(backgroundEntryState(treeOf([background, subject]), 3).code, "background_locked");
});

test("clip chain determines the actual insertion location", () => {
  const anchor = node(7);
  const clipped = node(8, { clip_to: 7 });
  const subject = node(5, { clip_to: 8 });
  const state = backgroundEntryState(treeOf([anchor, clipped, subject]), 5);
  assert.equal(state.ok, true);
  assert.equal(state.replacesExisting, false);
  assert.match(state.locationText, /剪贴顺序/);
  assert.match(state.locationText, /置于「层 7」之前/);
});

test("plain subject inserts directly below the subject", () => {
  const state = backgroundEntryState(treeOf([node(1), node(2)]), 1);
  assert.equal(state.ok, true);
  assert.match(state.locationText, /新背景将插入到「层 1」正下方/);
});

test("draft request is text-only and requires description and subject", () => {
  const missing = buildBackgroundRequest({ subjectNodeId: 1, description: "   " });
  assert.equal(missing.error, GENERATIVE_BACKGROUND_ERROR_HINTS.description_required);
  const noSubject = buildBackgroundRequest({ description: "studio" });
  assert.equal(noSubject.error, GENERATIVE_BACKGROUND_ERROR_HINTS.background_subject);
  const built = buildBackgroundRequest({ subjectNodeId: 3, description: "  soft studio grey  " });
  assert.deepEqual(built.req, {
    operation: "background",
    description: "soft studio grey",
    subjectNodeId: 3,
  });
  assert.equal(built.req.maskPngBase64, undefined);
  assert.equal(built.req.protectPngBase64, undefined);
});

test("service error codes map to actionable background hints", () => {
  assert.match(backgroundErrorHint(new Error("service.generative.subject_locked")), /已锁定/);
  assert.match(backgroundErrorHint("background_locked"), /已有背景层已锁定/);
  assert.match(backgroundErrorHint(new Error("service.generative.match_locked")), /匹配调整已锁定/);
  assert.equal(backgroundErrorHint(""), "准备生成背景失败，请重试。");
});

test("draft summary highlights text-only package and output size", () => {
  const view = {
    prompt: "soft studio grey",
    send: { requestKind: "text_only", size: "1024x1024" },
  };
  assert.equal(
    backgroundDraftSummary(view),
    "纯文字请求（不发送照片、蒙版或 EXIF） · 输出 1024x1024",
  );
  assert.equal(backgroundDraftSummary(null), "");
});
