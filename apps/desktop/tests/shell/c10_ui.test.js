import test from "node:test";
import assert from "node:assert/strict";
import {
  createItemSelection,
  nextIntent,
  orderedTargets,
  outcomeSummary,
  usablePresets,
} from "../../src/shell/c10_ui.js";

const group = () => ({
  workspaceId: "w1",
  entries: [
    { photoId: "p1", name: "A.png" },
    { photoId: "p2", name: "B.png" },
    { photoId: "p3", name: "C.png" },
    { photoId: "p4", name: "D.png" },
  ],
});

test("C10-02 目标按清单顺序去重并排除来源", () => {
  // 也勾选来源 A，未勾选 D；重复提交同一 ID 不算两张。
  assert.deepEqual(orderedTargets(group(), "p1", ["p1", "p3", "p2", "p3"]), ["p2", "p3"]);
  assert.deepEqual(orderedTargets(group(), "p2", ["p1", "p2"]), ["p1"]);
  assert.deepEqual(orderedTargets(group(), "p1", ["p4"]), ["p4"]);
});

test("C10-01 圆盘两轴独立选择，默认全不勾", () => {
  const items = [
    { key: "exposure.ev", label: "曝光" },
    { key: "color.temperature", label: "色温" },
    { key: "tone.contrast", label: "对比度" },
    { key: "color.vibrance", label: "自然饱和度" },
  ];
  const picked = createItemSelection(items);
  assert.deepEqual(picked.keys(), []);
  picked.toggle("tone.contrast");
  picked.toggle("color.vibrance");
  assert.deepEqual(picked.keys(), ["tone.contrast", "color.vibrance"]);
  picked.toggle("detail.sharpen"); // 表外 key 不进入选择
  assert.equal(picked.count(), 2);
  picked.set(["exposure.ev", "color.temperature"]);
  assert.deepEqual(picked.keys(), ["exposure.ev", "color.temperature"]);
  picked.clear();
  assert.deepEqual(picked.keys(), []);
});

test("C10-05 意图号由前端单调分配", () => {
  assert.equal(nextIntent(undefined), 1);
  assert.equal(nextIntent(0), 1);
  assert.equal(nextIntent(7), 8);
});

test("C10-03 汇总不把跳过、无变化、失败或末执行报成已保存", () => {
  const batch = {
    items: [
      { photoId: "p2", outcome: { kind: "saved", revision: 3 } },
      { photoId: "p3", outcome: { kind: "unchanged" } },
      { photoId: "p4", outcome: { kind: "failed", reason: "service.archive.stale_write" } },
      { photoId: "p5", outcome: { kind: "skipped", reason: "sync.source_changed" } },
      { photoId: "p6", outcome: { kind: "not_run" } },
    ],
  };
  assert.deepEqual(outcomeSummary(batch), {
    saved: 1,
    unchanged: 1,
    skipped: 1,
    failed: 1,
    notRun: 1,
  });
  assert.deepEqual(outcomeSummary(null), {
    saved: 0,
    unchanged: 0,
    skipped: 0,
    failed: 0,
    notRun: 0,
  });
});

test("C10-04 坏预设保留在目录但不进入可试用列表", () => {
  const entries = [
    { id: "1", name: "晴天", usable: true },
    { id: "2", name: "坏项", usable: false, reason: "service.preset.corrupt" },
  ];
  assert.deepEqual(usablePresets(entries).map((e) => e.id), ["1"]);
});
