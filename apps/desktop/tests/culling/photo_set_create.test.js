import test from "node:test";
import assert from "node:assert/strict";
import { buildCreatePlan, chooseCreateSide, defaultCreateScope, sideLabelOf } from "../../src/culling/photo_set_create.js";
import { projectCurationEntries } from "../../src/culling/curation_projection.js";
import { createCurationQuery } from "../../src/culling/curation_query.js";

const workspace = {
  workspaceId: "w1",
  currentPhotoId: "raw-1",
  entries: [
    { photoId: "raw-1", name: "B.NEF" },
    { photoId: "jpg-1", name: "B.JPG" },
    { photoId: "p3", name: "C.jpg" },
    { photoId: "p4", name: "A.jpg" },
  ],
  selected: [],
  starIds: [],
};

const confirmedPair = {
  pairId: "pair-1",
  rawId: "raw-1",
  jpegId: "jpg-1",
  sharedFlag: 2,
  revision: 1,
  editSource: "",
};

function planInput(overrides = {}) {
  const flags = { "raw-1": 0, "jpg-1": 0, p3: 0, p4: 0 };
  const entries = projectCurationEntries({
    workspace,
    flags,
    revisions: {},
    confirmedPairs: [confirmedPair],
    meta: { devices: {}, times: {}, edited: {}, pending: 0 },
    pairView: null,
    expandedPairs: new Set(),
  });
  return {
    workspace,
    entries,
    query: createCurationQuery({ sort: "name" }),
    selectedFiles: new Set(),
    selectedPairCards: new Set(),
    flags,
    confirmedPairs: [confirmedPair],
    meta: { times: {}, edited: {} },
    scope: "selected",
    sideChoices: {},
    ...overrides,
  };
}

test("无勾选默认精选范围；侧标签识别 RAW/JPEG", () => {
  assert.equal(defaultCreateScope(new Set(), new Set()), "starred");
  assert.equal(defaultCreateScope(new Set(["p1"]), new Set()), "selected");
  assert.equal(sideLabelOf("A.NEF"), "RAW");
  assert.equal(sideLabelOf("A.JPG"), "JPEG");
  assert.equal(sideLabelOf("A.PNG"), "PNG");
});

test("勾选范围：合并卡默认主侧 RAW，可显式改选 JPEG，顺序沿用选片排序", () => {
  const input = planInput({ selectedPairCards: new Set(["raw-1"]), selectedFiles: new Set(["p4", "p3"]) });
  const plan = buildCreatePlan(input);
  assert.deepEqual(plan.photoIds, ["p4", "raw-1", "p3"], "按名称排序且合并卡取默认主侧");
  assert.equal(plan.count, 3);
  const card = plan.items.find((item) => item.key === "raw-1");
  assert.equal(card.side, "RAW");
  assert.equal(card.sides.length, 2);
  const chosen = chooseCreateSide(plan, "raw-1", "jpg-1", {});
  const jpegPlan = buildCreatePlan({ ...input, sideChoices: chosen });
  assert.deepEqual(jpegPlan.photoIds, ["p4", "jpg-1", "p3"]);
  assert.equal(jpegPlan.items.find((item) => item.key === "raw-1").side, "JPEG");
});

test("勾选范围：隐藏勾选保留文件并单独提示，空范围提示如何选择", () => {
  const input = planInput({
    selectedFiles: new Set(["p4"]),
    query: createCurationQuery({ search: "C" }),
  });
  const plan = buildCreatePlan(input);
  assert.deepEqual(plan.photoIds, ["p4"], "被筛选隐藏的勾选文件仍保留");
  assert.equal(plan.hiddenCount, 1);
  assert.match(plan.hiddenNote, /隐藏/);
  assert.equal(plan.items[0].hidden, true);
  const empty = buildCreatePlan(planInput());
  assert.equal(empty.count, 0);
  assert.match(empty.emptyReason, /勾选|精选/);
});

test("精选范围：沿用 V4-04 精选投影与排序，无精选不冒充全部照片", () => {
  const noSelected = buildCreatePlan(planInput({
    scope: "starred",
    flags: { "raw-1": 1, "jpg-1": 1, p3: 3, p4: 0 },
  }));
  assert.equal(noSelected.count, 0);
  assert.match(noSelected.emptyReason, /精选/);
  const withSelected = buildCreatePlan(planInput({
    scope: "starred",
    flags: { "raw-1": 2, "jpg-1": 2, p3: 2, p4: 0 },
    query: createCurationQuery({ sort: "name", reverse: true }),
  }));
  assert.equal(withSelected.count, 2);
  assert.deepEqual(withSelected.items.map((item) => item.photoId), ["p3", "raw-1"], "倒序按名称，合并卡取精选投影当前侧");
  const pairItem = withSelected.items.find((item) => item.pairId === "pair-1");
  assert.deepEqual(pairItem.sides.map((side) => side.photoId).sort(), ["jpg-1", "raw-1"]);
  const choice = chooseCreateSide(withSelected, pairItem.key, "jpg-1", {});
  const switched = buildCreatePlan(planInput({
    scope: "starred",
    flags: { "raw-1": 2, "jpg-1": 2, p3: 2, p4: 0 },
    query: createCurationQuery({ sort: "name", reverse: true }),
    sideChoices: choice,
  }));
  assert.equal(switched.items.find((item) => item.pairId === "pair-1").photoId, "jpg-1");
});

test("换源/空工作区时给出明确原因", () => {
  const plan = buildCreatePlan(planInput({
    scope: "starred",
    workspace: { ...workspace, workspaceId: "" },
  }));
  assert.equal(plan.count, 0);
  assert.match(plan.emptyReason, /清单|就绪/);
});
