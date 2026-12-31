import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  SAMPLE_ENTRIES,
  createSampleCards,
  createSampleMarksServer,
  sampleCardModel,
} from "../fixtures/culling/sample_app.js";
import { createMarkCoordinator } from "../../src/culling/mark_coordinator.js";
import { createCurationQuery, runCurationQuery } from "../../src/culling/curation_query.js";
import { projectCurationEntries } from "../../src/culling/curation_projection.js";

function fakeDocument() {
  const create = (tag) => ({
    tagName: tag.toUpperCase(),
    className: "",
    dataset: {},
    attributes: {},
    children: [],
    listeners: {},
    textContent: "",
    title: "",
    type: "",
    src: "",
    alt: "",
    hidden: false,
    checked: false,
    value: "",
    style: {},
    append(...items) { this.children.push(...items); },
    replaceChildren(...items) { this.children = [...items]; },
    setAttribute(name, value) { this.attributes[name] = value; },
    removeAttribute(name) { delete this.attributes[name]; },
    addEventListener(name, handler) { (this.listeners[name] ??= []).push(handler); },
  });
  return { createElement: create };
}

function find(root, predicate) {
  if (predicate(root)) return root;
  for (const child of root.children ?? []) {
    const hit = find(child, predicate);
    if (hit) return hit;
  }
  return null;
}

test("开发样例用正式卡片组件渲染，样式结构、可访问说明与截断一致", () => {
  const board = createSampleCards(fakeDocument());
  assert.equal(board.cards.length, SAMPLE_ENTRIES.length);
  const first = board.cards[0].el;
  assert.equal(first.className, "photo-card");
  assert.ok(find(first, (n) => n.className === "photo-card-media"));
  assert.ok(find(first, (n) => n.className === "photo-card-info"));
  assert.equal(find(first, (n) => n.className === "photo-star").textContent, "★", "样例保留收藏星标状态");
  const longCard = board.cards[1].el;
  const ext = find(longCard, (n) => n.className === "photo-name-ext");
  assert.equal(ext.textContent, ".NEF", "长中文名保留完整扩展名");
  const open = find(first, (n) => n.className === "photo-open");
  assert.match(open.attributes["aria-label"], /1111199999\.jpg/);
  assert.equal(open.title, "1111199999.jpg");
});

test("开发样例与真实目录共用键位、焦点步进与选中反馈", async () => {
  const doc = fakeDocument();
  const board = createSampleCards(doc, SAMPLE_ENTRIES.slice(0, 3));
  assert.equal(board.press({ key: "ArrowRight" }).focusedId, "s2");
  assert.equal(board.press({ key: "ArrowDown" }).focusedId, "s2", "末行下键停在当前项");
  assert.equal(board.press({ key: "ArrowLeft" }).focusedId, "s1");
  assert.deepEqual(board.press({ key: "1" }), { action: "mark", flag: 1, focusedId: "s1" });
  assert.equal(board.press({ key: "1", repeat: true }).action, null);
  assert.equal(board.press({ key: "1", target: { tagName: "INPUT" } }).action, null);
  assert.equal(board.press({ key: "z", metaKey: true }).action, "undo");
  assert.equal(board.press({ key: "0" }).action, null, "0 不再清除");

  // 用正式标记协调器 + 内存命令替身走一次改标与勾选反馈。
  const server = createSampleMarksServer();
  const ws = {
    workspaceId: "sample",
    currentPhotoId: null,
    entries: SAMPLE_ENTRIES.slice(0, 3).map((entry) => ({ photoId: entry.photoId, name: entry.name })),
    starIds: [],
    starGeneration: 0,
  };
  const query = createCurationQuery();
  const selected = { files: new Set(), pairCards: new Set() };
  let coord;
  const readEntries = () => projectCurationEntries({
    workspace: ws,
    flags: coord.currentMarks.flags,
    revisions: coord.currentMarks.revisions,
    confirmedPairs: coord.currentMarks.confirmedPairs ?? [],
    meta: null,
    pairView: null,
    expandedPairs: new Set(),
  });
  coord = createMarkCoordinator({
    invoke: server.invoke,
    readSource: () => ({ workspaceId: "sample", bindingGeneration: 0 }),
    readEntries,
    readQuery: () => query,
    readVisibleEntryIds: () => runCurationQuery(readEntries(), query).visible.map((e) => e.photoId),
    readSelection: () => selected,
    readSignature: () => "sample|0|fixed",
  });
  await coord.load();
  const outcome = await coord.applySingle(board.focusedId, 1);
  assert.equal(outcome.kind, "applied");
  selected.files.add(board.focusedId);
  board.cards[0].update(sampleCardModel(SAMPLE_ENTRIES[0], {
    flag: 1,
    markLabel: "初选",
    checked: true,
    isCurrent: true,
    editingLabel: "当前",
  }));
  assert.equal(board.cards[0].el.dataset.flag, "1");
  assert.equal(board.cards[0].el.dataset.selected, "1");
  assert.equal(board.cards[0].el.dataset.current, "1");
  assert.equal(find(board.cards[0].el, (n) => n.className === "photo-mark-state").textContent, "初选");
  assert.equal(find(board.cards[0].el, (n) => n.className === "photo-select").checked, true);
  const plan = coord.planBatch(2);
  assert.equal(plan.targetCount, 1, "样例勾选按正式批量计划计数");
});

