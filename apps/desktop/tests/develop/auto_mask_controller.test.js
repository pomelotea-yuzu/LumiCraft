// node --test apps/desktop/src/auto_mask_controller.test.js
import test from "node:test";
import assert from "node:assert/strict";
import {
  autoStroke,
  createAutoMaskController,
  invertAutoRegion,
  isAutoKind,
} from "../../src/develop/auto_mask_controller.js";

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

test("V3-14/2.2 点选物体：请求→命中→确认按所见 key 回传，取消清状态", async () => {
  const calls = [];
  const controller = createAutoMaskController({
    invoke: async (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "prod_auto_object_detect") {
        return { key: "seen-1", instances: [{ id: 1, coverageId: "c1", fraction: 0.9 }] };
      }
      if (cmd === "prod_auto_object_hit") return 0;
      if (cmd === "prod_auto_object_overlay") return { width: 1, height: 1, rgba: [0, 190, 230, 240] };
      if (cmd === "prod_auto_object_confirm") return { objectId: "auto-object-1" };
      return null;
    },
    applyPatches: async () => {},
    current: () => ({ local_regions: [] }),
    status: () => {},
  });
  const detection = await controller.detectObjects();
  assert.equal(detection.key, "seen-1");
  assert.equal(controller.object.detection.key, "seen-1");
  assert.equal(controller.object.hit, null);
  const hit = await controller.hitObject(120, 340);
  assert.equal(hit, 0);
  assert.equal(controller.object.overlay.rgba.at(-1), 240);
  assert.deepEqual(calls.find((c) => c[0] === "prod_auto_object_hit")[1], {
    req: { x: 120, y: 340, current: null, seen: "seen-1" },
  });
  const confirmed = await controller.confirmObject();
  assert.equal(confirmed.objectId, "auto-object-1");
  assert.deepEqual(calls.find((c) => c[0] === "prod_auto_object_confirm")[1], {
    req: { hit: 0, seen: "seen-1" },
  });
  // 确认后候选清空，避免重复确认写两次。
  assert.equal(controller.object.detection, null);
  assert.equal(controller.object.hit, null);
  await controller.detectObjects();
  await controller.hitObject(1, 2);
  controller.cancelObjects();
  assert.equal(controller.object.detection, null);
  assert.equal(controller.object.hit, null);
});

test("点选取消后在途结果不恢复旧候选", async () => {
  let finish;
  const controller = createAutoMaskController({
    invoke: () => new Promise((resolve) => { finish = resolve; }),
    current: () => ({}),
    status() {},
    applyPatches() {},
  });
  const pending = controller.detectObjects();
  controller.cancelObjects();
  finish({ key: "old", instances: [{}] });
  assert.equal(await pending, null);
  assert.equal(controller.object.detection, null);
  assert.equal(controller.object.busy, false);
});
