// V4-12/7：修图观察点与几何换算（首次居中、适窗/对照返回、会话记忆、临时夹紧、旋转裁剪、绑定与畸变）。
import test from "node:test";
import assert from "node:assert/strict";
import {
  OBSERVATION_MEMORY_LIMIT,
  createObservationMemory,
  observationBinding,
  observationCenter,
  observationReasonText,
  observationSlot,
  reconcileObservation,
  resolveObservation,
  viewFromObservation,
} from "../../src/develop/view_observation.js";

function composition({
  id = "c0",
  source = { width: 4000, height: 3000 },
  quarterTurns = 0,
  crop = null,
} = {}) {
  const base = quarterTurns % 2 === 0
    ? { width: source.width, height: source.height }
    : { width: source.height, height: source.width };
  const grid = { ...base };
  const output = crop
    ? { width: crop.width, height: crop.height }
    : { ...grid };
  return {
    editGeneration: 1,
    observation: "after",
    compositionId: id,
    source,
    base,
    grid,
    output,
    crop,
    framing: { quarterTurns, angleTenths: 0 },
    quad: [[0, 0], [grid.width, 0], [grid.width, grid.height], [0, grid.height]],
    cos: 1,
    sin: 0,
  };
}

const near = (value, expected, eps = 1e-6) => {
  assert.ok(Math.abs(value - expected) <= eps, `${value} 应约等于 ${expected}`);
};

test("首次进入 100% 从裁后成片中心开始", () => {
  const comp = composition({ output: undefined, crop: { x: 0, y: 0, width: 4000, height: 3000 } });
  const out = resolveObservation({ entry: null, composition: comp });
  assert.deepEqual(out.anchor, { x: 2000, y: 1500 });
  assert.equal(out.reason, null);
  assert.equal(out.source, "center");
  assert.deepEqual(observationCenter(comp), { x: 2000, y: 1500 });
});

test("平移后切适窗或临时查看，再回 100% 仍取回该观察点", () => {
  const memory = createObservationMemory();
  const ctx = {
    workspaceId: "ws1", photoId: "p1", sourcePath: "/a/DSC1.NEF",
    sourceSha256: "sha-a", variantId: "v1",
  };
  const key = observationSlot(ctx);
  const comp = composition({ id: "c1" });
  memory.remember({
    key,
    binding: observationBinding(ctx),
    anchor: { x: 3200, y: 2100 },
    compositionId: comp.compositionId,
    composition: comp,
    distortion: false,
  });
  // 适窗只切换观察方式，不写入或消耗记忆；临时对照也不改记忆。
  const afterFit = resolveObservation({
    entry: memory.recall(key), binding: "sha-a", composition: comp, compositionId: "c1",
  });
  assert.deepEqual(afterFit.anchor, { x: 3200, y: 2100 });
  assert.equal(afterFit.reason, null);
  const entry = memory.recall(key);
  assert.deepEqual(entry.anchor, { x: 3200, y: 2100 });
  assert.equal(memory.size, 1);
});

