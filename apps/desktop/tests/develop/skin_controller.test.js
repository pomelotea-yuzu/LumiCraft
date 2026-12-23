// C15 · 精修控制器的纯函数回归：槽位克隆、祛瑕点命中与半径钳制。
import test from "node:test";
import assert from "node:assert/strict";

export function cloneSlot(slot) {
  return slot ? JSON.parse(JSON.stringify(slot)) : null;
}

export function hitSkinSpot(spots, point, tolerance = 0) {
  return (
    spots.find(
      (spot) =>
        Number.isFinite(spot.x) &&
        Number.isFinite(spot.y) &&
        Math.hypot(point.x - spot.x, point.y - spot.y) <=
          Math.max(spot.radius ?? 0, tolerance),
    ) ?? null
  );
}

export function clampSkinRadius(value) {
  const number = Number(value);
  if (!Number.isFinite(number)) return 8;
  return Math.max(1, Math.min(48, Math.round(number)));
}

test("槽位克隆不共享嵌套对象", () => {
  const slot = {
    object_id: "skin-1",
    params: { smooth: 0.5, cool_warm: 0, reduce_red: 0 },
    spots: [{ id: 1, x: 10, y: 10, radius: 4, donor: [12, 10] }],
  };
  const copy = cloneSlot(slot);
  assert.deepEqual(copy, slot);
  copy.spots[0].x = 20;
  assert.equal(slot.spots[0].x, 10);
  assert.equal(cloneSlot(null), null);
});

test("祛瑕点命中按较大半径判定，越界不命中", () => {
  const spots = [
    { id: 1, x: 10, y: 10, radius: 4 },
    { id: 2, x: 30, y: 30, radius: 4 },
  ];
  assert.equal(hitSkinSpot(spots, { x: 13, y: 10 })?.id, 1);
  assert.equal(hitSkinSpot(spots, { x: 16, y: 10 }, 6)?.id, 1);
  assert.equal(hitSkinSpot(spots, { x: 20, y: 20 }), null);
});

test("半径钳制在 1…48 的整数区间", () => {
  assert.equal(clampSkinRadius(0), 1);
  assert.equal(clampSkinRadius(999), 48);
  assert.equal(clampSkinRadius(12.4), 12);
  assert.equal(clampSkinRadius(Number.NaN), 8);
});

// The earlier geometry-only tests did not exercise synchronization with the editor document.
import { createSkinController } from "../../src/develop/skin_controller.js";

function mockSkinUi() {
  const elements = new Map();
  function make() {
    const events = new Map();
    return {
      value: "0", textContent: "", hidden: false, disabled: false, dataset: {},
      matches: () => false,
      replaceChildren() {},
      addEventListener: (name, fn) => events.set(name, fn),
      fire: (name) => events.get(name)?.(),
    };
  }
  const document = {
    getElementById(id) {
      if (!elements.has(id)) elements.set(id, make());
      return elements.get(id);
    },
    createElement: make,
  };
  document.getElementById("skin-radius").value = "8";
  return document;
}

test("精修确认用同修订权威文档回读，后续点位、半径和冷暖保持附件身份", async () => {
  const document = mockSkinUi();
  const original = {
    object_id: "coverage-7", provider_version: "vision|edgescreen.1", person_object_id: "person-2",
    enabled: true, params: { smooth: 0, cool_warm: 0, reduce_red: 0 }, strokes: [], spots: [],
  };
  let skin = null;
  let revision = 3;
  const edits = [];
  const ui = createSkinController({
    document,
    invoke: async (name, { req }) => {
      if (name === "prod_skin_confirm") return { document: { skin: original }, revision: ++revision };
      assert.equal(name, "prod_skin_edit");
      assert.equal(req.activation, 15);
      const next = structuredClone(req.slot);
      edits.push(next);
      return { document: { skin: next }, revision: ++revision };
    },
    readContext: () => ({ activationId: 15, skinSlot: skin, sourceSize: { width: 200, height: 200 } }),
    applyRevision: (out, activation) => {
      assert.equal(activation, 15);
      skin = out.document.skin;
      ui.setVisible(true); // same redraw path as production syncControlsFrom
      return true;
    },
    status() {}, clearError() {}, fail: (error) => assert.fail(error),
  });
  const settled = () => new Promise((resolve) => setImmediate(resolve));
  await document.getElementById("skin-apply").fire("click");
  assert.equal(ui.onPointerDown({ x: 80, y: 70 }, {}), true);
  await settled();
  assert.equal(edits[0].provider_version, original.provider_version);
  assert.equal(edits[0].person_object_id, original.person_object_id);
  assert.deepEqual(edits[0].spots[0], { id: 1, x: 80, y: 70, radius: 8, donor: [84, 70] });
  assert.equal(ui.onPointerDown({ x: 80, y: 70 }, {}), true);
  ui.onPointerMove({ x: 85, y: 74 });
  assert.equal(skin.spots[0].x, 80, "草稿不能改写确认槽");
  assert.equal(ui.onPointerUp(), true);
  await settled();
  assert.equal(skin.spots[0].x, 85);
  const radius = document.getElementById("skin-radius");
  radius.value = "12";
  radius.fire("input");
  assert.equal(skin.spots[0].radius, 8);
  radius.fire("change");
  await settled();
  assert.equal(skin.spots[0].radius, 12);
  const warm = document.getElementById("skin-warm");
  warm.value = "0.4";
  warm.fire("change");
  await settled();
  assert.deepEqual(skin.params, { smooth: 0, cool_warm: 0.4, reduce_red: 0 });
  assert.equal(skin.spots[0].radius, 12);
});
