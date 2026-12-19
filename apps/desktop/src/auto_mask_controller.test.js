// node --test apps/desktop/src/auto_mask_controller.test.js
import test from "node:test";
import assert from "node:assert/strict";
import {
  autoStroke,
  createAutoMaskController,
  invertAutoRegion,
  isAutoKind,
} from "./auto_mask_controller.js";

test("只把主体与天空当自动区", () => {
  assert.equal(isAutoKind("subject"), true);
  assert.equal(isAutoKind("sky"), true);
  assert.equal(isAutoKind("person"), false);
  assert.equal(isAutoKind("brush"), false);
});

test("反选只翻当前标记，保留对象、笔迹、参数与开关", () => {
  const region = {
    id: 7,
    enabled: false,
    params: { "exposure.ev": { f32: 1 } },
    geometry: {
      kind: "sky",
      object_id: "auto-1",
      inverted: false,
      strokes: [{ stroke: { erase: false }, inverted: true }],
    },
  };
  const patch = invertAutoRegion(region);
  assert.equal(patch.id, 7);
  assert.equal(patch.enabled, false);
  assert.equal(patch.geometry.inverted, true);
  assert.equal(patch.geometry.object_id, "auto-1");
  assert.equal(patch.geometry.strokes[0].inverted, true);
  assert.deepEqual(patch.params, region.params);
  assert.equal(invertAutoRegion({ geometry: { kind: "brush" } }), null);
});

test("自动笔迹记住落笔时的所见侧", () => {
  assert.deepEqual(autoStroke({ erase: true }, true), {
    stroke: { erase: true },
    inverted: true,
  });
});

test("候选只在显式应用后进入文档；失败状态可区分", async () => {
  const calls = [];
  let doc = { local_regions: [] };
  const messages = [];
  const controller = createAutoMaskController({
    invoke: async (name, args) => {
      calls.push([name, args]);
      if (name === "prod_auto_detect") {
        return { candidates: [{ candidate_id: "candidate-1", preview: new Array(4096).fill(0), coverage: 0.7 }], reason: "" };
      }
      doc = {
        local_regions: [{
          id: 3,
          geometry: { kind: "subject", object_id: "auto-9", inverted: false, strokes: [] },
          params: {},
        }],
      };
      return { object_id: "auto-9", region_id: 3, revision: 8 };
    },
    current: () => doc,
    status: (text) => messages.push(text),
    applyPatches: async () => {},
  });
  await controller.detect("subject");
  assert.equal(calls[0][0], "prod_auto_detect");
  assert.deepEqual(doc.local_regions, [], "查看候选不写文档");
  assert.match(controller.message(), /未应用候选/);
  await controller.apply(false);
  assert.deepEqual(calls[1], ["prod_auto_confirm", { req: { kind: "subject", replace: false, candidateId: "candidate-1" } }]);
  assert.equal(doc.local_regions.length, 1);
  await controller.cancel("subject");
  assert.equal(controller.candidate(), null);
  assert.equal(calls.at(-1)[0], "prod_auto_cancel", "取消须通知服务端失效候选槽");
});
