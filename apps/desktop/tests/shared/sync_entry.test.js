import test from "node:test";
import assert from "node:assert/strict";
import { createCurationQuery, toggleFacet } from "../../src/culling/curation_query.js";
import { buildCullingSyncScope, buildSelectedSyncTargets } from "../../src/shared/sync_entry.js";

function member(photoId, name, primary, format = "jpeg") {
  return { photoId, name, format, device: null, edited: null, time: null, starred: false, primary };
}

function entry(photoId, name, members, overrides = {}) {
  return {
    photoId,
    name,
    flag: 0,
    explicitSide: false,
    members,
    format: members[0].format,
    device: null,
    edited: null,
    time: null,
    pair: null,
    suggestedPair: null,
    revision: 0,
    failed: false,
    ...overrides,
  };
}

const jpegQuery = () => toggleFacet(createCurationQuery(), "formats", "jpeg");

function fixture() {
  const pair = entry(
    "pair",
    "pair.jpg",
    [member("raw", "pair.NEF", true, "raw"), member("jpg", "pair.jpg", false)],
    { pair: { pairId: "pair-1", rawId: "raw", jpegId: "jpg", sharedFlag: 0, revision: 1 } },
  );
  const a = entry("a", "a.jpg", [member("a", "a.jpg", true)]);
  const b = entry("b", "b.NEF", [member("b", "b.NEF", true, "raw")]);
  return { entries: [a, pair, b] };
}

test("勾选范围内合并卡默认取一份明确文件，显式勾选两侧与改选两侧都按实际文件计数", () => {
  const { entries } = fixture();
  const cardOnly = buildCullingSyncScope({
    entries,
    query: createCurationQuery(),
    selectedFiles: [],
    selectedPairCards: ["pair"],
    scope: "selected",
  });
  assert.deepEqual(cardOnly.photoIds, ["raw"]);
  assert.equal(cardOnly.count, 1);
  assert.equal(cardOnly.selectedCount, 1);
  assert.equal(cardOnly.hiddenCount, 0);
  assert.equal(cardOnly.items[0].side, "RAW");
  assert.deepEqual(cardOnly.items[0].sides.map((side) => side.photoId), ["raw", "jpg"]);

  const bothExplicit = buildCullingSyncScope({
    entries,
    query: createCurationQuery(),
    selectedFiles: ["raw", "jpg"],
    selectedPairCards: [],
    scope: "selected",
  });
  assert.deepEqual(bothExplicit.photoIds, ["raw", "jpg"]);
  assert.equal(bothExplicit.selectedCount, 2);

  const bothChosen = buildCullingSyncScope({
    entries,
    query: createCurationQuery(),
    selectedFiles: [],
    selectedPairCards: ["pair"],
    sideChoices: { pair: ["jpg", "raw"] },
    scope: "selected",
  });
  assert.deepEqual(bothChosen.photoIds, ["jpg", "raw"]);
  assert.equal(bothChosen.selectedCount, 2);

  const oneChosen = buildCullingSyncScope({
    entries,
    query: createCurationQuery(),
    selectedFiles: [],
    selectedPairCards: ["pair"],
    sideChoices: { pair: ["jpg"] },
    scope: "selected",
  });
  assert.deepEqual(oneChosen.photoIds, ["jpg"]);
});

test("被当前筛选隐藏的勾选单独计数且默认不带入，明确带入后才加入", () => {
  const { entries } = fixture();
  const query = jpegQuery();
  const input = {
    entries,
    query,
    selectedFiles: ["a", "b"],
    selectedPairCards: ["pair"],
    scope: "selected",
  };
  const without = buildCullingSyncScope(input);
  assert.deepEqual(without.photoIds, ["a", "jpg"]);
  assert.equal(without.selectedCount, 2);
  assert.equal(without.hiddenCount, 1);
  assert.match(without.hiddenNote, /1 张/);
  assert.equal(without.items.some((item) => item.photoId === "b"), false);
  assert.equal(without.items.find((item) => item.photoId === "jpg").hidden, false,
    "合并卡按已匹配成员取默认侧");

  const withHidden = buildCullingSyncScope({ ...input, includeHidden: true });
  assert.deepEqual(withHidden.photoIds, ["a", "jpg", "b"]);
  assert.equal(withHidden.count, 3);
  assert.equal(withHidden.selectedCount, 2);
  assert.equal(withHidden.hiddenCount, 1);
  assert.equal(withHidden.items.find((item) => item.photoId === "b").hidden, true);
});

