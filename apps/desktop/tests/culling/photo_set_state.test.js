import test from "node:test";
import assert from "node:assert/strict";
import {
  addMemberFromCandidate,
  applySaveReceipt,
  clampPreviewCenter,
  contentSignature,
  createSetState,
  currentPageMembers,
  discardDraft,
  focusMember,
  gridShape,
  isDirty,
  moveMember,
  moveMemberBy,
  moveToAdjacentPage,
  moveToEdge,
  pageCount,
  pageForMember,
  previewCenterMovable,
  removeMember,
  replaceMember,
  setLayout,
  setMemberVariant,
  setPreviewCenter,
  setPreviewMode,
  squareObjectPosition,
  stepPage,
  wireLayout,
  wireMembers,
} from "../../src/culling/photo_set_state.js";

const memberWire = (id, sha, name = id, extra = {}) => ({
  memberId: id,
  path: `/tmp/${id}`,
  sha256: sha,
  displayName: name,
  variantId: "",
  previewCenter: null,
  ...extra,
});
const candidate = (refId, sha, name = refId) => ({
  refId,
  path: `/tmp/${name}`,
  sha256: sha,
  displayName: name,
});
const stateOf = (members, extra = {}) => createSetState({
  setId: "s1",
  displayName: "组 A",
  revision: 3,
  previewMode: "small_square",
  members,
  ...extra,
});

test("旧组缺省分页、取景居中；新建组保留小屏方形与预览模式", () => {
  const legacy = createSetState({ setId: "old", displayName: "旧组", revision: 2, members: [memberWire("m1", "a")] });
  assert.equal(legacy.previewMode, "pages");
  assert.equal(legacy.members[0].previewCenter, null);
  const fresh = stateOf([memberWire("m1", "a", "a.jpg", { previewCenter: [0.4, 0.5] })]);
  assert.equal(fresh.previewMode, "small_square");
  assert.deepEqual(fresh.members[0].previewCenter, [0.4, 0.5]);
  assert.equal(isDirty(fresh), false);
});

test("小屏 1–9 张排列与第十张分页", () => {
  const shapes = [1, 2, 3, 4, 5, 9].map((n) => gridShape(n));
  assert.deepEqual(shapes, [
    { columns: 1, rows: 1 },
    { columns: 2, rows: 1 },
    { columns: 3, rows: 1 },
    { columns: 2, rows: 2 },
    { columns: 3, rows: 2 },
    { columns: 3, rows: 3 },
  ]);
  const ten = stateOf(Array.from({ length: 10 }, (_, i) => memberWire(`m${i + 1}`, `sha-${i + 1}`)));
  assert.equal(pageCount(ten), 2);
  const first = currentPageMembers(ten);
  assert.equal(first.length, 9);
  assert.deepEqual(first.map((m) => m.memberId), ["m1", "m2", "m3", "m4", "m5", "m6", "m7", "m8", "m9"]);
  const page2 = stepPage(ten, 1);
  assert.equal(page2.page, 1);
  assert.equal(page2.lastMemberId, "m10", "翻页记该页首项");
  assert.deepEqual(currentPageMembers(page2).map((m) => m.memberId), ["m10"]);
  assert.equal(pageForMember(ten, "m10"), 1);
});

test("切换预览模式让活动成员保持可见页", () => {
  let s = stateOf(Array.from({ length: 10 }, (_, i) => memberWire(`m${i + 1}`, `sha-${i + 1}`)));
  s = focusMember(s, "m10");
  assert.equal(s.page, 1);
  s = setPreviewMode(s, "small_original");
  assert.equal(s.page, 1, "小屏原比例仍按九张一页");
  s = setPreviewMode(s, "pages");
  s = setLayout(s, { perPage: 4 });
  assertEqualsPage(s, "m10", 2);
  s = setPreviewMode(s, "small_square");
  assert.equal(s.page, 1, "切回小屏仍让活动成员可见");
  assert.equal(currentPageMembers(s).some((m) => m.memberId === "m10"), true);
});

function assertEqualsPage(s, memberId, page) {
  assert.equal(s.lastMemberId, memberId);
  assert.equal(s.page, page);
}

