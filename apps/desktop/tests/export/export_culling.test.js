// V4-11 T02 · 选片纯浏览导出范围投影与请求构造。
import test from "node:test";
import assert from "node:assert/strict";
import { projectCurationEntries } from "../../src/culling/curation_projection.js";
import { createCurationQuery } from "../../src/culling/curation_query.js";
import {
  buildCullingExportPlan,
  buildCullingExportRequest,
  buildCullingManifestRequest,
  cullingManifestStale,
  defaultCullingExportScope,
} from "../../src/export/export_culling.js";

const workspace = {
  workspaceId: "w1",
  currentPhotoId: "p3",
  bindingGeneration: 4,
  entries: [
    { photoId: "raw-1", name: "B.NEF" },
    { photoId: "jpg-1", name: "B.JPG" },
    { photoId: "p3", name: "C.jpg" },
    { photoId: "p4", name: "A.jpg" },
  ],
  selected: [],
  starIds: ["p4"],
  stars: ["p4"],
};

const confirmedPair = {
  pairId: "pair-1",
  rawId: "raw-1",
  jpegId: "jpg-1",
  sharedFlag: 2,
  revision: 1,
  editSource: "",
};

function input(overrides = {}) {
  const flags = { "raw-1": 0, "jpg-1": 0, p3: 2, p4: 2, ...(overrides.flags ?? {}) };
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
    selectedFiles: [],
    selectedPairCards: [],
    flags,
    confirmedPairs: [confirmedPair],
    meta: { times: {}, edited: {} },
    sideChoices: {},
    ...overrides,
  };
}

test("所选范围按网格排序展开，合并卡默认匹配主侧，显式改选与双选分别成行", () => {
  const plan = buildCullingExportPlan(input({
    selectedFiles: ["p4", "p3"],
    selectedPairCards: ["raw-1"],
  }), "selected");
  assert.deepEqual(plan.orderedPhotoIds, ["p4", "raw-1", "p3"], "A → B(合并卡 RAW) → C");
  assert.equal(plan.count, 3);
  const card = plan.items.find((item) => item.key === "raw-1");
  assert.equal(card.side, "RAW");
  assert.equal(card.sides.length, 2);

  const switched = buildCullingExportPlan(input({
    selectedFiles: ["p4", "p3"],
    selectedPairCards: ["raw-1"],
    sideChoices: { "raw-1": "jpg-1" },
  }), "selected");
  assert.deepEqual(switched.orderedPhotoIds, ["p4", "jpg-1", "p3"], "显式改选 JPEG 侧");

  const both = buildCullingExportPlan(input({
    selectedFiles: ["raw-1", "jpg-1"],
    selectedPairCards: [],
  }), "selected");
  assert.deepEqual(both.orderedPhotoIds.sort(), ["jpg-1", "raw-1"], "明确选择两侧时分别成行");
  assert.equal(both.count, 2);
});

test("隐藏勾选单独计数、默认不带入，明确选择后才加入", () => {
  const filtered = input({
    selectedFiles: ["p4"],
    query: createCurationQuery({ search: "C" }),
  });
  const plan = buildCullingExportPlan(filtered, "selected");
  assert.equal(plan.count, 0, "隐藏勾选默认不包含");
  assert.equal(plan.hiddenCount, 1);
  assert.equal(plan.available, false);
  assert.match(plan.hiddenNote, /隐藏/);
  const included = buildCullingExportPlan({ ...filtered, includeHidden: true }, "selected");
  assert.deepEqual(included.orderedPhotoIds, ["p4"]);
  assert.equal(included.count, 1);
  assert.match(included.hiddenNote, /已包含/);
});

test("星标和整个来源跨当前筛选，隐藏项按同一排序落位", () => {
  const filtered = input({
    query: createCurationQuery({ search: "C" }),
  });
  const stars = buildCullingExportPlan(filtered, "stars");
  assert.deepEqual(stars.orderedPhotoIds, ["p4", "p3"], "星标按名称排序，含被筛选隐藏的 p4");
  assert.equal(stars.hiddenCount, 1);

  const all = buildCullingExportPlan(filtered, "all");
  assert.deepEqual(all.orderedPhotoIds, ["p4", "raw-1", "p3"], "整组按网格排序且合并卡取一份");
  assert.equal(all.count, 3);
  assert.equal(all.hiddenCount, 2, "p4 与合并卡默认侧 raw-1 都被名称筛选隐藏");
});

test("无当前照片时当前范围不可用，并给出下一步原因", () => {
  const none = buildCullingExportPlan(input({ workspace: { ...workspace, currentPhotoId: null } }), "current");
  assert.equal(none.available, false);
  assert.match(none.emptyReason, /当前/);
  const current = buildCullingExportPlan(input(), "current");
  assert.deepEqual(current.orderedPhotoIds, ["p3"]);
  assert.equal(current.count, 1);
});

test("默认范围优先可见勾选，其次落到整个来源", () => {
  assert.equal(defaultCullingExportScope(input()), "all", "无勾选时不冒充所选");
  assert.equal(defaultCullingExportScope(input({ selectedFiles: ["p4"] })), "selected");
  assert.equal(
    defaultCullingExportScope(input({ selectedFiles: ["p4"], query: createCurationQuery({ search: "C" }) })),
    "all",
    "勾选全被筛选隐藏时落到整个来源",
  );
});

test("清单与接纳请求携带绑定代次与有序实际文件 ID，不传源路径", () => {
  const capture = { workspaceId: "w1", bindingGeneration: 4 };
  const manifestReq = buildCullingManifestRequest(capture, ["p4", "raw-1"], 3);
  assert.deepEqual(manifestReq, {
    workspaceId: "w1",
    currentPhotoId: "",
    activationId: 0,
    scope: { scope: "culling", ordered_ids: ["p4", "raw-1"], binding_generation: 4 },
    intent: 3,
  });
  assert.equal(buildCullingManifestRequest(capture, [], 4), null);
  const manifest = {
    manifestId: 21,
    source: "culling",
    workspaceId: "w1",
    bindingGeneration: 4,
    rows: [{ photoId: "p4" }, { photoId: "raw-1" }],
  };
  assert.equal(cullingManifestStale(manifest, capture, ["p4", "raw-1"]), false);
  assert.equal(cullingManifestStale(manifest, capture, ["raw-1", "p4"]), true, "顺序变化视为过期");
  assert.equal(cullingManifestStale({ ...manifest, bindingGeneration: 5 }, capture, ["p4", "raw-1"]), true);
  assert.equal(cullingManifestStale({ ...manifest, source: "editor" }, capture, ["p4", "raw-1"]), true);

  const req = buildCullingExportRequest(manifest, capture, ["p4", "raw-1"], "jpeg", { maxLongEdge: 2000 }, "/out", {
    naming: { mode: "original", prefix: "", suffix: "" },
  });
  assert.equal(req.manifestId, 21);
  assert.equal(req.baseRevision, 0);
  assert.equal(req.targetDir, "/out");
  assert.deepEqual(req.scope, {
    scope: "culling",
    ordered_ids: ["p4", "raw-1"],
    binding_generation: 4,
  });
  assert.equal(JSON.stringify(req).includes("sourcePath"), false);
});
