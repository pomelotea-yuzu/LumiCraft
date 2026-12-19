import test from "node:test";
import assert from "node:assert/strict";
import { buildFormalSyncRequest, captureSyncSource, presentTargets } from "./sync_confirm.js";

const context = {
  currentId: "p1",
  sourceSha256: "b".repeat(64),
  activationId: 5,
  editContext: 7,
  baseRevision: 3,
  variant: { variantId: "v1", revisionToken: "r1" },
};

test("capture source uses explicit no-record branch only when identity absent", () => {
  const full = captureSyncSource(context);
  assert.equal(full.noRecord, false);
  assert.equal(full.bindingSha256, "b".repeat(64));
  const empty = captureSyncSource({ ...context, variant: null });
  assert.equal(empty.noRecord, true);
});

test("present targets keeps unavailable rows and disables confirm", () => {
  const precheck = {
    rows: [
      {
        photoId: "p2",
        name: "B",
        status: "archiveConfirmed",
        reason: null,
        bindingSha256: "c".repeat(64),
        variants: [
          { variantId: "v2", name: "默认", revision: 4, revisionToken: "r2", current: true },
          { variantId: "v3", name: "高光", revision: 2, revisionToken: "r3", current: false },
        ],
      },
      {
        photoId: "p3",
        name: "C",
        status: "unavailable",
        reason: "archive.token_missing",
        bindingSha256: null,
        variants: [],
      },
    ],
  };
  const presented = presentTargets(precheck, null);
  assert.equal(presented.confirmable, false);
  assert.equal(presented.rows.length, 2);
  assert.equal(presented.rows[0].chosen, "v2");
  assert.equal(presented.unavailable.length, 1);

  const usable = {
    rows: [precheck.rows[0]],
  };
  assert.equal(presentTargets(usable, null).confirmable, true);
});

test("formal request binds selected variant with exact token and excludes no-record default", () => {
  const precheck = {
    rows: [
      {
        photoId: "p2",
        name: "B",
        status: "archiveConfirmed",
        bindingSha256: "c".repeat(64),
        variants: [
          { variantId: "v2", name: "默认", revision: 4, revisionToken: "r2", current: true },
          { variantId: "v3", name: "高光", revision: 2, revisionToken: "r3", current: false },
        ],
      },
    ],
  };
  const presented = presentTargets(precheck, null);
  const base = {
    workspaceId: "w1",
    sourcePhotoId: "p1",
    targetIds: ["p2"],
  };
  const req = buildFormalSyncRequest(
    base,
    captureSyncSource(context),
    presented.rows,
    { p2: "v3" },
    ["tone.contrast"],
  );
  assert.equal(req.targetVariants.length, 1);
  assert.deepEqual(req.targetVariants[0].expectation, {
    kind: "exact",
    variantId: "v3",
    revision: 2,
    revisionToken: "r3",
  });
  assert.equal(req.targetVariants[0].bindingSha256, "c".repeat(64));
  assert.deepEqual(req.sourceConfirmation, captureSyncSource(context));
  assert.deepEqual(req.film, { keys: [] });
  assert.deepEqual(req.lightColorKeys, []);

  // 无档目标：显式 noRecord，不带方案头。
  const noRecordRows = [
    { photoId: "p3", status: "noRecord", bindingSha256: "d".repeat(64), variants: [] },
  ];
  const req2 = buildFormalSyncRequest(base, captureSyncSource(context), noRecordRows, {}, ["exposure.ev"]);
  assert.deepEqual(req2.targetVariants[0].expectation, { kind: "noRecord" });

  // 缺字段一律不成请求。
  assert.equal(buildFormalSyncRequest(base, captureSyncSource(context), presented.rows, {}, []), null);
  assert.equal(
    buildFormalSyncRequest(base, { ...captureSyncSource(context), bindingSha256: "" }, presented.rows, {}, ["k"]),
    null,
  );
});

test("formal request splits light-color keys from scalar and film keys", () => {
  const base = {
    workspaceId: "w1",
    sourcePhotoId: "p1",
    targetIds: ["p2"],
  };
  const rows = [
    { photoId: "p2", status: "noRecord", bindingSha256: "c".repeat(64), variants: [] },
  ];
  const req = buildFormalSyncRequest(
    base,
    captureSyncSource(context),
    rows,
    {},
    ["tone.contrast", "light.band.red", "light.group.curves", "style.film_grain"],
  );
  assert.deepEqual(req.keys, ["tone.contrast"]);
  assert.deepEqual(req.lightColorKeys, ["light.band.red", "light.group.curves"]);
  assert.deepEqual(req.film, { keys: ["style.film_grain"] });
});

test("formal request carries segment sync options and allows segments-only sync", () => {
  const base = { workspaceId: "w1", sourcePhotoId: "p1", targetIds: ["p2"] };
  const rows = [
    { photoId: "p2", status: "noRecord", bindingSha256: "c".repeat(64), variants: [] },
  ];
  const req = buildFormalSyncRequest(
    base,
    captureSyncSource(context),
    rows,
    {},
    [],
    { rawDevelop: true, geometry: false },
  );
  assert.ok(req, "只勾段同步也应成请求");
  assert.deepEqual(req.keys, []);
  assert.deepEqual(req.segments, { rawDevelop: true, geometry: false });
});

test("V3-14/4.1 只选蒙版也能成请求，且只传蒙版 ID 不含轮廓", () => {
  const base = { workspaceId: "w1", sourcePhotoId: "p1", targetIds: ["p2"] };
  const rows = [{
    photoId: "p2",
    name: "b",
    status: "ready",
    bindingSha256: "c".repeat(64),
    variants: [{ variantId: "v2", revision: 1, revisionToken: "r2", current: true }],
  }];
  const req = buildFormalSyncRequest(
    base,
    captureSyncSource(context),
    rows,
    {},
    [],
    {},
    [1, 3],
  );
  assert.ok(req, "只勾蒙版也应成请求");
  assert.deepEqual(req.keys, []);
  assert.deepEqual(req.autoMaskIds, [1, 3]);
  assert.deepEqual(req.segments, { rawDevelop: false, geometry: false });
  // 无蒙版、无键、无段 → 不成请求。
  assert.equal(buildFormalSyncRequest(base, captureSyncSource(context), rows, {}, [], {}, []), null);
});
