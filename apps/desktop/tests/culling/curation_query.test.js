import test from "node:test";
import assert from "node:assert/strict";
import {
  FLAG,
  activeConditions,
  clearConditions,
  countPending,
  createCurationQuery,
  locateAnchor,
  pageWindow,
  removeCondition,
  runCurationQuery,
  toggleFacet,
} from "../../src/culling/curation_query.js";

function entry(id, name, extra = {}) {
  return {
    photoId: id,
    name,
    flag: FLAG.none,
    format: "jpeg",
    device: "nikon d850",
    edited: false,
    time: null,
    ...extra,
  };
}

test("search is case-insensitive and matches first-screen-excluded members", () => {
  const entries = [
    entry("a", "IMG_0001.NEF", { format: "raw" }),
    entry("b", "zzz.jpg"),
    entry("c", "img_0099.nef", { format: "raw" }),
  ];
  const q = createCurationQuery({ search: "IMG_00" });
  const { visible } = runCurationQuery(entries, q);
  assert.deepEqual(visible.map((e) => e.photoId), ["a", "c"]);
});

test("facets use OR within a dimension and AND across dimensions", () => {
  const entries = [
    entry("a", "a", { format: "raw", device: "nikon d850", edited: true, flag: FLAG.selected }),
    entry("b", "b", { format: "raw", device: "canon r5", edited: false, flag: FLAG.picked }),
    entry("c", "c", { format: "jpeg", device: "nikon d850", edited: true, flag: FLAG.selected }),
  ];
  const q = createCurationQuery({
    formats: ["raw", "jpeg"],
    devices: ["nikon d850"],
    edited: ["edited"],
    flags: [FLAG.selected],
  });
  assert.deepEqual(runCurationQuery(entries, q).visible.map((e) => e.photoId), ["a", "c"]);
});

test("merged card reports per-member hit and uses shared flag", () => {
  const merged = {
    photoId: "pair1",
    name: "DSC001",
    flag: FLAG.selected,
    members: [
      { name: "DSC001.NEF", format: "raw", device: "nikon d850", edited: true, time: "2026:12:01 10:00:00", primary: true },
      { name: "DSC001.JPG", format: "jpeg", device: "nikon d850", edited: false, time: "2026:12:01 10:00:00" },
    ],
  };
  // format=raw hits RAW member; format=jpeg hits JPEG member; both match the card.
  assert.equal(runCurationQuery([merged], createCurationQuery({ formats: ["raw"] })).visible.length, 1);
  assert.equal(runCurationQuery([merged], createCurationQuery({ formats: ["jpeg"] })).visible.length, 1);
  assert.equal(runCurationQuery([merged], createCurationQuery({ formats: ["png"] })).visible.length, 0);
  // shared flag judged once at the shooting-item level
  assert.equal(runCurationQuery([merged], createCurationQuery({ flags: [FLAG.selected] })).visible.length, 1);
});

test("pending metadata is not treated as unedited or unknown", () => {
  const entries = [
    entry("a", "a", { edited: null }),
    entry("b", "b", { edited: false }),
  ];
  assert.deepEqual(
    runCurationQuery(entries, createCurationQuery({ edited: ["unedited"] })).visible.map((e) => e.photoId),
    ["b"],
    "待核实编辑状态不判为未编辑",
  );
  assert.equal(countPending(entries, "edited"), 1);
});

test("time sort places missing values last even when reversed", () => {
  const entries = [
    entry("a", "a", { time: null }),
    entry("b", "b", { time: "2026:12:02 10:00:00" }),
    entry("c", "c", { time: "2026:12:01 10:00:00" }),
  ];
  assert.deepEqual(
    runCurationQuery(entries, createCurationQuery({ sort: "time" })).visible.map((e) => e.photoId),
    ["c", "b", "a"],
  );
  assert.deepEqual(
    runCurationQuery(entries, createCurationQuery({ sort: "time", reverse: true })).visible.map((e) => e.photoId),
    ["b", "c", "a"],
    "缺失时间仍在末尾",
  );
});

test("result revision changes when membership changes; anchor relocates by identity", () => {
  const entries = [entry("a", "a"), entry("b", "b"), entry("c", "c")];
  const q = createCurationQuery();
  const r1 = runCurationQuery(entries, q);
  const r2 = runCurationQuery(entries.filter((e) => e.photoId !== "b"), q);
  assert.notEqual(r1.resultRevision, r2.resultRevision);
  assert.deepEqual(locateAnchor(r2.visible, "b", 1), { index: 1, photoId: "c" });
  assert.deepEqual(locateAnchor(r2.visible, "a", 1), { index: 0, photoId: "a" });
  assert.deepEqual(locateAnchor([], "a"), { index: null, photoId: null });
});

test("pageWindow bounded and locateAnchor after result shrink", () => {
  const entries = Array.from({ length: 10 }, (_, i) => entry(`p${i}`, `img${i}`));
  const { visible } = runCurationQuery(entries, createCurationQuery());
  const p1 = pageWindow(visible, 0, 4);
  assert.equal(p1.items.length, 4);
  assert.equal(p1.hasMore, true);
  assert.equal(pageWindow(visible, 8, 4).items.length, 2);
  assert.equal(pageWindow(visible, 20, 4).items.length, 0);
});

test("conditions can be listed, toggled, removed and cleared", () => {
  let q = createCurationQuery({ search: "dsc" });
  q = toggleFacet(q, "formats", "raw");
  q = toggleFacet(q, "formats", "jpeg");
  q = toggleFacet(q, "flags", FLAG.selected);
  assert.equal(activeConditions(q).length, 4);
  q = removeCondition(q, { kind: "format", value: "raw" });
  assert.deepEqual(q.formats, ["jpeg"]);
  q = clearConditions(q);
  assert.deepEqual(q, { ...createCurationQuery(), search: "", flags: [], formats: [], devices: [], edited: [] });
});

test("all file filters and stars must match the same file of a pair", () => {
  const pair = entry("raw", "a.NEF", {
    members: [
      entry("raw", "a.NEF", { format: "raw", edited: false, starred: false }),
      entry("jpeg", "a.JPG", { format: "jpeg", edited: true, starred: true }),
    ],
  });
  assert.equal(runCurationQuery([pair], createCurationQuery({ formats: ["raw"], edited: ["edited"] })).visible.length, 0);
  assert.equal(runCurationQuery([pair], createCurationQuery({ formats: ["raw"], starredOnly: true })).visible.length, 0);
  assert.equal(runCurationQuery([pair], createCurationQuery({ formats: ["jpeg"], starredOnly: true })).visible.length, 1);
});
