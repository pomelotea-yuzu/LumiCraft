import test from "node:test";
import assert from "node:assert/strict";
import { createLayoutPanel } from "../../src/layout/layout_panel.js";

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

function frameDoc(revision = 2) {
  const doc = blankDoc();
  doc.root.children.push({
    node_id: 2,
    name: "照片框 2",
    kind: {
      Frame: {
        framing: { fit: "Fill", scale_percent: 100, center_x_permille: 500, center_y_permille: 500 },
        border: {},
        binding: null,
        mask: null,
      },
    },
    transform: { x: 0, y: 0, width: 320, height: 240, angle_millideg: 0, flip_h: false, flip_v: false },
    visible: true,
    locked: false,
    children: [],
  });
  return { assetId: "w1", displayName: "作品", revision, document: doc, viewState: "" };
}

function harness(handler, readCuration) {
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
    readCuration: readCuration || (() => null),
  });
  return { panel, calls, statuses, errors };
}

test("createBlank 调用命令并采纳回执", async () => {
  const h = harness((name) => (name === "prod_layout_create_blank" ? receipt() : []));
  const doc = await h.panel.createBlank(1920, 1080, "作品");
  assert.equal(doc.canvasWidth, 1920);
  assert.equal(h.panel.state.assetId, "w1");
  assert.equal(h.calls[0].name, "prod_layout_create_blank");
  assert.equal(h.calls[0].args.req.width, 1920);
});

test("commit 用期望修订，成功后推进", async () => {
  const h = harness((name) => (name === "prod_layout_create_blank" ? receipt() : { revision: 2 }));
  await h.panel.createBlank(1920, 1080, "作品");
  h.panel.state.document.canvasWidth = 1280;
  const ok = await h.panel.commit("作品");
  assert.equal(ok, true);
  assert.equal(h.panel.state.revision, 2);
  const commit = h.calls.find((c) => c.name === "prod_layout_commit");
  assert.equal(commit.args.req.expectedRevision, 1);
  assert.equal(commit.args.req.document.canvasWidth, 1280);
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
  assert.deepEqual(save.args.req.keepNodes, [2]);
  assert.deepEqual(save.args.req.keepManualOverrides, [[2, 1]]);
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

test("assembleGlyphs 调用字形命令并回退字体提示", async () => {
  const layout = { lineCount: 1, missingGlyphs: 0, fontsUsed: ["Helvetica", "PingFangSC"] };
  const h = harness((name) => (name === "prod_layout_glyphs" ? layout : receipt()));
  const result = await h.panel.assembleGlyphs({
    lines: ["ISO 400"],
    fontFamily: "Helvetica",
    fontSize: 24,
    maxWidth: 300,
  });
  assert.equal(result, layout);
  const call = h.calls.find((c) => c.name === "prod_layout_glyphs");
  assert.deepEqual(call.args.req.lines, ["ISO 400"]);
  assert.equal(call.args.req.maxWidth, 300);
});

test("addTextLayer 缺字时不落文档", async () => {
  const h = harness((name) =>
    name === "prod_layout_glyphs"
      ? { lineCount: 1, missingGlyphs: 2, fontsUsed: [] }
      : name === "prod_layout_create_blank"
        ? receipt()
        : { revision: 2 },
  );
  await h.panel.createBlank(800, 600, "作品");
  const result = await h.panel.addTextLayer({
    text: "缺字文本",
    fontFamily: "X",
    fontSize: 24,
    width: 640,
    height: 80,
  });
  assert.equal(result.ok, false);
  assert.equal(result.reason, "missingGlyphs");
  assert.equal(h.panel.state.document.root.children.length, 0, "不落文字层");
});

test("addTextLayer 无缺字时提交文字层", async () => {
  const h = harness((name) =>
    name === "prod_layout_glyphs"
      ? { lineCount: 1, missingGlyphs: 0, fontsUsed: ["Helvetica"] }
      : name === "prod_layout_create_blank"
        ? receipt()
        : { revision: 2 },
  );
  await h.panel.createBlank(800, 600, "作品");
  const result = await h.panel.addTextLayer({
    text: "ISO 400\nabc",
    fontFamily: "Helvetica",
    fontSize: 20,
    width: 640,
    height: 80,
  });
  assert.equal(result.ok, true);
  assert.equal(h.panel.state.revision, 2);
  assert.equal(h.panel.state.document.root.children.length, 1);
  const child = h.panel.state.document.root.children[0];
  assert.equal(child.kind.Text.lines.length, 2);
});

test("editFrame 部分更新取景与变换并刷新到新修订", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return frameDoc(1);
    if (name === "prod_layout_edit_frame") return { revision: 2 };
    if (name === "prod_layout_open") return frameDoc(2);
    return receipt();
  });
  await h.panel.createBlank(1000, 800, "作品");
  const call = h.calls.find((c) => c.name === "prod_layout_edit_frame");
  assert.equal(call, undefined);
  const ok = await h.panel.editFrame(2, {
    framing: { fit: "Adapt", center_x_permille: 300 },
    transform: { x: 80 },
  });
  assert.equal(ok, true);
  const edit = h.calls.find((c) => c.name === "prod_layout_edit_frame");
  assert.equal(edit.args.req.nodeId, 2);
  assert.equal(edit.args.req.expectedRevision, 1);
  assert.deepEqual(edit.args.req.edit.transform, { x: 80 });
  assert.equal(h.panel.state.revision, 2);
});

