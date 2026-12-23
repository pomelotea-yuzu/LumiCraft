import test from "node:test";
import assert from "node:assert/strict";
import {
  batchProgress,
  createMigrationController,
} from "../../src/shell/migration_controller.js";

function migrationState(overrides = {}) {
  return {
    schema: 1,
    opId: "op-1",
    batches: [
      {
        queueKind: "photo",
        batchId: "photo-1",
        oldTarget: "/old/photo",
        paused: true,
        rows: [
          { rowId: "r1", ordinal: 1, class: "sourceCompleted", fileName: "a.png", reason: "migration.source_completed" },
          { rowId: "r2", ordinal: 2, class: "resumable", fileName: "b.png", reason: "migration.resumable" },
          { rowId: "r3", ordinal: 3, class: "needsReconcile", fileName: "c.png", reason: "migration.needs_reconcile" },
          { rowId: "r4", ordinal: 4, class: "missingDependency", fileName: "d.png", reason: "migration.input_missing", sourceHint: "/Volumes/offline/d.png" },
        ],
      },
      {
        queueKind: "layout",
        batchId: "layout-1",
        oldTarget: "/old/layout",
        paused: true,
        rows: [
          { rowId: "mix:r1", ordinal: 1, class: "verifiedPublished", fileName: "done.png", reason: "migration.verified_published" },
          { rowId: "mix:r2", ordinal: 2, class: "resumable", fileName: "resume.png", reason: "migration.resumable" },
        ],
      },
    ],
    ...overrides,
  };
}

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function harness(overrides = {}) {
  const calls = [];
  const current = migrationState();
  const deps = {
    status: async () => current,
    verify: async (queueKind, batchId) => {
      calls.push(["verify", queueKind, batchId]);
      return current;
    },
    reconcile: async (queueKind, batchId) => {
      calls.push(["reconcile", queueKind, batchId]);
      return current;
    },
    pickTargetDir: async () => "/new/target",
    planTarget: async (queueKind, batchId, targetDir) => {
      calls.push(["planTarget", queueKind, batchId, targetDir]);
      return {
        queueKind,
        batchId,
        targetDir,
        planDigest: "digest-1",
        rows: [
          { rowId: "r2", ordinal: 2, action: "write", file_name: "b-1.png", fileName: "b-1.png", plannedTarget: "/new/target/b-1.png", oldDestination: "/old/photo/b.png" },
          { rowId: "r1", ordinal: 1, action: "skip", reason: "migration.source_completed" },
        ],
      };
    },
    confirmTarget: async (queueKind, batchId, targetDir, planDigest) => {
      calls.push(["confirmTarget", queueKind, batchId, targetDir, planDigest]);
      return {
        queueKind,
        batchId,
        targetDir,
        planDigest,
        alreadyConfirmed: false,
        authorized: ["r2"],
        skipped: ["r1"],
        blocked: [],
      };
    },
    planSaveAs: async (queueKind, batchId, rowId, targetDir) => {
      calls.push(["planSaveAs", queueKind, batchId, rowId, targetDir]);
      return {
        queueKind,
        batchId,
        rowId,
        targetDir,
        fileName: "c-new.png",
        plannedTarget: `${targetDir}/c-new.png`,
        oldDestination: "/old/photo/c.png",
        oldAttemptKey: "pub-old",
        planDigest: "save-digest",
      };
    },
    confirmSaveAs: async (queueKind, batchId, rowId, targetDir, planDigest) => {
      calls.push(["confirmSaveAs", queueKind, batchId, rowId, targetDir, planDigest]);
      return { queueKind, batchId, rowId, plannedTarget: `${targetDir}/c-new.png`, alreadyConfirmed: false };
    },
    continueBatch: async (queueKind, batchId) => {
      calls.push(["continueBatch", queueKind, batchId]);
      return { batchId: 9 };
    },
    ...overrides,
  };
  return { ctrl: createMigrationController(deps), calls, current };
}

test("V4-02 迁移进度按完成/可续/待核对/缺件分类统计", () => {
  const batch = migrationState().batches[0];
  assert.deepEqual(batchProgress(batch), {
    total: 4,
    done: 1,
    resumable: 1,
    needsReconcile: 1,
    missingDependency: 1,
  });
  assert.equal(batchProgress(null).total, 0);
});

test("V4-02 只读核对与输入核对返回逐行分类并记录原因", async () => {
  const h = harness();
  const loaded = await h.ctrl.refreshStatus();
  assert.equal(loaded.ok, true);
  assert.equal(h.ctrl.state().migration.batches.length, 2);
  const verified = await h.ctrl.verify("photo", "photo-1");
  assert.equal(verified.ok, true);
  assert.equal(h.ctrl.state().notice, "输入核对完成");
  const reconciled = await h.ctrl.reconcile("layout", "layout-1");
  assert.equal(reconciled.ok, true);
  assert.deepEqual(h.calls, [
    ["verify", "photo", "photo-1"],
    ["reconcile", "layout", "layout-1"],
  ]);
});

