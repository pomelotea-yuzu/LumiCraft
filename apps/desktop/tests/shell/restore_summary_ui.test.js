import test from "node:test";
import assert from "node:assert/strict";
import {
  createBundleController,
  formatRestoreCurrentState,
  formatRestoreDependencies,
  formatRestoreImpact,
  BUNDLE_IMPACT_NOTICE,
} from "../../src/shell/bundle_controller.js";

test("V4-02 预检展示本机库状态，未知不当作零", () => {
  assert.match(formatRestoreCurrentState({ kind: "absent" }), /首次恢复/);
  assert.match(
    formatRestoreCurrentState({ kind: "present", position: "/data/workspace" }),
    /将替换本机档库.*\/data\/workspace/,
  );
  assert.match(
    formatRestoreCurrentState({ kind: "unreadable", reason: "busy" }),
    /无法读取或比较.*busy/,
  );
  assert.match(formatRestoreCurrentState(null), /状态未知/);
});

test("V4-02 编辑差异可见同数字异修订、当前独有与旧格式无法比较", () => {
  const text = formatRestoreImpact({
    backupOnly: [
      { variantId: "v-new", variantName: "备份新版本", revision: 2, revisionToken: "aaaa1111" },
    ],
    currentOnly: [
      { variantId: "v-local", variantName: "本机独有版本", revision: 1, revisionToken: "cccc3333" },
    ],
    changed: [
      {
        backup: { variantId: "v-same", variantName: "同数字异修订", revision: 3, revisionToken: "1111aaaa" },
        current: { variantId: "v-same", variantName: "同数字异修订", revision: 3, revisionToken: "2222bbbb" },
      },
    ],
    sameCount: 4,
    incomparable: [
      { side: "backup", reason: "legacy_identity", count: 2 },
      { side: "current", reason: "legacy_schema", count: 1 },
    ],
  });
  assert.match(text, /备份独有版本 1 项：备份新版本/);
  assert.match(text, /仅本机独有版本（恢复后移出）1 项：本机独有版本/);
  assert.match(text, /同内容已保存修订不同 1 项：同数字异修订（备份修订 3·1111aaaa \/ 本机修订 3·2222bbbb）/);
  assert.match(text, /两边已保存修订一致 4 项/);
  assert.match(text, /无法比较：备份侧 2 项（legacy_identity）；本机侧 1 项（legacy_schema）/);
});

test("V4-02 缺件依赖逐项展示名称、来源提示与受影响项", () => {
  const formatted = formatRestoreDependencies([
    { kind: "original", identity: "sha-a", name: "A-sample.nef", status: "verified", affected: [] },
    {
      kind: "original",
      identity: "sha-missing",
      name: "B-sample.nef",
      sourceHint: "/Volumes/archive/photos/B-sample.nef",
      status: "missing",
      affected: ["image_versions:2:source", "project_member:4"],
    },
    {
      kind: "lut",
      identity: "lut-1",
      name: "电影调色.cube",
      sourceHint: "/Users/me/LUTs/电影调色.cube",
      status: "damaged",
      affected: ["lut_asset:1"],
    },
  ]);
  assert.match(formatted.summary, /通过 1 项/);
  assert.match(formatted.summary, /缺件 1 项/);
  assert.match(formatted.summary, /损坏 1 项/);
  assert.equal(formatted.lines.length, 2);
  assert.match(formatted.lines[0], /B-sample\.nef/);
  assert.match(formatted.lines[0], /来源提示：\/Volumes\/archive\/photos\/B-sample\.nef/);
  assert.match(formatted.lines[0], /受影响：image_versions:2:source、project_member:4/);
  assert.match(formatted.lines[1], /电影调色\.cube/);
  assert.match(formatted.lines[1], /损坏/);
});

test("V4-02 预检控制器保留影响、依赖与计数供确认页展示", async () => {
  const ctrl = createBundleController({
    inventory: async () => ({}),
    pickPublishDir: async () => "/tmp/unused",
    publish: async () => ({}),
    pickBundleDir: async () => "/tmp/backup.bundle",
    precheck: async () => ({
      ticket: "brst-4",
      snapshotDigest: "digest-4",
      createdAt: 1700000000,
      dbVersion: 16,
      variantCount: 5,
      projectCount: 1,
      sourceCount: 3,
      checks: [],
      currentState: { kind: "present", position: "/data/workspace" },
      impact: {
        backupOnly: [],
        currentOnly: [{ variantName: "本机独有版本", revision: 1 }],
        changed: [{
          backup: { variantName: "同数字异修订", revision: 3, revisionToken: "aaaa1111" },
          current: { variantName: "同数字异修订", revision: 3, revisionToken: "bbbb2222" },
        }],
        sameCount: 1,
        incomparable: [{ side: "backup", reason: "legacy_identity", count: 1 }],
      },
      dependencies: [{
        kind: "original",
        identity: "sha-missing",
        name: "B-sample.nef",
        sourceHint: "/offline/B-sample.nef",
        status: "missing",
        affected: ["image_versions:2:source"],
      }],
      hasPreferences: false,
      impactNotice: BUNDLE_IMPACT_NOTICE,
    }),
    confirm: async () => ({ ok: true }),
    cancel: () => {},
    onRestartRequired: () => {},
  });
  const result = await ctrl.beginRestore();
  assert.equal(result.ok, true);
  const summary = ctrl.state().candidate;
  assert.equal(summary.currentState.kind, "present");
  assert.equal(summary.dependencies[0].name, "B-sample.nef");
  assert.equal(summary.sourceCount, 3);
  assert.equal(summary.impact.changed[0].current.revision, 3);
  assert.equal(summary.impact.incomparable[0].reason, "legacy_identity");
});

test("V4-02 启动受阻信息展示阶段、原因与涉及位置", async () => {
  const { formatBackupBootStatus } = await import("../../src/shell/backup_dialog_controller.js");
  assert.equal(formatBackupBootStatus({ blocked: false }), "");
  const text = formatBackupBootStatus({
    blocked: true,
    stage: "restore",
    code: "archive.restore_blocked",
    reason: "cleanup_pending",
    locations: ["/data/workspace/lumicraft.edits.sqlite3", "/data/backup-restore/journal.json"],
  });
  assert.match(text, /恢复裁决：archive\.restore_blocked/);
  assert.match(text, /原因：cleanup_pending/);
  assert.match(text, /涉及位置：\/data\/workspace\/lumicraft\.edits\.sqlite3、\/data\/backup-restore\/journal\.json/);
  assert.match(text, /重新|重试/);
  const upgrade = formatBackupBootStatus({ blocked: true, stage: "upgrade", code: "archive.upgrade_blocked" });
  assert.match(upgrade, /档库升级：archive\.upgrade_blocked/);
});