test("editFrame 无画框时拒绝且不发命令", async () => {
  const h = harness((name) => (name === "prod_layout_create_blank" ? receipt() : { revision: 2 }));
  await h.panel.createBlank(1000, 800, "作品");
  const ok = await h.panel.editFrame(null, { transform: { x: 10 } });
  assert.equal(ok, false);
  assert.equal(h.calls.some((c) => c.name === "prod_layout_edit_frame"), false);
  assert.equal(h.errors.length, 1);
});

test("replaceBinding 传 null 清空走同一命令", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return frameDoc(1);
    if (name === "prod_layout_replace_binding") return { revision: 2 };
    if (name === "prod_layout_open") return frameDoc(2);
    return receipt();
  });
  await h.panel.createBlank(1000, 800, "作品");
  const ok = await h.panel.replaceBinding(2, null, "撤销换片");
  assert.equal(ok, true);
  const call = h.calls.find((c) => c.name === "prod_layout_replace_binding");
  assert.equal(call.args.req.binding, null);
  assert.equal(call.args.req.name, "撤销换片");
});

test("placePending 按待放栏索引放入空框", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return frameDoc(1);
    if (name === "prod_layout_place_pending") return { revision: 2 };
    if (name === "prod_layout_open") return frameDoc(2);
    return receipt();
  });
  await h.panel.createBlank(1000, 800, "作品");
  const binding = { content_id: "cid-a", revision: 2, crop_width: 600, crop_height: 400 };
  const ok = await h.panel.placePending(0, 2, binding, "放入甲");
  assert.equal(ok, true);
  const call = h.calls.find((c) => c.name === "prod_layout_place_pending");
  assert.equal(call.args.req.pendingIndex, 0);
  assert.equal(call.args.req.nodeId, 2);
  assert.equal(call.args.req.binding.content_id, "cid-a");
});

test("placePendingByContent 按待放栏索引与服务解析命令放入画框", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return frameDoc(1);
    if (name === "prod_layout_place_pending_by_content") return { revision: 2 };
    if (name === "prod_layout_open") return frameDoc(2);
    return receipt();
  });
  await h.panel.createBlank(1000, 800, "作品");
  const ok = await h.panel.placePendingByContent(1, 2, "放入甲");
  assert.equal(ok, true);
  const call = h.calls.find((c) => c.name === "prod_layout_place_pending_by_content");
  assert.equal(call.args.req.pendingIndex, 1);
  assert.equal(call.args.req.nodeId, 2);
  assert.equal(call.args.req.name, "放入甲");
});

test("bringFromCuration 按勾选顺序一次带入待放栏", async () => {
  const view = {
    entries: [
      { photoId: "p1", contentId: "cid-a", revision: 2, name: "甲" },
      { photoId: "p2", contentId: "cid-b", revision: 5, name: "乙" },
      { photoId: "p3", contentId: "cid-c", revision: 1, name: "丙" },
    ],
    selectedIds: ["p2", "p1"],
  };
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return frameDoc(1);
    if (name === "prod_layout_add_pending_batch") return { revision: 2 };
    if (name === "prod_layout_open") return frameDoc(2);
    return receipt();
  }, () => view);
  await h.panel.createBlank(1000, 800, "作品");
  const ok = await h.panel.bringFromCuration("组图带入");
  assert.equal(ok, true);
  const call = h.calls.find((c) => c.name === "prod_layout_add_pending_batch");
  assert.equal(call.args.req.photos.length, 2);
  // 按 entries 顺序（确认顺序）带入，不按勾选集合的无序顺序。
  assert.deepEqual(call.args.req.photos.map((p) => p.contentId), ["cid-a", "cid-b"]);
  assert.equal(call.args.req.photos[0].revision, 2);
  assert.ok(h.statuses.some((s) => String(s).includes("带入 2 张")));
});

test("bringFromCuration 空范围或缺身份时拒绝且不发命令", async () => {
  const h1 = harness((name) => (name === "prod_layout_create_blank" ? frameDoc(1) : { revision: 2 }), () => ({ entries: [] }));
  await h1.panel.createBlank(1000, 800, "作品");
  assert.equal(await h1.panel.bringFromCuration(), false);
  assert.equal(h1.calls.some((c) => c.name === "prod_layout_add_pending_batch"), false);

  const h2 = harness((name) => (name === "prod_layout_create_blank" ? frameDoc(1) : { revision: 2 }),
    () => ({ entries: [{ photoId: "p1" }] }));
  await h2.panel.createBlank(1000, 800, "作品");
  assert.equal(await h2.panel.bringFromCuration(), false);
  assert.equal(h2.calls.some((c) => c.name === "prod_layout_add_pending_batch"), false);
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

test("navigate 撤销采纳恢复的快照并推进修订", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return receipt(1);
    if (name === "prod_layout_navigate") return receipt(2);
    return [];
  });
  await h.panel.createBlank(1920, 1080, "作品");
  const ok = await h.panel.navigate("undo");
  assert.equal(ok, true);
  assert.equal(h.panel.state.revision, 2);
  const call = h.calls.find((c) => c.name === "prod_layout_navigate");
  assert.equal(call.args.direction, "undo");
  assert.equal(call.args.expectedRevision, 1);
});

