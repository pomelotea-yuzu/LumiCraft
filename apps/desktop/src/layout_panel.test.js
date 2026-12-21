import test from "node:test";
import assert from "node:assert/strict";
import { createLayoutPanel } from "./layout_panel.js";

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

function receipt(revision = 1) {
  return {
    assetId: "w1",
    displayName: "作品",
    revision,
    document: blankDoc(),
    viewState: "",
  };
}

function harness(handler) {
  const calls = [];
  const statuses = [];
  const errors = [];
  const panel = createLayoutPanel({
    invoke: (name, args) => {
      calls.push({ name, args });
      return handler(name, args);
    },
    status: (s) => statuses.push(s),
    fail: (e) => errors.push(e),
  });
  return { panel, calls, statuses, errors };
}

test("createBlank 调用命令并采纳回执", async () => {
  const h = harness((name) => (name === "prod_layout_create_blank" ? receipt() : []));
  const doc = await h.panel.createBlank(1920, 1080, "作品");
  assert.equal(doc.canvasWidth, 1920);
  assert.equal(h.panel.state.assetId, "w1");
  assert.equal(h.calls[0].name, "prod_layout_create_blank");
  assert.equal(h.calls[0].args.width, 1920);
});

test("commit 用期望修订，成功后推进", async () => {
  const h = harness((name) => (name === "prod_layout_create_blank" ? receipt() : { revision: 2 }));
  await h.panel.createBlank(1920, 1080, "作品");
  h.panel.state.document.canvasWidth = 1280;
  const ok = await h.panel.commit("作品");
  assert.equal(ok, true);
  assert.equal(h.panel.state.revision, 2);
  const commit = h.calls.find((c) => c.name === "prod_layout_commit");
  assert.equal(commit.args.expectedRevision, 1);
  assert.equal(commit.args.document.canvasWidth, 1280);
});

test("commit 修订冲突作废且不推进", async () => {
  const h = harness((name) => (name === "prod_layout_create_blank" ? receipt() : { revision: 9 }));
  await h.panel.createBlank(100, 100, "作品");
  const ok = await h.panel.commit("作品");
  assert.equal(ok, false);
  assert.equal(h.panel.state.revision, 1);
  assert.equal(h.errors.length, 1);
});

test("迟到的打开回执不改变状态", async () => {
  // 第一次请求挂起，第二次请求先返回并采纳；随后第一次的旧回执到达须被丢弃。
  const pending = [];
  const h = harness(() => new Promise((resolve) => pending.push(resolve)));
  const first = h.panel.open("old");
  const second = h.panel.open("new");
  // 先结算第二次（当前意图），采纳 revision 2。
  pending[1](receipt(2));
  await second;
  assert.equal(h.panel.state.revision, 2);
  // 再结算第一次（过期意图），不应覆盖。
  pending[0](receipt(1));
  await first;
  assert.equal(h.panel.state.revision, 2, "过期意图回执被丢弃");
});

test("refreshList 缓存作品与模板", async () => {
  const h = harness((name, args) => (args.kind === "work" ? [{ assetId: "w" }] : [{ assetId: "t" }]));
  await h.panel.refreshList("work");
  await h.panel.refreshList("template");
  assert.equal(h.panel.listCache().work[0].assetId, "w");
  assert.equal(h.panel.listCache().template[0].assetId, "t");
});

test("saveTemplate 传留用清单并刷新列表", async () => {
  const h = harness((name) => (name === "prod_layout_save_template" ? { templateId: "t9" } : [{ assetId: "t9" }]));
  await h.panel.createBlank(100, 100, "作品");
  const result = await h.panel.saveTemplate("边框", {
    keepNodes: [2],
    keepManualOverrides: [[2, 1]],
  });
  assert.equal(result.templateId, "t9");
  const save = h.calls.find((c) => c.name === "prod_layout_save_template");
  assert.deepEqual(save.args.keepNodes, [2]);
  assert.deepEqual(save.args.keepManualOverrides, [[2, 1]]);
});

test("touchView 只更新视图状态不产生修订", async () => {
  const h = harness((name) => (name === "prod_layout_create_blank" ? receipt() : {}));
  await h.panel.createBlank(100, 100, "作品");
  await h.panel.touchView("zoom:2");
  assert.equal(h.panel.state.viewState, "zoom:2");
  assert.equal(h.panel.state.revision, 1);
  const touch = h.calls.find((c) => c.name === "prod_layout_touch_view");
  assert.equal(touch.args.viewState, "zoom:2");
});

test("命令抛错被 fail 捕获不崩", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_open") throw new Error("boom");
    return receipt();
  });
  const doc = await h.panel.open("bad");
  assert.equal(doc, null);
  assert.equal(h.errors.length, 1);
});
