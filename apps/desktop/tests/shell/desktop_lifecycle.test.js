import test from "node:test";
import assert from "node:assert/strict";
import { createDesktopLifecycle } from "../../src/shell/desktop_lifecycle.js";
import { createBootGate } from "../../src/shell/boot_gate.js";
import { createExitSession } from "../../src/shell/exit_session.js";
import { startDesktop } from "../../src/app/start_desktop.js";

function fakeTarget() {
  const listeners = new Map();
  return {
    listeners,
    addEventListener(type, fn) {
      if (!listeners.has(type)) listeners.set(type, new Set());
      listeners.get(type).add(fn);
    },
    removeEventListener(type, fn) {
      listeners.get(type)?.delete(fn);
    },
    fire(type, event = {}) {
      for (const fn of [...(listeners.get(type) ?? [])]) fn(event);
    },
    count(type) {
      return listeners.get(type)?.size ?? 0;
    },
  };
}

function fakeElement(id) {
  return {
    id,
    dataset: {},
    hidden: true,
    textContent: "",
    ...fakeTarget(),
  };
}

test("生命周期逆序释放、幂等并在销毁后登记立即清理", () => {
  const scope = createDesktopLifecycle();
  const order = [];
  const target = fakeTarget();
  scope.add(() => order.push("first"));
  scope.on(target, "click", () => order.push("click"));
  const interval = scope.interval(() => {}, 1000);
  assert.equal(typeof interval, "function");
  scope.dispose();
  assert.deepEqual(order, ["first"]);
  assert.equal(target.count("click"), 0, "监听器随销毁移除");
  assert.equal(scope.disposed, true);
  assert.equal(scope.size, 0);
  scope.dispose();
  let ran = false;
  scope.add(() => { ran = true; });
  assert.equal(ran, true, "已销毁作用域的新资源立即释放");
});

test("待定原生事件订阅在销毁后补退订，正常订阅只退订一次", async () => {
  const scope = createDesktopLifecycle();
  let release;
  let unlistens = 0;
  const pending = new Promise((resolve) => { release = resolve; });
  scope.subscribe(() => pending, "late", () => {});
  scope.dispose();
  release(() => { unlistens += 1; });
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(unlistens, 1, "销毁时尚未获得的 unlisten 在到达后立即调用");

  const live = createDesktopLifecycle();
  let liveUnlistens = 0;
  live.subscribe(async () => () => { liveUnlistens += 1; }, "live", () => {});
  await new Promise((resolve) => setTimeout(resolve, 0));
  live.dispose();
  live.dispose();
  assert.equal(liveUnlistens, 1, "退订幂等");
});

test("子作用域随父销毁且可重建新实例", () => {
  const parent = createDesktopLifecycle();
  const child = parent.scope();
  let childCleaned = 0;
  child.add(() => { childCleaned += 1; });
  parent.dispose();
  assert.equal(child.disposed, true);
  assert.equal(childCleaned, 1);
  const rebuilt = createDesktopLifecycle();
  let rebuiltRan = false;
  rebuilt.add(() => { rebuiltRan = true; });
  rebuilt.dispose();
  assert.equal(rebuiltRan, true, "新生命周期独立重建");
});

test("启动门槛显示受阻原因、重试成功后隐藏并可销毁", async () => {
  const gate = fakeElement("boot-gate");
  const text = fakeElement("boot-gate-text");
  const retry = fakeElement("boot-gate-retry");
  const document = {
    getElementById(id) {
      return { "boot-gate": gate, "boot-gate-text": text, "boot-gate-retry": retry }[id] ?? null;
    },
  };
  const calls = [];
  let blocked = true;
  const lifecycle = createDesktopLifecycle();
  const messages = [];
  const controller = createBootGate({
    document,
    lifecycle,
    status: (message) => messages.push(message),
    invoke: async (command) => {
      calls.push(command);
      if (command === "prod_boot_status") {
        return blocked ? { blocked: true, stage: "upgrade", code: "upgrade.blocked" } : { blocked: false };
      }
      if (command === "prod_boot_retry") {
        blocked = false;
        return { blocked: false };
      }
      throw new Error(command);
    },
  });
  const first = await controller.refresh();
  assert.equal(first.blocked, true);
  assert.equal(gate.hidden, false);
  assert.match(text.textContent, /upgrade\.blocked/);
  retry.fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.equal(gate.hidden, true);
  assert.match(messages.at(-1), /启动检查已通过/);
  lifecycle.dispose();
  assert.equal(retry.count("click"), 0);
});

