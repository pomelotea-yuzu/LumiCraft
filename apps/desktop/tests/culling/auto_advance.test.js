import test from "node:test";
import assert from "node:assert/strict";
import {
  AUTO_ADVANCE_KEY,
  advanceCandidates,
  buildAdvanceContext,
  loadAutoAdvance,
  queryKeyOf,
  resolveAdvance,
  resolveUndoFocus,
  saveAutoAdvance,
} from "../../src/culling/auto_advance.js";
import { createCurationQuery } from "../../src/culling/curation_query.js";
import { projectCurationEntries } from "../../src/culling/curation_projection.js";

function fakeStorage(initial = {}) {
  const map = new Map(Object.entries(initial));
  return {
    map,
    getItem: (key) => (map.has(key) ? map.get(key) : null),
    setItem: (key, value) => { map.set(key, value); },
  };
}

function entriesOf(names) {
  return projectCurationEntries({
    workspace: {
      workspaceId: "w1",
      currentPhotoId: null,
      entries: names.map((name, index) => ({ photoId: `p${index + 1}`, name })),
      starIds: [],
      starGeneration: 0,
    },
    flags: {},
    revisions: {},
    confirmedPairs: [],
    meta: null,
    pairView: null,
    expandedPairs: new Set(),
  });
}

function context(overrides = {}) {
  return buildAdvanceContext({
    sourceKey: "w1|0",
    view: "grid",
    query: createCurationQuery(),
    focusId: "p1",
    order: ["p1", "p2", "p3"],
    markedId: "p1",
    ...overrides,
  });
}

test("自动前进偏好默认开启并沿用本机存储", () => {
  const storage = fakeStorage();
  assert.equal(loadAutoAdvance(storage), true);
  saveAutoAdvance(storage, false);
  assert.equal(storage.map.get(AUTO_ADVANCE_KEY), "0");
  assert.equal(loadAutoAdvance(storage), false);
  saveAutoAdvance(storage, true);
  assert.equal(loadAutoAdvance(storage), true);
  const broken = { getItem() { throw new Error("denied"); }, setItem() { throw new Error("denied"); } };
  assert.equal(loadAutoAdvance(broken), true, "存储不可用时按默认开启且不抛出");
  saveAutoAdvance(broken, false);
});

test("查询意图键随筛选、搜索与排序变化", () => {
  const base = createCurationQuery();
  assert.equal(queryKeyOf(base), queryKeyOf(createCurationQuery()));
  assert.notEqual(queryKeyOf(base), queryKeyOf(createCurationQuery({ search: "cat" })));
  assert.notEqual(queryKeyOf(base), queryKeyOf(createCurationQuery({ flags: [1] })));
  assert.notEqual(queryKeyOf(base), queryKeyOf(createCurationQuery({ sort: "time" })));
  assert.notEqual(queryKeyOf(base), queryKeyOf(createCurationQuery({ reverse: true })));
});

test("后继候选按提交前顺序；展开配对跳过共享标记已处理的另一侧", () => {
  assert.deepEqual(advanceCandidates(["a", "b", "c"], "a"), ["b", "c"]);
  assert.deepEqual(advanceCandidates(["raw", "jpeg", "x"], "raw", ["raw", "jpeg"]), ["x"]);
  assert.deepEqual(advanceCandidates(["a", "b"], "missing"), []);
});

test("成功后在原来源/原视图/原筛选/原焦点时前进到仍留结果的第一个后继", () => {
  const entriesAfter = entriesOf(["a.jpg", "b.jpg", "c.jpg"]);
  const orderAfter = entriesAfter.map((e) => e.photoId);
  const ctx = context({ order: orderAfter, markedId: "p1", focusId: "p1" });
  const moved = resolveAdvance({
    enabled: true,
    sameSource: true,
    sameView: true,
    queryUnchanged: true,
    focusUnchanged: true,
    applied: 1,
    context: ctx,
    entriesAfter,
    orderAfter,
  });
  assert.deepEqual(moved, { targetId: "p2", moved: true, reason: "successor" });
});

