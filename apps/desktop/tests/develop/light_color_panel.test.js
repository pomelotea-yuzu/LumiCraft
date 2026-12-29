import test from "node:test";
import assert from "node:assert/strict";
import {
  groupEnabled,
  gradingZone,
  gradingBalance,
  gradingMix,
  splitParams,
  monoEnabled,
  monoWeights,
  segmentIsNeutral,
  normalizeSegment,
  withGroup,
  withGradingAxis,
  withGradingField,
  withSplitField,
  withLumaCurve,
  withMonoEnabled,
  withMonoWeight,
  resetGroup,
} from "../../src/develop/light_color_panel.js";

test("空文档全部组启用、值为默认", () => {
  const doc = {};
  assert.equal(groupEnabled(doc, "curves"), true);
  assert.deepEqual(gradingZone(doc, "shadows"), { hue_shift: 0, saturation: 0, lightness: 0 });
  assert.equal(gradingBalance(doc), 0);
  assert.equal(gradingMix(doc), 500);
  assert.deepEqual(splitParams(doc), {
    center_hue_deg: 0, width_deg: 0, softness_deg: 0,
    hue_shift: 0, saturation: 0, lightness: 0,
  });
  assert.equal(monoEnabled(doc), false);
  assert.deepEqual(monoWeights(doc), Array(8).fill(0));
});

test("关闭组生成段补丁且保留其它字段", () => {
  const doc = { light_color: { grading: { shadows: { saturation: 20 } } } };
  const seg = withGroup(doc, "grading", false);
  assert.ok(seg, "停用组使段非中性");
  assert.equal(seg.groups.grading, false);
  assert.equal(seg.groups.curves, true);
  assert.equal(seg.grading.shadows.saturation, 20, "组值保留");
});

test("分级轴与字段补丁保留原值", () => {
  let doc = { light_color: { grading: { shadows: { saturation: 20 } } } };
  doc = { light_color: withGradingAxis(doc, "shadows", "hue_shift", -15) };
  assert.equal(gradingZone(doc, "shadows").saturation, 20);
  assert.equal(gradingZone(doc, "shadows").hue_shift, -15);
  doc = { light_color: withGradingField(doc, "mix_milli", 700) };
  assert.equal(gradingMix(doc), 700);
  assert.equal(gradingZone(doc, "shadows").hue_shift, -15);
});

test("黑白开关与权重补丁", () => {
  let doc = {};
  doc = { light_color: withMonoEnabled(doc, true) };
  assert.equal(monoEnabled(doc), true);
  doc = { light_color: withMonoWeight(doc, 0, 40) };
  assert.equal(monoWeights(doc)[0], 40);
  assert.equal(monoEnabled(doc), true, "权重补丁保留开关");
});

test("中性写法归一为缺段", () => {
  assert.equal(segmentIsNeutral(null), true);
  assert.equal(segmentIsNeutral({}), true);
  assert.equal(segmentIsNeutral({ grading: { mix_milli: 500 } }), true);
  assert.equal(segmentIsNeutral({ grading: { shadows: { saturation: 10 } } }), false);
  assert.equal(segmentIsNeutral({ groups: { curves: false } }), false);
  assert.equal(normalizeSegment({ grading: { mix_milli: 500 } }), null);
});

test("明度曲线单位线归一后移除", () => {
  const identity = [{ x: 0, y: 0 }, { x: 4096, y: 4096 }];
  const doc = { light_color: withLumaCurve({}, identity) };
  assert.equal(doc.light_color, null, "单位线不产生段");
  const lifted = [{ x: 0, y: 0 }, { x: 2048, y: 2400 }, { x: 4096, y: 4096 }];
  const doc2 = { light_color: withLumaCurve({}, lifted) };
  assert.ok(doc2.light_color?.luma_curve?.points);
  assert.equal(doc2.light_color.version, 1, "新段必须带 schema 版本，否则服务端拒绝");
});

test("新建光色段的补丁都携带版本并保留已有版本", () => {
  const graded = withGradingAxis({}, "shadows", "saturation", 20);
  assert.equal(graded.version, 1);
  const mono = withMonoEnabled({}, true);
  assert.equal(mono.version, 1);
  const split = withSplitField({}, "saturation", 30);
  assert.equal(split.version, 1);
  const kept = withGradingAxis({ light_color: { version: 1, grading: { shadows: { saturation: 20 } } } }, "shadows", "hue_shift", -15);
  assert.equal(kept.version, 1);
});

test("分色字段补丁与读取", () => {
  // 只设中心色相（三轴仍零）按设计无效果，归一为缺段。
  assert.equal(withSplitField({}, "center_hue_deg", 240), null);
  // 有调整轴时整组参数一起保留。
  let doc = { light_color: withSplitField({}, "saturation", 30) };
  doc = { light_color: withSplitField(doc, "center_hue_deg", 240) };
  assert.equal(splitParams(doc).center_hue_deg, 240);
  assert.equal(splitParams(doc).saturation, 30);
});

test("整组重置只清目标子段，保留其它组", () => {
  const withAll = {
    light_color: {
      grading: { shadows: { saturation: 30 }, mix_milli: 700 },
      split: { saturation: 40 },
      monochrome: { enabled: true, weights: [20, 0, 0, 0, 0, 0, 0, 0] },
    },
  };
  const afterGrade = { light_color: resetGroup(withAll, "grading") };
  assert.equal(gradingZone(afterGrade, "shadows").saturation, 0);
  assert.equal(splitParams(afterGrade).saturation, 40, "分色保留");
  assert.equal(monoEnabled(afterGrade), true, "黑白开关保留");
  const afterMono = { light_color: resetGroup(withAll, "mono") };
  assert.equal(monoEnabled(afterMono), true, "黑白重置只清权重、保留开关");
  assert.deepEqual(monoWeights(afterMono), Array(8).fill(0));
});
