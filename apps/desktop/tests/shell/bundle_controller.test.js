import test from "node:test";
import assert from "node:assert/strict";
import { createBundleController, BUNDLE_IMPACT_NOTICE } from "../../src/shell/bundle_controller.js";

function harness(overrides = {}) {
  const calls = [];
  let cancels = 0;
  let restarts = 0;
  const ctrl = createBundleController({
    inventory: async () => ({ dependencyCount: 3, byKind: { original: 2, lut: 1 } }),
    pickPublishDir: async () => "/Volumes/backup/full-backup",
    pickBundleDir: async () => "/Volumes/backup/full-backup-2",
    publish: async (path, includeOriginals, prefs) => {
      calls.push(["publish", path, includeOriginals, prefs]);
      return { path, format: 1, payloadCount: 2 };
    },
    precheck: async () => ({
      ticket: "brst-1",
      snapshotDigest: "deadbeef",
      createdAt: 1700000000,
      dbVersion: 15,
      variantCount: 3,
      projectCount: 2,
      sourceCount: 4,
      checks: [{ identity: "lut-x", kind: "external" }],
      hasPreferences: true,
      impactNotice: BUNDLE_IMPACT_NOTICE,
    }),
    confirm: async (ticket, digest) => {
      calls.push(["confirm", ticket, digest]);
      return { ok: true };
    },
    cancel: () => { cancels += 1; },
    onRestartRequired: () => { restarts += 1; },
    restorePreferences: async (prefs) => {
      calls.push(["prefs", prefs]);
      return { applied: true };
    },
    ...overrides,
  });
  return { ctrl, calls, stats: () => ({ cancels, restarts }) };
}

test("清单预览先于发布，可展示分类计数", async () => {
  const h = harness();
  const r = await h.ctrl.previewInventory();
  assert.equal(r.ok, true);
  assert.equal(r.inventory.dependencyCount, 3);
  assert.equal(r.inventory.byKind.lut, 1);
});

test("发布走原生选址并传递原片与偏好选项", async () => {
  const h = harness();
  const r = await h.ctrl.publish(true, { theme: "dark" });
  assert.equal(r.ok, true);
  assert.deepEqual(h.calls[0], ["publish", "/Volumes/backup/full-backup", true, { theme: "dark" }]);
  assert.equal(h.ctrl.state().phase, "menu");
});

test("发布取消不改状态", async () => {
  const h = harness({ pickPublishDir: async () => null });
  const r = await h.ctrl.publish(false, {});
  assert.equal(r.ok, false);
  assert.equal(r.reason, "cancelled");
  assert.equal(h.ctrl.state().phase, "menu");
});

test("发布失败时不用于燥的错误混淆成功", async () => {
  const h = harness({ publish: async () => { throw { stableCode: "service.backup.bundle.target" }; } });
  const r = await h.ctrl.publish(false, {});
  assert.equal(r.ok, false);
  assert.equal(r.reason, "service.backup.bundle.target");
  assert.equal(h.ctrl.state().phase, "menu");
});

test("恢复预检钉住固定影响文案与票", async () => {
  const h = harness();
  const r = await h.ctrl.beginRestore();
  assert.equal(r.ok, true);
  assert.equal(r.summary.notice, BUNDLE_IMPACT_NOTICE);
  assert.equal(r.summary.ticket, "brst-1");
  assert.equal(h.ctrl.state().phase, "restore-summary");
});

test("缺少影响文案的候选被拒", async () => {
  const h = harness({ precheck: async () => ({ ticket: "t", snapshotDigest: "d" }) });
  const r = await h.ctrl.beginRestore();
  assert.equal(r.ok, false);
  assert.equal(r.reason, "no_notice");
});

test("确认只消费一次票", async () => {
  const h = harness();
  await h.ctrl.beginRestore();
  const r = await h.ctrl.confirmRestore();
  assert.equal(r.ok, true);
  assert.deepEqual(h.calls[0], ["confirm", "brst-1", "deadbeef"]);
  assert.equal(h.stats().restarts, 1);
  assert.equal(h.ctrl.state().phase, "done");
  // 再次确认被阶段拒绝。
  const again = await h.ctrl.confirmRestore();
  assert.equal(again.ok, false);
  assert.equal(again.reason, "phase");
});

