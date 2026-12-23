import test from "node:test";
import assert from "node:assert/strict";
import { createMarkCoordinator } from "../../src/culling/mark_coordinator.js";
import { MARK } from "../../src/culling/mark_controller.js";
import { projectCurationEntries } from "../../src/culling/curation_projection.js";
import { createCurationQuery, runCurationQuery } from "../../src/culling/curation_query.js";

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

function createServer({ flags = {}, revisions = {}, pairs = [] } = {}) {
  const server = {
    flags: { ...flags },
    revisions: { ...revisions },
    pairs: pairs.map((p) => ({ ...p })),
    calls: [],
    lastUndo: null,
    failMarks: false,
    failUndo: false,
    afterApply: null,
    beforeApply: null,
  };
  server.undoOutcome = null;
  server.invoke = async (cmd, args) => {
    server.calls.push({ cmd, args });
    if (cmd === "prod_curation_marks") {
      if (server.failMarks) throw new Error("service.archive.unavailable");
      return { flags: { ...server.flags }, revisions: { ...server.revisions }, pairs: server.pairs.map((p) => ({ ...p })) };
    }
    if (cmd === "prod_curation_apply_marks") {
      if (server.beforeApply) await server.beforeApply(args);
      let changed = 0;
      for (const item of args.req.items) {
        if (item.kind === "file") {
          if ((server.revisions[item.photoId] ?? 0) !== item.expectedRevision) {
            throw new Error("service.archive.stale_write");
          }
          if ((server.flags[item.photoId] ?? 0) !== item.flag) {
            const old = server.flags[item.photoId] ?? 0;
            server.flags[item.photoId] = item.flag;
            server.revisions[item.photoId] = (server.revisions[item.photoId] ?? 0) + 1;
            changed += 1;
            server.lastUndo = { kind: "file", photoId: item.photoId, oldFlag: old };
          }
        } else if (item.kind === "pair") {
          const pair = server.pairs.find((p) => p.pairId === item.pairId);
          if (!pair || pair.revision !== item.expectedRevision) {
            throw new Error("service.archive.stale_write");
          }
          if (pair.sharedFlag !== item.flag) {
            const old = pair.sharedFlag;
            pair.sharedFlag = item.flag;
            pair.revision += 1;
            changed += 1;
            server.lastUndo = { kind: "pair", pairId: pair.pairId, oldFlag: old };
          }
        } else if (item.kind === "confirmPair") {
          const rawRev = server.revisions[item.rawId] ?? 0;
          const jpegRev = server.revisions[item.jpegId] ?? 0;
          if (rawRev !== item.expectedRawRevision || jpegRev !== item.expectedJpegRevision) {
            throw new Error("service.archive.stale_write");
          }
          const pairId = `pair-${server.pairs.length + 1}`;
          server.pairs.push({ pairId, rawId: item.rawId, jpegId: item.jpegId, sharedFlag: item.flag, revision: 1 });
          server.flags[item.rawId] = item.flag;
          server.flags[item.jpegId] = item.flag;
          changed += 1;
        }
      }
      if (server.afterApply) server.afterApply(args);
      return { applied: changed };
    }
    if (cmd === "prod_curation_undo_marks") {
      if (server.failUndo) throw new Error("service.archive.write_failed");
      if (server.undoOutcome) return server.undoOutcome;
      if (!server.lastUndo) return { undone: false, outcome: "none" };
      if (server.lastUndo.kind === "file") {
        const { photoId, oldFlag } = server.lastUndo;
        server.flags[photoId] = oldFlag;
        server.revisions[photoId] = (server.revisions[photoId] ?? 0) + 1;
      } else {
        const pair = server.pairs.find((p) => p.pairId === server.lastUndo.pairId);
        if (pair) {
          pair.sharedFlag = server.lastUndo.oldFlag;
          pair.revision += 1;
        }
      }
      server.lastUndo = null;
      return { undone: true, outcome: "undone" };
    }
    throw new Error(`unexpected command ${cmd}`);
  };
  return server;
}

