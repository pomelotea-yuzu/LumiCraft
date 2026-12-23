import test from "node:test";
import assert from "node:assert/strict";
import { projectCurationEntries } from "../../src/culling/curation_projection.js";
import { createCurationQuery, runCurationQuery } from "../../src/culling/curation_query.js";
import {
  MARK,
  batchPlanBlockedReason,
  batchPlanNotice,
  planBatchMark,
} from "../../src/culling/mark_controller.js";

function project(entries, overrides = {}) {
  return projectCurationEntries({
    workspace: { workspaceId: "w1", currentPhotoId: null, entries, starIds: [], starGeneration: 0 },
    flags: {},
    revisions: {},
    confirmedPairs: [],
    meta: null,
    pairView: null,
    expandedPairs: new Set(),
    ...overrides,
  });
}

function plan(entries, { files = [], pairCards = [], query = createCurationQuery(), flag } = {}) {
  const visibleEntryIds = runCurationQuery(entries, query).visible.map((entry) => entry.photoId);
  return planBatchMark({
    selection: { files, pairCards },
    entries,
    query,
    visibleEntryIds,
    ...(flag === undefined ? {} : { flag }),
  });
}

test("视口外仍命中的勾选继续计入本批目标", () => {
  const entries = project([
    { photoId: "w1-p1", name: "a.jpg" },
    { photoId: "w1-p2", name: "b.jpg" },
    { photoId: "w1-p3", name: "c.jpg" },
  ]);
  // 结果顺序包含三张；视口只显示前两张也不影响目标计算（只看查询结果成员）。
  const batch = plan(entries, { files: ["w1-p1", "w1-p2", "w1-p3"] });
  assert.equal(batch.targetCount, 3);
  assert.equal(batch.hidden.length, 0);
  assert.deepEqual(batch.writable.map((t) => t.target.photoId), ["w1-p1", "w1-p2", "w1-p3"]);
});

test("筛选全隐藏：没有可改目标、说明原因且不扩大范围", () => {
  const entries = project([
    { photoId: "w1-p1", name: "a.jpg" },
    { photoId: "w1-p2", name: "b.jpg" },
  ]);
  const query = createCurationQuery({ flags: [MARK.selected] });
  const batch = plan(entries, { files: ["w1-p1", "w1-p2"], query, flag: MARK.picked });
  assert.equal(batch.targetCount, 0);
  assert.deepEqual(batch.hidden, ["w1-p1", "w1-p2"]);
  assert.equal(batch.writable.length, 0);
  assert.equal(batch.reason, "all-hidden");
  assert.match(batchPlanBlockedReason(batch, MARK.picked), /筛选隐藏/);
});

test("收起后单侧勾选：按该文件是否命中判定，保留身份", () => {
  const entries = project(
    [
      { photoId: "w1-p1", name: "shot.NEF" },
      { photoId: "w1-p2", name: "shot.JPG" },
    ],
    { confirmedPairs: [{ pairId: "pair-1", rawId: "w1-p1", jpegId: "w1-p2", sharedFlag: 0, revision: 3 }] },
  );
  assert.equal(entries.length, 1, "收起为合并卡片");
  // 无筛选：明确勾选的 JPEG 命中 → 整对共享目标。
  const included = plan(entries, { files: ["w1-p2"] });
  assert.equal(included.targetCount, 1);
  assert.deepEqual(included.targets[0].target, { kind: "pair", pairId: "pair-1", expectedRevision: 3 });
  assert.deepEqual(included.targets[0].photoIds, ["w1-p1", "w1-p2"]);
  // 仅 RAW 格式筛选：JPEG 自己不命中 → 记隐藏，且不额外纳入配对目标。
  const excluded = plan(entries, {
    files: ["w1-p2"],
    query: createCurationQuery({ formats: ["raw"] }),
    flag: MARK.picked,
  });
  assert.equal(excluded.targetCount, 0);
  assert.deepEqual(excluded.hidden, ["w1-p2"]);
  assert.deepEqual(excluded.hiddenShared, []);
  assert.equal(excluded.reason, "all-hidden");
});

