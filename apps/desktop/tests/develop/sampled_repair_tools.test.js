// V3-12 取样修复工具纯函数回归。
import test from "node:test";
import assert from "node:assert/strict";

import {
  acceptsResult,
  allocateRepairId,
  anchorCenter,
  borrowMaskRange,
  changeSource,
  circleShape,
  clampStrength,
  gestureBaseline,
  lassoShape,
  makeSegment,
  newRepair,
  removeItem,
  repairLabel,
  replaceItem,
  segmentItems,
  segmentPatch,
  singlePointStroke,
  toggleItem,
  toolMatches,
} from "../../src/develop/sampled_repair_tools.js";

function item(id, kind = "point") {
  return {
    entry: "sampled",
    id,
    kind,
    enabled: true,
    strength: 1,
    target_anchor: { x: 10.5, y: 10.5 },
    source_anchor: { x: 30.5, y: 10.5 },
    source_mode: "auto",
  };
}

test("稳定 ID 只增不减", () => {
  assert.equal(allocateRepairId([], 0), 1);
  assert.equal(allocateRepairId([{ id: 3 }, { id: 7 }], 2), 8);
});

test("锚点落到像素中心口径", () => {
  assert.deepEqual(anchorCenter({ x: 10.2, y: 20.9 }), { x: 10.5, y: 20.5 });
});

test("强度钳在 0…1", () => {
  assert.equal(clampStrength(1.5), 1);
  assert.equal(clampStrength(-2), 0);
  assert.equal(clampStrength(0.4), 0.4);
});

test("V3-14/3.4 借用蒙版范围写进修复快照，原蒙版改动不影响借用值", () => {
  const repair = newRepair({
    id: 1,
    kind: "point",
    target: { kind: "point", x: 10.5, y: 10.5 },
    targetAnchor: { x: 10, y: 10 },
    sourceAnchor: { x: 30, y: 10 },
  });
  const mask = {
    components: [
      { enabled: true, geometry: { kind: "automatic", object_id: "person", develop_prefix: "a" } },
      { enabled: false, geometry: { kind: "automatic", object_id: "disabled", develop_prefix: "a" } },
      { enabled: true, geometry: { kind: "linear" } },
    ],
    boundary: { object_id: "boundary", develop_prefix: "a" },
    protection: { object_id: "protect", develop_prefix: "a" },
  };
  const borrowed = borrowMaskRange(repair, mask);
  assert.deepEqual(borrowed.range_refs, ["person"]);
  assert.deepEqual(borrowed.boundary, { object_id: "boundary", develop_prefix: "a" });
  assert.deepEqual(borrowed.protection_cover, { object_id: "protect", develop_prefix: "a" });
  // 原修复与蒙版不被就地改动。
  assert.deepEqual(repair.range_refs, []);
  assert.equal(repair.boundary, undefined);
  // 改掉原蒙版的引用，借用的快照保持旧值（独立重开）。
  mask.boundary.object_id = "changed";
  mask.components[0].geometry.object_id = "changed";
  assert.equal(borrowed.boundary.object_id, "boundary");
  assert.deepEqual(borrowed.range_refs, ["person"]);
});

test("V3-14/3.4 newRepair 支持带借用引用与边界/保护，重复引用去重", () => {
  const repair = newRepair({
    id: 2,
    kind: "point",
    target: { kind: "point", x: 1, y: 1 },
    targetAnchor: { x: 1, y: 1 },
    sourceAnchor: { x: 2, y: 1 },
    rangeRefs: ["auto-a", "auto-b"],
    boundary: { object_id: "b", develop_prefix: "p" },
    protectionCover: { object_id: "c", develop_prefix: "p" },
  });
  assert.deepEqual(repair.range_refs, ["auto-a", "auto-b"]);
  assert.deepEqual(repair.boundary, { object_id: "b", develop_prefix: "p" });
  assert.deepEqual(repair.protection_cover, { object_id: "c", develop_prefix: "p" });
  const again = borrowMaskRange(repair, {
    components: [{ enabled: true, geometry: { object_id: "auto-b" } }],
  });
  assert.deepEqual(again.range_refs, ["auto-a", "auto-b"], "重复引用去重");
  assert.equal(again.boundary.object_id, "b", "无新边界时保留已借用值");
});

