import test from "node:test";
import assert from "node:assert/strict";
import { projectStrip, stripNeighbor } from "../../src/culling/strip_projection.js";
import { stepPhotoId } from "../../src/culling/workspace_ui.js";

function ws(entries, extra = {}) {
  return {
    workspaceId: "w1",
    currentPhotoId: entries[0]?.photoId ?? null,
    entries,
    starIds: [],
    starGeneration: 0,
    ...extra,
  };
}

function input(overrides = {}) {
  return {
    workspace: ws([
      { photoId: "p1", name: "a.jpg" },
      { photoId: "p2", name: "b.jpg" },
      { photoId: "p3", name: "c.jpg" },
    ]),
    marksState: "ready",
    flags: {},
    confirmedPairs: [],
    meta: null,
    sort: { key: "name" },
    currentId: "p1",
    ...overrides,
  };
}

test("只浏览当前来源的精选（选片标记 2），顺序沿用选片排序与方向", () => {
  const projection = projectStrip(input({
    flags: { p1: 2, p2: 1, p3: 2 },
    currentId: "p1",
    sort: { key: "name", reverse: true },
  }));
  assert.equal(projection.status, "selected");
  assert.equal(projection.note, "精选");
  assert.deepEqual(projection.entries.map((e) => e.photoId), ["p3", "p1"], "按选片排序倒序");
  assert.equal(projection.currentIndex, 1);
  assert.equal(projection.currentOutside, false);
  // 星标与批量勾选不进入照片带范围。
  const starredOnly = projectStrip(input({
    workspace: ws([
      { photoId: "p1", name: "a.jpg" },
      { photoId: "p2", name: "b.jpg" },
    ], { starIds: ["p2"], selected: ["p2"] }),
    flags: { p1: 2, p2: 0 },
    currentId: "p1",
  }));
  assert.deepEqual(starredOnly.entries.map((e) => e.photoId), ["p1"], "星标/勾选不会把未精选照片带入照片带");
});

test("标记正在读取或失败时保留当前编辑并给出状态", () => {
  const loading = projectStrip(input({ marksState: "loading" }));
  assert.equal(loading.status, "loading");
  assert.equal(loading.entries.length, 0);
  assert.match(loading.note, /正在读取/);
  const failed = projectStrip(input({ marksState: "failed" }));
  assert.equal(failed.status, "failed");
  assert.match(failed.note, /可重试/);
  const stale = projectStrip(input({ marksState: "stale" }));
  assert.equal(stale.status, "failed", "读回失败同样显示可重试等待状态");
});

test("确认没有精选时显示全部照片（暂无精选），仍按同一排序", () => {
  const projection = projectStrip(input({
    flags: { p1: 1, p2: 3 },
    sort: { key: "name", reverse: true },
    currentId: "p2",
  }));
  assert.equal(projection.status, "unselected");
  assert.equal(projection.note, "全部照片（暂无精选）");
  assert.deepEqual(projection.entries.map((e) => e.photoId), ["p3", "p2", "p1"]);
  assert.equal(projection.currentIndex, 1);
  assert.equal(projection.currentOutside, false);
});

test("当前照片不在精选里：保留编辑，提示并可从下一张进入首个可用精选", () => {
  const projection = projectStrip(input({
    flags: { p1: 2, p3: 2 },
    currentId: "p2",
  }));
  assert.equal(projection.currentOutside, true);
  assert.equal(projection.currentIndex, -1);
  assert.equal(projection.note, "当前照片不在精选中");
  assert.equal(stripNeighbor(projection, 1, "p2"), "p1", "下一张进入第一张可用精选");
  assert.equal(stripNeighbor(projection, -1, "p2"), null, "上一张不可用");
});

test("已确认配对合并为一条目，续修侧按当前编辑/显式切侧/续修记录/已修/格式偏好解析", () => {
  const entries = [
    { photoId: "raw", name: "shot.NEF" },
    { photoId: "jpg", name: "shot.JPG" },
  ];
  const pairs = [{ pairId: "pair-1", rawId: "raw", jpegId: "jpg", sharedFlag: 2, revision: 1 }];
  const base = {
    workspace: ws(entries),
    marksState: "ready",
    flags: { raw: 2, jpg: 2 },
    confirmedPairs: pairs,
    meta: null,
    sort: { key: "name" },
  };
  const defaultRaw = projectStrip({ ...base, currentId: null });
  assert.equal(defaultRaw.entries.length, 1);
  assert.equal(defaultRaw.entries[0].photoId, "raw", "无记录默认 RAW");
  assert.deepEqual(defaultRaw.entries[0].sides.map((s) => s.photoId), ["raw", "jpg"]);
  // 当前编辑在 JPEG 侧：条目归到正在编辑的一侧。
  const editingJpeg = projectStrip({ ...base, currentId: "jpg" });
  assert.equal(editingJpeg.entries[0].photoId, "jpg");
  assert.equal(editingJpeg.currentIndex, 0);
  // 服务返回续修来源。
  const editSourceJpeg = projectStrip({
    ...base,
    confirmedPairs: [{ ...pairs[0], editSource: "jpeg" }],
    currentId: null,
  });
  assert.equal(editSourceJpeg.entries[0].photoId, "jpg");
  // 缺记录时优先仅有的一份已确认修法。
  const onlyJpegEdited = projectStrip({
    ...base,
    meta: { times: {}, edited: { raw: false, jpg: true } },
    currentId: "raw",
  });
  assert.equal(onlyJpegEdited.entries[0].photoId, "raw", "当前编辑优先于续修规则");
  const onlyJpegEditedOutside = projectStrip({
    ...base,
    meta: { times: {}, edited: { raw: false, jpg: true } },
    currentId: null,
  });
  assert.equal(onlyJpegEditedOutside.entries[0].photoId, "jpg");
  // 显式切侧覆盖续修顺序。
  const explicit = projectStrip({
    ...base,
    editSides: { "pair-1": "jpeg" },
    currentId: null,
  });
  assert.equal(explicit.entries[0].photoId, "jpg");
});