test("配对另一侧隐藏勾选单列为随配对共享，其他隐藏勾选保持原标记", () => {
  const entries = project(
    [
      { photoId: "w1-p1", name: "shot.NEF" },
      { photoId: "w1-p2", name: "shot.JPG" },
      { photoId: "w1-p3", name: "other.jpg" },
    ],
    { confirmedPairs: [{ pairId: "pair-1", rawId: "w1-p1", jpegId: "w1-p2", sharedFlag: 0, revision: 2 }] },
  );
  const query = createCurationQuery({ formats: ["raw"] });
  const batch = plan(entries, { files: ["w1-p1", "w1-p2", "w1-p3"], query, flag: MARK.picked });
  assert.equal(batch.targetCount, 1, "只有命中的 RAW 纳入批次并共享整对");
  assert.deepEqual(batch.hiddenShared, ["w1-p2"], "配对另一侧隐藏勾选随共享变更");
  assert.deepEqual(batch.hidden, ["w1-p3"], "其他隐藏勾选保留原标记");
  const notice = batchPlanNotice(MARK.picked, batch);
  assert.match(notice, /将把 1 个目标标为「初选」/);
  assert.match(notice, /1 张随配对共享标记/);
  assert.match(notice, /1 张隐藏勾选不变/);
});

test("冻结可写范围排除已是目标状态并显示排除原因", () => {
  const entries = project(
    [
      { photoId: "w1-p1", name: "a.jpg" },
      { photoId: "w1-p2", name: "b.jpg" },
      { photoId: "w1-p3", name: "shot.NEF" },
      { photoId: "w1-p4", name: "shot.JPG" },
    ],
    {
      flags: { "w1-p1": MARK.picked, "w1-p2": MARK.none, "w1-p3": MARK.picked, "w1-p4": MARK.picked },
      revisions: { "w1-p1": 1, "w1-p2": 0, "w1-p3": 1, "w1-p4": 1 },
      confirmedPairs: [{ pairId: "pair-1", rawId: "w1-p3", jpegId: "w1-p4", sharedFlag: MARK.picked, revision: 2 }],
    },
  );
  const batch = plan(entries, {
    files: ["w1-p1", "w1-p2"],
    pairCards: ["w1-p3"],
    flag: MARK.picked,
  });
  assert.equal(batch.targetCount, 3);
  assert.deepEqual(batch.alreadyTarget.sort(), ["w1-p1", "w1-p3", "w1-p4"].sort());
  assert.deepEqual(batch.writable.map((t) => t.target), [
    { kind: "file", photoId: "w1-p2", expectedRevision: 0 },
  ]);
  assert.deepEqual(batch.writablePhotoIds, ["w1-p2"]);
  const notice = batchPlanNotice(MARK.picked, batch);
  assert.match(notice, /将把 1 个目标标为「初选」/);
  assert.match(notice, /3 张已是目标状态已排除/);
  // 全部已是目标状态：没有可写目标并说明原因。
  const allDone = plan(entries, { files: ["w1-p1"], pairCards: ["w1-p3"], flag: MARK.picked });
  assert.equal(allDone.writable.length, 0);
  assert.equal(allDone.reason, "already-target");
  assert.match(batchPlanBlockedReason(allDone, MARK.picked), /初选/);
});

test("合并卡片整组勾选：任一成员命中即计入，整组被筛掉记隐藏", () => {
  const entries = project(
    [
      { photoId: "w1-p1", name: "shot.NEF" },
      { photoId: "w1-p2", name: "shot.JPG" },
      { photoId: "w1-p3", name: "other.jpg" },
    ],
    {
      flags: { "w1-p1": MARK.picked, "w1-p2": MARK.picked, "w1-p3": MARK.rejected },
      confirmedPairs: [{ pairId: "pair-1", rawId: "w1-p1", jpegId: "w1-p2", sharedFlag: MARK.picked, revision: 1 }],
    },
  );
  // 只看 JPEG 成员命中：合并卡片仍在结果里，整组勾选计入。
  const jpegOnly = plan(entries, {
    pairCards: ["w1-p1"],
    query: createCurationQuery({ formats: ["jpeg"] }),
  });
  assert.equal(jpegOnly.targetCount, 1);
  assert.equal(jpegOnly.targets[0].target.kind, "pair");
  // 只看淘汰：配对花色初选被筛掉，整组勾选记隐藏，不扩大范围。
  const filteredOut = plan(entries, {
    pairCards: ["w1-p1"],
    query: createCurationQuery({ flags: [MARK.rejected] }),
    flag: MARK.selected,
  });
  assert.equal(filteredOut.targetCount, 0);
  assert.deepEqual(filteredOut.hidden, ["w1-p1"]);
  assert.equal(filteredOut.reason, "all-hidden");
});
