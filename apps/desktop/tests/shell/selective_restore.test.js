// V4-22/任务1 · 选择性恢复入口与控制器：近期副本选择、键盘导航、关闭/换候选、
// 过期回执丢弃与独立于整库恢复的入口。

import test from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { createSelectiveRestore, parseRecents, recentEntryLabel } from "../../src/shell/selective_restore.js";

function makeElement(tag = "div") {
  const listeners = [];
  const el = {
    tagName: tag.toUpperCase(),
    className: "",
    hidden: false,
    disabled: false,
    value: "",
    type: "",
    dataset: {},
    attrs: new Map(),
    children: [],
    textContent: "",
    scrolled: false,
    scrollIntoView() {
      el.scrolled = true;
    },
    append(...nodes) {
      for (const node of nodes) {
        node.parent = el;
        el.children.push(node);
      }
    },
    replaceChildren(...nodes) {
      el.children = [];
      el.append(...nodes);
    },
    setAttribute(name, value) {
      el.attrs.set(name, String(value));
    },
    getAttribute(name) {
      return el.attrs.get(name) ?? null;
    },
    addEventListener(type, fn, opts) {
      listeners.push({ type, fn, signal: opts?.signal ?? null });
    },
    dispatch(type, event = {}) {
      for (const { type: t, fn, signal } of [...listeners]) {
        if (t !== type) continue;
        if (signal?.aborted) continue;
        fn({ preventDefault() {}, ...event });
      }
    },
    querySelectorAll(selector) {
      if (selector === "[role='option']") return el.children.filter((c) => c.getAttribute("role") === "option");
      return [];
    },
  };
  return el;
}

function makeDoc() {
  const ids = new Map();
  for (const [id, tag] of [
    ["selective-restore-dialog", "div"],
    ["selective-restore-recents", "div"],
    ["selective-restore-status", "p"],
    ["selective-restore-meta", "p"],
    ["selective-restore-choose", "button"],
    ["selective-restore-open", "button"],
    ["selective-restore-close", "button"],
  ]) {
    const el = makeElement(tag);
    el.id = id;
    ids.set(id, el);
  }
  const doc = {
    getElementById: (id) => ids.get(id) ?? null,
    createElement: (tag) => makeElement(tag),
  };
  return { doc, ids };
}

const RECENTS = [
  { fileName: "auto-300", path: "/data/auto-backups/auto-300", createdAt: 300, sizeBytes: 2048, kind: "bundle" },
  { fileName: "auto-200.lcbackup", path: "/data/auto-backups/auto-200.lcbackup", createdAt: 200, sizeBytes: 1024, kind: "legacy" },
];

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function harness({ openImpl, pickImpl } = {}) {
  const { doc, ids } = makeDoc();
  const calls = [];
  let layerClosed = 0;
  let layerOpened = 0;
  const ctrl = createSelectiveRestore({
    document: doc,
    invoke: async (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "prod_auto_backup_status") return { entries: RECENTS };
      if (cmd === "prod_selective_restore_open") {
        if (openImpl) return openImpl(cmd, args);
        return { candidateId: `cand:${args.path}`, kind: args.kind, createdAt: 300, photoCount: 3, workCount: 1 };
      }
      if (cmd === "prod_selective_restore_close") return { closed: true };
      return null;
    },
    openTopLayer: () => {
      layerOpened += 1;
    },
    closeTopLayer: () => {
      layerClosed += 1;
    },
    pickBackup: pickImpl,
  });
  return { ctrl, ids, calls, layerClosed: () => layerClosed, layerOpened: () => layerOpened };
}

const tick = () => new Promise((res) => setImmediate(res));

test("parseRecents filters malformed entries and keeps order", () => {
  const list = parseRecents({ entries: [...RECENTS, null, {}, { path: "" }, { fileName: "x", kind: "weird" }] });
  assert.equal(list.length, 3);
  assert.equal(list[0].kind, "bundle");
  assert.equal(list[1].kind, "legacy");
  assert.equal(list[2].kind, "bundle");
  assert.match(recentEntryLabel(RECENTS[0]), /目录包/);
  assert.match(recentEntryLabel(RECENTS[1]), /旧封装/);
  assert.match(recentEntryLabel({ path: "/x" }), /时间未知/);
});

test("open loads recents, selects first and keyboard moves selection", async () => {
  const { ctrl, ids } = harness();
  ctrl.open();
  await tick();
  const state = ctrl.state();
  assert.equal(state.phase, "recents");
  assert.equal(state.recents.length, 2);
  assert.equal(state.selectedIndex, 0);
  assert.equal(ids.get("selective-restore-dialog").hidden, false);
  const options = () => ids.get("selective-restore-recents").children;
  assert.equal(options().length, 2);
  assert.equal(options()[0].getAttribute("aria-selected"), "true");

  ctrl.handleKey({ key: "ArrowDown" });
  assert.equal(ctrl.state().selectedIndex, 1);
  assert.equal(options()[1].getAttribute("aria-selected"), "true");
  assert.equal(options()[0].getAttribute("aria-selected"), "false");

  ctrl.handleKey({ key: "End" });
  assert.equal(ctrl.state().selectedIndex, 1);
  ctrl.handleKey({ key: "Home" });
  assert.equal(ctrl.state().selectedIndex, 0);
  ctrl.handleKey({ key: "ArrowUp" });
  assert.equal(ctrl.state().selectedIndex, 0, "首项处上移不越界");

  // 关闭：隐藏对话框、closeTopLayer 被调用、代次递增。
  const before = ctrl.state().generation;
  ctrl.handleKey({ key: "Escape" });
  assert.equal(ids.get("selective-restore-dialog").hidden, true);
  assert.equal(ctrl.state().phase, "closed");
  assert.ok(ctrl.state().generation > before);
});