test("navigate 栈空返回 null 时报告无历史且不改状态", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return receipt(1);
    if (name === "prod_layout_navigate") return null;
    return [];
  });
  await h.panel.createBlank(1920, 1080, "作品");
  assert.equal(await h.panel.navigate("redo"), false);
  assert.equal(h.panel.state.revision, 1);
});

test("navigate 迟到回执按意图丢弃", async () => {
  let first = true;
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return receipt(1);
    if (name === "prod_layout_navigate") {
      if (first) { first = false; return receipt(2); }
      return receipt(3);
    }
    return [];
  });
  await h.panel.createBlank(1920, 1080, "作品");
  const p = h.panel.navigate("undo");
  // 在回执抵达前切走意图，模拟切作品/重开。
  h.panel.state.intent += 1;
  assert.equal(await p, false);
  assert.equal(h.panel.state.revision, 1);
});

test("buildGrid 调用来源解析命令并采纳回执", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return receipt(1);
    if (name === "prod_layout_build_grid_from_source") return { frameIds: [2, 3], emptySlots: [], overflow: 0 };
    if (name === "prod_layout_open") return receipt(2);
    return [];
  });
  await h.panel.createBlank(1920, 1080, "作品");
  const report = await h.panel.buildGrid({ rows: 2, columns: 3, margin: 10, gutter: 5 });
  assert.deepEqual(report.frameIds, [2, 3]);
  const call = h.calls.find((c) => c.name === "prod_layout_build_grid_from_source");
  assert.equal(call.args.req.rows, 2);
  assert.equal(call.args.req.columns, 3);
  assert.equal(call.args.req.expectedRevision, 1);
});

test("rearrange 传节点与槽位并在成功后刷新", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return receipt(1);
    if (name === "prod_layout_rearrange") return { revision: 2 };
    if (name === "prod_layout_open") return receipt(2);
    return [];
  });
  await h.panel.createBlank(1920, 1080, "作品");
  const slots = [{ x: 0, y: 0, width: 100, height: 100 }];
  assert.equal(await h.panel.rearrange([2], slots), true);
  const call = h.calls.find((c) => c.name === "prod_layout_rearrange");
  assert.deepEqual(call.args.req.nodeIds, [2]);
  assert.deepEqual(call.args.req.slotTransforms, slots);
});

test("previewTemplate 不写盘，返回清理清单", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return receipt(1);
    if (name === "prod_layout_preview_template") {
      return { emptiedFrames: [2], removedNodes: [], clearedAutoFields: 3, clearedPending: 2, document: { slices: { rows: 2, columns: 2 } } };
    }
    return [];
  });
  await h.panel.createBlank(1920, 1080, "作品");
  const preview = await h.panel.previewTemplate();
  assert.deepEqual(preview.emptiedFrames, [2]);
  assert.equal(preview.clearedPending, 2);
  const call = h.calls.find((c) => c.name === "prod_layout_preview_template");
  assert.ok(call, "调用了预览命令");
  assert.equal(h.calls.some((c) => c.name === "prod_layout_save_template"), false, "预览不写盘");
});

test("adoptForeground 传确切绑定与覆盖引用并采纳回执", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return receipt(1);
    if (name === "prod_layout_adopt_foreground") return { revision: 2, nodeId: 10 };
    if (name === "prod_layout_open") return receipt(2);
    return [];
  });
  await h.panel.createBlank(1920, 1080, "作品");
  const binding = { content_id: "abc", variant_id: "", revision: 3 };
  const mask = { object_id: "obj", content_id: "hash", enabled: true, inset: 0, feather: 0 };
  const r = await h.panel.adoptForeground(2, binding, mask, null, "主体");
  assert.equal(r.nodeId, 10);
  const call = h.calls.find((c) => c.name === "prod_layout_adopt_foreground");
  assert.equal(call.args.req.sourceFrameId, 2);
  assert.deepEqual(call.args.req.mask, mask);
});

test("editForeground 传 transform 部分更新", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return receipt(1);
    if (name === "prod_layout_edit_foreground") return { revision: 2 };
    if (name === "prod_layout_open") return receipt(2);
    return [];
  });
  await h.panel.createBlank(1920, 1080, "作品");
  assert.equal(await h.panel.editForeground(10, { transform: { x: 100 } }), true);
  const call = h.calls.find((c) => c.name === "prod_layout_edit_foreground");
  assert.deepEqual(call.args.req.edit, { transform: { x: 100 } });
});

test("foregroundCandidates 回显候选覆盖与作品/绑定身份，foregroundDiagnostics 返回逐层诊断", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return receipt(1);
    if (name === "prod_layout_foreground_candidates") {
      return {
        assetId: "w1",
        revision: 1,
        frameId: 2,
        bindingKey: "bk",
        candidates: [
          { objectId: "o1", contentId: "h1", kind: "subject", gridWidth: 16, gridHeight: 24, preview: [1, 2] },
        ],
        note: "",
      };
    }
    if (name === "prod_layout_foreground_diagnostics") {
      return [{ nodeId: 10, resolvable: false, reason: "layout.mask_missing" }];
    }
    return [];
  });
  await h.panel.createBlank(1920, 1080, "作品");
  const list = await h.panel.foregroundCandidates(2);
  assert.equal(list.assetId, "w1");
  assert.equal(list.revision, 1);
  assert.equal(list.bindingKey, "bk");
  assert.equal(list.candidates[0].objectId, "o1");
  const call = h.calls.find((c) => c.name === "prod_layout_foreground_candidates");
  assert.equal(call.args.assetId, "w1");
  assert.equal(call.args.frameId, 2);
  const diag = await h.panel.foregroundDiagnostics();
  assert.equal(diag[0].reason, "layout.mask_missing");
  assert.equal(h.calls.find((c) => c.name === "prod_layout_foreground_diagnostics").args.assetId, "w1");
});