test("正式入口与发行资源不携带样例，1–3 节迁移调用链在正式源码中", () => {
  const html = readFileSync(new URL("../../../../src/production.html", import.meta.url), "utf8");
  const css = readFileSync(new URL("../../../../src/production.css", import.meta.url), "utf8");
  const js = readFileSync(new URL("../../../../src/app/desktop_workspace.js", import.meta.url), "utf8");
  const compare = readFileSync(new URL("../../../../src/culling/compare_session.js", import.meta.url), "utf8");
  assert.match(html, /id="grid-thumb-size"/, "改用缩略图大小");
  assert.doesNotMatch(html, /id="grid-density"|几张\/屏/, "移除旧的几张/屏入口");
  assert.match(html, /id="auto-advance"/, "自动前进本机开关");
  assert.match(html, /id="grid-view-large"/);
  assert.match(html, /id="grid-enter-edit"/);
  assert.match(html, /id="grid-more"/, "低频动作收进更多菜单");
  assert.match(html, /id="browse-context"/, "纯浏览时左侧显示选片上下文");
  assert.doesNotMatch(html, /id="grid-compare-bar"/, "比较不足提示不再常驻占行");
  assert.match(html, /id="variant-left-mark"/);
  assert.doesNotMatch(css, /data-density/, "移除旧密度样式");
  assert.match(css, /--thumb-size/);
  assert.match(js, /onMark: \(id\) => curation\.markPhoto\(id\)/);
  assert.match(js, /onViewLarge: \(id\) => curation\.openSingleReview\(id\)/);
  assert.match(js + compare, /markPhotoFlag\(id, flag\)/, "双图浮层共用改标入口");
  assert.doesNotMatch(js, /injectMarkButtons|collectBatchTargets|gridDensity/);
  const manifest = JSON.parse(readFileSync(new URL("../../manifest.json", import.meta.url), "utf8"));
  assert.ok(manifest.inputs.some((item) => item.path === "src/app/start_desktop.js"), "正式 ESM 图包含启动装配模块");
  assert.ok(manifest.inputs.some((item) => item.path === "src/app/desktop_workspace.js"), "正式 ESM 图包含工作区模块");
  // V4-19 任务2：随包资源仅排版示例小图（经正式整幅求值预生成，无样例数据或演示入口）。
  assert.deepEqual(
    manifest.runtimeAssets,
    [
      "assets/layout-examples/photo-border.jpg",
      "assets/layout-examples/photo-grid.jpg",
      "assets/layout-examples/free-canvas.jpg",
    ],
    "发行资源仅随包排版示例小图",
  );
  assert.equal(manifest.inputs.some((item) => item.path.includes("culling/sample_app")), false, "正式输入不含样例模块");
  assert.equal(manifest.outputs.some((item) => item.path.includes("culling/sample_app")), false, "正式输出不含样例数据");
  assert.equal(manifest.entry.html, "production.html");
  assert.ok(manifest.tests.some((file) => file.includes("culling/sample_consistency.test.js")), "正式构建自动发现样例测试");
});
