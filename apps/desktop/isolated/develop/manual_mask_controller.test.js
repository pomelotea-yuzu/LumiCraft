import test from "node:test";
import assert from "node:assert/strict";
import {
  segmentFromDocument,
  hasEffectiveMasks,
  addMask,
  addComponent,
  createManualMaskController,
} from "./manual_mask_controller.js";

test("segment from document: missing becomes empty", () => {
  assert.deepEqual(segmentFromDocument({}), { version: 1, masks: [] });
  const seg = { version: 1, masks: [{ id: 1, name: "a" }] };
  assert.equal(segmentFromDocument({ manual_masks: seg }), seg);
  assert.equal(hasEffectiveMasks(seg), false, "无来源不算生效（但段仍保留）");
});

test("add mask allocates monotonic id", () => {
  const first = addMask({ version: 1, masks: [] }, "天空");
  assert.equal(first.id, 1);
  const second = addMask(first.segment, "背景");
  assert.equal(second.id, 2);
  assert.equal(second.segment.masks.length, 2);
});

test("add component builds correct geometry", () => {
  let { segment, id } = addMask({ version: 1, masks: [] }, "天空");
  segment = addComponent(segment, id, {
    kind: "linear",
    start: { x: 0, y: 0 },
    end: { x: 10, y: 0 },
  });
  assert.equal(segment.masks[0].components[0].geometry.kind, "linear");
  segment = addComponent(segment, id, {
    kind: "lasso",
    points: [{ x: 0, y: 0 }, { x: 1, y: 0 }, { x: 1, y: 1 }],
    feather: 0.5,
  });
  assert.equal(segment.masks[0].components[1].geometry.kind, "lasso");
  assert.equal(segment.masks[0].components[1].id, 2);
});

test("controller submit command uses JSON or null", async () => {
  const calls = [];
  let doc = {};
  const controller = createManualMaskController({
    invoke: async (name, args) => {
      calls.push({ name, args });
      return {};
    },
    document: () => doc,
    commit: async () => ({}),
    status: () => {},
    clearError: () => {},
    fail: () => {},
  });
  const id = await controller.newMask("天空");
  assert.equal(id, 1);
  assert.equal(calls[0].name, "prod_set_manual_masks");
  assert.match(calls[0].args.segmentJson, /天空/);

  await controller.deleteMask(1);
  assert.equal(calls[1].args.segmentJson, null, "删空后传 null 清除段");
});

test("controller surfaces failures", async () => {
  const controller = createManualMaskController({
    invoke: async () => {
      throw new Error("bad segment");
    },
    document: () => ({}),
    commit: async () => ({}),
    status: () => {},
    clearError: () => {},
    fail: (m) => {
      assert.equal(m, "bad segment");
    },
  });
  const ok = await controller.setSegment({ version: 1, masks: [] });
  assert.equal(ok, false);
});
