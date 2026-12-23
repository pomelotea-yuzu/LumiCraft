import test from "node:test";
import assert from "node:assert/strict";
import { createWorkspaceState } from "../../src/culling/workspace_ui.js";
import {
  buildExportOptions,
  buildExportRequest,
  buildManifestExportRequest,
  resolveExportSize,
  buildManifestRequest,
  canSubmitExport,
  confirmButtonLabel,
  exportContextStale,
  manifestStale,
  manifestSummary,
  openExportContext,
  scopeIds,
  summarizeBatch,
} from "../../src/export/export_ui.js";

function state() {
  return {
    activationId: 17,
    revision: 4,
    editContext: 9,
    sourceSha256: "a".repeat(64),
    variant: { variantId: "v1", revisionToken: "r1" },
    workspaceState: {
      workspaceId: "w2",
      currentId: "p1",
      entries: [
        { photoId: "p1", name: "a.png" },
        { photoId: "p2", name: "b.png" },
        { photoId: "p3", name: "c.png" },
      ],
      selected: ["p3", "p1"],
    },
  };
}

test("scope ids follow display order and dedupe", () => {
  const captured = openExportContext(state());
  assert.deepEqual(scopeIds(captured, "current"), ["p1"]);
  assert.deepEqual(scopeIds(captured, "selected"), ["p1", "p3"]);
  assert.deepEqual(scopeIds(captured, "all"), ["p1", "p2", "p3"]);
});

test("late selection and changed session cannot submit", () => {
  const captured = openExportContext(state());
  assert.equal(canSubmitExport(captured, state(), "/tmp/out"), true);
  assert.equal(canSubmitExport(captured, state(), null), false);
  const changed = state();
  changed.activationId = 18;
  assert.equal(canSubmitExport(captured, changed, "/tmp/out"), false);
  const switched = state();
  switched.workspaceState.currentId = "p2";
  assert.equal(exportContextStale(captured, switched), true);
  const reselected = state();
  reselected.workspaceState.selected = ["p2"];
  assert.equal(exportContextStale(captured, reselected), true);
});

test("request carries ids and directory only", () => {
  const captured = openExportContext(state());
  const req = buildExportRequest(captured, "selected", "png", "fit2048", "/tmp/out");
  assert.deepEqual(req, {
    workspaceId: "w2",
    currentPhotoId: "p1",
    activationId: 17,
    baseRevision: 4,
    variantId: "v1",
    baseRevisionToken: "r1",
    currentConfirmation: {
      sourcePhotoId: "p1",
      bindingSha256: "a".repeat(64),
      activationId: 17,
      editContext: 9,
      baseRevision: 4,
      noRecord: false,
      variantId: "v1",
      revisionToken: "r1",
    },
    targetVariants: [
      { photoId: "p1" },
      { photoId: "p3" },
    ],
    format: "png",
    size: "fit2048",
    targetDir: "/tmp/out",
    scope: { scope: "selected", selected_ids: ["p1", "p3"] },
  });
  assert.equal(JSON.stringify(req).includes("sourcePath"), false);
  const single = buildExportRequest(captured, "current", "png", "original", "/tmp");
  assert.deepEqual(single.scope, { scope: "current" });
  const all = buildExportRequest(captured, "all", "png", "original", "/tmp");
  assert.deepEqual(all.scope, { scope: "all" });
  assert.deepEqual(scopeIds(captured, "current"), ["p1"]);
});

test("single photo export uses the open receipt workspace identity", () => {
  const single = {
    activationId: 6,
    revision: 2,
    variant: null,
    workspaceState: createWorkspaceState(null),
    workspaceExportId: "w-single",
    currentPhotoId: "p-single",
  };
  const captured = openExportContext(single);
  assert.deepEqual(scopeIds(captured, "current"), ["p-single"]);
  assert.deepEqual(buildExportRequest(captured, "current", "png", "original", "/tmp/out"), {
    workspaceId: "w-single",
    currentPhotoId: "p-single",
    activationId: 6,
    baseRevision: 2,
    variantId: null,
    baseRevisionToken: null,
    currentConfirmation: {
      sourcePhotoId: "p-single",
      bindingSha256: "",
      activationId: 6,
      editContext: 0,
      baseRevision: 2,
      noRecord: true,
      variantId: null,
      revisionToken: null,
    },
    targetVariants: [{ photoId: "p-single" }],
    format: "png",
    size: "original",
    targetDir: "/tmp/out",
    scope: { scope: "current" },
  });
});

test("manifest request carries identity only from the captured context", () => {
  const captured = openExportContext(state());
  assert.deepEqual(buildManifestRequest(captured, "current", 1), null);
  assert.deepEqual(buildManifestRequest(captured, "selected", 3), {
    workspaceId: "w2",
    currentPhotoId: "p1",
    activationId: 17,
    scope: { scope: "selected", selected_ids: ["p1", "p3"] },
    intent: 3,
  });
  assert.deepEqual(buildManifestRequest(captured, "all", 4).scope, { scope: "all" });
});

test("manifest staleness compares header and displayed order", () => {
  const captured = openExportContext(state());
  const manifest = {
    workspaceId: "w2",
    currentPhotoId: "p1",
    activationId: 17,
    baseRevision: 4,
    variantId: "v1",
    revisionToken: "r1",
    rows: [{ photoId: "p1" }, { photoId: "p3" }],
  };
  assert.equal(manifestStale(manifest, captured, "selected"), false);
  assert.equal(manifestStale(null, captured, "selected"), true);
  assert.equal(manifestStale(manifest, captured, "all"), true);
  const changed = state();
  changed.revision = 5;
  assert.equal(manifestStale(manifest, openExportContext(changed), "selected"), true);
});

