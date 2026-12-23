import test from "node:test";
import assert from "node:assert/strict";
import {
  MARK,
  adoptBatch,
  adoptUndo,
  createMarkState,
  flagOf,
  freezeBatch,
  nextFlag,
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
    bindingGeneration: 2,
    targets: [{ kind: "file", photoId: "a", flag: MARK.selected, expectedRevision: 0 }],
    signature: sig,
    advanceTo: "b",
  });
  assert.equal(frozen.request.bindingGeneration, 2, "冻结请求携带绑定代次");
  state = frozen.state;
  const adopted = adoptBatch(state, frozen.intent, { applied: 1 }, {
    signature: sig,
    flags: { a: MARK.selected },
    revisions: { a: 1 },
  });
  assert.equal(flagOf(adopted.state, "a"), MARK.selected);
  assert.equal(adopted.advanceTo, "b", "单项 + 焦点未变才自动前进");
});

test("batch does not advance when user changed filter/focus during write", () => {
  let state = createMarkState();
  const sig = sourceSignature({ sourceId: "w1", queryKey: "q1", focusId: "a" });
  const frozen = freezeBatch(state, {
    scope: "w1",
    targets: [{ kind: "file", photoId: "a", flag: MARK.picked, expectedRevision: 0 }],
    signature: sig,
    advanceTo: "b",
  });
  state = frozen.state;
  const newSig = sourceSignature({ sourceId: "w1", queryKey: "q2", focusId: "c" });
  const adopted = adoptBatch(state, frozen.intent, { applied: 1 }, {
    signature: newSig,
    flags: { a: MARK.picked },
  });
  assert.equal(adopted.advanceTo, null, "用户已切片/改筛选，不强移焦点");
  assert.equal(flagOf(adopted.state, "a"), MARK.picked, "同一来源仍合入权威回执标记");
});

test("multi-target batch never auto-advances; stale intent ignored", () => {
  let state = createMarkState();
  const sig = "w1|q1|a";
  const frozen = freezeBatch(state, {
    scope: "w1",
    targets: [
      { kind: "file", photoId: "a", flag: 1, expectedRevision: 0 },
      { kind: "file", photoId: "b", flag: 1, expectedRevision: 0 },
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

test("undo adopts old flags only when undone", () => {
  const state = createMarkState({ flags: { a: MARK.selected } });
  const kept = adoptUndo(state, false, { a: MARK.none });
  assert.equal(kept.flags.a, MARK.selected);
  const restored = adoptUndo(state, true, { a: MARK.none });
  assert.equal(restored.flags.a, MARK.none);
  assert.equal(restored.lastUndone, true);
});