function setup({
  entries = [{ photoId: "p1", name: "a.jpg" }, { photoId: "p2", name: "b.jpg" }],
  flags = {},
  revisions = {},
  pairs = [],
  pairView = null,
  selection = { files: [], pairCards: [] },
  query = createCurationQuery(),
  source = { workspaceId: "w1", bindingGeneration: 0 },
} = {}) {
  const server = createServer({ flags, revisions, pairs });
  const ws = {
    workspaceId: source.workspaceId,
    currentPhotoId: entries[0]?.photoId ?? null,
    entries,
    starIds: [],
    starGeneration: 0,
    bindingGeneration: source.bindingGeneration,
  };
  let currentSource = { ...source };
  let currentSelection = selection;
  let currentQuery = query;
  let signatureExtra = "";
  let coord;
  const notices = [];
  const busyLog = [];
  const readEntries = () => projectCurationEntries({
    workspace: ws,
    flags: coord.currentMarks.flags,
    revisions: coord.currentMarks.revisions,
    confirmedPairs: coord.currentMarks.confirmedPairs ?? [],
    meta: null,
    pairView,
    expandedPairs: new Set(),
  });
  coord = createMarkCoordinator({
    invoke: server.invoke,
    readSource: () => currentSource,
    readEntries,
    readQuery: () => currentQuery,
    readVisibleEntryIds: () => runCurationQuery(readEntries(), currentQuery).visible.map((e) => e.photoId),
    readSelection: () => currentSelection,
    readSignature: () => `${currentSource.workspaceId}|${runCurationQuery(readEntries(), currentQuery).resultRevision}|${ws.currentPhotoId ?? ""}|${signatureExtra}`,
    onBusy: (busy) => busyLog.push(busy),
    onNotice: (text) => notices.push(text),
  });
  return {
    coord,
    server,
    ws,
    notices,
    busyLog,
    setSignatureExtra: (value) => { signatureExtra = value; },
    setSelection: (next) => { currentSelection = next; },
    setQuery: (next) => { currentQuery = next; },
    switchSource: (next) => { currentSource = next; },
  };
}

test("单张改标成功后更新标记、保留撤回资格，签名未变才前进", async () => {
  const { coord, server } = setup();
  await coord.load();
  const outcome = await coord.applySingle("p1", MARK.picked, { advanceTo: "p2" });
  assert.equal(outcome.kind, "applied");
  assert.equal(outcome.applied, 1);
  assert.equal(outcome.advanceTo, "p2");
  assert.equal(outcome.readbackFailed, false);
  assert.equal(coord.snapshot().marks.flags.p1, MARK.picked);
  assert.equal(coord.snapshot().marks.canUndo, true);
  const applyCall = server.calls.find((c) => c.cmd === "prod_curation_apply_marks");
  assert.equal(applyCall.args.req.bindingGeneration, 0);
  assert.deepEqual(applyCall.args.req.items, [
    { kind: "file", photoId: "p1", expectedRevision: 0, flag: MARK.picked },
  ]);
});

test("慢写期间焦点/筛选变化：同来源仍刷新标记但不自动前进", async () => {
  const { coord, server, setSignatureExtra } = setup();
  await coord.load();
  const gate = deferred();
  server.beforeApply = () => gate.promise;
  const pending = coord.applySingle("p1", MARK.picked, { advanceTo: "p2" });
  await new Promise((resolve) => setTimeout(resolve, 0));
  setSignatureExtra("changed");
  gate.resolve();
  const outcome = await pending;
  assert.equal(outcome.kind, "applied");
  assert.equal(outcome.advanceTo, null, "用户已移焦/改筛选，不强移焦点");
  assert.equal(coord.snapshot().marks.flags.p1, MARK.picked, "同来源权威回执仍刷新标记");
});

test("慢写在途显示忙态并拒绝新的改标，完成后恢复", async () => {
  const { coord, server, busyLog } = setup({ selection: { files: ["p1", "p2"], pairCards: [] } });
  await coord.load();
  const gate = deferred();
  server.beforeApply = () => gate.promise;
  const first = coord.applySingle("p1", MARK.picked);
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(coord.snapshot().busy, "saving");
  const second = await coord.applySingle("p2", MARK.picked);
  assert.equal(second.kind, "blocked");
  assert.equal(second.reason, "busy");
  assert.match(second.message, /正在保存标记/);
  const batch = await coord.applyBatch(MARK.picked);
  assert.equal(batch.kind, "blocked");
  gate.resolve();
  const done = await first;
  assert.equal(done.kind, "applied");
  assert.equal(coord.snapshot().busy, null);
  assert.deepEqual(busyLog, ["saving", null]);
  assert.equal(server.calls.filter((c) => c.cmd === "prod_curation_apply_marks").length, 1);
});