test("把十张末张移到首位与反向拖动、焦点跟随", () => {
  let s = stateOf(Array.from({ length: 10 }, (_, i) => memberWire(`m${i + 1}`, `sha-${i + 1}`)));
  s = focusMember(s, "m10");
  s = moveMember(s, 9, 0);
  assert.deepEqual(s.members.map((m) => m.memberId), [
    "m10", "m1", "m2", "m3", "m4", "m5", "m6", "m7", "m8", "m9",
  ]);
  assert.equal(s.lastMemberId, "m10");
  assert.equal(s.page, 0);
  // 反向拖动：第一张拖到原第五张之后（插入槽 5 → 最终下标 4）
  const reversed = moveMember(s, 0, 4);
  assert.deepEqual(reversed.members.map((m) => m.memberId), [
    "m1", "m2", "m3", "m4", "m10", "m5", "m6", "m7", "m8", "m9",
  ]);
  assert.equal(reversed.lastMemberId, "m10");
});

test("键盘上下移与跨页移、组首尾和边界", () => {
  const ten = stateOf(Array.from({ length: 10 }, (_, i) => memberWire(`m${i + 1}`, `sha-${i + 1}`)));
  // m10 在第 2 页首；移到上页末
  let s = moveToAdjacentPage(ten, "m10", -1);
  assert.equal(s.members[8].memberId, "m10");
  assert.equal(s.page, 0);
  assert.equal(s.members.length, 10);
  // m10 在第 1 页末；移到下页首
  s = moveToAdjacentPage(s, "m10", 1);
  assert.equal(s.members[9].memberId, "m10");
  assert.equal(s.page, 1);
  assert.equal(moveToAdjacentPage(s, "m10", 1), s, "末页向下保持原序");
  // 边界上下移保持原状态
  assert.equal(moveMemberBy(ten, "m1", -1), ten);
  assert.equal(moveMemberBy(ten, "m10", 1), ten);
  const moved = moveMemberBy(ten, "m1", 1);
  assert.equal(moved.members[1].memberId, "m1");
  const end = moveToEdge(ten, "m1", "end");
  assert.equal(end.members[9].memberId, "m1");
  const start = moveToEdge(ten, "m10", "start");
  assert.equal(start.members[0].memberId, "m10");
});

test("移出只改成员关系并把锚点交给相邻项", () => {
  let s = stateOf([memberWire("m1", "a"), memberWire("m2", "b"), memberWire("m3", "c")]);
  s = focusMember(s, "m2");
  s = removeMember(s, "m2");
  assert.deepEqual(s.members.map((m) => m.memberId), ["m1", "m3"]);
  assert.equal(s.lastMemberId, "m3", "优先后一项");
  assert.equal(s.page, 0);
  s = focusMember(s, "m3");
  s = removeMember(s, "m3");
  assert.equal(s.lastMemberId, "m1", "末项移出取前一项");
});

test("追加与替换按内容身份判重，替换保留成员 ID/位置并重置取景与版本", () => {
  let s = stateOf([memberWire("m1", "sha-a", "a.jpg", { previewCenter: [0.4, 0.5], variantId: "v1", variantName: "旧版", variantToken: "t1" })]);
  const dup = addMemberFromCandidate(s, candidate("ref-dup", "SHA-A", "dup.jpg"), "m2");
  assert.equal(dup.added, false);
  assert.match(dup.reason, /已在组中/);
  assert.equal(dup.state.members[0].variantId, "v1", "保留原成员版本与位置");
  const added = addMemberFromCandidate(s, candidate("ref-b", "sha-b", "b.jpg"), "m2");
  assert.equal(added.added, true);
  assert.equal(added.state.members[1].memberId, "m2");
  assert.equal(added.state.members[1].candidateRef, "ref-b");
  assert.equal(added.state.members[1].previewCenter, null);
  s = added.state;
  const conflict = replaceMember(s, "m1", candidate("ref-x", "sha-b", "x.jpg"));
  assert.equal(conflict.replaced, false);
  const rep = replaceMember(s, "m1", candidate("ref-c", "sha-c", "c.jpg"));
  assert.equal(rep.replaced, true);
  assert.equal(rep.state.members[0].memberId, "m1");
  assert.equal(rep.state.members[0].sha256, "sha-c");
  assert.equal(rep.state.members[0].variantId, "", "替换后版本回到原片");
  assert.equal(rep.state.members[0].previewCenter, null, "替换重置取景");
  assert.equal(rep.state.members[0].candidateRef, "ref-c");
  assert.equal(rep.state.members[0].replaced, true);
});