test("会话内按绑定和版本分别记忆，A→B→A 恢复各自观察点且有界淘汰", () => {
  const memory = createObservationMemory(3);
  const comp = composition();
  const slotA1 = observationSlot({ photoId: "A", sourceSha256: "sha-a", variantId: "v1" });
  const slotA2 = observationSlot({ photoId: "A", sourceSha256: "sha-a", variantId: "v2" });
  const slotB = observationSlot({ photoId: "B", sourceSha256: "sha-b", variantId: "v1" });
  assert.notEqual(slotA1, slotA2);
  assert.notEqual(slotA1, slotB);
  for (const [key, anchor] of [
    [slotA1, { x: 600, y: 500 }],
    [slotA2, { x: 2600, y: 1800 }],
    [slotB, { x: 3400, y: 2400 }],
  ]) {
    memory.remember({ key, binding: key.startsWith("A") ? "sha-a" : "sha-b", anchor, compositionId: "c1", composition: comp });
  }
  assert.deepEqual(memory.recall(slotA1).anchor, { x: 600, y: 500 });
  assert.equal(memory.size, 3);
  // 新增条目超过上限后淘汰最久未用：A1 刚被访问，A2 成为最旧条目。
  memory.remember({ key: "C|current", binding: "sha-c", anchor: { x: 1, y: 2 }, compositionId: "c1", composition: comp });
  assert.equal(memory.size, 3);
  assert.equal(memory.recall(slotA2), null, "最久未用的版本槽先被淘汰");
  assert.deepEqual(memory.recall(slotA1).anchor, { x: 600, y: 500 });
  assert.deepEqual(memory.recall(slotB).anchor, { x: 3400, y: 2400 });
  assert.ok(memory.size <= OBSERVATION_MEMORY_LIMIT);
});

test("旋转与裁框后按几何投影保留同一源位置", () => {
  const oldComp = composition({ id: "before" });
  const rotated = composition({ id: "rot90", quarterTurns: 1 });
  const entry = {
    key: "A|v1",
    binding: "sha",
    anchor: { x: 1200, y: 800 },
    compositionId: oldComp.compositionId,
    composition: oldComp,
    distortion: false,
  };
  const mapped = resolveObservation({
    entry, binding: "sha", composition: rotated, compositionId: rotated.compositionId,
  });
  assert.equal(mapped.reason, null);
  assert.equal(mapped.source, "mapped");
  near(mapped.anchor.x, 2200);
  near(mapped.anchor.y, 1200);

  const cropped = composition({
    id: "rot90-crop", quarterTurns: 1,
    crop: { x: 500, y: 300, width: 2000, height: 3000 },
  });
  const cropMapped = resolveObservation({
    entry, binding: "sha", composition: cropped, compositionId: cropped.compositionId,
  });
  assert.equal(cropMapped.reason, null);
  near(cropMapped.anchor.x, 1700);
  near(cropMapped.anchor.y, 900);
});

test("新构图裁掉原观察点时回到中心并给出原因", () => {
  const oldComp = composition({ id: "before" });
  const cut = composition({
    id: "cut", quarterTurns: 1,
    crop: { x: 2300, y: 0, width: 1000, height: 3000 },
  });
  const entry = {
    key: "A|v1", binding: "sha", anchor: { x: 1200, y: 800 },
    compositionId: "before", composition: oldComp, distortion: false,
  };
  const out = resolveObservation({
    entry, binding: "sha", composition: cut, compositionId: "cut",
  });
  assert.deepEqual(out.anchor, { x: 500, y: 1500 });
  assert.equal(out.reason, "cropped_out");
  assert.match(observationReasonText(out.reason), /裁掉/);

  const rec = reconcileObservation({
    anchor: { x: 1200, y: 800 },
    previous: { composition: oldComp, compositionId: "before", distortion: false, binding: "sha" },
    current: { composition: cut, compositionId: "cut", distortion: false, binding: "sha" },
  });
  assert.deepEqual(rec.anchor, { x: 500, y: 1500 });
  assert.equal(rec.changed, true);
  assert.equal(rec.reason, "cropped_out");
});

