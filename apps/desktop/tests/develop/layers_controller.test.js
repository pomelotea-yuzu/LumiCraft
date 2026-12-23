// C19 · 图层右栏控制器的确定性测试：一次动作一次补丁、层序/显隐/透明度/变换、
// 纯色不接受变换、模板试用确认/取消、素材诊断与在途回执过期。

import test from "node:test";
import assert from "node:assert/strict";
import {
  createLayersController,
  validateStack,
  normalizeLayer,
  isSolid,
  contentKind,
  stackFromWire,
  stackToWire,
  MAX_LAYERS,
} from "../../src/develop/layers_controller.js";

function photo() {
  return {
    id: 1,
    content: { kind: "photo", subject_cutout: false },
    visible: true,
    opacity: 100,
    transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100 },
    background: false,
  };
}
function solid(bg = true) {
  return {
    id: 2,
    content: { kind: "solid", color: [0.1, 0.2, 0.3] },
    visible: true,
    opacity: 100,
    transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100 },
    background: bg,
  };
}
function image(id = 3, bg = false) {
  return {
    id,
    content: { kind: "image", reference: { content_id: `c${id}` } },
    visible: true,
    opacity: 100,
    transform: { center_x_permille: 500, center_y_permille: 500, scale_percent: 100 },
    background: bg,
  };
}

function harness(stack) {
  let current = { version: 1, enabled: true, template: "", layers: stack };
  const applied = [];
  const messages = [];
  const calls = [];
  const invokeCalls = [];
  const ctrl = createLayersController({
    invoke: async (name, args) => {
      invokeCalls.push([name, args]);
      if (name === "prod_composition_template") {
        return { template: "photo-card.v1", subject_cutout: true, layers: [solid(), photo(), image(3)] };
      }
      if (name === "prod_composition_apply_template") return { revision: 5, content_identity: "x" };
      if (name === "prod_composition_status") {
        return [{ layer_id: 3, is_photo: false, background: false, reason: "composition.content_mismatch" }];
      }
      if (name === "prod_composition_relink") return { ok: true };
      return {};
    },
    currentStack: () => current,
    applyStack: async (next) => { applied.push(next); current = { ...current, layers: next.layers, enabled: next.enabled }; return true; },
    status: (m) => messages.push(m),
  });
  return { ctrl, applied, messages, invokeCalls, get current() { return current; } };
}

test("validateStack enforces slots and ranges", () => {
  const stack = (layers) => ({ layers });
  assert.equal(validateStack(stack([solid(), photo()])), null);
  assert.equal(validateStack(stack([solid()])), "composition.photo_layer");
  const secondBg = solid(true); secondBg.id = 5;
  assert.equal(validateStack(stack([solid(), photo(), secondBg])), "composition.background_count");
  const p2 = photo(); p2.id = 4;
  assert.equal(validateStack(stack([solid(), photo(), p2])), "composition.photo_layer");
  assert.equal(validateStack(stack([solid(), photo(), { ...photo(), id: 1 }])), "composition.layer_id");
  const bad = [solid(), photo()];
  bad[1].opacity = 101;
  assert.equal(validateStack(stack(bad)), "composition.opacity");
  const tooMany = [solid(true), photo(), ...Array.from({ length: MAX_LAYERS - 1 }, (_, i) => image(i + 3))];
  assert.equal(validateStack(stack(tooMany)), "composition.layer_count");
});

test("solid ignores transform", () => {
  const s = solid();
  s.transform = { center_x_permille: 900, center_y_permille: 900, scale_percent: 400 };
  assert.equal(isSolid(s), true);
  const n = normalizeLayer(s);
  assert.deepEqual(n.transform, { center_x_permille: 500, center_y_permille: 500, scale_percent: 100 });
});

test("reorder produces one undoable patch with changed order", async () => {
  const h = harness([solid(), image(3), photo()]);
  await h.ctrl.reorder(3, 2);
  assert.equal(h.applied.length, 1);
  assert.deepEqual(h.applied[0].layers.map((l) => l.id), [3, 2, 1]);
});

