import assert from "node:assert/strict";
import test from "node:test";
import { createLeaveController } from "../../src/shared/leave_controller.js";
import { createLeaveRequests } from "../../src/shared/save_status.js";

function fakeDom() {
  const nodes = new Map();
  const make = () => ({
    dataset: {},
    textContent: "",
    listeners: new Map(),
    addEventListener(type, fn) {
      this.listeners.set(type, fn);
    },
    fire(type, event = {}) {
      this.listeners.get(type)?.(event);
    },
  });
  return {
    getElementById(id) {
      if (!nodes.has(id)) nodes.set(id, make());
      return nodes.get(id);
    },
    fire(id, type, event) {
      nodes.get(id)?.fire(type, event);
    },
  };
}

function harness(invoke) {
  const doc = fakeDom();
  const leaveRequests = createLeaveRequests(invoke);
  const saveStatus = {
    invalidate() {},
    refresh: async () => ({ save: { state: "saved" } }),
    isRetryPending: () => false,
  };
  let leaveHandler = null;
  const controller = createLeaveController({
    document: doc,
    invoke,
    listen: async (_event, handler) => { leaveHandler = handler; },
    leaveRequests,
    saveStatus,
    setServiceFrozen() {},
    keepCurrentSession() {},
    defaultResume() {},
    status() {},
    fail() {},
  });
  return { controller, doc, leaveHandler: (event) => leaveHandler?.(event) };
}

test("离页意图作废后，迟到的 blocked 回执不续接也不挂计时器", async () => {
  let resolveVerdict;
  const calls = [];
  const invoke = async (cmd) => {
    calls.push(cmd);
    if (cmd === "prod_leave_request") {
      return new Promise((resolve) => { resolveVerdict = resolve; });
    }
    return {};
  };
  let resumed = 0;
  const h = harness(invoke);
  const pending = h.controller.mayLeave("switch", () => { resumed += 1; });
  h.controller.close();
  resolveVerdict({ status: "blocked", revision: 7, code: "io" });
  assert.equal(await pending, false);
  assert.equal(resumed, 0);
  assert.equal(h.controller.idle(), true);
  assert.deepEqual(calls, ["prod_leave_request"]);
});

test("留下作废原轮询：晚到的 free 不关窗、不续接、不重新挂计时器", async () => {
  const timers = [];
  const originalSet = globalThis.setTimeout;
  const originalClear = globalThis.clearTimeout;
  globalThis.setTimeout = (fn) => { timers.push(fn); return timers.length; };
  globalThis.clearTimeout = () => {};
  try {
    let resolvePoll;
    const calls = [];
    const invoke = async (cmd) => {
      calls.push(cmd);
      if (cmd === "prod_leave_request") return { status: "blocked", revision: 7, code: "io" };
      if (cmd === "prod_leave_poll") {
        return new Promise((resolve) => { resolvePoll = resolve; });
      }
      return {};
    };
    let resumed = 0;
    const h = harness(invoke);
    const pending = h.controller.mayLeave("switch", () => { resumed += 1; });
    await pending;
    assert.equal(timers.length, 1, "blocked 后挂一次轮询");
    const tick = timers.shift();
    void tick();
    await Promise.resolve();
    h.controller.close();
    resolvePoll({ status: "free", revision: 8, freeze: null });
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(resumed, 0);
    assert.equal(timers.length, 0);
    assert.ok(!calls.includes("prod_close_window"));
  } finally {
    globalThis.setTimeout = originalSet;
    globalThis.clearTimeout = originalClear;
  }
});

test("同步意图被保存拦下时按「同步」说明，落定后自动续接且不关窗", async () => {
  const timers = [];
  const originalSet = globalThis.setTimeout;
  const originalClear = globalThis.clearTimeout;
  globalThis.setTimeout = (fn) => { timers.push(fn); return timers.length; };
  globalThis.clearTimeout = () => {};
  try {
    const calls = [];
    const invoke = async (cmd) => {
      calls.push(cmd);
      if (cmd === "prod_leave_request") return { status: "blocked", revision: 7, code: "io" };
      if (cmd === "prod_leave_poll") return { status: "free", revision: 8, freeze: null };
      return {};
    };
    let resumed = 0;
    const h = harness(invoke);
    const free = await h.controller.mayLeave("sync", () => { resumed += 1; });
    assert.equal(free, false);
    assert.match(h.doc.getElementById("leave-text").textContent, /可重试或放弃同步/);
    assert.equal(h.doc.getElementById("leave-giveup").textContent, "放弃并继续");
    assert.equal(timers.length, 1);
    await timers.shift()();
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(resumed, 1);
    assert.equal(h.controller.idle(), true);
    assert.ok(!calls.includes("prod_close_window"));
  } finally {
    globalThis.setTimeout = originalSet;
    globalThis.clearTimeout = originalClear;
  }
});