test("改选版本重置取景并记录显式版本 token；相同版本不变", () => {
  let s = stateOf([memberWire("m1", "a", "a.jpg", { previewCenter: [0.3, 0.5], variantId: "", variantName: "原片" })]);
  s = setPreviewCenter(s, "m1", [0.3, 0.5]);
  const changed = setMemberVariant(s, "m1", "v2", { name: "暖调", token: "tok-2" });
  const m = changed.members[0];
  assert.equal(m.variantId, "v2");
  assert.equal(m.variantName, "暖调");
  assert.equal(m.variantToken, "tok-2");
  assert.equal(m.previewCenter, null);
  assert.equal(setMemberVariant(changed, "m1", "v2", { name: "暖调", token: "tok-2" }), changed);
});

test("方形取景钳制、可移动方向与 object-position 换算", () => {
  // 横图 2:1：只能水平移动，方形窗口宽占 1/2，中心范围 [0.25, 0.75]
  assert.deepEqual(clampPreviewCenter([0.1, 0.3], 2000, 1000), [0.25, 0.5]);
  assert.deepEqual(clampPreviewCenter([0.9, 0.9], 2000, 1000), [0.75, 0.5]);
  assert.deepEqual(previewCenterMovable(2000, 1000), { x: true, y: false });
  // 竖图 1:2：只能垂直移动
  assert.deepEqual(clampPreviewCenter([0.1, 0.1], 1000, 2000), [0.5, 0.25]);
  assert.deepEqual(previewCenterMovable(1000, 2000), { x: false, y: true });
  assert.deepEqual(previewCenterMovable(1000, 1000), { x: false, y: false });
  // 居中与靠边
  assert.deepEqual(squareObjectPosition([0.5, 0.5], 2000, 1000), [50, 50]);
  assert.deepEqual(squareObjectPosition([0.25, 0.5], 2000, 1000), [0, 50]);
  assert.deepEqual(squareObjectPosition([0.75, 0.5], 2000, 1000), [100, 50]);
  assert.deepEqual(clampPreviewCenter([0.5, 0.5], 0, 0), [0.5, 0.5]);
});

test("保存回执清理草稿引用并重建上次保存；放弃草稿还原全部修改", () => {
  let s = stateOf([memberWire("m1", "sha-a", "a.jpg")]);
  const savedSig = contentSignature(s);
  s = { ...s, displayName: "改名", previewMode: "small_original" };
  s = setMemberVariant(s, "m1", "v9", { name: "新调色", token: "tok9" });
  s = setPreviewCenter(s, "m1", [0.3, 0.5]);
  s = addMemberFromCandidate(s, candidate("ref-b", "sha-b", "b.jpg"), "m2").state;
  assert.equal(isDirty(s), true);
  assert.equal(contentSignature(s) === savedSig, false);
  // 放弃草稿：恢复原名称/模式/版本/取景/成员
  const discarded = discardDraft(s);
  assert.equal(discarded.displayName, "组 A");
  assert.equal(discarded.previewMode, "small_square");
  assert.equal(discarded.members.length, 1);
  assert.equal(discarded.members[0].variantId, "");
  assert.equal(discarded.members[0].previewCenter, null);
  assert.equal(isDirty(discarded), false);
  // 保存回执
  const saved = applySaveReceipt(s, 4);
  assert.equal(saved.revision, 4);
  assert.equal(saved.members[1].candidateRef, null);
  assert.equal(saved.members[1].origin, "saved");
  assert.equal(isDirty(saved), false);
  const wire = wireMembers(saved);
  assert.equal(wire[0].variantId, "v9");
  assert.equal(wire[0].variantToken, "tok9");
  assert.deepEqual(wire[0].previewCenter, [0.3, 0.5]);
  assert.equal("candidateRef" in wire[1], false);
  assert.deepEqual(wireLayout(saved), {
    perPage: 9, aspectMode: "original", targetRatio: "1:1", previewMode: "small_original",
  });
});
