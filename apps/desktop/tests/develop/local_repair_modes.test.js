// V4-16/2 · 局部与修复的画布模式互斥、提示推导与退出规则。
import test from "node:test";
import assert from "node:assert/strict";
import {
  createLocalRepairModes,
  describeLocal,
  describeRepair,
  deriveMode,
  localToolName,
  repairToolName,
  statusLabel,
} from "../../src/develop/local_repair_modes.js";

test("局部与修复的画布模式互斥：同一时刻只有一个画布意图", () => {
  const m = createLocalRepairModes();
  m.setTool("gradient");
  m.enterMaskDraw(2);
  assert.equal(m.snapshot().mode, "geometry");
  assert.equal(m.snapshot().maskDrawTarget, 2);

  // 补擦与保护互斥
  assert.equal(m.setRefine(true).ok, true);
  assert.equal(m.snapshot().mode, "maskRefine");
  assert.equal(m.setMaskProtection(true).ok, true);
  assert.equal(m.snapshot().mode, "maskProtection");
  assert.equal(m.snapshot().refineMode, false);

  // 进入取色：结束蒙版绘制意图，模式切到取色
  assert.equal(m.enterColorRangePick().ok, true);
  assert.equal(m.snapshot().mode, "rangeColorPick");
  assert.equal(m.snapshot().maskDrawTarget, null);
  assert.equal(m.snapshot().paintMaskProtection, false);
  assert.equal(m.cursor(false), "crosshair");
});

test("Space 临时抓手在松开后回到当前有效工具的指针", () => {
  const m = createLocalRepairModes();
  m.setTool("gradient");
  m.setLocalTool("brush");
  assert.equal(m.cursor(false), "crosshair");
  assert.equal(m.cursor(true), "grab");
  m.setTool("view");
  assert.equal(m.snapshot().mode, "browse");
  assert.equal(m.cursor(true), "grab");
  assert.equal(m.cursor(false), "");
});

test("局部子工具切换与切到风格清除旧目标与模式", () => {
  const m = createLocalRepairModes();
  m.setTool("gradient");
  m.setLocalTool("brush");
  m.enterMaskDraw(1);
  m.setRefine(true);
  // 切到不绘制几何的子工具：退出蒙版绘制目标
  m.setLocalTool("subject");
  assert.equal(m.snapshot().maskDrawTarget, null);
  assert.equal(m.snapshot().refineMode, false);
  assert.equal(m.snapshot().mode, "geometry");

  // 回到画笔重新进入绘制
  m.setLocalTool("brush");
  m.enterMaskDraw(1);
  m.setRefine(true);
  // 切到风格（非 gradient）：清除目标与临时模式
  m.setTool("style");
  const s = m.snapshot();
  assert.equal(s.mode, "browse");
  assert.equal(s.maskDrawTarget, null);
  assert.equal(s.refineMode, false);
  assert.equal(s.paintMaskProtection, false);
  assert.equal(s.rangeColorPick, false);
});

test("修复模式：取源、落笔、保护互斥且改选会取消旧取源", () => {
  const m = createLocalRepairModes();
  m.setTool("repair");
  assert.equal(m.snapshot().mode, "repairPaint");
  m.setRepairSelection(null);
  assert.equal(m.setRepairProtection(true).ok, false, "无选中项不能画保护");
  assert.equal(m.beginRepairSourcePick("next").ok, true);
  assert.equal(m.snapshot().mode, "repairSourcePick");
  // 等待取源时改选既有项：旧取源作废
  m.setRepairSelection(4);
  assert.equal(m.snapshot().repairSourcePick, null);
  assert.equal(m.snapshot().mode, "repairPaint");
  // 既有项取源后改选另一项也作废
  assert.equal(m.beginRepairSourcePick(4).ok, true);
  m.setRepairSelection(5);
  assert.equal(m.snapshot().repairSourcePick, null);
  // 保护需要在有选中项时进入，并清除取源
  assert.equal(m.beginRepairSourcePick(5).ok, true);
  assert.equal(m.setRepairProtection(true).ok, true);
  assert.equal(m.snapshot().mode, "repairProtectPaint");
  assert.equal(m.snapshot().repairSourcePick, null);
  // 切到别的工具：清除修复模式
  m.setTool("gradient");
  assert.equal(m.snapshot().repairProtection, false);
  assert.equal(m.snapshot().mode, "geometry");
  assert.equal(m.beginRepairSourcePick("next").ok, false, "不在修复工具不能进入取源");
});

test("Esc 只取消当前未结算的取点或取源，不碰已确认编辑", () => {
  const m = createLocalRepairModes();
  m.setTool("gradient");
  m.enterColorRangePick();
  const first = m.escape();
  assert.deepEqual([first.handled, first.action], [true, "rangePick"]);
  assert.equal(m.snapshot().rangeColorPick, false);
  assert.equal(m.escape().handled, false);

  m.setTool("repair");
  m.setRepairSelection(2);
  m.beginRepairSourcePick(2);
  const second = m.escape();
  assert.deepEqual([second.handled, second.action], [true, "repairSourcePick"]);
  assert.equal(m.snapshot().repairSourcePick, null);
  // 已确认的选中对象与已进入的工具保持不变
  assert.equal(m.snapshot().repairSelection, 2);
  assert.equal(m.snapshot().tool, "repair");
});

test("失焦/指针取消只释放未结算候选，不结束已进入的绘制模式", () => {
  const m = createLocalRepairModes();
  m.setTool("gradient");
  m.enterMaskDraw(3);
  m.setRefine(true);
  m.enterColorRangePick(); // 已经结束蒙版绘制目标
  assert.equal(m.releaseUnsettled(), true);
  assert.equal(m.snapshot().rangeColorPick, false);
  assert.equal(m.releaseUnsettled(), false);

  m.enterMaskDraw(3);
  m.setRepairSelection(1);
  // 非取点的绘制模式不被失焦打断
  assert.equal(m.releaseUnsettled(), false);
  assert.equal(m.snapshot().maskDrawTarget, 3);
});