test("adoptForeground 可带候选取得时的期望修订（旧候选由服务拒绝）", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return receipt(1);
    if (name === "prod_layout_adopt_foreground") return { revision: 2, nodeId: 10 };
    if (name === "prod_layout_open") return receipt(2);
    return [];
  });
  await h.panel.createBlank(1920, 1080, "作品");
  const binding = { content_id: "abc", variant_id: "", revision: 3 };
  const mask = { object_id: "brush:2", content_id: "hash", enabled: true, inset: 0, feather: 0 };
  await h.panel.adoptForeground(2, binding, mask, null, "主体", 1);
  const call = h.calls.find((c) => c.name === "prod_layout_adopt_foreground");
  assert.equal(call.args.req.expectedRevision, 1, "使用候选取得时的作品修订而非当前修订");
});

test("setSlices 写入行列留隙并采纳回执", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return receipt(1);
    if (name === "prod_layout_set_slices") return { revision: 2 };
    if (name === "prod_layout_open") return receipt(2);
    return [];
  });
  await h.panel.createBlank(1920, 1080, "作品");
  assert.equal(await h.panel.setSlices(3, 4, 8), true);
  const call = h.calls.find((c) => c.name === "prod_layout_set_slices");
  assert.equal(call.args.req.rows, 3);
  assert.equal(call.args.req.columns, 4);
  assert.equal(call.args.req.gutter, 8);
});

test("slicePlan 返回尺寸与出片行", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return receipt(1);
    if (name === "prod_layout_slice_plan") return { targetWidth: 1600, targetHeight: 1200, lines: [{ ordinal: 1, fileName: "拼图_1.png" }], jpegQuality: 92 };
    return [];
  });
  await h.panel.createBlank(1920, 1080, "作品");
  const plan = await h.panel.slicePlan(1600, "拼图");
  assert.equal(plan.targetWidth, 1600);
  assert.equal(plan.lines[0].fileName, "拼图_1.png");
  const call = h.calls.find((c) => c.name === "prod_layout_slice_plan");
  assert.equal(call.args.longEdge, 1600);
});

test("setSliceOrder 传排列并采纳回执", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return receipt(1);
    if (name === "prod_layout_set_slice_order") return { revision: 2 };
    if (name === "prod_layout_open") return receipt(2);
    return [];
  });
  await h.panel.createBlank(1920, 1080, "作品");
  assert.equal(await h.panel.setSliceOrder([3, 2, 1, 0]), true);
  const call = h.calls.find((c) => c.name === "prod_layout_set_slice_order");
  assert.deepEqual(call.args.req.order, [3, 2, 1, 0]);
});

test("acceptTicket 校验共享对象后接纳", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_accept_ticket") return { ok: true, batchId: "b1" };
    return [];
  });
  const ticket = { batchId: "b1", scene: {}, rows: [] };
  assert.equal(await h.panel.acceptTicket(ticket, ["src", "obj"]), true);
  const call = h.calls.find((c) => c.name === "prod_layout_accept_ticket");
  assert.deepEqual(call.args.req.available, ["src", "obj"]);
});

test("tickets 与 advanceTicket 驱动续跑与取消", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_tickets") return [{ batchId: "b1", rows: [] }];
    if (name === "prod_layout_advance_ticket") return { batchId: "b1", rows: [] };
    return [];
  });
  const list = await h.panel.tickets();
  assert.equal(list[0].batchId, "b1");
  const t = await h.panel.advanceTicket("b1", "resume");
  assert.equal(t.batchId, "b1");
  const call = h.calls.find((c) => c.name === "prod_layout_advance_ticket");
  assert.equal(call.args.req.action, "resume");
  assert.equal(call.args.req.rowId, null);
});

test("exportPrecheck 与 exportWhole 传冻结输入并返回票", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return receipt(1);
    if (name === "prod_layout_export_precheck") {
      return { width: 320, height: 240, format: "png", fileName: "作品.png", sourceRefs: ["source:a"], glyphRefs: ["glyph:2:x"] };
    }
    if (name === "prod_layout_export_start") {
      return { batchId: "lt1", targetDir: "/out", rows: [{ rowId: "lt1:r1", fileName: "作品.png", state: "published", bytes: 123, width: 320, height: 240 }] };
    }
    return [];
  });
  await h.panel.createBlank(1920, 1080, "作品");
  const plan = await h.panel.exportPrecheck("/out", 320, "png", "作品");
  assert.equal(plan.fileName, "作品.png");
  const ticket = await h.panel.exportWhole("/out", 320, "png", "作品");
  assert.equal(ticket.rows[0].state, "published");
  const pre = h.calls.find((c) => c.name === "prod_layout_export_precheck");
  assert.equal(pre.args.req.assetId, "w1");
  assert.equal(pre.args.req.targetDir, "/out");
  assert.equal(pre.args.req.longEdge, 320);
  const start = h.calls.find((c) => c.name === "prod_layout_export_start");
  assert.equal(start.args.req.format, "png");
  assert.equal(start.args.req.baseName, "作品");
});