test("慢写后换来源：迟到回执丢弃，不覆盖新来源状态", async () => {
  const { coord, server, switchSource } = setup();
  await coord.load();
  const gate = deferred();
  server.beforeApply = () => gate.promise;
  const pending = coord.applySingle("p1", MARK.picked);
  await new Promise((resolve) => setTimeout(resolve, 0));
  switchSource({ workspaceId: "w2", bindingGeneration: 0 });
  coord.reset();
  gate.resolve();
  const outcome = await pending;
  assert.equal(outcome.kind, "stale-source");
  assert.deepEqual(coord.snapshot().marks.flags, {});
  assert.equal(coord.snapshot().readState, "idle");
  assert.equal(coord.snapshot().error, null);
});

test("标记读取失败不把未知当未标记：拒绝写入并可重试", async () => {
  const { coord, server } = setup();
  server.failMarks = true;
  const failed = await coord.load();
  assert.equal(failed.ok, false);
  assert.equal(coord.snapshot().readState, "failed");
  const blocked = await coord.applySingle("p1", MARK.picked);
  assert.equal(blocked.kind, "blocked");
  assert.equal(blocked.reason, "unread");
  assert.equal(server.calls.filter((c) => c.cmd === "prod_curation_apply_marks").length, 0);
  server.failMarks = false;
  assert.equal((await coord.load()).ok, true);
  const ok = await coord.applySingle("p1", MARK.picked);
  assert.equal(ok.kind, "applied");
});

test("提交成功但读回失败：说明已提交、等待刷新，重试读取后恢复", async () => {
  const { coord, server } = setup();
  await coord.load();
  server.afterApply = () => { server.failMarks = true; };
  const outcome = await coord.applySingle("p1", MARK.picked);
  assert.equal(outcome.kind, "applied");
  assert.equal(outcome.readbackFailed, true);
  assert.match(outcome.message, /已标记/);
  assert.match(outcome.message, /等待刷新/);
  assert.equal(coord.snapshot().readState, "stale");
  const blocked = await coord.applySingle("p2", MARK.picked);
  assert.equal(blocked.kind, "blocked");
  assert.equal(blocked.reason, "unread");
  assert.match(blocked.message, /等待刷新|重试读取/);
  server.failMarks = false;
  server.afterApply = null;
  assert.equal((await coord.load()).ok, true);
  assert.equal(coord.snapshot().marks.flags.p1, MARK.picked);
  assert.equal((await coord.applySingle("p2", MARK.picked)).kind, "applied");
});

test("修订冲突后刷新最新标记并可重试", async () => {
  const { coord, server } = setup({ flags: { p1: MARK.picked }, revisions: { p1: 2 } });
  await coord.load();
  // 别处先把 p1 改为淘汰（修订 3），本地仍持有修订 2。
  server.flags.p1 = MARK.rejected;
  server.revisions.p1 = 3;
  const conflict = await coord.applySingle("p1", MARK.selected);
  assert.equal(conflict.kind, "conflict");
  assert.match(conflict.message, /已刷新最新标记/);
  assert.equal(coord.snapshot().marks.pending, null);
  assert.equal(coord.snapshot().marks.flags.p1, MARK.rejected, "刷新后保留最新已保存值");
  assert.equal(coord.snapshot().marks.revisions.p1, 3);
  const retry = await coord.applySingle("p1", MARK.selected);
  assert.equal(retry.kind, "applied");
  const lastApply = server.calls.filter((c) => c.cmd === "prod_curation_apply_marks").at(-1);
  assert.equal(lastApply.args.req.items[0].expectedRevision, 3, "重试使用刷新后的修订");
  assert.equal(coord.snapshot().marks.flags.p1, MARK.selected);
});