test("resetAll 覆盖换片/切版/对照：对象与绘制目标都重置", () => {
  const m = createLocalRepairModes();
  m.setTool("repair");
  m.setRepairSelection(7);
  m.beginRepairSourcePick(7);
  m.resetAll();
  const s = m.snapshot();
  assert.equal(s.repairSelection, null);
  assert.equal(s.repairSourcePick, null);
  assert.equal(s.repairProtection, false);
  assert.equal(s.maskDrawTarget, null);
  assert.equal(s.status, "idle");
});

test("describeLocal 在滚动参数外仍给出对象、动作与退出方式", () => {
  const out = describeLocal({
    localTool: "brush",
    mask: { id: 2, name: "天空" },
    component: { id: 1, kind: "画笔", inverted: true },
    overlayLabel: "黑白蒙版",
    maskDrawTarget: 2,
    refineMode: false,
    paintMaskProtection: false,
    rangeColorPick: false,
    rangeKind: null,
    candidate: false,
    status: "idle",
  });
  assert.match(out.toolLine, /局部 · 画笔/);
  assert.match(out.targetLine, /蒙版 #2 天空 · 组成区 #1 画笔（反选）/);
  assert.match(out.actionLine, /正在蒙版 #2 上绘制 画笔/);
  assert.match(out.exitLine, /退出蒙版绘制/);
  assert.equal(out.badge, "已确认");

  const picking = describeLocal({
    localTool: "linear",
    mask: null,
    component: null,
    overlayLabel: "彩色叠加",
    maskDrawTarget: null,
    refineMode: false,
    paintMaskProtection: false,
    rangeColorPick: true,
    rangeKind: "color",
    candidate: false,
    status: "picking",
  });
  assert.match(picking.actionLine, /取点中/);
  assert.match(picking.exitLine, /Esc/);
  assert.equal(picking.badge, "取点中");
});

test("describeLocal 区分命名蒙版与临时选区，没范围时给出第一步", () => {
  const base = {
    localTool: "linear",
    mask: null,
    component: null,
    region: null,
    overlayLabel: "彩色叠加",
    maskDrawTarget: null,
    refineMode: false,
    paintMaskProtection: false,
    rangeColorPick: false,
    rangeKind: null,
    candidate: false,
    status: "idle",
  };
  const empty = describeLocal(base);
  assert.equal(empty.targetLine, "还没有调整范围");
  assert.match(empty.actionLine, /在画面上拖出线性渐变范围/);
  assert.equal(empty.exitLine, "", "未进入任何画布模式时不显示退出提示");

  const region = describeLocal({ ...base, region: { id: 3, kind: "线性", enabled: true } });
  assert.match(region.targetLine, /选区 #3 线性/);
  assert.match(region.actionLine, /拖动端点或重画范围/);

  const mask = describeLocal({
    ...base,
    mask: { id: 2, name: "天空" },
    maskDrawTarget: null,
  });
  assert.match(mask.actionLine, /点「在选中蒙版上绘制」后/);
});

test("describeRepair：仿制仅在缺源时显示取源提示，其余工具显示来源与下一步", () => {
  const missing = describeRepair({
    repairTool: "clone",
    targetLabel: null,
    sourcePick: null,
    repairProtection: false,
    cloneNeedsSource: true,
    sourceText: "未指定",
    status: "idle",
  });
  assert.equal(missing.needsSource, true);
  assert.match(missing.actionLine, /需要先指定取样/);
  assert.match(missing.targetLine, /下一处/);

  const picked = describeRepair({
    repairTool: "clone",
    targetLabel: null,
    sourcePick: "next",
    repairProtection: false,
    cloneNeedsSource: false,
    sourceText: "手动 (120, 80)",
    status: "picking",
  });
  assert.equal(picked.needsSource, false);
  assert.match(picked.actionLine, /取源中/);
  assert.match(picked.exitLine, /取消取源/);

  const withSource = describeRepair({
    repairTool: "clone",
    targetLabel: "#3 仿制图章",
    sourcePick: null,
    repairProtection: false,
    cloneNeedsSource: false,
    sourceText: "手动 (120, 80)",
    status: "idle",
  });
  assert.match(withSource.targetLine, /已选 #3 仿制图章/);
  assert.match(withSource.actionLine, /仿制图章：在画面上落笔；来源 手动/);
});

test("标签助手与状态推导", () => {
  assert.equal(localToolName("linear"), "线性渐变");
  assert.equal(repairToolName("area"), "区域修补");
  assert.equal(statusLabel("candidate"), "候选待采用");
  const snap = {
    tool: "repair",
    localTool: "linear",
    mode: "repairPaint",
    status: "idle",
    maskDrawTarget: null,
    refineMode: false,
    paintMaskProtection: false,
    rangeColorPick: false,
    repairTool: "point",
    repairSelection: null,
    repairSourcePick: null,
    repairProtection: false,
  };
  assert.equal(deriveMode(snap), "repairPaint");
  assert.equal(deriveMode({ ...snap, repairSourcePick: 2 }), "repairSourcePick");
  assert.equal(deriveMode({ ...snap, repairProtection: true }), "repairProtectPaint");
  assert.equal(deriveMode({ ...snap, tool: "view", rangeColorPick: true }), "rangeColorPick");
  assert.equal(deriveMode({ ...snap, tool: "gradient", maskDrawTarget: 1, refineMode: true }), "maskRefine");
});
