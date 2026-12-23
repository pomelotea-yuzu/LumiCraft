import test from "node:test";
import assert from "node:assert/strict";
import { projectCurationEntries } from "../../src/culling/curation_projection.js";
import { createCurationQuery, runCurationQuery } from "../../src/culling/curation_query.js";
import { planBatchMark } from "../../src/culling/mark_controller.js";

function workspace(entries) {
  return {
    workspaceId: "w1",
    currentPhotoId: entries[0]?.photoId ?? null,
    entries,
    starIds: [],
    starGeneration: 0,
  };
}

function project(ws, overrides = {}) {
  return projectCurationEntries({
    workspace: ws,
    flags: {},
    revisions: {},
    confirmedPairs: [],
    meta: null,
    pairView: null,
    expandedPairs: new Set(),
    ...overrides,
  });
}

function plan(entries, files, pairCards = [], query = createCurationQuery(), flag) {
  const visible = runCurationQuery(entries, query).visible.map((e) => e.photoId);
  return planBatchMark({
    selection: { files, pairCards },
    entries,
    query,
    visibleEntryIds: visible,
    ...(flag === undefined ? {} : { flag }),
  });
}

// 图 07–08：勾选两张独立 JPEG（人像与猫）批量标初选，修复前按缺省摘要合并成 1 个目标。
test("图 07–08：正式投影下两张独立 JPEG 各自成为一个批量目标", () => {
  const ws = workspace([
    { photoId: "w1-p1", name: "portrait.jpg" },
    { photoId: "w1-p2", name: "cat.jpg" },
  ]);
  const entries = project(ws);
  const batch = plan(entries, ["w1-p1", "w1-p2"]);
  // 修复前实测：targets.length === 1（只保留首张），勾选 2 张实际只写 1 张。
  assert.equal(batch.targetCount, 2, "勾选的两张独立 JPEG 都应成为目标");
  assert.deepEqual(batch.targets.map((t) => t.target.photoId).sort(), ["w1-p1", "w1-p2"]);
  assert.ok(batch.targets.every((t) => t.target.kind === "file"));
  assert.equal(batch.hidden.length, 0);
});

test("独立项缺摘要仍按各自 photoId 分目标，同内容的两份文件互不合并", () => {
  const ws = workspace([
    { photoId: "w1-p1", name: "dup-a.jpg" },
    { photoId: "w1-p2", name: "dup-b.jpg" },
  ]);
  // 投影不携带摘要；即使两份文件内容相同，也只按工作区 photoId 建目标。
  const entries = project(ws, {
    flags: { "w1-p1": 1, "w1-p2": 0 },
    revisions: { "w1-p1": 2, "w1-p2": 0 },
  });
  const batch = plan(entries, ["w1-p1", "w1-p2"], [], createCurationQuery(), 1);
  assert.equal(batch.targetCount, 2);
  assert.deepEqual(
    batch.targets.map((t) => t.target),
    [
      { kind: "file", photoId: "w1-p1", expectedRevision: 2 },
      { kind: "file", photoId: "w1-p2", expectedRevision: 0 },
    ],
  );
  assert.deepEqual(batch.alreadyTarget, ["w1-p1"], "已是目标状态的文件被排除");
  assert.deepEqual(batch.writable.map((t) => t.target.photoId), ["w1-p2"]);
  assert.equal(entries[0].flag, 1);
  assert.equal(entries[1].flag, 0);
});

test("已确认配对只有一侧在场时仍以服务 pairId 与共享修订为目标", () => {
  const ws = workspace([{ photoId: "w1-p2", name: "same-shoot.jpg" }]);
  const entries = project(ws, {
    flags: { "w1-p2": 2 },
    revisions: { "w1-p2": 4 },
    confirmedPairs: [{
      pairId: "pair-7", rawId: null, jpegId: "w1-p2", sharedFlag: 2, revision: 4, editSource: "jpeg",
    }],
  });
  assert.equal(entries.length, 1);
  assert.equal(entries[0].pair?.pairId, "pair-7");
  assert.equal(entries[0].flag, 2);
  const batch = plan(entries, ["w1-p2"]);
  assert.deepEqual(batch.targets[0].target, {
    kind: "pair", pairId: "pair-7", expectedRevision: 4,
  });
  assert.deepEqual(batch.targets[0].photoIds, ["w1-p2"]);
});

test("已确认配对两侧都在场时合并为一张卡片，整组勾选只产生一个共享目标", () => {
  const ws = workspace([
    { photoId: "w1-p1", name: "same.NEF" },
    { photoId: "w1-p2", name: "same.JPG" },
  ]);
  const entries = project(ws, {
    confirmedPairs: [{ pairId: "pair-1", rawId: "w1-p1", jpegId: "w1-p2", sharedFlag: 0, revision: 5 }],
  });
  assert.equal(entries.length, 1, "未展开时合并为锚点卡片");
  assert.deepEqual(entries[0].members.map((m) => m.photoId), ["w1-p1", "w1-p2"]);
  const batch = plan(entries, [], ["w1-p1"]);
  assert.equal(batch.targetCount, 1);
  assert.deepEqual(batch.targets[0].target, { kind: "pair", pairId: "pair-1", expectedRevision: 5 });
  assert.deepEqual(batch.targets[0].photoIds, ["w1-p1", "w1-p2"]);
});

