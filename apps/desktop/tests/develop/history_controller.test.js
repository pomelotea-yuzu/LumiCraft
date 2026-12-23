// V3-02 · 版本历史控制器单测。纯逻辑，注入假原生，不依赖 DOM/Tauri。
import test from "node:test";
import assert from "node:assert/strict";
import {
  createHistoryController,
  validPointName,
} from "../../src/develop/history_controller.js";

const VIEW = {
  current: { stepId: "s3", revision: 3, contentKey: "k3", current: true },
  undo: [
    { stepId: "s1", revision: 1, contentKey: "k1", current: false },
    { stepId: "s2", revision: 2, contentKey: "k2", current: false },
  ],
  redo: [],
  savePoints: [{ pointId: "sp1", name: "肤色完成", stepId: "s1", createdAt: 1 }],
  activationId: 7,
};

function harness(overrides = {}) {
  const calls = [];
  const deps = {
    view: async () => {
      calls.push("view");
      return structuredClone(VIEW);
    },
    createPoint: async (name) => {
      calls.push(`create:${name}`);
    },
    deletePoint: async (id) => {
      calls.push(`delete:${id}`);
    },
    gotoStep: async (id) => {
      calls.push(`goto:${id}`);
    },
    fail: (message) => calls.push(`fail:${message}`),
    ...overrides,
  };
  return { controller: createHistoryController(deps), calls };
}

test("名称校验：去空白、限长、拒控制字符", () => {
  assert.equal(validPointName("  肤色完成  "), true);
  assert.equal(validPointName(""), false);
  assert.equal(validPointName("   "), false);
  assert.equal(validPointName("a\nb"), false);
  assert.equal(validPointName("x".repeat(65)), false);
  assert.equal(validPointName("x".repeat(64)), true);
});

test("refresh 收敛回包并暴露只读投影", async () => {
  const { controller } = harness();
  const view = await controller.refresh();
  assert.equal(view.current.stepId, "s3");
  assert.deepEqual(
    view.undo.map((s) => s.stepId),
    ["s1", "s2"],
  );
  assert.equal(view.savePoints.length, 1);
  assert.equal(controller.state().current.stepId, "s3");
});

test("切代次后迟到的历史回包被丢弃", async () => {
  let resolveView;
  const { controller, calls } = harness({
    view: () =>
      new Promise((resolve) => {
        resolveView = resolve;
      }),
  });
  const pending = controller.refresh();
  controller.invalidate(); // 切图/切版
  resolveView(structuredClone(VIEW));
  const view = await pending;
  assert.equal(view, null, "过期回包不得成为当前投影");
  assert.equal(controller.state(), null);
  assert.ok(!calls.some((c) => c.startsWith("fail:")));
});

test("归属不符的回包被拒", async () => {
  const { controller } = harness({ matches: (view) => view.activationId === 999 });
  assert.equal(await controller.refresh(), null);
});

test("建保存点：非法名不派单，合法名派单后刷新", async () => {
  const { controller, calls } = harness();
  await controller.refresh();
  assert.deepEqual(await controller.createPoint(" \n "), { ok: false, reason: "name" });
  assert.ok(!calls.some((c) => c.startsWith("create:")));
  const result = await controller.createPoint("  新保存点  ");
  assert.deepEqual(result, { ok: true });
  assert.ok(calls.includes("create:新保存点"), "派单用去空白后的名称");
});

test("回不到投影里不存在的步骤", async () => {
  const { controller, calls } = harness();
  await controller.refresh();
  assert.deepEqual(await controller.gotoStep("s999"), {
    ok: false,
    reason: "unavailable",
  });
  assert.ok(!calls.some((c) => c.startsWith("goto:")));
});

test("回到可达的保存点目标步骤", async () => {
  const { controller, calls } = harness();
  await controller.refresh();
  const result = await controller.gotoStep("s1"); // 保存点 sp1 指向 s1
  assert.deepEqual(result, { ok: true });
  assert.ok(calls.includes("goto:s1"));
});

test("建保存点期间切代次，结果按 stale 处理", async () => {
  let resolveCreate;
  const { controller } = harness({
    createPoint: () =>
      new Promise((resolve) => {
        resolveCreate = resolve;
      }),
  });
  await controller.refresh();
  const pending = controller.createPoint("新点");
  controller.invalidate();
  resolveCreate();
  const result = await pending;
  assert.deepEqual(result, { ok: false, reason: "stale" });
});

test("原生失败通过 fail 上报且不污染投影", async () => {
  const { controller, calls } = harness({
    createPoint: async () => {
      throw new Error("boom");
    },
  });
  await controller.refresh();
  const before = controller.state();
  const result = await controller.createPoint("新点");
  assert.deepEqual(result, { ok: false, reason: "error" });
  assert.ok(calls.includes("fail:boom"));
  assert.deepEqual(controller.state(), before, "失败不改投影");
});
