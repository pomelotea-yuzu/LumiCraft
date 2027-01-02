// V4-24/3.4 · 已采用生成项本机入口与空间依据冲突门回归。
import test from "node:test";
import assert from "node:assert/strict";

import {
  adoptedItemsOf,
  conflictSummaryText,
  createGenerativeAdoptedController,
  disableListOf,
  spatialChangeOf,
} from "../../src/develop/generative_adopted_controller.js";

const DOC = {
  generative: {
    patches: [
      {
        id: "p-1",
        kind: "erase",
        enabled: true,
        rect: { x: 4, y: 6, width: 20, height: 12 },
        blend_radius: 8,
        edge_feather: 2,
      },
      {
        id: "p-2",
        kind: "replace",
        enabled: false,
        rect: { x: 30, y: 8, width: 10, height: 10 },
        blend_radius: 4,
        edge_feather: 0,
      },
    ],
    expansion: {
      enabled: true,
      left: 10,
      top: 0,
      right: 20,
      bottom: 0,
      inner_seam: 3,
    },
  },
  layer_composition: {
    version: 2,
    enabled: true,
    template: "",
    root: {
      id: 0,
      name: "整幅作品",
      kind: "Root",
      visible: true,
      children: [
        {
          id: 7,
          name: "主体 7",
          kind: { Photo: {} },
          visible: true,
          children: [
            {
              id: 8,
              name: "生成背景",
              kind: { Solid: {} },
              visible: true,
              background_for: 7,
              children: [],
            },
          ],
        },
      ],
    },
  },
};

test("已采用项投影覆盖补片、扩图与主体背景", () => {
  const items = adoptedItemsOf(DOC);
  assert.equal(items.length, 4);
  assert.deepEqual(
    items.map((item) => [item.kind, item.id, item.enabled]),
    [
      ["patch", "p-1", true],
      ["patch", "p-2", false],
      ["expansion", "expansion", true],
      ["background", "7", true],
    ],
  );
  assert.deepEqual(items[0].patch, {
    operation: "erase",
    rect: { x: 4, y: 6, width: 20, height: 12 },
    blendRadius: 8,
    edgeFeather: 2,
  });
  assert.equal(items[1].label, "局部替换");
});

test("构图空间变更区分显式清空与未提供", () => {
  const change = spatialChangeOf({
    framing: { quarterTurns: 1, angleTenths: 0 },
    crop: null,
    frameExtras: { zoomMilli: 1200 },
  });
  assert.deepEqual(change, {
    framing: { quarterTurns: 1, angleTenths: 0 },
    crop: null,
    frameExtras: { zoomMilli: 1200 },
  });
  assert.deepEqual(spatialChangeOf({ crop: { x: 1, y: 2, width: 3, height: 4 } }), {
    crop: { x: 1, y: 2, width: 3, height: 4 },
  });
});

test("冲突提示列出受影响项并映射为停用列表", () => {
  const conflicts = [
    { kind: "patch", id: "p-1", objectId: "obj-1" },
    { kind: "expansion", id: "expansion", objectId: "obj-2" },
  ];
  const text = conflictSummaryText(conflicts, adoptedItemsOf(DOC));
  assert.match(text, /生成式消除/);
  assert.match(text, /生成式扩图/);
  assert.deepEqual(disableListOf(conflicts), [
    { kind: "patch", id: "p-1", action: "disable" },
    { kind: "expansion", id: "expansion", action: "disable" },
  ]);
});

test("取消冲突不提交任何写入命令", async () => {
  const calls = [];
  const controller = createGenerativeAdoptedController({
    invoke: async (cmd, args) => {
      calls.push([cmd, args]);
      return [];
    },
  });
  const change = { framing: { quarterTurns: 1, angleTenths: 0 } };
  const conflicts = [{ kind: "patch", id: "p-1", objectId: "obj-1" }];
  const result = await controller.commitSpatialChange(change, conflicts, "cancel");
  assert.equal(result.status, "cancelled");
  assert.deepEqual(calls, []);
});

test("同一步停用并继续只调用原子提交命令且携带完整停用列表", async () => {
  const calls = [];
  const view = { kind: "spatial", id: "patch:p-1", action: "commit", revision: 9, renderGeneration: 3, document: DOC };
  const controller = createGenerativeAdoptedController({
    invoke: async (cmd, args) => {
      calls.push([cmd, args]);
      return cmd === "prod_generative_commit_spatial_change" ? view : [];
    },
  });
  const change = { framing: { quarterTurns: 1, angleTenths: 0 }, crop: null };
  const conflicts = [{ kind: "patch", id: "p-1", objectId: "obj-1" }];
  assert.deepEqual(await controller.conflictsForChange(change), []);
  const result = await controller.commitSpatialChange(change, conflicts, "disable");
  assert.equal(result.status, "committed");
  assert.equal(result.view.revision, 9);
  assert.equal(calls.length, 2);
  assert.equal(calls[0][0], "prod_generative_placement_conflicts_for_change");
  assert.equal(calls[1][0], "prod_generative_commit_spatial_change");
  assert.deepEqual(calls[1][1], {
    framing: { quarterTurns: 1, angleTenths: 0 },
    crop: null,
    disable: [{ kind: "patch", id: "p-1", action: "disable" }],
  });
});

test("已采用项的停用、启用与移除走本机入口", async () => {
  const calls = [];
  const controller = createGenerativeAdoptedController({
    invoke: async (cmd, args) => {
      calls.push([cmd, args]);
      return { revision: 5, renderGeneration: 2, document: DOC };
    },
  });
  for (const action of ["disable", "enable", "remove"]) {
    await controller.update({ kind: "background", id: "7", action });
  }
  assert.deepEqual(calls.map(([cmd, args]) => [cmd, args.req.action]), [
    ["prod_generative_adopted_update", "disable"],
    ["prod_generative_adopted_update", "enable"],
    ["prod_generative_adopted_update", "remove"],
  ]);
});
