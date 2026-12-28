import test from "node:test";
import assert from "node:assert/strict";
import { createOpenFlow } from "../../src/develop/session/open_flow.js";
import { createOpenSequence, sourcePathAfterOpen } from "../../src/shared/session_open.js";

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

test("快速连开时旧开图回执按序号丢弃，只有最后一张接替会话", async () => {
  const state = { sourceId: 1, sourcePath: "/old.jpg" };
  const openSequence = createOpenSequence();
  const pending = { "/a.jpg": deferred(), "/b.jpg": deferred() };
  const adopted = [];
  const flow = createOpenFlow({
    state,
    invoke: (command, args) => {
      assert.equal(command, "prod_open");
      return pending[args.path].promise;
    },
    openSequence,
    settleBeforeContextChange: async () => {},
    adoptOpenInfo: async (info, path) => { adopted.push([info.name, path]); state.sourceId = info.sourceId; },
    keepCurrentSession: async () => { adopted.push(["kept"]); },
    fail: (message) => { throw new Error(message); },
    status: () => {},
    sourcePathAfterOpen,
  });
  const first = flow.openPath("/a.jpg");
  const second = flow.openPath("/b.jpg");
  pending["/b.jpg"].resolve({ name: "b", sourceId: 2 });
  await second;
  pending["/a.jpg"].resolve({ name: "a", sourceId: 3 });
  await first;
  assert.deepEqual(adopted, [["b", "/b.jpg"]], "旧回执不得改回旧图");
  assert.equal(state.sourceId, 2);
  assert.equal(state.sourcePath, "/b.jpg");
});

test("开图失败保留原路径并走留在会话，不抛出覆盖错误", async () => {
  const state = { sourceId: 7, sourcePath: "/prev.jpg" };
  const failures = [];
  const flow = createOpenFlow({
    state,
    invoke: async () => { throw new Error("bad image"); },
    openSequence: createOpenSequence(),
    settleBeforeContextChange: async () => {},
    adoptOpenInfo: async () => { throw new Error("不应落地"); },
    keepCurrentSession: async () => { failures.push("kept"); },
    fail: (message) => { failures.push(message); },
    status: () => {},
    sourcePathAfterOpen,
  });
  await flow.openPath("/broken.jpg");
  assert.equal(state.sourcePath, "/prev.jpg", "失败后不能停在坏片路径");
  assert.ok(failures.some((item) => item.includes("bad image")));
  assert.ok(failures.includes("kept"));
});

test("组图打开按回执源目录接替路径后统一落地", async () => {
  const state = { sourceId: 1, sourcePath: "/old.jpg" };
  const adopted = [];
  const flow = createOpenFlow({
    state,
    invoke: async () => ({
      sourceDir: "/imgs",
      fileName: "a.jpg",
      workspace: { entries: [{}, {}] },
    }),
    openSequence: createOpenSequence(),
    settleBeforeContextChange: async () => {},
    adoptOpenInfo: async (_info, path) => { adopted.push(path); },
    keepCurrentSession: async () => {},
    fail: (message) => { throw new Error(message); },
    status: () => {},
    sourcePathAfterOpen,
  });
  await flow.openWorkspacePaths(["/imgs/a.jpg", "/imgs/b.jpg"], "files");
  assert.equal(state.sourcePath, "/imgs/a.jpg");
  assert.deepEqual(adopted, ["/imgs/a.jpg"]);
});
