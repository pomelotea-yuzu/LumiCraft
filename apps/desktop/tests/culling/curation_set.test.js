import test from "node:test";
import assert from "node:assert/strict";
import {
  addMember,
  addResolvedPair,
  createSetState,
  currentPageMembers,
  focusMember,
  moveMember,
  moveToAdjacentPage,
  pageCount,
  removeMember,
  replaceMember,
  setLayout,
  setMemberVariant,
  stepPage,
  wireMembers,
} from "../../src/culling/curation_set.js";

const m = (id, sha, name = id) => ({ memberId: id, path: `/tmp/${id}`, sha256: sha, displayName: name, variantId: "" });

function stateOf(members, perPage = 9) {
  return createSetState({
    setId: "s1",
    displayName: "组 A",
    revision: 1,
    members,
    perPage,
  });
}

test("add dedups by identity and keeps existing member version", () => {
  let s = stateOf([m("m1", "sha-a")]);
  s = setMemberVariant(s, "m1", "v-look");
  const dup = addMember(s, m("m2", "sha-a"), "new-id");
  assert.equal(dup.added, false);
  assert.match(dup.reason, /已在组中/);
  assert.equal(dup.state.members[0].variantId, "v-look", "保留原成员版本与位置");

  const ok = addMember(s, m("m2", "sha-b"), "new-id");
  assert.equal(ok.added, true);
  assert.equal(ok.state.members[1].memberId, "new-id");
});

test("resolved pair uses the chosen file", () => {
  const s = stateOf([]);
  const added = addResolvedPair(s, m("jpg", "sha-jpg"), "mid");
  assert.equal(added.state.members[0].sha256, "sha-jpg");
});

test("replace keeps memberId and rejects cross-member conflict", () => {
  let s = stateOf([m("m1", "sha-a"), m("m2", "sha-b")]);
  const rep = replaceMember(s, 0, m("fresh", "sha-c", "new"));
  assert.equal(rep.replaced, true);
  assert.equal(rep.state.members[0].memberId, "m1");
  assert.equal(replaceMember(s, 0, m("x", "sha-b")).replaced, false);
});

test("remove only changes membership and adjusts page", () => {
  let s = stateOf([m("m1", "a"), m("m2", "b"), m("m3", "c")], 2);
  s = focusMember(s, "m2");
  s = removeMember(s, "m2");
  assert.equal(s.members.length, 2);
  assert.equal(s.lastMemberId, null);
  assert.equal(pageCount(s), 1);
});

test("move and cross-page reorder", () => {
  let s = stateOf([m("m1", "a"), m("m2", "b"), m("m3", "c"), m("m4", "d")], 2);
  s = moveMember(s, 0, 2);
  assert.deepEqual(s.members.map((x) => x.memberId), ["m2", "m3", "m1", "m4"]);
  s = { ...s, page: 0 };
  s = moveToAdjacentPage(s, "m2", 1);
  // m2 原在第 1 页首，移到第 2 页首（下标 2）：移除后 [m3,m1,m4]，插入到 2 → [m3,m1,m2,m4]。
  assert.deepEqual(s.members.map((x) => x.memberId), ["m3", "m1", "m2", "m4"]);
});

test("layout pages and last-page partial", () => {
  let s = stateOf([m("m1", "a"), m("m2", "b"), m("m3", "c")], 2);
  assert.equal(pageCount(s), 2);
  assert.deepEqual(currentPageMembers(s).map((x) => x.memberId), ["m1", "m2"]);
  s = stepPage(s, 1);
  assert.deepEqual(currentPageMembers(s).map((x) => x.memberId), ["m3"]);
  s = setLayout(s, { perPage: 4, aspectMode: "target", targetRatio: "4:5" });
  assert.equal(s.perPage, 4);
  assert.equal(s.aspectMode, "target");
  assert.equal(s.page, 0, "改每页张数后夹回有效页");
  assert.equal(currentPageMembers(s).length, 3);
});

test("wireMembers carries exact file binding and version ref", () => {
  let s = stateOf([m("m1", "sha-a", "one.NEF")]);
  s = setMemberVariant(s, "m1", "v-look");
  const wire = wireMembers(s);
  assert.equal(wire[0].sha256, "sha-a");
  assert.equal(wire[0].variantId, "v-look");
  assert.equal(wire[0].memberId, "m1");
});