test("visibility and opacity each produce a single patch", async () => {
  const h = harness([solid(), image(3), photo()]);
  await h.ctrl.setVisible(3, false);
  await h.ctrl.setOpacity(3, 55);
  assert.equal(h.applied.length, 2);
  assert.equal(h.applied[0].layers.find((l) => l.id === 3).visible, false);
  assert.equal(h.applied[1].layers.find((l) => l.id === 3).opacity, 55);
  assert.equal(h.applied[0].layers.find((l) => l.id === 2).background, true, "其他层不变");
});

test("transform rounds and rejects solid", async () => {
  const h = harness([solid(), image(3), photo()]);
  await h.ctrl.setTransform(3, { center_x_permille: 612.4, center_y_permille: 500.6, scale_percent: 80.2 });
  const t = h.applied[0].layers.find((l) => l.id === 3).transform;
  assert.deepEqual(t, { center_x_permille: 612, center_y_permille: 501, scale_percent: 80 });
  const before = h.applied.length;
  await h.ctrl.setTransform(2, { center_x_permille: 700, center_y_permille: 700, scale_percent: 90 });
  assert.equal(h.applied.length, before, "纯色不接受变换，不写补丁");
});

test("template cancel does not write; confirm writes once", async () => {
  const h = harness([solid(), photo()]);
  const preview = await h.ctrl.previewTemplate(true);
  assert.equal(preview.subject_cutout, true);
  assert.equal(h.applied.length, 0, "试用预览不写栈");
  h.ctrl.cancelTemplate();
  assert.equal(h.applied.length, 0, "取消不写栈");
  assert.match(h.messages.at(-1), /取消/);

  const h2 = harness([solid(), photo()]);
  await h2.ctrl.previewTemplate(true);
  const wire = await h2.ctrl.confirmTemplate();
  assert.equal(wire.revision, 5);
  assert.equal(h2.invokeCalls.filter(([n]) => n === "prod_composition_apply_template").length, 1);
});

test("stale in-flight receipt is dropped after invalidate", async () => {
  let release;
  let current = { version: 1, enabled: true, template: "", layers: [solid(), photo()] };
  const gate = new Promise((res) => { release = res; });
  const ctrl = createLayersController({
    invoke: async () => ({}),
    currentStack: () => current,
    applyStack: async (next) => { await gate; current = { ...current, enabled: next.enabled }; return true; },
    status: () => {},
  });
  const inFlight = ctrl.setEnabled(false);
  ctrl.invalidate(); // 切走方案：gen++，旧回执不得落到新代次
  release();
  const result = await inFlight;
  assert.equal(result, null, "过期回执返回 null");
  assert.equal(ctrl.state.generation, 1);
});

test("diagnose surfaces broken layer message", async () => {
  const h = harness([solid(), image(3), photo()]);
  const wires = await h.ctrl.diagnose();
  assert.equal(wires[0].reason, "composition.content_mismatch");
  assert.match(h.messages.at(-1), /内容已改变/);
});

test("relink rejects same-name different-content via error message", async () => {
  const h = harness([solid(), photo()]);
  const calls = [];
  const ctrl = createLayersController({
    invoke: async (name, args) => { calls.push([name, args]); throw new Error("重绑被拒：内容身份不同"); },
    currentStack: () => h.current,
    applyStack: async () => true,
    status: (m) => h.messages.push(m),
  });
  const result = await ctrl.relink(3, "/tmp/other.png");
  assert.equal(result, null);
  assert.match(h.messages.at(-1), /内容身份不同/);
});

test("enable toggle preserves stack", async () => {
  const h = harness([solid(), photo()]);
  await h.ctrl.setEnabled(false);
  assert.equal(h.current.enabled, false);
  assert.equal(h.current.layers.length, 2, "停用保留栈");
});

