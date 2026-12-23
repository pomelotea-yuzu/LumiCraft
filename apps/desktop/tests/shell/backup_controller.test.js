import test from "node:test";
import assert from "node:assert/strict";
import { createBackupController, IMPACT_NOTICE } from "../../src/shell/backup_controller.js";

function harness() {
  let restarts = 0;
  let cancels = 0;
  const calls = [];
  const ctrl = createBackupController({
    pickBackupPath: async () => "/tmp/backup.lcbackup",
    pickSavePath: async () => "/tmp/out.lcbackup",
    precheck: async () => ({
      ticket: "rst-1",
      digest: "deadbeef",
      createdAt: 1700000000,
      projectCount: 2,
      variantCount: 3,
      impactNotice: IMPACT_NOTICE,
    }),
    create: async (path) => {
      calls.push(["create", path]);
      return { path, digest: "abc" };
    },
    confirm: async (ticket, digest) => {
      calls.push(["confirm", ticket, digest]);
      return { restartRequired: true };
    },
    cancel: () => { cancels += 1; },
    onRestartRequired: () => { restarts += 1; },
  });
  return { ctrl, calls, stats: () => ({ restarts, cancels }) };
}

test("menu 起步，创建备份走原生选址", async () => {
  const h = harness();
  assert.equal(h.ctrl.state().phase, "menu");
  const r = await h.ctrl.createBackup();
  assert.equal(r.ok, true);
  assert.deepEqual(h.calls[0], ["create", "/tmp/out.lcbackup"]);
});

test("恢复候选进入摘要态并展示固定影响文案", async () => {
  const h = harness();
  const r = await h.ctrl.beginRestore();
  assert.equal(r.ok, true);
  assert.equal(h.ctrl.state().phase, "summary");
  assert.equal(h.ctrl.state().candidate.notice, IMPACT_NOTICE);
  assert.ok(h.ctrl.state().candidate.notice.includes("不合并"));
});

test("确认只消费一次票，成功后要求重启", async () => {
  const h = harness();
  await h.ctrl.beginRestore();
  const first = await h.ctrl.confirmRestore();
  assert.equal(first.ok, true);
  assert.equal(h.stats().restarts, 1);
  assert.equal(h.ctrl.state().phase, "done");
  const second = await h.ctrl.confirmRestore();
  assert.equal(second.ok, false);
  assert.equal(second.reason, "phase");
  assert.equal(h.stats().restarts, 1, "重复确认不得再次触发退出");
});

test("空白态同样可进入恢复（控制器不依赖当前照片）", async () => {
  const h = harness();
  // 控制器没有任何「需要当前照片」前置；menu → beginRestore 直接可用。
  const r = await h.ctrl.beginRestore();
  assert.equal(r.ok, true);
  assert.equal(h.ctrl.state().candidate.projectCount, 2);
});

test("取消回到 menu 并清理票", async () => {
  const h = harness();
  await h.ctrl.beginRestore();
  h.ctrl.cancel();
  assert.equal(h.ctrl.state().phase, "menu");
  assert.equal(h.ctrl.state().candidate, null);
  assert.equal(h.stats().cancels, 1);
});
