// V4-11 T01 · 修图导出入口的末值结算闸口：按钮与 ⌘E 共用同一判定。
import test from "node:test";
import assert from "node:assert/strict";
import { createEditorExportGuard } from "../../src/export/export_entry.js";

function harness(identity) {
  const state = { identity: { ...identity } };
  const pending = [];
  const guard = createEditorExportGuard({
    readIdentity: () => ({ ...state.identity }),
    awaitSettleDecision: () => new Promise((resolve) => pending.push(resolve)),
  });
  return { state, pending, guard };
}

const base = { activation: 7, sourceId: "src-a", currentPhotoId: "p1", variantId: "v1" };

test("结算完成后放行并保留发起时的当前照片与版本", async () => {
  const h = harness(base);
  const verdict = h.guard();
  await Promise.resolve();
  assert.equal(h.pending.length, 1, "必须先等末值结算");
  h.pending.shift()({ activation: 7, status: "confirmed" });
  assert.deepEqual(await verdict, { proceed: true });
});

test("末值被拒或未明时保留原工作区并说明原因", async () => {
  for (const [status, pattern] of [["rejected", /被拒绝/], ["unknown", /状态未明/], ["unsettled", /状态未明/]]) {
    const h = harness(base);
    const verdict = h.guard();
    await Promise.resolve();
    h.pending.shift()({ activation: 7, status });
    const out = await verdict;
    assert.equal(out.proceed, false, `${status} 不得开窗`);
    assert.match(out.message, pattern);
  }
});

test("等待期间切图或换版作废原意图，保持原工作区", async () => {
  for (const [key, value] of [["currentPhotoId", "p2"], ["variantId", "v2"], ["activation", 8]]) {
    const h = harness(base);
    const verdict = h.guard();
    await Promise.resolve();
    h.state.identity[key] = value;
    h.pending.shift()({ activation: 7, status: "confirmed" });
    const out = await verdict;
    assert.equal(out.proceed, false);
    assert.equal(out.message, undefined);
  }
});

test("新请求作废仍在等待的旧请求", async () => {
  const h = harness(base);
  const first = h.guard();
  const second = h.guard();
  await Promise.resolve();
  assert.equal(h.pending.length, 2);
  h.pending[0]({ activation: 7, status: "confirmed" });
  h.pending[1]({ activation: 7, status: "confirmed" });
  assert.equal((await first).proceed, false, "晚到的旧请求不接管");
  assert.equal((await second).proceed, true);
});

test("其他激活的结算结论不影响本次导出", async () => {
  const h = harness(base);
  const verdict = h.guard();
  await Promise.resolve();
  h.pending.shift()({ activation: 6, status: "rejected" });
  assert.deepEqual(await verdict, { proceed: true });
});
