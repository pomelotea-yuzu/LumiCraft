// V3-19/2.5：HDR/SDR 查看状态机逐项测试（纯逻辑，不依赖原生层）。
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  VIEW_SDR, VIEW_HDR, VIEW_SIMULATED, chooseHdrView, createHdrView,
} from "../../src/develop/hdr_view.js";

test("选 SDR 时无论 EDR 能力都按 SDR 查看", () => {
  assert.equal(chooseHdrView("sdr", true, 8), VIEW_SDR);
  assert.equal(chooseHdrView("sdr", false, 1), VIEW_SDR);
});

test("选 HDR 时按 EDR 可用性与 headroom 决定原生或模拟", () => {
  assert.equal(chooseHdrView("hdr", true, 4), VIEW_HDR);
  assert.equal(chooseHdrView("hdr", false, 4), VIEW_SIMULATED);
  assert.equal(chooseHdrView("hdr", true, 1), VIEW_SIMULATED);
  assert.equal(chooseHdrView("hdr", true, NaN), VIEW_SIMULATED);
  // 恰好 >1 才进入 HDR
  assert.equal(chooseHdrView("hdr", true, 1.0001), VIEW_HDR);
});

test("切模式不改显示代次，只改呈现方式", () => {
  const v = createHdrView("sdr");
  assert.equal(v.view, VIEW_SDR);
  assert.equal(v.generation, 0);
  assert.equal(v.select("hdr"), true);
  assert.equal(v.view, VIEW_SIMULATED, "默认无 EDR，HDR 走模拟");
  assert.equal(v.generation, 0, "切查看模式不推进显示代次");
  assert.equal(v.select("hdr"), false);
  assert.equal(v.select("sdr"), true);
  assert.equal(v.view, VIEW_SDR);
});

test("显示能力变化推进代次并更新呈现，headroom 延迟刷新不丢状态", () => {
  const v = createHdrView("hdr");
  const seq = v.begin();
  assert.equal(v.view, VIEW_SIMULATED);
  // 换到可用 EDR 屏：呈现变 HDR，代次 +1
  assert.equal(v.onDisplayChange(true, 6), true);
  assert.equal(v.view, VIEW_HDR);
  assert.equal(v.generation, 1);
  assert.equal(v.snapshot().view, VIEW_HDR);
  // 同屏能力刷新但呈现不变：代次仍推进（等待新帧）
  assert.equal(v.onDisplayChange(true, 8), false);
  assert.equal(v.generation, 2);
  // 退到 SDR 屏：回到模拟
  assert.equal(v.onDisplayChange(false, 1), true);
  assert.equal(v.view, VIEW_SIMULATED);
  assert.equal(v.generation, 3);
  assert.equal(seq, 1, "请求序号不受显示变化影响");
});

test("迟到帧、旧代次帧、模式不符帧一律拒收", () => {
  const v = createHdrView("sdr");
  v.select("hdr");
  v.onDisplayChange(true, 4); // generation=1, view=hdr
  const gen = v.generation;
  const seq = v.begin(); // seq=1

  assert.equal(v.acceptsFrame({ seq, generation: gen, view: VIEW_HDR }, gen), true);
  // 旧序号（迟到帧）
  assert.equal(v.acceptsFrame({ seq: seq - 1, generation: gen, view: VIEW_HDR }, gen), false);
  // 旧显示代次
  assert.equal(v.acceptsFrame({ seq, generation: gen - 1, view: VIEW_HDR }, gen), false);
  // 模式不符（旧 SDR 帧）
  assert.equal(v.acceptsFrame({ seq, generation: gen, view: VIEW_SDR }, gen), false);
  // 非法输入
  assert.equal(v.acceptsFrame(null, gen), false);
  assert.equal(v.acceptsFrame({ seq: "1", generation: gen, view: VIEW_HDR }, gen), false);
});

test("新请求作废旧帧：begin 后旧序号帧被拒", () => {
  const v = createHdrView("hdr");
  v.onDisplayChange(true, 3);
  const gen = v.generation;
  const first = v.begin();
  assert.equal(v.acceptsFrame({ seq: first, generation: gen, view: VIEW_HDR }, gen), true);
  const second = v.begin();
  assert.equal(v.acceptsFrame({ seq: first, generation: gen, view: VIEW_HDR }, gen), false);
  assert.equal(v.acceptsFrame({ seq: second, generation: gen, view: VIEW_HDR }, gen), true);
});

test("对照后回到单画布保留原查看模式（模式是独立状态）", () => {
  const v = createHdrView("hdr");
  v.onDisplayChange(true, 4);
  assert.equal(v.view, VIEW_HDR);
  // 对照期间临时按 SDR 查看：直接切模式
  v.select("sdr");
  assert.equal(v.view, VIEW_SDR);
  // 回到单画布：切回 HDR，显示状态未丢
  v.select("hdr");
  assert.equal(v.view, VIEW_HDR);
  assert.equal(v.snapshot().headroom, 4);
});