test("exportContinue 走正式续跑命令并回传最新票", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_export_continue") {
      return { batchId: "lt1", targetDir: "/out", rows: [{ rowId: "lt1:r1", fileName: "作品.png", state: "published", bytes: 123 }] };
    }
    return [];
  });
  const t = await h.panel.exportContinue("lt1");
  assert.equal(t.rows[0].bytes, 123);
  assert.equal(h.calls[0].name, "prod_layout_export_continue");
  assert.equal(h.calls[0].args.batchId, "lt1");
});

test("重排层序仅在回执成功后更新确认文档，失败保留原层序", async () => {
  const twoFrames = () => {
    const r = frameDoc(2);
    r.document.root.children.push({
      ...structuredClone(r.document.root.children[0]),
      node_id: 3,
      name: "照片框 3",
    });
    return r;
  };
  let fail = true;
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return twoFrames();
    if (name === "prod_layout_commit") {
      if (fail) throw new Error("commit.failed");
      return { revision: 3 };
    }
    return receipt();
  });
  await h.panel.createBlank(1000, 800, "作品");
  assert.deepEqual(h.panel.state.document.root.children.map((n) => n.node_id), [2, 3]);
  // 失败回执：不提前改确认文档，也不推进修订。
  assert.equal(await h.panel.moveLayer(2, [3, 2]), false);
  assert.deepEqual(h.panel.state.document.root.children.map((n) => n.node_id), [2, 3]);
  assert.equal(h.panel.state.revision, 2);
  assert.equal(h.panel.state.dirty, false);
  // 成功回执：发送重排后的完整文档并采纳到正式文档。
  fail = false;
  assert.equal(await h.panel.moveLayer(2, [3, 2]), true);
  const commit = h.calls.filter((c) => c.name === "prod_layout_commit").at(-1);
  assert.deepEqual(commit.args.req.document.root.children.map((n) => n.node_id), [3, 2]);
  assert.equal(commit.args.req.expectedRevision, 2);
  assert.deepEqual(h.panel.state.document.root.children.map((n) => n.node_id), [3, 2]);
  assert.equal(h.panel.state.revision, 3);
  // 无变化不产生提交。
  const callsBefore = h.calls.length;
  assert.equal(await h.panel.moveLayer(2, [3, 2]), false);
  assert.equal(h.calls.length, callsBefore);
});

test("添加文字回执失败保留确认文档，取景零值原样提交", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return frameDoc(2);
    if (name === "prod_layout_glyphs") return { lineCount: 1, missingGlyphs: 0, fontsUsed: ["system"] };
    if (name === "prod_layout_commit") throw new Error("layout.write_failed");
    return receipt();
  });
  await h.panel.createBlank(800, 600, "作品");
  const result = await h.panel.addTextLayer({ text: "标题", fontFamily: "system", fontSize: 24, width: 320, height: 40 });
  assert.equal(result, null);
  assert.equal(h.panel.state.document.root.children.length, 1, "失败不落文字层");
  assert.equal(h.panel.state.revision, 2);

  const h2 = harness((name) => {
    if (name === "prod_layout_create_blank") return frameDoc(1);
    if (name === "prod_layout_edit_frame") return { revision: 2 };
    if (name === "prod_layout_open") return frameDoc(2);
    return receipt();
  });
  await h2.panel.createBlank(1000, 800, "作品");
  assert.equal(await h2.panel.editFrame(2, {
    framing: { fit: "Adapt", center_x_permille: 0, center_y_permille: 0 },
  }), true);
  const edit = h2.calls.find((c) => c.name === "prod_layout_edit_frame");
  assert.equal(edit.args.req.edit.framing.center_x_permille, 0, "取景零值原样提交");
  assert.equal(edit.args.req.edit.framing.center_y_permille, 0);
});

test("编辑回执修订不符时报告冲突并重读确认画面（V4-19 任务8）", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return frameDoc(1);
    if (name === "prod_layout_edit_frame") return { revision: 9 };
    // 写入判定失败：重读恢复最后一次确认文档及画面。
    return frameDoc(1);
  });
  await h.panel.createBlank(1000, 800, "作品");
  const before = JSON.stringify(h.panel.state.document);
  assert.equal(await h.panel.editFrame(2, { transform: { x: 5 } }), false);
  assert.equal(h.panel.state.revision, 1);
  assert.equal(JSON.stringify(h.panel.state.document), before, "恢复最后一次确认文档");
  assert.ok(h.errors.length >= 1, "冲突有可读反馈");
  assert.ok(
    h.calls.some((c) => c.name === "prod_layout_open"),
    "失败后经档库重读确认画面",
  );
});

test("inspectFrame 只读调用成像检查命令并返回字节", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return frameDoc(1);
    if (name === "prod_layout_inspect_frame") return new Uint8Array([137, 80, 78, 71]);
    return receipt();
  });
  await h.panel.createBlank(1000, 800, "作品");
  const before = { revision: h.panel.state.revision, document: JSON.stringify(h.panel.state.document) };
  const bytes = await h.panel.inspectFrame(2, 800);
  assert.equal(bytes.length, 4);
  const call = h.calls.find((c) => c.name === "prod_layout_inspect_frame");
  assert.equal(call.args.req.assetId, "w1");
  assert.equal(call.args.req.nodeId, 2);
  assert.equal(call.args.req.longEdge, 800);
  assert.equal(h.panel.state.revision, before.revision);
  assert.equal(JSON.stringify(h.panel.state.document), before.document);
});