test("关闭自动前进、无可写变化、比较与用户改变意图都不前进", () => {
  const entriesAfter = entriesOf(["a.jpg", "b.jpg"]);
  const orderAfter = entriesAfter.map((e) => e.photoId);
  const ctx = context({ order: orderAfter, markedId: "p1", focusId: "p1" });
  const base = {
    enabled: true,
    sameSource: true,
    sameView: true,
    queryUnchanged: true,
    focusUnchanged: true,
    applied: 1,
    context: ctx,
    entriesAfter,
    orderAfter,
  };
  assert.equal(resolveAdvance({ ...base, enabled: false }).reason, "disabled");
  assert.equal(resolveAdvance({ ...base, applied: 0 }).reason, "not-applied");
  assert.equal(resolveAdvance({ ...base, focusUnchanged: false }).reason, "left-intent");
  assert.equal(resolveAdvance({ ...base, queryUnchanged: false }).reason, "left-intent");
  assert.equal(resolveAdvance({ ...base, sameSource: false }).reason, "left-intent");
  assert.equal(resolveAdvance({ ...base, sameView: false }).reason, "left-intent");
  const compareCtx = context({ view: "compare", order: orderAfter, markedId: "p1" });
  assert.equal(resolveAdvance({ ...base, context: compareCtx }).reason, "compare");
});

test("没有后继保留当前项；当前项被筛掉时按锚点规则定位", () => {
  const all = entriesOf(["a.jpg", "b.jpg", "c.jpg"]);
  const order = all.map((e) => e.photoId);
  const lastCtx = context({ order, markedId: "p3", focusId: "p3" });
  const stay = resolveAdvance({
    enabled: true,
    sameSource: true,
    sameView: true,
    queryUnchanged: true,
    focusUnchanged: true,
    applied: 1,
    context: lastCtx,
    entriesAfter: all,
    orderAfter: order,
  });
  assert.deepEqual(stay, { targetId: "p3", moved: false, reason: "stay" });

  // 当前项 p2 被筛掉，后继 p3 也被隐藏，只剩 p1：按原位置回落到邻项 p1。
  const remaining = all.filter((e) => e.photoId === "p1");
  const removedCtx = context({ order, markedId: "p2", focusId: "p2" });
  const anchor = resolveAdvance({
    enabled: true,
    sameSource: true,
    sameView: true,
    queryUnchanged: true,
    focusUnchanged: true,
    applied: 1,
    context: removedCtx,
    entriesAfter: remaining,
    orderAfter: ["p1"],
  });
  assert.deepEqual(anchor, { targetId: "p1", moved: true, reason: "anchor" });
});

test("撤回后仍在自动前进落点且原项回到结果时交还原项；用户移走则保留其位置", () => {
  const lastAdvance = {
    fromId: "p1",
    toId: "p2",
    sourceKey: "w1|0",
    queryKey: queryKeyOf(createCurationQuery()),
  };
  const restored = resolveUndoFocus({
    lastAdvance,
    currentFocusId: "p2",
    currentSourceKey: "w1|0",
    currentQueryKey: queryKeyOf(createCurationQuery()),
    orderAfter: ["p1", "p2"],
  });
  assert.equal(restored, "p1");
  assert.equal(resolveUndoFocus({
    lastAdvance,
    currentFocusId: "p3",
    currentSourceKey: "w1|0",
    currentQueryKey: queryKeyOf(createCurationQuery()),
    orderAfter: ["p1", "p2", "p3"],
  }), null, "用户已手动移动焦点");
  assert.equal(resolveUndoFocus({
    lastAdvance,
    currentFocusId: "p2",
    currentSourceKey: "w1|0",
    currentQueryKey: queryKeyOf(createCurationQuery({ search: "x" })),
    orderAfter: ["p1", "p2"],
  }), null, "筛选已变");
  assert.equal(resolveUndoFocus({
    lastAdvance,
    currentFocusId: "p2",
    currentSourceKey: "w1|0",
    currentQueryKey: queryKeyOf(createCurationQuery()),
    orderAfter: ["p2"],
  }), null, "原项尚未回到结果");
  assert.equal(resolveUndoFocus({
    lastAdvance: null,
    currentFocusId: "p2",
    currentSourceKey: "w1|0",
    currentQueryKey: queryKeyOf(createCurationQuery()),
    orderAfter: ["p1", "p2"],
  }), null);
});