test("begin request uses displayed rows and only fills the directory", () => {
  const manifest = {
    workspaceId: "w2",
    currentPhotoId: "p1",
    activationId: 17,
    baseRevision: 4,
    variantId: "v1",
    revisionToken: "r1",
    manifestId: 42,
    scope: { scope: "selected", selected_ids: ["p1", "p3"] },
    rows: [
      { photoId: "p1", kind: "currentConfirmed", variantId: "v1", revisionToken: "r1" },
      { photoId: "p3", kind: "archiveConfirmed", variantId: "b", revisionToken: "t-b" },
    ],
  };
  const req = buildManifestExportRequest(manifest, "png", "original", "/tmp/out");
  assert.equal(req.manifestId, 42);
  assert.deepEqual(req.scope, { scope: "selected", selected_ids: ["p1", "p3"] });
  assert.deepEqual(req.targetVariants, [
    { photoId: "p1", variantId: "v1", revisionToken: "r1" },
    { photoId: "p3", variantId: "b", revisionToken: "t-b" },
  ]);
  assert.equal(req.targetDir, "/tmp/out");
  assert.equal(JSON.stringify(req).includes("sourcePath"), false);
});

test("batch summary counts stable statuses", () => {
  const summary = summarizeBatch({
    batchId: 1,
    done: false,
    items: [
      { status: "published" },
      { status: "failed", reason: "io.publish.target_exists" },
      { status: "running" },
      { status: "notRun" },
    ],
  });
  assert.equal(summary.total, 4);
  assert.equal(summary.published, 1);
  assert.equal(summary.failed, 1);
  assert.equal(summary.running, 1);
  assert.deepEqual(summary.reasons, ["io.publish.target_exists"]);
});


test("UI03 R15 mixed manifest shows range/processable/unavailable and honest label", () => {
  const rows = [
    { photoId: "p1", name: "一", kind: "currentConfirmed", revision: 3, revisionToken: "r1" },
    { photoId: "p2", name: "二", kind: "archiveConfirmed", revision: 4, revisionToken: "r2" },
    { photoId: "p3", name: "三", kind: "unavailable", reason: "archive.token_missing" },
  ];
  const summary = manifestSummary({ rows });
  assert.equal(summary.range, 3);
  assert.equal(summary.processable, 2);
  assert.equal(summary.unavailable, 1);
  assert.equal(summary.mixed, true);
  assert.match(summary.reasons[0], /archive.token_missing/);
  assert.equal(confirmButtonLabel(summary), "确认导出");
  assert.equal(confirmButtonLabel(manifestSummary({ rows: rows.slice(0, 2) })), "导出 2 张");
});

test("C22-03 星标范围独立：不改勾选，请求只声明范围种类", () => {
  const s = state();
  s.workspaceState.stars = ["p3", "p1"];
  s.workspaceState.starGeneration = 5;
  const captured = openExportContext(s);
  assert.deepEqual(scopeIds(captured, "stars"), ["p1", "p3"], "按显示同序");
  assert.deepEqual(scopeIds(captured, "selected"), ["p1", "p3"]);
  const req = buildManifestRequest(captured, "stars", 7);
  assert.deepEqual(req.scope, { scope: "stars" }, "不携带客户端星标 ID");
  const full = buildExportRequest(captured, "stars", "png", "original", "/tmp/out");
  assert.deepEqual(full.scope, { scope: "stars" });
});

test("C22-03 星标代次变化使旧面板与旧清单过期", () => {
  const s = state();
  s.workspaceState.stars = ["p1"];
  s.workspaceState.starGeneration = 2;
  const captured = openExportContext(s);
  s.workspaceState.stars = ["p1"];
  s.workspaceState.starGeneration = 3;
  assert.equal(exportContextStale(captured, s), true, "改后又改回仍过期");
  const manifest = {
    workspaceId: "w2", currentPhotoId: "p1", activationId: 17, baseRevision: 4,
    variantId: "v1", revisionToken: "r1", starGeneration: 2,
    scope: { scope: "stars" }, rows: [{ photoId: "p1" }],
  };
  const fresh = openExportContext(s);
  assert.equal(manifestStale(manifest, fresh, "stars"), true, "旧代次清单不得提交");
  manifest.starGeneration = 3;
  assert.equal(manifestStale(manifest, fresh, "stars"), false);
});

test("V3-10 export options carry naming, privacy whitelist and long edge", () => {
  const read = {
    radio: () => "sequence",
    value: (id) => (id === "export-naming-prefix" ? "trip_" : "2400"),
    checked: (id) => id === "export-privacy-shutter" || id === "export-privacy-iso",
  };
  const options = buildExportOptions(read);
  assert.deepEqual(options.privacy, { keep: ["shutter", "iso"] });
  assert.deepEqual(options.naming, {
    mode: "sequence",
    prefix: "trip_",
    suffix: "",
    start: 1,
    digits: 3,
  });
  assert.deepEqual(resolveExportSize("original", "2400"), { maxLongEdge: 2400 });
  assert.equal(resolveExportSize("original", ""), "original");
  assert.equal(resolveExportSize("fit2048", "abc"), "fit2048");
});

test("V3-10 option-free builders stay compatible (default strip-all)", () => {
  const captured = {
    workspaceId: "w1",
    currentId: "p1",
    session: 5,
    baseRevision: 2,
    variant: null,
    selected: [],
    entries: [{ photoId: "p1" }],
  };
  const req = buildExportRequest(captured, "current", "png", "original", "/tmp/out");
  assert.equal(req.privacy, undefined);
  assert.equal(req.naming, undefined);
});
