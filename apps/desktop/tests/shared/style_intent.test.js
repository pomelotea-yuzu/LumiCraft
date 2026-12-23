import test from "node:test";
import assert from "node:assert/strict";
import {
  createSharedIntent,
  parseStrength,
  ownsSharedTrial,
} from "../../src/shared/style_intent.js";

test("shared intent is monotonic across both controllers", () => {
  const shared = createSharedIntent();
  const presetIntent = shared.next(); // 预设控制器取号
  const lutIntent = shared.next(); // LUT 控制器取号
  assert.equal(presetIntent, 1);
  assert.equal(lutIntent, 2);
  assert.equal(shared.current, 2);
  assert.equal(shared.isCurrent(presetIntent), false, "旧预设意图不再是最新");
  assert.equal(shared.isCurrent(lutIntent), true);
});

test("late receipt from other controller is rejected", () => {
  const shared = createSharedIntent();
  const context = { activationId: 7, editContext: 3, revision: 10 };
  const readContext = () => context;
  const oldTicket = {
    intent: shared.next(),
    activation: 7,
    editContext: 3,
    baseRevision: 10,
  };
  shared.next(); // 另一控制器发出更新意图
  assert.equal(
    ownsSharedTrial(shared, oldTicket, readContext),
    false,
    "过期回执不得覆盖新候选",
  );
});

test("ownership requires all tokens match", () => {
  const shared = createSharedIntent();
  const context = { activationId: 7, editContext: 3, revision: 10 };
  const ticket = {
    intent: shared.next(),
    activation: 7,
    editContext: 3,
    baseRevision: 10,
  };
  assert.equal(ownsSharedTrial(shared, ticket, () => context), true);
  assert.equal(
    ownsSharedTrial(shared, ticket, () => ({ ...context, revision: 11 })),
    false,
  );
  assert.equal(
    ownsSharedTrial(shared, ticket, () => ({ ...context, activationId: 8 })),
    false,
  );
});

test("zero strength is explicit, not rewritten to fallback", () => {
  assert.equal(parseStrength(0), 0);
  assert.equal(parseStrength("0"), 0);
  assert.equal(parseStrength(0.0), 0);
  assert.equal(parseStrength(35), 35);
  assert.equal(parseStrength("60"), 60);
});

test("unparsable strength falls back; out of range clamps", () => {
  assert.equal(parseStrength(""), 100);
  assert.equal(parseStrength(null), 100);
  assert.equal(parseStrength("abc"), 100);
  assert.equal(parseStrength(150), 100);
  assert.equal(parseStrength(-5), 0);
  assert.equal(parseStrength(42, 80), 42);
});