test("未确认候选独立成卡并提示另一侧，不是共享目标", () => {
  const ws = workspace([
    { photoId: "w1-p1", name: "shot.NEF" },
    { photoId: "w1-p2", name: "shot.JPG" },
  ]);
  const pairView = {
    byAnchor: new Map([["w1-p1", { anchorId: "w1-p1", rawId: "w1-p1", jpegId: "w1-p2" }]]),
    anchorOf: new Map([["w1-p1", "w1-p1"], ["w1-p2", "w1-p1"]]),
  };
  const entries = project(ws, { pairView });
  assert.equal(entries.length, 2, "待确认候选各自成卡");
  assert.equal(entries[0].pair, null, "未确认候选不共享标记");
  assert.deepEqual(entries[0].suggestedPair, { rawId: "w1-p1", jpegId: "w1-p2" });
  assert.deepEqual(entries[1].suggestedPair, { rawId: "w1-p1", jpegId: "w1-p2" });
  assert.deepEqual(entries[1].members.map((m) => m.photoId), ["w1-p2"]);
  const batch = plan(entries, ["w1-p1", "w1-p2"]);
  assert.equal(batch.targetCount, 2, "两张候选各自是独立文件目标");
  assert.ok(batch.targets.every((t) => t.target.kind === "file"));
});

test("待确认候选两侧旧标记不同时各自筛选，只命中 JPEG 也只显示 JPEG", () => {
  const ws = workspace([
    { photoId: "w1-p1", name: "shot.NEF" },
    { photoId: "w1-p2", name: "shot.JPG" },
  ]);
  const pairView = {
    byAnchor: new Map([["w1-p1", { anchorId: "w1-p1", rawId: "w1-p1", jpegId: "w1-p2" }]]),
    anchorOf: new Map(),
  };
  const entries = project(ws, {
    pairView,
    flags: { "w1-p1": 3, "w1-p2": 1 },
    revisions: { "w1-p1": 2, "w1-p2": 1 },
  });
  const result = runCurationQuery(entries, createCurationQuery({ flags: [1] }));
  assert.equal(result.visible.length, 1);
  assert.equal(result.visible[0].photoId, "w1-p2");
  assert.equal(result.visible[0].flag, 1);
  assert.equal(result.visible[0].suggestedPair?.rawId, "w1-p1");
});

test("已确认关系优先于候选建议：单侧在场的配对成员不再被另一个候选吸走", () => {
  const ws = workspace([
    { photoId: "w1-p1", name: "shot.NEF" },
    { photoId: "w1-p2", name: "shot.JPG" },
    { photoId: "w1-p3", name: "shot2.JPG" },
  ]);
  const pairView = {
    byAnchor: new Map([["w1-p1", { anchorId: "w1-p1", rawId: "w1-p1", jpegId: "w1-p3" }]]),
    anchorOf: new Map(),
  };
  const entries = project(ws, {
    pairView,
    // 已确认配对只有 RAW 在场，JPEG 不在清单。
    confirmedPairs: [{ pairId: "pair-1", rawId: "w1-p1", jpegId: null, sharedFlag: 2, revision: 6 }],
  });
  const raw = entries.find((e) => e.photoId === "w1-p1");
  const candidate = entries.find((e) => e.photoId === "w1-p3");
  assert.equal(raw.pair?.pairId, "pair-1");
  assert.equal(raw.suggestedPair, null, "已确认成员不接受候选建议");
  assert.equal(candidate.suggestedPair, null, "涉及已确认成员的候选整体让位");
});

test("已确认配对展开后两侧各自成卡并保留配对引用", () => {
  const ws = workspace([
    { photoId: "w1-p1", name: "same.NEF" },
    { photoId: "w1-p2", name: "same.JPG" },
  ]);
  const entries = project(ws, {
    confirmedPairs: [{ pairId: "pair-1", rawId: "w1-p1", jpegId: "w1-p2", sharedFlag: 1, revision: 3 }],
    expandedPairs: new Set(["w1-p1"]),
  });
  assert.equal(entries.length, 2);
  assert.ok(entries.every((e) => e.explicitSide && e.pair?.pairId === "pair-1"));
  assert.deepEqual(entries.map((e) => e.photoId), ["w1-p1", "w1-p2"]);
});

test("工作区状态以 stars 保存星标时精选筛选仍命中", () => {
  const ws = {
    workspaceId: "w1",
    currentId: null,
    entries: [
      { photoId: "w1-p1", name: "a.jpg" },
      { photoId: "w1-p2", name: "b.jpg" },
    ],
    stars: ["w1-p2"],
    starGeneration: 2,
  };
  const entries = project(ws);
  assert.equal(entries.find((e) => e.photoId === "w1-p2").members[0].starred, true);
  const result = runCurationQuery(entries, createCurationQuery({ starredOnly: true }));
  assert.deepEqual(result.visible.map((e) => e.photoId), ["w1-p2"]);
});