test("模板预览与保存携带来源作品修订与目标模板期望修订（V4-20 任务3）", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return receipt(1);
    if (name === "prod_layout_preview_template") return { emptiedFrames: [], workRevision: 1, templateRevision: 2 };
    if (name === "prod_layout_save_template") return { templateId: "t1" };
    return [];
  });
  await h.panel.createBlank(100, 100, "作品");
  await h.panel.previewTemplate({ templateId: "t1", expectedTemplateRevision: 2 });
  const preview = h.calls.find((c) => c.name === "prod_layout_preview_template");
  assert.equal(preview.args.req.expectedWorkRevision, 1, "按来源作品当前修订核对");
  assert.equal(preview.args.req.templateId, "t1", "明确选择更新哪个模板");
  assert.equal(preview.args.req.expectedTemplateRevision, 2, "按目标模板期望修订核对");
  await h.panel.saveTemplate("新名", { templateId: "t1", expectedTemplateRevision: 2 });
  const save = h.calls.find((c) => c.name === "prod_layout_save_template");
  assert.equal(save.args.req.expectedWorkRevision, 1);
  assert.equal(save.args.req.expectedTemplateRevision, 2);
  assert.equal(save.args.req.name, "新名");
});

test("createBatchDraft 从选片范围与待放栏建立套版草稿（V4-20 任务5）", async () => {
  const draft = {
    draftId: "lb1",
    templateId: "tpl-1",
    templateRevision: 1,
    scope: "curation",
    revision: 1,
    rows: [
      { rowId: "lb1:r0", itemId: "a", usable: true },
      { rowId: "lb1:r1", itemId: "b", usable: false, reason: "source.missing" },
    ],
    excluded: [],
  };
  const h = harness(
    (name) => {
      if (name === "prod_layout_create_blank") return receipt(1);
      if (name === "prod_layout_batch_create") return draft;
      return [];
    },
    async () => ({
      selectedIds: ["p2", "p1"],
      entries: [
        { photoId: "p1", contentId: "cid-1", variantId: "v1", revision: 2, displayName: "同名.png", usable: true },
        { photoId: "p2", contentId: "cid-2", variantId: "v2", revision: 0, displayName: "同名.png", usable: false, reason: "source.missing" },
        { photoId: "p3", contentId: "cid-3", variantId: "", revision: 1, displayName: "未选.png", usable: true },
      ],
    }),
  );
  await h.panel.createBlank(100, 100, "作品");
  const created = await h.panel.createBatchDraft("tpl-1", 1, { source: "curation" });
  assert.equal(created.draftId, "lb1");
  assert.equal(h.panel.state.batchDraft.draftId, "lb1");
  const call = h.calls.find((c) => c.name === "prod_layout_batch_create");
  assert.equal(call.args.req.templateId, "tpl-1");
  assert.equal(call.args.req.expectedTemplateRevision, 1);
  assert.equal(call.args.req.scope, "curation");
  assert.deepEqual(call.args.req.photos.map((p) => p.itemId), ["p1:v1:2", "p2:v2:0"], "按选片列表确认顺序与版本（未选条目不带入）");
  assert.equal(call.args.req.photos[1].verified, false);
  assert.equal(call.args.req.photos[1].unavailableReason, "source.missing");

  // 命名组图交接结果（待放栏）作为来源时按待放顺序投影，不读选片。
  h.panel.state.document.pending = [
    { content_id: "pc", variant_id: "pv", revision: 3, display_name: "组图.png", item_id: "g1", source_photo_id: "sp1", source_revision: 3, verified: true, unavailable_reason: "" },
  ];
  await h.panel.createBatchDraft("tpl-1", 2, { source: "pending" });
  const pendingCall = h.calls.filter((c) => c.name === "prod_layout_batch_create").at(-1);
  assert.equal(pendingCall.args.req.scope, "pending");
  assert.equal(pendingCall.args.req.expectedTemplateRevision, 2);
  assert.equal(pendingCall.args.req.photos[0].itemId, "g1");
  assert.equal(pendingCall.args.req.photos[0].contentId, "pc");
});