test("同值提交不改变撤回资格；配对确认不覆盖普通改标撤回记录", async () => {
  const entries = [
    { photoId: "p1", name: "solo.jpg" },
    { photoId: "p2", name: "shot.NEF" },
    { photoId: "p3", name: "shot.JPG" },
  ];
  const pairView = {
    byAnchor: new Map([["p2", { anchorId: "p2", rawId: "p2", jpegId: "p3" }]]),
    anchorOf: new Map([["p2", "p2"], ["p3", "p2"]]),
  };
  const { coord, server } = setup({ entries, pairView });
  await coord.load();
  const first = await coord.applySingle("p1", MARK.picked);
  assert.equal(first.applied, 1);
  assert.equal(coord.snapshot().marks.canUndo, true);
  // 同值提交：服务确认 0 个实际变更，不改写撤回记录。
  const same = await coord.applySingle("p1", MARK.picked);
  assert.equal(same.kind, "applied");
  assert.equal(same.applied, 0);
  assert.match(same.message, /没有实际变更/);
  assert.equal(coord.snapshot().marks.canUndo, true, "同值提交保留原撤回资格");
  // 显式确认配对：单独提交关系确认，不改写普通改标撤回记录。
  const confirm = await coord.confirmPair({ rawId: "p2", jpegId: "p3" }, MARK.selected);
  assert.equal(confirm.kind, "applied");
  assert.match(confirm.message, /已确认共享标记/);
  const confirmCall = server.calls.filter((c) => c.cmd === "prod_curation_apply_marks").at(-1);
  assert.deepEqual(confirmCall.args.req.items, [{
    kind: "confirmPair", rawId: "p2", jpegId: "p3", expectedRawRevision: 0, expectedJpegRevision: 0, flag: MARK.selected,
  }]);
  assert.equal(coord.snapshot().marks.canUndo, true, "配对确认不覆盖普通改标撤回记录");
  // 撤回恢复的是先前那份普通改标，配对共享值保留。
  const undone = await coord.undo();
  assert.equal(undone.kind, "undone");
  assert.equal(coord.snapshot().marks.flags.p1, MARK.none);
  assert.equal(coord.snapshot().marks.canUndo, false);
  assert.equal(server.pairs[0].sharedFlag, MARK.selected);
});

test("撤回区分无记录与冲突，冲突保留最新已保存值", async () => {
  const { coord, server } = setup({ flags: { p1: MARK.selected }, revisions: { p1: 1 } });
  await coord.load();
  const none = await coord.undo();
  assert.equal(none.kind, "none");
  assert.match(none.message, /没有可撤回/);
  // 服务返回冲突：目标已被新提交改动；撤回期间重新读取到最新值。
  server.undoOutcome = { undone: false, outcome: "conflict" };
  const conflict = await coord.undo();
  assert.equal(conflict.kind, "conflict");
  assert.match(conflict.message, /撤回冲突/);
  assert.equal(coord.snapshot().marks.flags.p1, MARK.selected, "保留最新已保存值");
  assert.equal(coord.snapshot().marks.canUndo, false);
  // 失败（非冲突）保留提交结果与错误反馈。
  server.undoOutcome = null;
  server.failUndo = true;
  const failed = await coord.undo();
  assert.equal(failed.kind, "failed");
  assert.match(failed.message, /service.archive.write_failed/);
});

test("配对候选变更时不提交确认", async () => {
  const entries = [
    { photoId: "p2", name: "shot.NEF" },
    { photoId: "p3", name: "shot.JPG" },
  ];
  const { coord, server } = setup({ entries, pairView: null });
  await coord.load();
  const outcome = await coord.confirmPair({ rawId: "p2", jpegId: "p3" }, MARK.selected);
  assert.equal(outcome.kind, "blocked");
  assert.equal(outcome.reason, "candidate-changed");
  assert.equal(server.calls.filter((c) => c.cmd === "prod_curation_apply_marks").length, 0);
});

test("批量冻结可写范围：提交前说明与回执实际计数一致，无目标时说明原因", async () => {
  const { coord, server, notices, setSelection, setQuery } = setup({
    flags: { p1: MARK.picked },
    revisions: { p1: 1 },
  });
  await coord.load();
  setSelection({ files: new Set(["p1", "p2"]), pairCards: new Set() });
  const outcome = await coord.applyBatch(MARK.picked);
  assert.equal(outcome.kind, "applied");
  assert.equal(outcome.applied, 1, "提示采用服务确认的实际变更数");
  assert.match(outcome.message, /已改标 1 个目标/);
  assert.ok(notices.some((n) => typeof n === "string" && /1 张已是目标状态已排除/.test(n)), "提交前显示已是目标状态");
  assert.ok(notices.some((n) => typeof n === "string" && /将把 1 个目标标为「初选」/.test(n)), "提交前显示会改张数");
  const applyCall = server.calls.find((c) => c.cmd === "prod_curation_apply_marks");
  assert.deepEqual(applyCall.args.req.items, [
    { kind: "file", photoId: "p2", expectedRevision: 0, flag: MARK.picked },
  ]);
  // 筛选隐藏全部勾选：没有可改目标，不发起提交。
  setQuery(createCurationQuery({ flags: [MARK.selected] }));
  const blocked = await coord.applyBatch(MARK.picked);
  assert.equal(blocked.kind, "blocked");
  assert.equal(blocked.reason, "all-hidden");
  assert.match(blocked.message, /筛选隐藏/);
  assert.equal(server.calls.filter((c) => c.cmd === "prod_curation_apply_marks").length, 1);
});
