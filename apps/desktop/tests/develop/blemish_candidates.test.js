import test from "node:test";
import assert from "node:assert/strict";

import {
  acceptsSuggestion,
  candidateLabel,
  candidateToRepair,
  repairIdForCandidate,
  syncCandidateRepairs,
} from "../../src/develop/blemish_candidates.js";

const suggest = {
  entry_id: "portrait-1",
  person_object_id: "person-1",
  source_hex: "aa".repeat(32),
  revision: 3,
  activation: 7,
  skin_object_id: "skin-1",
  skin_develop_prefix: "dev-1",
  candidates: [
    { id: "b:10:10", x: 10.5, y: 10.5, radius: 5, score: 0.3 },
    { id: "b:40:40", x: 40.5, y: 40.5, radius: 7, score: 0.2 },
  ],
};
const current = {
  entryId: "portrait-1",
  sourceHex: suggest.source_hex,
  revision: 3,
  activation: 7,
};

test("候选回执绑定条目/源/修订/激活", () => {
  assert.equal(acceptsSuggestion(suggest, current), true);
  assert.equal(acceptsSuggestion(suggest, { ...current, revision: 4 }), false);
  assert.equal(acceptsSuggestion(suggest, { ...current, activation: 8 }), false);
  assert.equal(acceptsSuggestion(suggest, { ...current, entryId: "portrait-2" }), false);
  assert.equal(acceptsSuggestion(suggest, { ...current, sourceHex: "bb" }), false);
});

test("勾选项带本人皮肤供体足迹与点修目标", () => {
  const repair = candidateToRepair(suggest.candidates[0], suggest, []);
  assert.equal(repair.entry, "sampled");
  assert.equal(repair.kind, "point");
  assert.equal(repair.enabled, true);
  assert.equal(repair.donor_cover.object_id, "skin-1");
  assert.equal(repair.donor_cover.develop_prefix, "dev-1");
  assert.equal(repair.source_mode, "auto");
  assert.equal(repair.target_anchor.x, 10.5);
  assert.equal(repair.target_anchor.y, 10.5);
  assert.equal(repair.target.radius, 5);
});

test("同候选反复勾选沿用同一 ID", () => {
  const first = candidateToRepair(suggest.candidates[0], suggest, []);
  const again = candidateToRepair(suggest.candidates[0], suggest, [first]);
  assert.equal(again.id, first.id);
});

test("勾选与取消只动候选派生项，保留手动修复", () => {
  const manual = { entry: "sampled", id: 1, source_mode: "manual" };
  let items = [manual];
  items = syncCandidateRepairs(items, suggest, ["b:10:10"]);
  assert.equal(items.length, 2, "勾选应新增一处候选修复");
  const derived = items.find((item) => item.donor_cover?.object_id === "skin-1");
  assert.ok(derived);
  items = syncCandidateRepairs(items, suggest, []);
  assert.equal(items.length, 1, "取消应移除候选修复");
  assert.equal(items[0], manual, "手动修复不动");
});

test("切换勾选集合只增删对应项", () => {
  let items = syncCandidateRepairs([], suggest, ["b:10:10", "b:40:40"]);
  assert.equal(items.length, 2);
  items = syncCandidateRepairs(items, suggest, ["b:40:40"]);
  assert.equal(items.length, 1);
  assert.equal(items[0].target_anchor.x, 40.5);
});

test("展示读数含序号、半径、分数与勾选态", () => {
  const label = candidateLabel(suggest.candidates[0], 0, true);
  assert.match(label, /#1/);
  assert.match(label, /r5/);
  assert.match(label, /已纳入/);
});
