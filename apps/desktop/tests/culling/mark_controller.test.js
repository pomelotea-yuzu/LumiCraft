import test from "node:test";
import assert from "node:assert/strict";
import {
  MARK,
  adoptBatch,
  adoptUndo,
  batchNotice,
  collectBatchTargets,
  createMarkState,
  flagOf,
  freezeBatch,
  nextFlag,
  pairMarkDecision,
  rejectBatch,
  sourceSignature,
} from "../../src/culling/mark_controller.js";

test("flag cycles through four states", () => {
  assert.equal(nextFlag(MARK.none), MARK.picked);
  assert.equal(nextFlag(MARK.picked), MARK.selected);
  assert.equal(nextFlag(MARK.selected), MARK.rejected);
  assert.equal(nextFlag(MARK.rejected), MARK.none);
});

test("freeze and adopt batch: single target advances only when signature stable", () => {
  let state = createMarkState();
  const sig = sourceSignature({ sourceId: "w1", queryKey: "q1", focusId: "a" });
  const frozen = freezeBatch(state, {
    scope: "w1",
    targets: [{ sha: "sha-a", entity: "file", flag: MARK.selected, expectedRevision: 0 }],
    signature: sig,
    advanceTo: "b",
  });
  state = frozen.state;
  const adopted = adoptBatch(state, frozen.intent, { applied: 1 }, {
    signature: sig,
    flags: { "sha-a": MARK.selected },
    revisions: { "sha-a": 1 },
  });
  assert.equal(flagOf(adopted.state, "sha-a"), MARK.selected);
  assert.equal(adopted.advanceTo, "b", "单项 + 焦点未变才自动前进");
});

test("batch does not advance when user changed filter/focus during write", () => {
  let state = createMarkState();
  const sig = sourceSignature({ sourceId: "w1", queryKey: "q1", focusId: "a" });
  const frozen = freezeBatch(state, {
    scope: "w1",
    targets: [{ sha: "sha-a", entity: "file", flag: MARK.picked, expectedRevision: 0 }],
    signature: sig,
    advanceTo: "b",
  });
  state = frozen.state;
  const newSig = sourceSignature({ sourceId: "w1", queryKey: "q2", focusId: "c" });
  const adopted = adoptBatch(state, frozen.intent, { applied: 1 }, {
    signature: newSig,
    flags: { "sha-a": MARK.picked },
  });
  assert.equal(adopted.advanceTo, null, "用户已切片/改筛选，不强移焦点");
  assert.equal(flagOf(adopted.state, "sha-a"), MARK.none, "迟到回执不覆盖新状态");
});

test("multi-target batch never auto-advances; stale intent ignored", () => {
  let state = createMarkState();
  const sig = "w1|q1|a";
  const frozen = freezeBatch(state, {
    scope: "w1",
    targets: [
      { sha: "s1", entity: "file", flag: 1, expectedRevision: 0 },
      { sha: "s2", entity: "file", flag: 1, expectedRevision: 0 },
    ],
    signature: sig,
    advanceTo: "next",
  });
  const adopted = adoptBatch(frozen.state, frozen.intent, { applied: 2 }, { signature: sig });
  assert.equal(adopted.advanceTo, null);
  const stale = adoptBatch(adopted.state, 999, { applied: 2 }, { signature: sig });
  assert.equal(stale.state, adopted.state);
});

test("reject clears pending, keeps committed flags", () => {
  let state = createMarkState({ flags: { old: MARK.picked } });
  const frozen = freezeBatch(state, {
    scope: "w1", targets: [], signature: "s",
  });
  state = rejectBatch(frozen.state, frozen.intent);
  assert.equal(state.pending, null);
  assert.equal(flagOf(state, "old"), MARK.picked);
});

test("collect targets dedups pairs and separates hidden checks", () => {
  const entries = [
    { photoId: "raw", sha: "rawSha", pairId: "p1", revision: 1 },
    { photoId: "jpg", sha: "jpgSha", pairId: "p1", revision: 2 },
    { photoId: "solo", sha: "soloSha", revision: 0 },
    { photoId: "hidden", sha: "hSha", revision: 0 },
  ];
  const { targets, hidden } = collectBatchTargets(
    ["raw", "jpg", "solo", "hidden"],
    entries,
    ["raw", "jpg", "solo"],
  );
  assert.equal(targets.length, 2, "配对两侧只算一个目标");
  assert.deepEqual(hidden, ["hidden"]);
  assert.equal(targets[0].entity, "pair");
  assert.match(batchNotice(MARK.selected, targets, hidden.length), /1 张已勾选但不在当前结果/);
});

test("formal curation projection: paired photo dedups and hidden checks stay separated", () => {
  // 按 curationEntriesProjection() 的真实字段构造：当前正式投影有 pairId 但缺省 sha。
  const entries = [
    { photoId: "raw-1", name: "a.nef", pairId: "raw-1|jpg-1", pairRawId: "raw-1", pairJpegId: "jpg-1", revision: 0, flag: 0, members: [] },
    { photoId: "jpg-1", name: "a.jpg", pairId: "raw-1|jpg-1", pairRawId: "raw-1", pairJpegId: "jpg-1", revision: 0, flag: 0, members: [] },
    { photoId: "hidden", name: "b.jpg", pairId: null, pairRawId: null, pairJpegId: null, revision: 0, flag: 0, members: [] },
  ];
  const { targets, hidden } = collectBatchTargets(
    ["raw-1", "jpg-1", "hidden"],
    entries,
    ["raw-1", "jpg-1"],
  );
  assert.equal(targets.length, 1, "已配对两侧只产生一个目标");
  assert.equal(targets[0].photoId, "raw-1");
  assert.equal(targets[0].entity, "pair");
  assert.deepEqual(hidden, ["hidden"]);
  assert.match(batchNotice(MARK.selected, targets, hidden.length), /1 张已勾选但不在当前结果/);
});

test("pair decision confirms only when one side unmarked or agrees", () => {
  assert.deepEqual(pairMarkDecision({ rawSha: "r", jpegSha: "j" }, { r: MARK.picked, j: MARK.none }), {
    confirm: true, flag: MARK.picked,
  });
  assert.equal(pairMarkDecision({ rawSha: "r", jpegSha: "j" }, { r: MARK.picked, j: MARK.rejected }).confirm, false);
});

test("undo adopts old flags only when undone", () => {
  const state = createMarkState({ flags: { a: MARK.selected } });
  const kept = adoptUndo(state, false, { a: MARK.none });
  assert.equal(kept.flags.a, MARK.selected);
  const restored = adoptUndo(state, true, { a: MARK.none });
  assert.equal(restored.flags.a, MARK.none);
  assert.equal(restored.lastUndone, true);
});