// FIX08 · 生产命令 wire：内部 kind 模型 ↔ Rust Serde 外部标记。
test("stackToWire emits externally-tagged LayerContent and stackFromWire round-trips", () => {
  const internal = {
    version: 1,
    enabled: true,
    template: "",
    layers: [
      { id: 1, content: { kind: "photo", subject_cutout: true }, visible: true, opacity: 100, transform: {}, background: false },
      { id: 2, content: { kind: "solid", color: [0.1, 0.2, 0.3] }, visible: true, opacity: 100, transform: {}, background: true },
      { id: 3, content: { kind: "image", reference: { content_id: "c3", width: 4, height: 4 } }, visible: true, opacity: 90, transform: {}, background: false },
    ],
  };
  const wire = stackToWire(internal);
  assert.ok(Object.hasOwn(wire.layers[0].content, "Photo"));
  assert.ok(Object.hasOwn(wire.layers[1].content, "Solid"));
  assert.ok(Object.hasOwn(wire.layers[2].content, "Image"));
  assert.equal(wire.layers[0].content.Photo.subject_cutout, true);
  assert.deepEqual(wire.layers[2].content.Image.asset, { content_id: "c3", width: 4, height: 4 });
  // 外部 Serde 栈归一回内部模型，层值与顺序不变。
  const back = stackFromWire(wire);
  assert.equal(contentKind(back.layers[0]), "photo");
  assert.equal(contentKind(back.layers[1]), "solid");
  assert.equal(contentKind(back.layers[2]), "image");
  assert.equal(back.layers[2].content.reference.content_id, "c3");
  assert.equal(back.layers[2].opacity, 90);
});

test("relink sends captured intent when captureIntent is provided", async () => {
  const calls = [];
  const ctrl = createLayersController({
    invoke: async (name, args) => { calls.push([name, args]); return { ok: true }; },
    currentStack: () => ({ version: 1, enabled: true, layers: [photo()] }),
    applyStack: async () => true,
    status: () => {},
    captureIntent: () => ({ activationId: 7, variantId: "v1", revision: 4, revisionToken: "tok" }),
  });
  await ctrl.relink(2, "moved.png");
  const req = calls.find(([n]) => n === "prod_composition_relink")[1].req;
  assert.equal(req.activation, 7);
  assert.equal(req.variantId, "v1");
  assert.equal(req.expectedRevision, 4);
  assert.equal(req.revisionToken, "tok");
});

test("importAsset posts path to prod_composition_import and returns reference", async () => {
  const calls = [];
  const ref = { content_id: "c", width: 4, height: 4, locator: "composition-assets/x.png" };
  const ctrl = createLayersController({
    invoke: async (name, args) => { calls.push([name, args]); return ref; },
    currentStack: () => null,
    applyStack: async () => true,
    status: () => {},
  });
  const got = await ctrl.importAsset("/outside/photo.png", "photo.png");
  assert.deepEqual(got, ref);
  const req = calls.find(([n]) => n === "prod_composition_import")[1].req;
  assert.equal(req.path, "/outside/photo.png");
  assert.equal(req.name, "photo.png");
});

test("FIX08/R01 template cutout survives wire shape (confirm uses trial choice)", async () => {
  const calls = [];
  const ctrl = createLayersController({
    invoke: async (name, args) => {
      calls.push([name, args]);
      // 真实 prod_composition_template 的 Photo 层字段是 camelCase，根无 subject_cutout；
      // 确认阶段必须从试用入参固定裁切选择，不能回读这个 wire。
      if (name === "prod_composition_template") {
        return { template: "photo-card.v1", layers: [{ Photo: { subjectCutout: true } }] };
      }
      if (name === "prod_composition_apply_template") return { revision: 5 };
      return null;
    },
    currentStack: () => null,
    applyStack: async () => true,
    status: () => {},
  });
  await ctrl.previewTemplate(true);
  await ctrl.confirmTemplate();
  const apply = calls.find(([n]) => n === "prod_composition_apply_template")[1];
  assert.equal(apply.req.subjectCutout, true, "确认应用必须带试用时的主体裁切选择");
});