test("套版单行编辑与预览命令边界（V4-20 任务6）", async () => {
  const saved = { draftId: "lb1", revision: 2, rows: [{ rowId: "r0" }], excluded: [] };
  const h = harness((name) => {
    if (name === "prod_layout_batch_row_preview") return new Uint8Array([137, 80, 78, 71]);
    if (name === "prod_layout_batch_edit_row"
      || name === "prod_layout_batch_retry_row"
      || name === "prod_layout_batch_relink_row") return saved;
    return [];
  });
  const preview = await h.panel.batchRowPreview("lb1", "r0", 160);
  assert.ok(preview instanceof Uint8Array);
  const previewCall = h.calls.find((c) => c.name === "prod_layout_batch_row_preview");
  assert.deepEqual(previewCall.args, { draftId: "lb1", rowId: "r0", longEdge: 160 });
  const edited = await h.panel.editBatchRow("lb1", 1, "r0", { framing: { fit: "Fill", scale_percent: 200 } });
  assert.equal(edited.revision, 2);
  assert.equal(h.panel.state.batchDraft.revision, 2, "保存后更新当前草稿");
  const editCall = h.calls.find((c) => c.name === "prod_layout_batch_edit_row");
  assert.equal(editCall.args.req.draftId, "lb1");
  assert.equal(editCall.args.req.expectedRevision, 1);
  assert.equal(editCall.args.req.rowId, "r0");
  assert.equal(editCall.args.req.edit.framing.scale_percent, 200);
  await h.panel.retryBatchRow("lb1", 2, "r0");
  const retryCall = h.calls.find((c) => c.name === "prod_layout_batch_retry_row");
  assert.equal(retryCall.args.expectedRevision, 2);
  await h.panel.relinkBatchRow("lb1", 2, "r0", "/tmp/moved.png");
  const relinkCall = h.calls.find((c) => c.name === "prod_layout_batch_relink_row");
  assert.equal(relinkCall.args.candidatePath, "/tmp/moved.png");
});

test("confirmBatchDraft 与 withdrawBatch 命令边界（V4-20 任务7）", async () => {
  const report = {
    draft: { draftId: "lb1", revision: 2, rows: [], creations: [] },
    creationId: "bc1",
    created: [{ rowId: "r0", workAssetId: "w9", displayName: "套版 · 横图.png" }],
    skipped: [{ rowId: "r1", reason: "layout_batch.excluded" }],
    duplicate: false,
  };
  const withdrawn = { draft: { draftId: "lb1", revision: 3, rows: [], creations: [] }, withdrawn: true, edited: [], removedWorks: ["w9"] };
  const h = harness((name) => {
    if (name === "prod_layout_batch_confirm") return report;
    if (name === "prod_layout_batch_withdraw") return withdrawn;
    return [];
  });
  const confirmed = await h.panel.confirmBatchDraft("lb1", 1, ["r0", "r1"], "套版");
  assert.equal(confirmed.creationId, "bc1");
  assert.equal(h.panel.state.batchDraft.revision, 2, "确认后更新当前草稿（含行→作品映射）");
  const confirmCall = h.calls.find((c) => c.name === "prod_layout_batch_confirm");
  assert.deepEqual(confirmCall.args.req, { draftId: "lb1", expectedRevision: 1, rowIds: ["r0", "r1"], namePrefix: "套版" });
  const done = await h.panel.withdrawBatch("lb1", 2, "bc1");
  assert.equal(done.withdrawn, true);
  assert.equal(h.panel.state.batchDraft.revision, 3);
  const withdrawCall = h.calls.find((c) => c.name === "prod_layout_batch_withdraw");
  assert.deepEqual(withdrawCall.args, { draftId: "lb1", expectedRevision: 2, creationId: "bc1" });
});

test("setSliceSettings / slicePreflight / foregroundOverlays 命令边界（V4-20 任务10）", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return receipt(1);
    if (name === "prod_layout_set_slice_settings") return { ok: true, revision: 2 };
    if (name === "prod_layout_open") return receipt(2);
    if (name === "prod_layout_slice_preflight") return { plan: { lines: [{ ordinal: 1, index: 0 }] } };
    if (name === "prod_layout_foreground_overlays") return [{ nodeId: 5, coveragePermille: 300 }];
    return [];
  });
  await h.panel.createBlank(300, 300, "切片作品");
  const settings = {
    rows: 2, columns: 2,
    crop: { left_permille: 100, top_permille: 0, right_permille: 900, bottom_permille: 1000 },
    v_cuts_permille: [500], h_cuts_permille: [500],
    v_gutters: [10], h_gutters: [10], order: [0, 1, 2, 3],
  };
  assert.equal(await h.panel.setSliceSettings(settings, true), true);
  const save = h.calls.find((c) => c.name === "prod_layout_set_slice_settings");
  assert.equal(save.args.req.assetId, "w1");
  assert.equal(save.args.req.expectedRevision, 1);
  assert.equal(save.args.req.renumber, true);
  assert.deepEqual(save.args.req.settings, settings);
  const report = await h.panel.slicePreflight(800, "拼图");
  assert.equal(report.plan.lines[0].ordinal, 1);
  const pf = h.calls.find((c) => c.name === "prod_layout_slice_preflight");
  assert.equal(pf.args.assetId, "w1");
  assert.equal(pf.args.longEdge, 800);
  assert.equal(pf.args.baseName, "拼图");
  const overlays = await h.panel.foregroundOverlays();
  assert.equal(overlays[0].nodeId, 5);
  assert.equal(h.calls.find((c) => c.name === "prod_layout_foreground_overlays").args.assetId, "w1");
});