test("原片绑定变化或畸变映射无法核实时回到中心并说明原因", () => {
  const comp = composition();
  const entry = {
    key: "A|v1", binding: "sha-old", anchor: { x: 800, y: 700 },
    compositionId: comp.compositionId, composition: comp, distortion: false,
  };
  const rebound = resolveObservation({
    entry, binding: "sha-new", composition: comp, compositionId: comp.compositionId,
  });
  assert.deepEqual(rebound.anchor, { x: 2000, y: 1500 });
  assert.equal(rebound.reason, "binding_changed");
  assert.match(observationReasonText(rebound.reason), /绑定/);

  const distortionEntry = { ...entry, binding: "sha", distortion: true };
  const changedGeometry = composition({ id: "next" });
  const verified = resolveObservation({
    entry: distortionEntry, binding: "sha",
    composition: changedGeometry, compositionId: changedGeometry.compositionId,
  });
  assert.deepEqual(verified.anchor, { x: 2000, y: 1500 });
  assert.equal(verified.reason, "distortion_unverified");
  assert.match(observationReasonText(verified.reason), /畸变/);

  // 同一构图下切换畸变校正也改变内容映射，不能沿用旧像素位置。
  const same = reconcileObservation({
    anchor: { x: 800, y: 700 },
    previous: { composition: comp, compositionId: comp.compositionId, distortion: false, binding: "sha" },
    current: { composition: comp, compositionId: comp.compositionId, distortion: true, binding: "sha" },
  });
  assert.equal(same.reason, "distortion_unverified");
  assert.deepEqual(same.anchor, { x: 2000, y: 1500 });
});

test("临时缩窄视口只夹紧实际区域，目标锚点保留并在范围允许时恢复", () => {
  const comp = composition();
  const anchor = { x: 3700, y: 1500 };
  const wide = viewFromObservation({ anchor, composition: comp, canvas: { width: 1200, height: 800 }, zoom: 1 });
  assert.deepEqual(wide.anchor, anchor, "目标锚点不因夹紧被覆盖");
  assert.deepEqual(wide.pan, { x: 2800, y: 1100 });
  assert.deepEqual(wide.actualAnchor, { x: 3400, y: 1500 });
  assert.deepEqual(wide.region, { x: 2800, y: 1100, width: 1200, height: 800 });

  const narrow = viewFromObservation({ anchor, composition: comp, canvas: { width: 400, height: 800 }, zoom: 1 });
  assert.deepEqual(narrow.anchor, anchor);
  assert.deepEqual(narrow.pan, { x: 3500, y: 1100 });
  assert.deepEqual(narrow.actualAnchor, { x: 3700, y: 1500 }, "临时缩窄后画面能落在目标点");
  assert.deepEqual(narrow.region, { x: 3500, y: 1100, width: 400, height: 800 });

  const back = viewFromObservation({ anchor, composition: comp, canvas: { width: 1200, height: 800 }, zoom: 1 });
  assert.deepEqual(back.anchor, anchor);
  assert.deepEqual(back.actualAnchor, { x: 3400, y: 1500 }, "恢复宽视口后仍按同一目标锚点限位");

  const zoomed = viewFromObservation({ anchor, composition: comp, canvas: { width: 1200, height: 800 }, zoom: 2 });
  assert.deepEqual(zoomed.anchor, anchor, "观察倍率切换不覆盖目标锚点");
  assert.deepEqual(zoomed.actualAnchor, { x: 3700, y: 1500 });
  assert.deepEqual(zoomed.region, { x: 3400, y: 1300, width: 600, height: 400 });
});

test("当前几何变化时由 reconcile 保守沿用或回中心，不产生 NaN", () => {
  const comp = composition();
  const same = reconcileObservation({
    anchor: { x: 800, y: 700 },
    previous: { composition: comp, compositionId: comp.compositionId, distortion: false, binding: "sha" },
    current: { composition: comp, compositionId: comp.compositionId, distortion: false, binding: "sha" },
  });
  assert.deepEqual(same.anchor, { x: 800, y: 700 });
  assert.equal(same.changed, false);
  assert.equal(same.reason, null);

  const noGeometry = reconcileObservation({
    anchor: { x: 800, y: 700 },
    previous: { composition: null, compositionId: "old", distortion: false, binding: "sha" },
    current: { composition: composition({ id: "x" }), compositionId: "x", distortion: false, binding: "sha" },
  });
  assert.equal(noGeometry.reason, "unverifiable");
  assert.deepEqual(noGeometry.anchor, { x: 2000, y: 1500 });
});
