// V3-19/2.4-2.5：EDR 控制器与 hdr_view 联动逐项测试（注入 invoke）。
import assert from "node:assert/strict";
import { test } from "node:test";
import { createEdrController } from "./edr_controller.js";
import { VIEW_HDR, VIEW_SDR, VIEW_SIMULATED } from "../../src/develop/hdr_view.js";

function fakeInvoke(overrides = {}) {
  const calls = [];
  const invoke = async (name, args) => {
    calls.push({ name, args });
    if (overrides.fail?.includes(name)) throw new Error(name);
    if (name === "prod_edr_capabilities") {
      return { edrAvailable: true, potentialHeadroom: 4, currentHeadroom: 4 };
    }
    if (name === "prod_edr_attach") return { attached: true };
    return { ok: true };
  };
  return { invoke, calls };
}

test("能力查询失败时安全回退不可用", async () => {
  const { invoke } = fakeInvoke({ fail: ["prod_edr_capabilities"] });
  const c = createEdrController({ invoke });
  assert.deepEqual(await c.capabilities(), {
    edrAvailable: false, potentialHeadroom: 1, currentHeadroom: 1,
  });
});

test("进入 HDR 才附着并放置原生层，SDR/模拟撤下", async () => {
  const { invoke, calls } = fakeInvoke();
  const c = createEdrController({ invoke });
  const rect = { x: 10, y: 20, width: 100, height: 80 };

  assert.equal(await c.syncView(VIEW_SIMULATED, rect), false);
  assert.equal(c.isAttached, false, "模拟态不附着原生存层");

  assert.equal(await c.syncView(VIEW_HDR, rect), true);
  assert.equal(c.isAttached, true);
  assert.ok(calls.some((x) => x.name === "prod_edr_attach"));
  assert.ok(calls.some((x) => x.name === "prod_edr_place"));

  const before = calls.length;
  assert.equal(await c.syncView(VIEW_SDR, rect), false);
  assert.ok(calls.slice(before).some((x) => x.name === "prod_edr_hide"), "切 SDR 隐藏原生层");
});

test("附着失败时只走 SDR，不上传", async () => {
  const { invoke } = fakeInvoke({ fail: ["prod_edr_attach"] });
  const c = createEdrController({ invoke });
  assert.equal(await c.syncView(VIEW_HDR, { x: 0, y: 0, width: 10, height: 10 }), false);
  assert.equal(await c.uploadFrame(new Float32Array(40), 2, 2), false);
});

test("非法矩形隐藏原生层", async () => {
  const { invoke, calls } = fakeInvoke();
  const c = createEdrController({ invoke });
  assert.equal(await c.syncView(VIEW_HDR, { x: 0, y: 0, width: 0, height: 10 }), false);
  assert.ok(calls.some((x) => x.name === "prod_edr_hide"));
});

test("只在原生 EDR 呈现时上传浮点帧，长度不符拒收", async () => {
  const { invoke, calls } = fakeInvoke();
  const c = createEdrController({ invoke });
  await c.syncView(VIEW_HDR, { x: 0, y: 0, width: 10, height: 10 });
  assert.equal(await c.uploadFrame(new Float32Array(3), 1, 1), false, "长度不符拒收");
  const ok = new Float32Array([1, 1, 1, 1]);
  assert.equal(await c.uploadFrame(ok, 1, 1), true);
  assert.ok(calls.some((x) => x.name === "prod_edr_upload"));
});

test("上传失败标记原生层失效，后续不再上传", async () => {
  const { invoke } = fakeInvoke({ fail: ["prod_edr_upload"] });
  const c = createEdrController({ invoke });
  await c.syncView(VIEW_HDR, { x: 0, y: 0, width: 10, height: 10 });
  assert.equal(await c.uploadFrame(new Float32Array([1, 1, 1, 1]), 1, 1), false);
  assert.equal(c.isAttached, false);
  assert.equal(await c.uploadFrame(new Float32Array([1, 1, 1, 1]), 1, 1), false);
});
