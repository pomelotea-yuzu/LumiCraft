// V4-14/12 · 参考取色赋给渐变指定色标 / 双色调暗亮部的独立候选回归。
import assert from "node:assert/strict";
import test from "node:test";
import { createColorAssignment, targetOptions } from "../../src/develop/color_assignment.js";

const SAMPLE = { r: 17, g: 34, b: 51, space: "sRGB", converted: false };

function baseline() {
  return {
    revision: 7,
    segment: {
      version: 2,
      color_order: [
        "style.color.lut", "style.color.match", "style.color.gradient",
        "style.color.duotone", "style.color.selective", "style.color.split_tone",
        "style.color.film_tone",
      ],
      color: {
        gradient: {
          component: { enabled: true, strength_percent: 35 },
          range: { mask_id: "" },
          stops: [
            { position: 0, color: [10, 20, 30] },
            { position: 500, color: [100, 110, 120] },
            { position: 1000, color: [240, 230, 220] },
          ],
        },
        duotone: {
          component: { enabled: true, strength_percent: 35 },
          range: { mask_id: "" },
          shadow: [20, 30, 40],
          highlight: [210, 200, 190],
          balance: 500,
          transition: 320,
        },
      },
    },
  };
}

function harness() {
  let base = baseline();
  let draft = null;
  const calls = [];
  const assignment = createColorAssignment({
    readBaseline: () => base,
    previewDraft: async (seg) => { calls.push("preview"); draft = seg; },
    commitDraft: async () => {
      calls.push("commit");
      base = { revision: base.revision + 1, segment: draft };
      draft = null;
    },
    cancelDraft: async () => { calls.push("cancel"); draft = null; },
    status() {},
  });
  return {
    assignment, calls,
    get base() { return base; },
    bumpRevision() { base = { ...base, revision: base.revision + 1 }; },
    deleteMiddleStop() {
      const seg = JSON.parse(JSON.stringify(base.segment));
      seg.color.gradient.stops.splice(1, 1);
      base = { ...base, segment: seg };
    },
  };
}

test("目标列表覆盖渐变指定色标与双色调暗亮部，只取色不写参数", () => {
  const h = harness();
  const options = targetOptions(h.base.segment);
  assert.equal(options.length, 5);
  assert.ok(options.some((o) => o.value === "gradient:1"));
  assert.ok(options.some((o) => o.value === "duotone:shadow"));
  assert.ok(options.some((o) => o.value === "duotone:highlight"));
  h.assignment.setSample(SAMPLE, h.base.revision);
  assert.deepEqual(h.calls, [], "只取色不改变参数");
});

test("试用渐变指定色标只改该色标，取消恢复、采用一步写入", async () => {
  const h = harness();
  h.assignment.setSample(SAMPLE, h.base.revision);
  h.assignment.chooseTarget("gradient:1");
  assert.equal(await h.assignment.trial(), true);
  assert.deepEqual(h.calls, ["preview"], "试用不写历史");
  assert.deepEqual(h.assignment.sample, SAMPLE);
  await h.assignment.cancel();
  assert.deepEqual(h.calls, ["preview", "cancel"]);
  assert.deepEqual(h.base.segment.color.gradient.stops[1].color, [100, 110, 120]);

  assert.equal(await h.assignment.trial(), true);
  assert.equal(await h.assignment.adopt(), true);
  assert.deepEqual(h.calls, ["preview", "cancel", "preview", "commit"]);
  assert.deepEqual(h.base.segment.color.gradient.stops[1].color, [17, 34, 51]);
  assert.deepEqual(h.base.segment.color.gradient.stops[0].color, [10, 20, 30], "其他色标原样保留");
  assert.deepEqual(h.base.segment.color.gradient.stops[2].color, [240, 230, 220]);
});

test("双色调暗部/亮部可分别赋色，切目标废弃旧试用", async () => {
  const h = harness();
  h.assignment.setSample(SAMPLE, h.base.revision);
  assert.equal(h.assignment.chooseTarget("duotone:shadow"), true);
  await h.assignment.trial();
  assert.equal(h.assignment.canAdopt, true);
  assert.equal(h.assignment.chooseTarget("duotone:highlight"), true, "切目标作废旧试用");
  assert.equal(h.assignment.canAdopt, false);
  assert.deepEqual(h.calls, ["preview", "cancel"]);
  await h.assignment.trial();
  await h.assignment.adopt();
  assert.deepEqual(h.base.segment.color.duotone.highlight, [17, 34, 51]);
  assert.deepEqual(h.base.segment.color.duotone.shadow, [20, 30, 40], "暗部未受影响");
});

test("版本变化或目标色标删除时废弃过期赋色", async () => {
  const h = harness();
  h.assignment.setSample(SAMPLE, h.base.revision);
  h.assignment.chooseTarget("gradient:1");
  await h.assignment.trial();
  h.bumpRevision();
  assert.equal(await h.assignment.adopt(), false, "版本变化不得采用旧候选");
  assert.equal(h.assignment.canAdopt, false);

  h.assignment.setSample(SAMPLE, h.base.revision);
  h.assignment.chooseTarget("gradient:1");
  await h.assignment.trial();
  h.deleteMiddleStop();
  assert.equal(await h.assignment.adopt(), false, "目标色标删除后不得应用");
  assert.equal(h.assignment.canAdopt, false);
});