test("V4-02 目标计划预览列出逐行结果，确认后继续并刷新", async () => {
  const h = harness();
  await h.ctrl.refreshStatus();
  const planned = await h.ctrl.planTarget("photo", "photo-1");
  assert.equal(planned.ok, true);
  const plan = h.ctrl.state().plan;
  assert.equal(plan.kind, "target");
  assert.equal(plan.targetDir, "/new/target");
  assert.equal(plan.data.rows[0].fileName, "b-1.png");
  assert.equal(plan.data.rows[0].oldDestination, "/old/photo/b.png");
  assert.equal(plan.data.planDigest, "digest-1");
  const confirmed = await h.ctrl.confirmPlan();
  assert.equal(confirmed.ok, true);
  assert.equal(h.ctrl.state().plan, null);
  assert.match(h.ctrl.state().notice, /已确认新目标 \/new\/target：可继续 1 行，跳过 1 行，阻断 0 行/);
  assert.match(h.ctrl.state().notice, /已继续批次 #9/);
  assert.deepEqual(h.calls, [
    ["planTarget", "photo", "photo-1", "/new/target"],
    ["confirmTarget", "photo", "photo-1", "/new/target", "digest-1"],
    ["continueBatch", "photo", "photo-1"],
  ]);
});

test("V4-02 切换批次后旧计划结果过期不落到新批次", async () => {
  const pending = deferred();
  const h = harness({
    planTarget: async () => pending.promise,
  });
  await h.ctrl.refreshStatus();
  const request = h.ctrl.planTarget("photo", "photo-1");
  await Promise.resolve();
  await Promise.resolve();
  h.ctrl.selectBatch("layout", "layout-1");
  pending.resolve({
    queueKind: "photo",
    batchId: "photo-1",
    targetDir: "/new/target",
    planDigest: "digest-old",
    rows: [],
  });
  const result = await request;
  assert.equal(result.ok, false);
  assert.equal(result.stale, true);
  assert.equal(h.ctrl.state().plan, null, "旧批次计划不得覆盖新批次");
  assert.deepEqual(h.ctrl.state().selected, { queueKind: "layout", batchId: "layout-1" });
});

test("V4-02 主动取消计划或在计划在途时取消，不确认也不回填", async () => {
  const h = harness();
  await h.ctrl.refreshStatus();
  await h.ctrl.planTarget("photo", "photo-1");
  assert.ok(h.ctrl.state().plan);
  const cancelled = h.ctrl.cancelPlan();
  assert.equal(cancelled.ok, true);
  assert.equal(h.ctrl.state().plan, null);
  assert.equal(h.ctrl.state().notice, "已取消");
  assert.equal(h.calls.filter((call) => call[0] === "confirmTarget").length, 0);

  const pending = deferred();
  const h2 = harness({
    planTarget: async () => pending.promise,
  });
  await h2.ctrl.refreshStatus();
  const request = h2.ctrl.planTarget("photo", "photo-1");
  await Promise.resolve();
  await Promise.resolve();
  h2.ctrl.cancelPlan();
  pending.resolve({
    queueKind: "photo",
    batchId: "photo-1",
    targetDir: "/new/target",
    planDigest: "digest-late",
    rows: [],
  });
  const result = await request;
  assert.equal(result.ok, false);
  assert.equal(result.stale, true);
  assert.equal(h2.ctrl.state().plan, null);
});

test("V4-02 核对与确认失败可见原因并可重试成功", async () => {
  let verifyAttempts = 0;
  let confirmAttempts = 0;
  const h = harness({
    verify: async (queueKind, batchId) => {
      verifyAttempts += 1;
      if (verifyAttempts === 1) throw "service.fault.migration.busy";
      return migrationState();
    },
    confirmTarget: async (queueKind, batchId, targetDir, planDigest) => {
      confirmAttempts += 1;
      if (confirmAttempts === 1) throw "service.stale.migration.plan";
      return {
        queueKind,
        batchId,
        targetDir,
        planDigest,
        alreadyConfirmed: false,
        authorized: ["r2"],
        skipped: ["r1"],
        blocked: [],
      };
    },
    continueBatch: async () => ({ batchId: 3 }),
  });
  await h.ctrl.refreshStatus();
  const failed = await h.ctrl.verify("photo", "photo-1");
  assert.equal(failed.ok, false);
  assert.equal(failed.reason, "service.fault.migration.busy");
  assert.equal(h.ctrl.state().lastError.action, "verify");
  const retried = await h.ctrl.retry();
  assert.equal(retried.ok, true);
  assert.equal(h.ctrl.state().lastError, null);

  await h.ctrl.planTarget("photo", "photo-1");
  const confirmFailed = await h.ctrl.confirmPlan();
  assert.equal(confirmFailed.ok, false);
  assert.equal(confirmFailed.reason, "service.stale.migration.plan");
  assert.ok(h.ctrl.state().plan, "确认失败保留原计划供重试");
  assert.equal(h.ctrl.state().lastError.action, "confirm");
  const confirmed = await h.ctrl.retry();
  assert.equal(confirmed.ok, true);
  assert.equal(h.ctrl.state().plan, null);
  assert.equal(confirmAttempts, 2);
  assert.equal(h.ctrl.state().lastError, null);
});

test("V4-02 待核对行另存一份先预览再确认并继续", async () => {
  const h = harness();
  await h.ctrl.refreshStatus();
  const planned = await h.ctrl.planSaveAs("photo", "photo-1", "r3");
  assert.equal(planned.ok, true);
  assert.equal(h.ctrl.state().plan.kind, "saveas");
  assert.equal(h.ctrl.state().plan.rowId, "r3");
  assert.equal(h.ctrl.state().plan.data.plannedTarget, "/new/target/c-new.png");
  assert.equal(h.ctrl.state().plan.data.oldAttemptKey, "pub-old");
  const confirmed = await h.ctrl.confirmPlan();
  assert.equal(confirmed.ok, true);
  assert.match(h.ctrl.state().notice, /已确认另存一份：\/new\/target\/c-new\.png/);
  assert.deepEqual(h.calls, [
    ["planSaveAs", "photo", "photo-1", "r3", "/new/target"],
    ["confirmSaveAs", "photo", "photo-1", "r3", "/new/target", "save-digest"],
    ["continueBatch", "photo", "photo-1"],
  ]);
});