test("点修项构造带确定锚点与来源方式", () => {
  const repair = newRepair({
    id: 1,
    kind: "point",
    target: circleShape({ x: 10.2, y: 10.7 }, 8),
    targetAnchor: { x: 10.2, y: 10.7 },
    sourceAnchor: { x: 30.1, y: 10.7 },
    auto: true,
  });
  assert.equal(repair.source_mode, "auto");
  assert.deepEqual(repair.source_anchor, { x: 30.5, y: 10.5 });
  assert.equal(repair.algorithm_version, 1);
});

test("替换/删除/启停按 ID 定位且保持顺序", () => {
  const items = [item(1), item(2), item(3)];
  const replacement = { ...item(2), strength: 0.5 };
  assert.equal(replaceItem(items, replacement), true);
  assert.equal(items[1].strength, 0.5);
  assert.equal(toggleItem(items, 2, false), true);
  assert.equal(items[1].enabled, false);
  assert.equal(removeItem(items, 2), true);
  assert.deepEqual(items.map((e) => e.id), [1, 3]);
  assert.equal(removeItem(items, 99), false, "删除不存在的 ID 不产生变化");
});

test("换源只改来源锚点与方式", () => {
  const items = [item(1)];
  assert.equal(changeSource(items, 1, { x: 50.2, y: 10.1 }, false), true);
  assert.deepEqual(items[0].source_anchor, { x: 50.5, y: 10.5 });
  assert.equal(items[0].source_mode, "manual");
  assert.deepEqual(items[0].target_anchor, { x: 10.5, y: 10.5 });
});

test("整段与补丁形态", () => {
  const items = [item(1)];
  const seg = makeSegment(items);
  assert.equal(seg.version, 1);
  const patch = segmentPatch(seg);
  assert.equal(patch.kind, "sampledRepairs");
  assert.equal(JSON.parse(patch.segmentJson).items.length, 1);
  const clear = segmentPatch(null);
  assert.equal(clear.clear, true);
});

test("迟到回执按源/版本/目标/序号/代次拒绝", () => {
  const baseline = gestureBaseline("photo", 3, 1, 7);
  const result = { seq: 7, generation: 0 };
  const current = { sourceId: "photo", revision: 3, targetId: 1, seq: 7 };
  assert.equal(acceptsResult(baseline, result, current), true);
  assert.equal(
    acceptsResult(baseline, result, { ...current, seq: 8 }),
    false,
    "新笔的 basline 变了，旧回执被拒"
  );
  assert.equal(
    acceptsResult(baseline, { seq: 6, generation: 0 }, current),
    false,
    "过时的手势序号被拒"
  );
  assert.equal(
    acceptsResult(baseline, result, { ...current, sourceId: "other" }),
    false,
    "切图后旧帧不回跳"
  );
});

test("查找命中工具但不修改照片", () => {
  assert.deepEqual(toolMatches("污点"), ["point"]);
  assert.deepEqual(toolMatches("仿制"), ["clone"]);
  assert.deepEqual(toolMatches(""), []);
});

test("列表读数标明启停与兼容项", () => {
  assert.match(repairLabel(item(1), 0), /#1 点修/);
  assert.match(repairLabel({ ...item(1), enabled: false }, 0), /已暂停/);
  assert.match(
    repairLabel({ ...item(1), entry: "legacy" }, 0),
    /原有点修/
  );
});

test("段读取兼容 snake_case 与空段", () => {
  assert.deepEqual(segmentItems({ sampled_repairs: { items: [item(1)] } }).length, 1);
  assert.deepEqual(segmentItems({}), []);
});

test("工具类型与形状匹配：点修圆、画笔/仿制笔迹、区域套索", () => {
  const center = { x: 10.2, y: 10.7 };
  const circle = circleShape(center, 8);
  const brush = { kind: "brush", strokes: [singlePointStroke(center, 6)] };
  const area = lassoShape([
    { x: 5, y: 5 },
    { x: 15, y: 5 },
    { x: 10, y: 15 },
  ]);
  assert.equal(circle.kind, "circle");
  assert.equal(brush.kind, "brush");
  assert.equal(brush.strokes[0].paths[0].length, 1);
  assert.equal(area.kind, "area");
  assert.equal(area.components[0].geometry.kind, "lasso");
  assert.equal(area.components[0].geometry.points.length, 3);
});
