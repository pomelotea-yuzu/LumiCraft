import test from "node:test";
import assert from "node:assert/strict";
import {
  compareButtonLabel,
  compareShortageText,
  resolveCompareCandidates,
} from "../../src/culling/compare_candidates.js";
import { createCurationQuery } from "../../src/culling/curation_query.js";

function member(photoId, name, format, extra = {}) {
  return { photoId, name, format, starred: false, edited: false, primary: format === "raw", ...extra };
}

function pairEntry(rawId, jpegId, extra = {}) {
  return {
    photoId: rawId,
    name: `${rawId}.NEF`,
    flag: 0,
    explicitSide: false,
    members: [member(rawId, `${rawId}.NEF`, "raw"), member(jpegId, `${jpegId}.JPG`, "jpeg", { primary: false })],
    format: "raw",
    pair: { pairId: "pair1", rawId, jpegId, sharedFlag: 0, revision: 0 },
    suggestedPair: null,
    revision: 0,
    failed: false,
    ...extra,
  };
}

function singleEntry(photoId, extra = {}) {
  return {
    photoId,
    name: `${photoId}.JPG`,
    flag: 0,
    explicitSide: false,
    members: [member(photoId, `${photoId}.JPG`, "jpeg", { primary: true })],
    format: "jpeg",
    pair: null,
    suggestedPair: null,
    revision: 0,
    failed: false,
    ...extra,
  };
}

const all = createCurationQuery();
const jpegOnly = createCurationQuery({ formats: ["jpeg"] });
const rawOnly = createCurationQuery({ formats: ["raw"] });

test("整卡勾选：双方匹配取主成员，仅 JPEG 命中取 JPEG", () => {
  const entries = [pairEntry("r1", "j1"), singleEntry("j2")];
  const both = resolveCompareCandidates({
    entries, query: all, selectedFiles: new Set(), selectedPairCards: new Set(["r1", "j2"]),
  });
  assert.deepEqual(both.candidates, ["r1", "j2"]);
  assert.equal(both.hiddenSelectedCount, 0);

  const jpeg = resolveCompareCandidates({
    entries, query: jpegOnly, selectedFiles: new Set(), selectedPairCards: new Set(["r1", "j2"]),
  });
  assert.deepEqual(jpeg.candidates, ["j1", "j2"]);
  assert.equal(jpeg.hiddenSelectedCount, 0);
});

test("显式成员勾选优先于整卡勾选，全被筛掉时保留为隐藏勾选", () => {
  const entries = [pairEntry("r1", "j1"), singleEntry("j2")];
  const explicit = resolveCompareCandidates({
    entries,
    query: all,
    selectedFiles: new Set(["j1", "j2"]),
    selectedPairCards: new Set(["r1"]),
  });
  assert.deepEqual(explicit.candidates, ["j1", "j2"], "显式勾选的 JPEG 优先于整卡主成员 RAW");

  const hidden = resolveCompareCandidates({
    entries,
    query: rawOnly,
    selectedFiles: new Set(["j1", "j2"]),
    selectedPairCards: new Set(["r1"]),
  });
  assert.deepEqual(hidden.candidates, [], "j1/j2 被筛掉，保留为隐藏勾选，不自动替换为整卡主成员或扩大范围");
  assert.equal(hidden.hiddenSelectedCount, 2);
});

test("两侧都明确勾选时各占一格，按实际文件去重且统计视口外勾选", () => {
  const entries = [pairEntry("r1", "j1"), singleEntry("j2")];
  const bothSides = resolveCompareCandidates({
    entries,
    query: all,
    selectedFiles: new Set(["r1", "j1", "j2"]),
    selectedPairCards: new Set(["r1"]),
  });
  assert.deepEqual(bothSides.candidates, ["r1", "j1", "j2"]);
  assert.equal(bothSides.hiddenSelectedCount, 0);
});

test("不足两张与隐藏勾选的说明文案", () => {
  const one = resolveCompareCandidates({
    entries: [singleEntry("j1"), singleEntry("j2")],
    query: rawOnly,
    selectedFiles: new Set(["j1"]),
    selectedPairCards: new Set(),
  });
  assert.equal(one.comparableCount, 0);
  assert.equal(one.hiddenSelectedCount, 1);
  assert.equal(one.missingCount, 2);
  assert.match(compareShortageText(one), /还需勾选 2 张/);
  assert.match(compareShortageText(one), /1 张勾选已被筛选隐藏/);
  assert.match(compareButtonLabel(one), /比较所选/);
});
