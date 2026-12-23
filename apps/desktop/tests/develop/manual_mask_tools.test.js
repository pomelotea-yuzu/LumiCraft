import test from "node:test";
import assert from "node:assert/strict";
import {
  allocateMaskId,
  allocateComponentId,
  createMask,
  automaticComponent,
  emptySegment,
  segmentIsEmpty,
  maskHasSource,
  componentIsEffective,
  linearComponent,
  radialComponent,
  lassoComponent,
  simplifyLasso,
  duplicateMask,
  removeMask,
  updateMask,
  setMaskParam,
  maskParam,
  maskParamsNeutral,
  addRefineStroke,
  setMaskBoundary,
  setMaskProtection,
  attachAutoMask,
  componentKindLabel,
  blendLabel,
  maskLabel,
  DEFAULT_BRUSH,
  upsertPreset,
  removePreset,
  loadBrushPresets,
  saveBrushPresets,
} from "../../src/develop/manual_mask_tools.js";

test("mask and component IDs only increase", () => {
  const masks = [createMask(1, "a"), createMask(5, "b")];
  assert.equal(allocateMaskId(masks, 0), 6);
  assert.equal(allocateMaskId(masks, 10), 10);
  const mask = { ...createMask(1, "a"), components: [linearComponent(1, {}, {}), linearComponent(4, {}, {})] };
  assert.equal(allocateComponentId(mask, 0), 5);
});

test("empty segment and source detection", () => {
  assert.equal(segmentIsEmpty(emptySegment()), true);
  const empty = createMask(1, "empty");
  assert.equal(maskHasSource(empty), false);
  const withLinear = { ...empty, components: [linearComponent(1, {}, {})] };
  assert.equal(maskHasSource(withLinear), true);
  assert.equal(segmentIsEmpty({ version: 1, masks: [withLinear] }), false);
  assert.equal(componentIsEffective(lassoComponent(1, [{ x: 0 }, { x: 1 }])), false);
  assert.equal(componentIsEffective(lassoComponent(1, [{ x: 0, y: 0 }, { x: 1, y: 0 }, { x: 1, y: 1 }])), true);
});

test("component constructors clamp values", () => {
  const radial = radialComponent(1, { x: 5, y: 5 }, 0, -3, 2);
  assert.equal(radial.geometry.radius_x, 1);
  assert.equal(radial.geometry.radius_y, 3);
  assert.equal(radial.geometry.feather, 1);
  const lasso = lassoComponent(1, Array.from({ length: 600 }, (_, i) => ({ x: i, y: i })), 0.5);
  assert.equal(lasso.geometry.points.length, 512);
});

test("simplify lasso keeps endpoints and respects limit", () => {
  const points = Array.from({ length: 1000 }, (_, i) => ({ x: i, y: i }));
  const simplified = simplifyLasso(points, 5);
  assert.deepEqual(simplified[0], points[0]);
  assert.deepEqual(simplified[simplified.length - 1], points[points.length - 1]);
  assert.ok(simplified.length <= 512);
});

test("duplicate makes independent copy with new id", () => {
  const original = createMask(1, "sky");
  original.components = [linearComponent(1, { x: 0, y: 0 }, { x: 10, y: 0 })];
  const segment = { version: 1, masks: [original] };
  const duplicated = duplicateMask(segment, 1);
  assert.equal(duplicated.masks.length, 2);
  assert.equal(duplicated.masks[1].id, 2);
  assert.equal(duplicated.masks[1].name, "sky 副本");
  assert.equal(duplicated.masks[1].components[0].id, 1);
  duplicated.masks[1].components[0].geometry.kind = "lasso";
  assert.equal(duplicated.masks[0].components[0].geometry.kind, "linear", "源不被副本改动");
});

test("remove and update target by id", () => {
  const segment = { version: 1, masks: [createMask(1, "a"), createMask(2, "b")] };
  assert.deepEqual(removeMask(segment, 1).masks.map((m) => m.id), [2]);
  const updated = updateMask(segment, 1, (m) => ({ ...m, name: "renamed" }));
  assert.equal(updated.masks[0].name, "renamed");
  assert.equal(updated.masks[1].name, "b");
});

test("mask params use typed values and neutral detection", () => {
  let segment = { version: 1, masks: [createMask(1, "a")] };
  assert.equal(maskParamsNeutral(segment.masks[0]), true);
  segment = setMaskParam(segment, 1, "color.temperature", 0.3);
  assert.equal(maskParam(segment.masks[0], "color.temperature"), 0.3);
  assert.equal(maskParamsNeutral(segment.masks[0]), false);
});

test("V3-14/3.1 按蒙版 ID 写参数只改目标蒙版，其他蒙版与旧选区不受影响", () => {
  const segment = {
    version: 1,
    masks: [createMask(1, "甲"), createMask(2, "乙")],
    local_regions: [{ id: 7, params: { "exposure.ev": 0.9 } }],
  };
  const next = setMaskParam(segment, 2, "exposure.ev", -0.4);
  // 目标蒙版写入，值域内其他蒙版、旧选区同名参数都不变。
  assert.equal(maskParam(next.masks[1], "exposure.ev"), -0.4);
  assert.equal(maskParam(next.masks[0], "exposure.ev"), 0);
  assert.equal(next.local_regions[0].params["exposure.ev"], 0.9);
  // 原段不被就地改动（段替换走不可变更新）。
  assert.equal(maskParam(segment.masks[1], "exposure.ev"), 0);
  assert.equal(next.masks[0], segment.masks[0], "未改蒙版保持同一引用");
});

