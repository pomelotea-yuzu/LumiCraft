// C16 · 当帧点投影封装的纯逻辑回归：恒等旁路、凭据透传、批内去重与失配 fail closed。
import test from "node:test";
import assert from "node:assert/strict";
import { createWarpProjector, warpActive } from "../../src/develop/warp_projection.js";

test("中性形变旁路：不发起 IPC，逐点恒等", async () => {
  let calls = 0;
  const proj = createWarpProjector({
    invoke: async () => {
      calls += 1;
      return { points: [] };
    },
  });
  const out = await proj.project(
    [{ x: 1, y: 2 }], "toSource", { activation: 1, revision: 1 }, false,
  );
  assert.deepEqual(out, [{ x: 1, y: 2 }]);
  assert.equal(calls, 0);
});

test("缺当帧身份时不接落点（恒等返回，不 IPC）", async () => {
  let calls = 0;
  const proj = createWarpProjector({
    invoke: async () => {
      calls += 1;
      return { points: [] };
    },
  });
  const out = await proj.project([{ x: 3, y: 4 }], "toSource", null, true);
  assert.deepEqual(out, [{ x: 3, y: 4 }]);
  assert.equal(calls, 0);
});

test("投影请求带当帧凭据与方向，返回坐标按序回填", async () => {
  const seen = [];
  const proj = createWarpProjector({
    invoke: async (name, { req }) => {
      seen.push({ name, req });
      // 核心模拟：toSource 把 x 减一。
      return { points: req.points.map(([x, y]) => [x - 1, y]) };
    },
  });
  const out = await proj.project(
    [{ x: 10, y: 20 }, { x: 30, y: 40 }],
    "toSource", { activation: 7, revision: 9 }, true,
  );
  assert.deepEqual(out, [{ x: 9, y: 20 }, { x: 29, y: 40 }]);
  assert.equal(seen.length, 1);
  assert.equal(seen[0].name, "prod_warp_project");
  assert.equal(seen[0].req.activation, 7);
  assert.equal(seen[0].req.revision, 9);
  assert.equal(seen[0].req.direction, "toSource");
});

test("同凭据批内去重：重复点只查询一次并复用结果", async () => {
  let calls = 0;
  const proj = createWarpProjector({
    invoke: async (_name, { req }) => {
      calls += 1;
      return { points: req.points.map(([x, y]) => [x + 100, y]) };
    },
  });
  const identity = { activation: 1, revision: 2 };
  const first = await proj.project(
    [{ x: 5, y: 5 }, { x: 5, y: 5 }], "toWarp", identity, true,
  );
  assert.equal(first.length, 2);
  assert.ok(first.every((p) => p.x === 105 && p.y === 5));
  assert.equal(calls, 1);
  const second = await proj.project([{ x: 5, y: 5 }], "toWarp", identity, true);
  assert.equal(second[0].x, 105);
  assert.equal(calls, 1, "cached across calls under same identity");
});

test("映射失配：核心拒绝时整批返回 null，不猜坐标", async () => {
  const proj = createWarpProjector({
    invoke: async () => {
      throw new Error("service.stale.warp.project");
    },
  });
  const out = await proj.project(
    [{ x: 1, y: 1 }], "toSource", { activation: 1, revision: 1 }, true,
  );
  assert.equal(out, null);
});

test("形变升级使缓存失效，旧凭据不再命中", async () => {
  let seen = 0;
  const proj = createWarpProjector({
    invoke: async () => {
      seen += 1;
      return { points: [[seen, seen]] };
    },
  });
  await proj.project([{ x: 1, y: 1 }], "toSource", { activation: 1, revision: 1 }, true);
  await proj.project([{ x: 1, y: 1 }], "toSource", { activation: 1, revision: 2 }, true);
  assert.equal(seen, 2);
  proj.invalidate();
});

test("A/B 共享源标记：按各自当帧凭据投影，不写方案", async () => {
  const calls = [];
  const proj = createWarpProjector({
    invoke: async (name, { req }) => {
      calls.push({ name, req });
      // A 有生效形变，把标记右移 22px；B 中性，逐点恒等。
      const shift = req.activation === 1 ? 22 : 0;
      return { points: req.points.map(([x, y]) => [x + shift, y]) };
    },
  });
  const shared = { x: 560.5, y: 1100.5 };
  const a = await proj.project([shared], "toWarp", { activation: 1, revision: 2 }, true);
  const b = await proj.project([shared], "toWarp", { activation: 2, revision: 3 }, true);
  assert.deepEqual(a, [{ x: 582.5, y: 1100.5 }]);
  assert.deepEqual(b, [shared], "同一源标记在中性侧保持原位");
  assert.equal(calls.length, 2, "换侧不复用上一侧的缓存");
  assert.ok(
    calls.every(({ name }) => name === "prod_warp_project"),
    "投影是只读查询，不得调用写入或切换命令",
  );
  const aAgain = await proj.project([shared], "toWarp", { activation: 1, revision: 2 }, true);
  assert.deepEqual(aAgain, a, "切回 A 仍得到 A 的落点，不串侧");
  assert.equal(calls.length, 3);
});

test("warpActive 只认生效形变", () => {
  assert.equal(warpActive(null), false);
  assert.equal(warpActive({ enabled: false, controls: [50] }), false);
  assert.equal(warpActive({ enabled: true, controls: [0, 0, 0, 0, 0] }), false);
  assert.equal(warpActive({ enabled: true, controls: [0, 40, 0, 0, 0] }), true);
  assert.equal(warpActive({ enabled: true, controls: [0, 0, 0, 0, 0], strokes: [{ strength: 0.5, points: [[0, 0], [1, 1]] }] }), true);
});