test("Enter opens selected candidate with its kind and records candidate", async () => {
  const { ctrl, calls } = harness();
  ctrl.open();
  await tick();
  ctrl.handleKey({ key: "ArrowDown" });
  ctrl.handleKey({ key: "Enter" });
  await tick();
  const openCall = calls.find(([cmd]) => cmd === "prod_selective_restore_open");
  assert.deepEqual(openCall[1], { path: RECENTS[1].path, kind: "legacy" });
  const state = ctrl.state();
  assert.equal(state.phase, "catalog");
  assert.equal(state.candidate.candidateId, `cand:${RECENTS[1].path}`);
  assert.equal(calls.filter(([c]) => c === "prod_selective_restore_close").length, 0, "首次打开无需关闭旧候选");
});

test("closing discards late open result and never writes candidate", async () => {
  const gate = deferred();
  const { ctrl, calls } = harness({ openImpl: async (cmd, args) => gate.promise.then(() => ({ candidateId: `late:${args.path}` })) });
  ctrl.open();
  await tick();
  ctrl.openCandidateAt(0); // 不等待，模拟在途
  await tick();
  ctrl.close();
  gate.resolve({});
  await tick();
  const state = ctrl.state();
  assert.equal(state.phase, "closed");
  assert.equal(state.candidate, null);
  assert.equal(state.busy, false);
  // 迟到候选只做服务端释放，不写入当前状态。
  const closes = calls.filter(([cmd]) => cmd === "prod_selective_restore_close");
  assert.ok(closes.length >= 1);
  assert.ok(closes.some(([, args]) => args && typeof args.candidateId === "string" && args.candidateId.startsWith("late:")));
});

test("changing candidate releases prior candidate and keeps latest generation", async () => {
  const { ctrl, calls } = harness();
  ctrl.open();
  await tick();
  await ctrl.openCandidateAt(0);
  assert.equal(ctrl.state().candidate.candidateId, `cand:${RECENTS[0].path}`);
  await ctrl.openCandidateAt(1);
  const state = ctrl.state();
  assert.equal(state.candidate.candidateId, `cand:${RECENTS[1].path}`);
  const closeCalls = calls.filter(([cmd]) => cmd === "prod_selective_restore_close");
  assert.ok(closeCalls.length >= 1, "换候选前释放旧候选");
  const openCalls = calls.filter(([cmd]) => cmd === "prod_selective_restore_open");
  assert.deepEqual(openCalls.map(([, args]) => args.kind), ["bundle", "legacy"]);
  const closeIndex = calls.findIndex(([cmd]) => cmd === "prod_selective_restore_close");
  const secondOpenIndex = calls.map(([cmd]) => cmd).lastIndexOf("prod_selective_restore_open");
  assert.ok(closeIndex < secondOpenIndex, "先释放旧候选再打开新副本");
});

test("stale response returns to recents with re-select hint", async () => {
  const { ctrl } = harness({
    openImpl: async () => {
      throw new Error("service.backup.stale");
    },
  });
  ctrl.open();
  await tick();
  await ctrl.openCandidateAt(0);
  const state = ctrl.state();
  assert.equal(state.phase, "recents");
  assert.equal(state.candidate, null);
  assert.match(state.error, /过期|重新选择/);
});

test("chooseOther opens picked backup with auto kind", async () => {
  let picked = 0;
  const { ctrl, calls } = harness({
    pickImpl: async () => {
      picked += 1;
      return { path: "/external/full-backup", kind: "auto" };
    },
  });
  ctrl.open();
  await tick();
  await ctrl.chooseOther();
  assert.equal(picked, 1);
  const openCall = calls.find(([cmd]) => cmd === "prod_selective_restore_open");
  assert.deepEqual(openCall[1], { path: "/external/full-backup", kind: "auto" });
  assert.equal(ctrl.state().candidate.candidateId, "cand:/external/full-backup");
});

test("settings backup panel keeps whole-library entry and adds independent selective entry", () => {
  let dir = process.cwd();
  let html = null;
  for (let i = 0; i < 8 && !html; i += 1) {
    const candidate = join(dir, "apps/desktop/src/templates/dialogs.html");
    if (existsSync(candidate)) html = readFileSync(candidate, "utf8");
    else dir = dirname(dir);
  }
  assert.ok(html, "应能定位正式对话框模板");
  const backupPanel = html.slice(html.indexOf('data-settings-panel="backup"'));
  assert.match(backupPanel, /id="backup-open"/, "整库备份与恢复入口仍可到达");
  assert.match(backupPanel, /id="settings-selective-restore"/, "选择性恢复独立入口在备份与恢复页");
  assert.match(html.slice(html.indexOf('id="backup-dialog"')), /id="backup-restore"/, "整库恢复入口保持原样");
  assert.match(html.slice(html.indexOf('id="selective-restore-dialog"')), /role="listbox"/);
});
