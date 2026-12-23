import test from "node:test";
import assert from "node:assert/strict";
import {
  addEmptyFrame,
  adoptCommit,
  adoptOpen,
  beginCommit,
  commitRequest,
  createLayoutState,
  editDocument,
  findNode,
  invalidate,
  nextIntent,
  nextNodeId,
  serializeView,
} from "../../src/layout/layout_workspace.js";

function blankDoc() {
  return {
    schema: 1,
    treeVersion: 1,
    canvasWidth: 1920,
    canvasHeight: 1080,
    background: "Transparent",
    margin: 0,
    gutter: 0,
    root: {
      nodeId: 1,
      name: "画布",
      kind: "Root",
      transform: { x: 0, y: 0, width: 100, height: 100, angleMillideg: 0, flipH: false, flipV: false },
      visible: true,
      locked: false,
      children: [],
    },
    pending: [],
  };
}

function openReceipt(revision = 1) {
  return {
    assetId: "w1",
    displayName: "作品一",
    revision,
    document: blankDoc(),
    viewState: "",
  };
}

test("adoptOpen 只接受当前意图", () => {
  const state = createLayoutState();
  const intent = nextIntent(state);
  assert.equal(adoptOpen(state, intent, openReceipt()), true);
  assert.equal(state.assetId, "w1");
  assert.equal(state.revision, 1);
  // 过期意图的回执被丢弃。
  assert.equal(adoptOpen(state, intent, openReceipt(9)), false);
  assert.equal(state.revision, 1);
});

test("提交按修订与意图推进，冲突作废", () => {
  const state = createLayoutState();
  adoptOpen(state, nextIntent(state), openReceipt());
  const intent = beginCommit(state);
  assert.ok(intent);
  assert.equal(adoptCommit(state, intent, { revision: 2 }), true);
  assert.equal(state.revision, 2);
  assert.equal(state.dirty, false);

  const intent2 = beginCommit(state);
  // 迟到/冲突回执：修订不符，作废但不推进。
  assert.equal(adoptCommit(state, intent2, { revision: 9 }), false);
  assert.equal(state.revision, 2);

  const intent3 = beginCommit(state);
  assert.equal(adoptCommit(state, intent3, { revision: 3 }), true);
  assert.equal(state.revision, 3);
});

test("invalidate 丢弃在途提交", () => {
  const state = createLayoutState();
  adoptOpen(state, nextIntent(state), openReceipt());
  const intent = beginCommit(state);
  invalidate(state, intent);
  assert.equal(adoptCommit(state, intent, { revision: 2 }), false);
  assert.equal(state.revision, 1);
});

test("editDocument 生成不可变副本并标脏", () => {
  const state = createLayoutState();
  adoptOpen(state, nextIntent(state), openReceipt());
  const before = state.document;
  editDocument(state, (doc) => {
    doc.canvasWidth = 1280;
  });
  assert.equal(state.document.canvasWidth, 1280);
  assert.equal(before.canvasWidth, 1920, "原文档未被修改");
  assert.equal(state.dirty, true);
});

test("addEmptyFrame 分配稳定节点 ID 并可查找", () => {
  const doc = blankDoc();
  assert.equal(nextNodeId(doc), 2);
  const id2 = addEmptyFrame(doc);
  const id3 = addEmptyFrame(doc);
  assert.equal(id2, 2);
  assert.equal(id3, 3);
  assert.equal(doc.root.children.length, 2);
  assert.equal(findNode(doc, id3).node_id, 3);
  assert.equal(findNode(doc, 999), null);
});

test("序列化视图状态不含修订", () => {
  const text = serializeView(createLayoutState(), {
    selection: [2],
    zoom: 2,
    panX: 10,
    panY: -5,
  });
  const parsed = JSON.parse(text);
  assert.deepEqual(parsed.selection, [2]);
  assert.equal(parsed.zoom, 2);
  assert.equal("revision" in parsed, false);
});

test("commitRequest 携带期望修订", () => {
  const state = createLayoutState();
  adoptOpen(state, nextIntent(state), openReceipt(4));
  const req = commitRequest(state, "改名");
  assert.equal(req.assetId, "w1");
  assert.equal(req.expectedRevision, 4);
  assert.equal(req.name, "改名");
  assert.equal(req.document, state.document);
});

test("无文档时 beginCommit 返回 null", () => {
  const state = createLayoutState();
  assert.equal(beginCommit(state), null);
});