test("exportPrecheck 带导出范围、exportWhole 带预检凭证、batchExportPreflight 命令边界（V4-20 任务11）", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return receipt(1);
    if (name === "prod_layout_export_precheck") return { mode: "slice", preflightKey: "k1", rows: [] };
    if (name === "prod_layout_export_start") return { batchId: "b1", rows: [] };
    if (name === "prod_layout_batch_export_preflight") return { rows: [{ ordinal: 1, state: "ready" }] };
    return [];
  });
  await h.panel.createBlank(300, 200, "作品");
  const pre = await h.panel.exportPrecheck("/out/dir", 800, "png", "作品", "slice");
  assert.equal(pre.preflightKey, "k1");
  const preCall = h.calls.find((c) => c.name === "prod_layout_export_precheck");
  assert.equal(preCall.args.req.mode, "slice");
  await h.panel.exportPrecheck("/out/dir", 800, "png", "作品");
  assert.equal(
    h.calls.filter((c) => c.name === "prod_layout_export_precheck").at(-1).args.req.mode,
    "whole",
    "默认整幅",
  );
  await h.panel.exportWhole("/out/dir", 800, "png", "作品", {
    mode: "whole", preflightKey: "k1", fileName: "作品.png",
    documentKey: "d1", directoryKey: "dir1",
  });
  const startCall = h.calls.find((c) => c.name === "prod_layout_export_start");
  assert.equal(startCall.args.req.preflightKey, "k1");
  assert.equal(startCall.args.req.fileName, "作品.png");
  assert.equal(startCall.args.req.documentKey, "d1");
  assert.equal(startCall.args.req.directoryKey, "dir1");
  // 无凭证（旧流程）不带预检字段。
  await h.panel.exportWhole("/out/dir", 800, "png", "作品");
  const plainCall = h.calls.filter((c) => c.name === "prod_layout_export_start").at(-1);
  assert.equal(plainCall.args.req.preflightKey, undefined);
  const batch = await h.panel.batchExportPreflight("lb1", "/out/dir", 800, "jpeg", "套版");
  assert.equal(batch.rows[0].ordinal, 1);
  const batchCall = h.calls.find((c) => c.name === "prod_layout_batch_export_preflight");
  assert.deepEqual(batchCall.args.req, {
    draftId: "lb1", targetDir: "/out/dir", longEdge: 800, format: "jpeg", baseName: "套版",
  });
});

test("exportWhole 切片预检带逐行文件名、exportBatch 套版出片命令边界（V4-20 任务12）", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return receipt(1);
    if (name === "prod_layout_export_start") return { batchId: "b1", rows: [] };
    if (name === "prod_layout_batch_export_start") return { batchId: "b2", rows: [] };
    return [];
  });
  await h.panel.createBlank(300, 200, "作品");
  await h.panel.exportWhole("/out/dir", 800, "png", "作品", {
    mode: "slice", preflightKey: "sk1", fileName: "拼图_1.png",
    documentKey: "d1", directoryKey: "dir1",
    rows: [{ fileName: "拼图_1.png" }, { fileName: "拼图_2.png" }],
  });
  const sliceCall = h.calls.find((c) => c.name === "prod_layout_export_start");
  assert.equal(sliceCall.args.req.mode, "slice");
  assert.equal(sliceCall.args.req.preflightKey, "sk1");
  assert.deepEqual(sliceCall.args.req.fileNames, ["拼图_1.png", "拼图_2.png"]);
  await h.panel.exportBatch("lb1", "/out/dir", 800, "jpeg", "套版", {
    preflightKey: "bk1", documentKey: "d2", directoryKey: "dir2",
    rows: [{ ordinal: 1, fileName: "套版_1.jpg" }, { ordinal: 2, fileName: "" }, { ordinal: 3, fileName: "套版_3.jpg" }],
  });
  const batchCall = h.calls.find((c) => c.name === "prod_layout_batch_export_start");
  assert.deepEqual(batchCall.args.req, {
    draftId: "lb1",
    targetDir: "/out/dir",
    longEdge: 800,
    format: "jpeg",
    baseName: "套版",
    preflightKey: "bk1",
    fileNames: ["套版_1.jpg", "", "套版_3.jpg"],
    documentKey: "d2",
    directoryKey: "dir2",
  });
});

test("任务面板停止/状态/核对/续跑命令边界（V4-20 任务13）", async () => {
  const h = harness((name) => {
    if (name === "prod_layout_create_blank") return receipt(1);
    if (name === "prod_layout_export_stop") return { batchId: "b1", stopped: true, rows: [{ ordinal: 1, state: "published" }, { ordinal: 2, state: "notRun" }] };
    if (name === "prod_layout_export_status") return { batchId: "b1", stopped: true, rows: [] };
    if (name === "prod_layout_export_reconcile") return { batchId: "b1", stopped: true, rows: [{ ordinal: 1, state: "published" }, { ordinal: 2, state: "needsReconcile", reason: "layout_export.target_exists" }] };
    if (name === "prod_layout_export_resume") return { batchId: "b1", stopped: false, rows: [{ ordinal: 1, state: "published" }, { ordinal: 2, state: "published" }] };
    return [];
  });
  await h.panel.createBlank(100, 100, "作品");
  const stopped = await h.panel.exportStop("b1");
  assert.equal(stopped.stopped, true);
  assert.equal(h.calls.find((c) => c.name === "prod_layout_export_stop").args.batchId, "b1");
  const status = await h.panel.exportStatus("b1");
  assert.equal(status.batchId, "b1");
  const reconciled = await h.panel.exportReconcile("b1");
  assert.equal(reconciled.rows[1].state, "needsReconcile");
  const resumed = await h.panel.exportResume("b1");
  assert.equal(resumed.stopped, false);
  assert.equal(h.calls.find((c) => c.name === "prod_layout_export_resume").args.batchId, "b1");
});