test("labels", () => {
  assert.equal(componentKindLabel("lasso"), "套索");
  assert.equal(blendLabel("intersect"), "相交");
  const mask = { ...createMask(2, "天空"), components: [linearComponent(1), linearComponent(2), linearComponent(3)] };
  assert.match(maskLabel(mask, 0), /#2 天空 · 3 项 · 开/);
});

test("brush presets upsert, remove and persist", () => {
  const store = new Map();
  const storage = {
    getItem: (k) => store.get(k) ?? null,
    setItem: (k, v) => store.set(k, v),
  };
  let presets = upsertPreset([], "soft", { radius: 20, pressureSize: true });
  assert.equal(presets.length, 1);
  assert.equal(presets[0].radius, 20);
  assert.equal(presets[0].hardness, DEFAULT_BRUSH.hardness);
  presets = upsertPreset(presets, "soft", { radius: 30 });
  assert.equal(presets.length, 1, "同名字覆盖");
  assert.equal(presets[0].radius, 30);
  saveBrushPresets(presets, storage);
  assert.deepEqual(loadBrushPresets(storage), presets);
  assert.deepEqual(removePreset(presets, "soft"), []);
});

import {
  lutScopeLabel,
  isFullImageLut,
  lutToFullImage,
  lutToMask,
  captureLutPatch,
  captureLutFromReference,
  lutScopeImpact,
} from "../../src/develop/manual_mask_tools.js";

test("lut scope label and full-image detection", () => {
  const masks = [{ id: 3, name: "天空", enabled: true }];
  assert.equal(isFullImageLut({}), true);
  assert.equal(isFullImageLut({ contentSha256: "x", mask_id: 3 }), false);
  assert.equal(lutScopeLabel({}, masks), "整张照片");
  assert.equal(lutScopeLabel({ maskId: 3 }, masks), "天空");
  assert.equal(lutScopeLabel({ maskId: 9 }, masks), "蒙版 #9（已失联）");
});

test("lut to full image removes mask binding", () => {
  const scoped = { contentSha256: "x", maskId: 3, mask_id: 3 };
  const full = lutToFullImage(scoped);
  assert.equal(isFullImageLut(full), true);
  assert.equal("maskId" in full, false);
  assert.equal("mask_id" in full, false);
  assert.equal(lutToMask(full, 5).maskId, 5);
});

test("lut patch three outcomes", () => {
  assert.deepEqual(captureLutPatch("skip"), { kind: "skip" });
  assert.deepEqual(captureLutPatch("reset"), { kind: "reset" });
  const set = captureLutPatch("set", {
    contentSha256: "abc",
    interpretation: "srgb",
    strengthPercent: 50,
  });
  assert.equal(set.kind, "set");
  assert.equal(set.scope, "full");
  assert.equal(set.strengthPercent, 50);
});

test("capture from reference distinguishes scoped vs full vs none", () => {
  assert.equal(captureLutFromReference(null).kind, "reset");
  assert.equal(captureLutFromReference({ mask_id: 3 }).kind, "skip");
  assert.equal(captureLutFromReference({ contentSha256: "x" }).kind, "set");
});

test("lut scope impact text", () => {
  const masks = [{ id: 3, name: "天空" }];
  assert.match(lutScopeImpact({ kind: "skip" }, null, masks), /保持不变/);
  assert.match(lutScopeImpact({ kind: "reset" }, { mask_id: 3 }, masks), /清除 LUT 及其蒙版范围/);
  assert.match(lutScopeImpact({ kind: "set" }, { mask_id: 3 }, masks), /天空 → 整张照片/);
});

test("V3-14/3.3 补擦/边界/保护只改目标蒙版，首笔擦除被拒", () => {
  const segment = { version: 1, masks: [createMask(1, "甲"), createMask(2, "乙")] };
  const good = { erase: false, radius: 8, feather: 0.2, paths: [[{ x: 1, y: 2 }, { x: 3, y: 4 }]] };
  let next = addRefineStroke(segment, 1, good);
  assert.equal(next.masks[0].refine.length, 1);
  assert.deepEqual(next.masks[0].refine[0].paths[0][0], { x: 1, y: 2 });
  assert.equal(next.masks[1].refine.length, 0, "其他蒙版不受影响");
  assert.equal(segment.masks[0].refine.length, 0, "原段不被就地改动");
  // 首笔擦除拒绝（与 core 校验一致）。
  const erase = { erase: true, radius: 8, feather: 0.2, paths: [[{ x: 1, y: 2 }]] };
  assert.equal(addRefineStroke(segment, 1, erase).masks[0].refine.length, 0);
  // 第二笔可擦除。
  assert.equal(addRefineStroke(next, 1, erase).masks[0].refine.length, 2);
  // 空笔画不改段。
  assert.equal(addRefineStroke(segment, 1, { paths: [] }), segment);
});

test("V3-14/3.3 人物边界与保护覆盖按蒙版 ID 设置/清除", () => {
  const segment = { version: 1, masks: [createMask(1, "甲"), createMask(2, "乙")] };
  let next = setMaskBoundary(segment, 1, { object_id: "bd", develop_prefix: "dev" });
  next = setMaskProtection(next, 1, { object_id: "prot", develop_prefix: "dev" });
  assert.deepEqual(next.masks[0].boundary, { object_id: "bd", develop_prefix: "dev" });
  assert.deepEqual(next.masks[0].protection, { object_id: "prot", develop_prefix: "dev" });
  assert.equal(next.masks[1].boundary, undefined);
  assert.equal(segment.masks[0].boundary, undefined, "原段不被就地改动");
  next = setMaskBoundary(next, 1, null);
  next = setMaskProtection(next, 1, null);
  assert.equal(next.masks[0].boundary, undefined);
  assert.equal(next.masks[0].protection, undefined);
});

test("V3-14/2.6 自动组成区组件只存引用与规则，带稳定人物标识", () => {
  const comp = automaticComponent(3, "auto-person-1", "dev", "person", {
    personId: "p-1", rule: "instance-2", ruleVersion: 2,
  });
  assert.equal(comp.geometry.kind, "automatic");
  assert.equal(comp.geometry.object_id, "auto-person-1");
  assert.equal(comp.geometry.person_id, "p-1");
  assert.equal(comp.geometry.selection, "person");
  assert.equal(comp.geometry.rule_version, 2);
  assert.equal(comp.blend, "add");
  assert.equal(comp.enabled, true);
  // 默认值：非人物区 person_id 为空串。
  const face = automaticComponent(4, "auto-face-1", "dev", "face");
  assert.equal(face.geometry.person_id, "");
  assert.equal(face.geometry.rule_version, 1);
});

test("V3-14/2.2 attachAutoMask 把确认的范围对象挂成命名蒙版，只存引用", () => {
  const base = createMask(1, "已有");
  base.components = [lassoComponent(1, [{ x: 1, y: 1 }, { x: 2, y: 2 }, { x: 1, y: 2 }])];
  const seg = { version: 1, masks: [base] };
  const confirmed = { object_id: "auto-object-7", develop_prefix: "dev-abc", content_id: "c" };
  const out = attachAutoMask(seg, confirmed, { name: "点选物体", selection: "object" });
  assert.equal(out.segment.masks.length, 2, "保留已有蒙版再追加");
  assert.equal(seg.masks.length, 1, "不改传入段");
  const mask = out.segment.masks[1];
  assert.equal(mask.name, "点选物体");
  assert.equal(mask.components.length, 1);
  const g = mask.components[0].geometry;
  assert.equal(g.kind, "automatic");
  assert.equal(g.selection, "object");
  assert.equal(g.object_id, "auto-object-7");
  assert.equal(g.develop_prefix, "dev-abc");
  // 不复制轮廓/内容摘要，只存引用。
  const s = JSON.stringify(mask);
  for (const leak of ["content_id", "coverage", "points", "rgba"]) {
    assert.ok(!s.includes(leak), `不应含 ${leak}`);
  }
});

test("V3-14/2.2 attachAutoMask 缺对象 ID 或 selection 返回 null", () => {
  assert.equal(attachAutoMask(null, { object_id: "x" }, {}), null, "缺 selection");
  assert.equal(attachAutoMask(null, {}, { selection: "object" }), null, "缺对象 ID");
  assert.equal(attachAutoMask(null, null, { selection: "object" }), null, "缺确认对象");
});

test("FIX09/4.2 attachAutoMask 把深度区间确认对象挂成命名蒙版", () => {
  const confirmed = { object_id: "auto-depth-1", develop_prefix: "dev-d", content_id: "c" };
  const out = attachAutoMask(null, confirmed, { name: "深度区间", selection: "depth" });
  assert.ok(out, "深度对象应能挂蒙版");
  const mask = out.segment.masks[0];
  assert.equal(mask.name, "深度区间");
  const g = mask.components[0].geometry;
  assert.equal(g.kind, "automatic");
  assert.equal(g.selection, "depth");
  assert.equal(g.object_id, "auto-depth-1");
  assert.equal(g.develop_prefix, "dev-d");
  assert.equal(g.rule_version, 1, "深度对象解释版本非零");
  assert.equal(g.person_id, "", "深度区不属于人物");
});

test("V3-14/2.2 attachAutoMask 人物区带 person_id，ID 分配递增", () => {
  const seg = { version: 1, masks: [createMask(3, "m3")] };
  const out = attachAutoMask(seg, { object_id: "auto-face-1", develop_prefix: "" }, {
    name: "人物 2 · face", selection: "face", personId: "person-2",
  });
  assert.ok(out.maskId > 3, "新 ID 避开已用 ID");
  assert.equal(out.segment.masks[1].components[0].geometry.person_id, "person-2");
});
