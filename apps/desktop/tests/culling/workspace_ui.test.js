import test from "node:test";
import assert from "node:assert/strict";
import {
  adoptActivation,
  adoptStarReceipt,
  clearSelection,
  createWorkspaceState,
  isGroup,
  markCurrent,
  markFailed,
  selectedCountLabel,
  selectedPhotoIds,
  starredPhotoIds,
  stepPhotoId,
  toggleSelection,
} from "../../src/culling/workspace_ui.js";

const fixture = () => ({
  workspaceId: "w1",
  currentPhotoId: "p1",
  entries: [
    { photoId: "p1", name: "A.png", failed: false },
    { photoId: "p2", name: "B.png", failed: false },
    { photoId: "p3", name: "C.png", failed: true },
    { photoId: "p4", name: "D.png", failed: false },
  ],
});

test("C09-01 单张不成组，组状态可区分当前图与勾选", () => {
  assert.equal(isGroup(createWorkspaceState({ entries: [], currentPhotoId: "p1" })), false);
  const state = createWorkspaceState(fixture());
  assert.deepEqual(selectedPhotoIds(state), []);
  const picked = toggleSelection(state, "p2");
  assert.equal(picked.currentId, "p1", "勾选不得换图");
  assert.deepEqual(selectedPhotoIds(picked), ["p2"]);
  assert.equal(state.selected.length, 0, "旧状态不可变");
});

test("C09-02 有序选中接口按显示顺序，切图保留、换组重置", () => {
  const first = createWorkspaceState(fixture());
  const selected = toggleSelection(toggleSelection(first, "p4"), "p2");
  assert.deepEqual(selectedPhotoIds(selected), ["p2", "p4"]);
  assert.deepEqual(selectedPhotoIds(markCurrent(selected, "p4")), ["p2", "p4"]);
  assert.deepEqual(selectedPhotoIds(clearSelection(markCurrent(selected, "p4"))), []);
  const swapped = createWorkspaceState({ ...fixture(), workspaceId: "w2" });
  assert.deepEqual(selectedPhotoIds(swapped), []);
});

test("UI03-01 同组激活保留相交勾选，换组清空", () => {
  const state = toggleSelection(createWorkspaceState(fixture()), "p2");
  const picked = toggleSelection(state, "p4");
  // 同组切图只换当前图与权威清单，勾选按清单顺序保留。
  const same = adoptActivation(picked, {
    workspaceId: "w1",
    currentPhotoId: "p4",
    workspace: { workspaceId: "w1", currentPhotoId: "p4", entries: fixture().entries },
  });
  assert.equal(same.currentId, "p4");
  assert.deepEqual(selectedPhotoIds(same), ["p2", "p4"]);
  // 同一组里换方案／另存也保留勾选。
  assert.deepEqual(selectedPhotoIds(adoptActivation(same, {
    workspaceId: "w1",
    currentPhotoId: "p2",
    workspace: { workspaceId: "w1", currentPhotoId: "p2", entries: fixture().entries },
  })), ["p2", "p4"]);
  // 新组清空。
  assert.deepEqual(selectedPhotoIds(adoptActivation(same, {
    workspaceId: "w2",
    currentPhotoId: "p1",
    workspace: { workspaceId: "w2", currentPhotoId: "p1", entries: fixture().entries },
  })), []);
});

test("UI03-01 失败只标对应卡片，不改当前图与勾选", () => {
  const state = toggleSelection(createWorkspaceState(fixture()), "p2");
  const failed = markFailed(state, "p2", true, "io.decode.raw_decode_failed");
  assert.equal(failed.currentId, state.currentId);
  assert.deepEqual(selectedPhotoIds(failed), ["p2"]);
  assert.equal(failed.entries.find((e) => e.photoId === "p2").failed, true);
  assert.equal(failed.entries.find((e) => e.photoId === "p2").reason, "io.decode.raw_decode_failed");
  assert.equal(failed.entries.find((e) => e.photoId === "p1").failed, false);
  assert.equal(markFailed(failed, "p2", false).entries.find((e) => e.photoId === "p2").reason, null);
  assert.equal(selectedCountLabel(failed), "已勾选 1 张");
});

test("C09-04 上一张/下一张跳过坏项且首尾不循环", () => {
  const state = createWorkspaceState(fixture());
  assert.equal(stepPhotoId(state, 1), "p2");
  assert.equal(stepPhotoId(markCurrent(state, "p2"), 1), "p4", "坏项 p3 被跳过");
  assert.equal(stepPhotoId(markCurrent(state, "p4"), 1), null, "末尾不循环");
  assert.equal(stepPhotoId(markCurrent(state, "p1"), -1), null, "开头不循环");
  const retried = markCurrent(state, "p3", false);
  assert.equal(stepPhotoId(markCurrent(retried, "p2"), 1), "p3");
});

test("C22-01 星标与勾选独立：星标只认权威集合，勾选不动", () => {
  const starred = createWorkspaceState({ ...fixture(), starIds: ["p1", "p3"], starGeneration: 2 });
  assert.deepEqual(starredPhotoIds(starred), ["p1", "p3"]);
  const picked = toggleSelection(starred, "p2");
  assert.deepEqual(starredPhotoIds(picked), ["p1", "p3"], "勾选不改星标");
  assert.deepEqual(selectedPhotoIds(picked), ["p2"], "星标不改勾选");
  assert.equal(picked.currentId, "p1");
});

test("C22-01 过期星标回执不覆盖，当前代次回执合入", () => {
  const state = createWorkspaceState({ ...fixture(), starIds: ["p1"], starGeneration: 3 });
  const stale = adoptStarReceipt(state, { workspaceId: "w1", starIds: ["p2"], starGeneration: 4 }, 2);
  assert.deepEqual(starredPhotoIds(stale), ["p1"], "意图代次过期不采用");
  const otherGroup = adoptStarReceipt(state, { workspaceId: "w2", starIds: ["p2"], starGeneration: 4 }, 3);
  assert.deepEqual(starredPhotoIds(otherGroup), ["p1"], "换组回执不覆盖");
  const fresh = adoptStarReceipt(state, { workspaceId: "w1", starIds: ["p2", "p4"], starGeneration: 4 }, 3);
  assert.deepEqual(starredPhotoIds(fresh), ["p2", "p4"]);
  assert.equal(fresh.starGeneration, 4);
  assert.equal(fresh.currentId, "p1", "打星不换图");
  assert.deepEqual(fresh.selected, [], "打星不动勾选");
});

test("C22-01 同组激活保留星标并采用回执代次，换组重置", () => {
  const state = createWorkspaceState({ ...fixture(), starIds: ["p1", "p4"], starGeneration: 5 });
  const same = adoptActivation(state, {
    workspaceId: "w1",
    currentPhotoId: "p2",
    workspace: {
      workspaceId: "w1", currentPhotoId: "p2", entries: fixture().entries,
      starIds: ["p1", "p4"], starGeneration: 6,
    },
  });
  assert.deepEqual(starredPhotoIds(same), ["p1", "p4"]);
  assert.equal(same.starGeneration, 6);
  const swapped = adoptActivation(same, {
    workspaceId: "w2",
    workspace: { workspaceId: "w2", entries: fixture().entries, starIds: [], starGeneration: 0 },
  });
  assert.deepEqual(starredPhotoIds(swapped), [], "换组清空星标");
});