test("退出会话按同代处理等待/停止流程，销毁时退订并移除监听", async () => {
  const ids = ["exit-dialog", "exit-text", "exit-wait", "exit-stop", "exit-stay"].map(fakeElement);
  const byId = Object.fromEntries(ids.map((el) => [el.id, el]));
  const document = { getElementById: (id) => byId[id] ?? null };
  let verdictHandler = null;
  let unlistened = 0;
  const calls = [];
  const lifecycle = createDesktopLifecycle();
  const session = createExitSession({
    document,
    lifecycle,
    listen: async (event, handler) => {
      assert.equal(event, "prod-exit");
      verdictHandler = handler;
      return () => { unlistened += 1; };
    },
    invoke: async (command, args) => {
      calls.push([command, args]);
      if (command === "prod_exit_choose") return { status: "awaiting" };
      if (command === "prod_exit_tasks_settled") return { generation: args.generation, status: "save-gate" };
      if (command === "prod_exit_final") return { generation: args.generation, status: "finalizing" };
      return {};
    },
    fail: (message) => { throw new Error(`unexpected fail: ${message}`); },
    status: () => {},
    mayLeaveWithSettle: async (_kind, finish) => {
      await finish();
      return true;
    },
  });
  await Promise.resolve();
  verdictHandler({ payload: { status: "need-choice", generation: 4, kind: "app", activeTask: 2 } });
  assert.equal(byId["exit-dialog"].dataset.open, "1");
  assert.match(byId["exit-text"].textContent, /退出|结束|任务/);
  byId["exit-stop"].fire("click");
  await new Promise((resolve) => setTimeout(resolve, 0));
  await new Promise((resolve) => setTimeout(resolve, 0));
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.ok(calls.some(([command]) => command === "prod_exit_choose"));
  assert.ok(calls.some(([command]) => command === "prod_exit_final"));
  assert.ok(calls.some(([command]) => command === "prod_exit_perform"));
  lifecycle.dispose();
  assert.equal(unlistened, 1);
  assert.equal(byId["exit-wait"].count("click"), 0);
  assert.equal(byId["exit-stop"].count("click"), 0);
  assert.equal(byId["exit-stay"].count("click"), 0);
});

test("startDesktop 启动失败清理已登记资源并显示错误，销毁后可重建", async () => {
  const errorEl = fakeElement("error");
  const document = { getElementById: (id) => (id === "error" ? errorEl : null) };
  let cleaned = 0;
  await assert.rejects(
    () => startDesktop({
      document,
      invoke: async () => ({}),
      listen: async () => () => {},
      mountWorkspace: async ({ lifecycle }) => {
        lifecycle.add(() => { cleaned += 1; });
        throw new Error("boom");
      },
    }),
    /boom/,
  );
  assert.equal(cleaned, 1, "启动失败清理已登记资源");
  assert.match(errorEl.textContent, /启动失败：boom/);

  const events = [];
  let destroyed = 0;
  const first = await startDesktop({
    document,
    invoke: async () => ({}),
    listen: async () => () => {},
    mountWorkspace: async ({ lifecycle }) => {
      lifecycle.add(() => events.push("first-clean"));
      return { destroy: () => { destroyed += 1; } };
    },
  });
  const second = await startDesktop({
    document,
    invoke: async () => ({}),
    listen: async () => () => {},
    mountWorkspace: async ({ lifecycle }) => {
      lifecycle.add(() => events.push("second-clean"));
      return { destroy: () => {} };
    },
  });
  assert.notEqual(first.lifecycle, second.lifecycle);
  first.destroy();
  first.destroy();
  assert.deepEqual(events, ["first-clean"], "销毁幂等且只清理首个实例");
  assert.equal(destroyed, 1);
  second.destroy();
  assert.deepEqual(events, ["first-clean", "second-clean"], "重建实例独立销毁");
});