test("配对仅一侧在范围时只用该侧；不可用侧标注失败并保留换侧信息", () => {
  const single = projectStrip({
    workspace: ws([{ photoId: "jpg", name: "shot.JPG" }]),
    marksState: "ready",
    flags: { jpg: 2 },
    confirmedPairs: [{ pairId: "pair-1", rawId: null, jpegId: "jpg", sharedFlag: 2, revision: 4 }],
    currentId: "jpg",
  });
  assert.equal(single.entries.length, 1);
  assert.equal(single.entries[0].photoId, "jpg");
  assert.equal(single.entries[0].rawId, null);
  assert.deepEqual(single.entries[0].memberIds, ["jpg"]);

  const failed = projectStrip({
    workspace: ws([
      { photoId: "raw", name: "shot.NEF", failed: true, reason: "io.open" },
      { photoId: "jpg", name: "shot.JPG" },
    ]),
    marksState: "ready",
    flags: { raw: 2, jpg: 2 },
    confirmedPairs: [{ pairId: "pair-1", rawId: "raw", jpegId: "jpg", sharedFlag: 2, revision: 1 }],
    meta: { times: {}, edited: { raw: false, jpg: true } },
    currentId: null,
  });
  assert.equal(failed.entries.length, 1);
  assert.equal(failed.entries[0].sides.length, 2, "保留两侧供明确换侧");
  assert.equal(failed.entries[0].photoId, "jpg", "续修规则选到可用侧");
});

test("前后导航略过不可用卡片，首尾停在当前图，不绕回", () => {
  const entries = [
    { photoId: "p1", name: "a.jpg" },
    { photoId: "p2", name: "b.jpg", failed: true, reason: "io.open" },
    { photoId: "p3", name: "c.jpg" },
  ];
  const projection = projectStrip(input({
    workspace: ws(entries),
    flags: { p1: 2, p2: 2, p3: 2 },
    currentId: "p1",
  }));
  assert.equal(projection.entries.map((e) => e.photoId).join(","), "p1,p2,p3");
  assert.equal(stripNeighbor(projection, 1, "p1"), "p3", "下一张略过已确认不可用卡片");
  assert.equal(stripNeighbor(projection, -1, "p1"), null, "首项上一张停在当前图（无目标）");
  assert.equal(stripNeighbor(projection, 1, "p3"), null, "末项下一张停在当前图（无目标）");
  assert.equal(stripNeighbor(projection, -1, "p3"), "p1");
});

test("已保存项目按项目成员投影并定位保存的打开位置", () => {
  const projection = projectStrip(input({
    workspace: ws(
      [
        { photoId: "m1", name: "A-wave.png" },
        { photoId: "m2", name: "C-tone.png" },
      ],
      { currentPhotoId: "m2", projectId: "proj-1" },
    ),
    flags: { m1: 2, m2: 2 },
    currentId: "m2",
  }));
  assert.equal(projection.status, "selected");
  assert.deepEqual(projection.entries.map((e) => e.photoId), ["m1", "m2"]);
  assert.equal(projection.currentIndex, 1, "定位到项目保存的打开位置");
  assert.equal(projection.currentOutside, false);
});

test("随记 34：旧完整清单相邻与精选序列错位，新序列由缩略图/按钮/方向键共用", () => {
  const entries = [
    { photoId: "p1", name: "a.jpg" },
    { photoId: "p2", name: "b.jpg" },
    { photoId: "p3", name: "c.jpg" },
  ];
  // 复现旧行为：照片带按 1、3 显示，前后按钮却在完整清单找相邻项 → 从 1 传出 2。
  const oldFullListStep = stepPhotoId({
    entries: entries.map((e) => ({ photoId: e.photoId, name: e.name, failed: false })),
    currentId: "p1",
  }, 1);
  assert.equal(oldFullListStep, "p2", "修复前按钮在完整清单找相邻项");
  // 修复后：缩略图（entries）、下一张按钮与照片带方向键读同一精选序列。
  const projection = projectStrip(input({
    workspace: ws(entries),
    flags: { p1: 2, p3: 2 },
    currentId: "p1",
  }));
  assert.deepEqual(projection.entries.map((e) => e.photoId), ["p1", "p3"]);
  assert.equal(projection.entries[1].photoId, "p3", "点击第 3 张缩略图走同一序列");
  assert.equal(stripNeighbor(projection, 1, "p1"), "p3", "下一张按钮/方向键直接到第 3 张");
  assert.equal(stripNeighbor(projection, -1, "p3"), "p1");
});

test("时间排序缺失时间置末尾，反向不翻转缺失项", () => {
  const projection = projectStrip(input({
    workspace: ws([
      { photoId: "p1", name: "a.jpg" },
      { photoId: "p2", name: "b.jpg" },
      { photoId: "p3", name: "c.jpg" },
    ]),
    flags: { p1: 2, p2: 2, p3: 2 },
    meta: { times: { p1: "2026:12:02 10:00:00", p3: "2026:12:01 10:00:00" }, edited: {} },
    sort: { key: "time", reverse: true },
  }));
  assert.deepEqual(projection.entries.map((e) => e.photoId), ["p1", "p3", "p2"]);
});