test("当前筛选范围逐张解析实际文件，隐藏勾选需明确带入", () => {
  const { entries } = fixture();
  const query = jpegQuery();
  const base = {
    entries,
    query,
    selectedFiles: ["a", "b"],
    selectedPairCards: [],
    scope: "filtered",
  };
  const plan = buildCullingSyncScope(base);
  assert.deepEqual(plan.photoIds, ["a", "jpg"]);
  assert.equal(plan.filteredCount, 2);
  assert.equal(plan.hiddenCount, 1, "b 是已勾选但被筛选隐藏的实际文件");

  const withHidden = buildCullingSyncScope({ ...base, includeHidden: true });
  assert.deepEqual(withHidden.photoIds, ["a", "jpg", "b"]);
  assert.equal(withHidden.count, 3);

  const search = createCurationQuery({ search: "a.jpg" });
  const onlyA = buildCullingSyncScope({ ...base, query: search });
  assert.deepEqual(onlyA.photoIds, ["a"]);
  assert.equal(onlyA.hiddenCount, 1);
});

test("空范围说明如何继续，隐藏勾选提示可明确带入", () => {
  const { entries } = fixture();
  const none = buildCullingSyncScope({
    entries,
    query: createCurationQuery(),
    selectedFiles: [],
    selectedPairCards: [],
    scope: "selected",
  });
  assert.equal(none.count, 0);
  assert.match(none.emptyReason, /勾选/);

  const hiddenOnly = buildCullingSyncScope({
    entries,
    query: jpegQuery(),
    selectedFiles: ["b"],
    selectedPairCards: [],
    scope: "selected",
  });
  assert.equal(hiddenOnly.count, 0);
  assert.equal(hiddenOnly.hiddenCount, 1);
  assert.match(hiddenOnly.emptyReason, /带入隐藏勾选/);

  const noResult = buildCullingSyncScope({
    entries,
    query: createCurationQuery({ search: "不存在" }),
    selectedFiles: [],
    selectedPairCards: [],
    scope: "filtered",
  });
  assert.equal(noResult.count, 0);
  assert.match(noResult.emptyReason, /当前筛选没有照片/);
});

test("修图沿用明确勾选且不看当前筛选隐藏，顺序按工作区条目", () => {
  const { entries } = fixture();
  const targets = buildSelectedSyncTargets({
    entries,
    selectedFiles: ["b", "a"],
    selectedPairCards: ["pair"],
    entryOrder: ["pair", "a", "b"],
  });
  assert.deepEqual(targets.photoIds, ["raw", "a", "b"]);
  assert.equal(targets.count, 3);

  const hiddenIgnore = buildCullingSyncScope({
    entries,
    query: createCurationQuery({ search: "不存在" }),
    selectedFiles: ["a"],
    selectedPairCards: [],
    scope: "selected",
    includeHidden: true,
  });
  assert.deepEqual(hiddenIgnore.photoIds, ["a"]);
});

test("合并卡显式选择不匹配筛选的一侧时标记为隐藏但仍按用户选择", () => {
  const { entries } = fixture();
  const plan = buildCullingSyncScope({
    entries,
    query: jpegQuery(),
    selectedFiles: ["raw"],
    selectedPairCards: [],
    scope: "selected",
  });
  assert.equal(plan.hiddenCount, 1);
  assert.equal(plan.count, 0);
  const forced = buildCullingSyncScope({
    entries,
    query: jpegQuery(),
    selectedFiles: ["raw"],
    selectedPairCards: [],
    scope: "filtered",
    includeHidden: true,
  });
  assert.deepEqual(forced.photoIds, ["a", "jpg", "raw"]);
});