test("偏好恢复可单独重试且失败不影响主流程", async () => {
  let attempts = 0;
  const h = harness({
    restorePreferences: async () => {
      attempts += 1;
      if (attempts === 1) throw { stableCode: "service.backup.bundle.scan" };
      return { applied: true };
    },
  });
  const first = await h.ctrl.restorePreferences({ theme: "dark" });
  assert.equal(first.ok, false);
  assert.equal(first.reason, "service.backup.bundle.scan");
  const second = await h.ctrl.restorePreferences({ theme: "dark" });
  assert.equal(second.ok, true);
  assert.equal(attempts, 2);
});

test("取消清理候选与票", async () => {
  const h = harness();
  await h.ctrl.beginRestore();
  h.ctrl.cancel();
  assert.equal(h.ctrl.state().phase, "menu");
  assert.equal(h.ctrl.state().candidate, null);
  assert.equal(h.stats().cancels, 1);
});

test("携带原片时确认前选定恢复目录并传入确认", async () => {
  const confirmCalls = [];
  const h = harness({
    confirm: async (ticket, digest, originalsDir) => {
      confirmCalls.push([ticket, digest, originalsDir]);
      return { ok: true };
    },
    precheck: async () => ({
      ticket: "brst-o",
      snapshotDigest: "digest-o",
      createdAt: 1700000000,
      dbVersion: 15,
      variantCount: 1,
      projectCount: 0,
      sourceCount: 2,
      checks: [
        { identity: "orig-a", kind: "verified", detail: { path: "payload/original-abc-0000", bytes: 10 } },
        { identity: "ext", kind: "external" },
      ],
      hasPreferences: false,
      impactNotice: BUNDLE_IMPACT_NOTICE,
    }),
    pickOriginalsDir: async () => "/Volumes/target/originals",
  });
  const pre = await h.ctrl.beginRestore();
  assert.equal(pre.ok, true);
  assert.equal(pre.summary.hasOriginals, true);
  const r = await h.ctrl.confirmRestore();
  assert.equal(r.ok, true);
  assert.deepEqual(confirmCalls, [["brst-o", "digest-o", "/Volumes/target/originals"]]);
  assert.equal(h.stats().restarts, 1);
});

test("未选恢复原片目录时取消确认且不消费票", async () => {
  let confirmCalls = 0;
  const h = harness({
    confirm: async () => {
      confirmCalls += 1;
      return { ok: true };
    },
    precheck: async () => ({
      ticket: "brst-c",
      snapshotDigest: "digest-c",
      createdAt: 1700000000,
      dbVersion: 15,
      variantCount: 1,
      projectCount: 0,
      sourceCount: 1,
      checks: [{ identity: "orig-a", kind: "verified", detail: { path: "payload/original-abc-0000" } }],
      hasPreferences: false,
      impactNotice: BUNDLE_IMPACT_NOTICE,
    }),
    pickOriginalsDir: async () => null,
  });
  await h.ctrl.beginRestore();
  const r = await h.ctrl.confirmRestore();
  assert.equal(r.ok, false);
  assert.equal(r.reason, "cancelled_originals");
  assert.equal(confirmCalls, 0);
  assert.equal(h.stats().restarts, 0);
  assert.equal(h.ctrl.state().phase, "restore-summary");
});

test("迁移队列状态与目标确认委托到服务命令", async () => {
  const h = harness({
    migrationStatus: async () => ({ schema: 1, opId: "op", batches: [{ queueKind: "layout", batchId: "mix", paused: true, rows: [] }] }),
    confirmMigration: async (queueKind, batchId, targetDir) => {
      h.calls.push(["confirmMigration", queueKind, batchId, targetDir]);
      return { queueKind, batchId, targetDir, settled: ["r1"], continued: ["r4"], attention: [], failed: [] };
    },
  });
  const status = await h.ctrl.migrationStatus();
  assert.equal(status.ok, true);
  assert.equal(status.state.batches[0].batchId, "mix");
  const confirmed = await h.ctrl.confirmMigration("layout", "mix", "/out/new");
  assert.equal(confirmed.ok, true);
  assert.deepEqual(h.calls[0], ["confirmMigration", "layout", "mix", "/out/new"]);
});
