// V3-11 · 手动蒙版右栏面板控制器的确定性测试。
import test from "node:test";
import assert from "node:assert/strict";
import {
  createManualMaskPanel,
  createPanelState,
  normalizeOverlay,
  locateTarget,
  OVERLAY_LABELS,
} from "../../src/develop/manual_mask_panel.js";

function storage() {
  const data = new Map();
  return {
    getItem: (k) => data.get(k) ?? null,
    setItem: (k, v) => data.set(k, v),
  };
}

function harness(initial = { version: 1, masks: [] }) {
  let doc = { manual_masks: structuredClone(initial) };
  let applied = 0;
  let previewed = 0;
  const panel = createManualMaskPanel({
    document: () => doc,
    segmentFromDocument: (d) => d?.manual_masks ?? null,
    setSegment: async (seg) => {
      applied += 1;
      doc = { manual_masks: structuredClone(seg) };
      return true;
    },
    requestPreview: () => { previewed += 1; },
    storage: storage(),
  });
  return {
    panel,
    stats: () => ({ applied, previewed, doc }),
  };
}

test("normalizeOverlay falls back to color", () => {
  assert.equal(normalizeOverlay("grayscale"), "grayscale");
  assert.equal(normalizeOverlay("hidden"), "hidden");
  assert.equal(normalizeOverlay("nonsense"), "color");
  assert.equal(OVERLAY_LABELS.grayscale, "黑白蒙版");
});

test("locateTarget resolves selection and missing", () => {
  const masks = [{ id: 3, name: "天空" }];
  assert.equal(locateTarget(null, masks), "new-mask");
  assert.equal(locateTarget(3, masks), "mask:3");
  assert.equal(locateTarget(99, masks), "new-mask");
});

test("createPanelState is a neutral snapshot", () => {
  const s = createPanelState();
  assert.equal(s.selectedMaskId, null);
  assert.equal(s.overlay, "color");
  assert.equal(s.localTool, "linear");
});

test("new mask selects and renders through view model", async () => {
  const h = harness();
  const id = await h.panel.newMask("天空");
  assert.equal(id, 1);
  assert.equal(h.panel.state.selectedMaskId, 1);
  const vm = h.panel.viewModel();
  assert.equal(vm.masks.length, 1);
  assert.equal(vm.masks[0].name, "天空");
  assert.equal(vm.masks[0].enabled, true);
  assert.equal(vm.locate, "mask:1");
  assert.equal(h.stats().previewed, 1);
});

test("toggle/invert/rename/duplicate/delete update the segment", async () => {
  const h = harness();
  await h.panel.newMask("天空");
  await h.panel.toggleMask(1);
  assert.equal(h.panel.masks()[0].enabled, false);
  await h.panel.invertMask(1);
  assert.equal(h.panel.masks()[0].inverted, true);
  await h.panel.renameMask(1, "背景");
  assert.equal(h.panel.masks()[0].name, "背景");
  await h.panel.duplicate(1);
  assert.equal(h.panel.masks().length, 2);
  // 删非选中项：先选中副本（ID 2），再删 1，选中保持 2。
  h.panel.selectMask(2);
  await h.panel.deleteMask(1);
  assert.equal(h.panel.masks().length, 1);
  assert.equal(h.panel.state.selectedMaskId, 2, "删非选中项不清空选中");
  await h.panel.deleteMask(2);
  assert.equal(h.panel.state.selectedMaskId, null, "删选中项清空选中");
});

test("component operations and overlay are panel state", async () => {
  const h = harness({
    version: 1,
    masks: [{
      id: 1, name: "天空", enabled: true, inverted: false,
      edge: { inset: 0, smooth: 0, feather: 0 }, refine: [], params: {},
      components: [
        { id: 1, enabled: true, blend: "add", inverted: false, geometry: { kind: "linear" } },
        { id: 2, enabled: true, blend: "subtract", inverted: false, geometry: { kind: "lasso", points: [[0,0],[1,0],[1,1]] } },
      ],
    }],
  });
  h.panel.selectMask(1);
  h.panel.setOverlay("grayscale");
  h.panel.setTool("brush");
  const vm = h.panel.viewModel();
  assert.equal(vm.overlay, "grayscale");
  assert.equal(vm.overlayLabel, "黑白蒙版");
  assert.equal(vm.tool, "brush");
  assert.equal(vm.masks[0].components[0].kind, "线性渐变");
  assert.equal(vm.masks[0].components[1].blend, "减去");
  await h.panel.toggleComponent(1, 2);
  assert.equal(h.panel.masks()[0].components[1].enabled, false);
  await h.panel.deleteComponent(1, 1);
  assert.equal(h.panel.masks()[0].components.length, 1);
});

test("range candidate request/confirm attaches object id to selected component", async () => {
  let doc = {
    manual_masks: {
      version: 1,
      masks: [{
        id: 1, name: "天空", enabled: true, inverted: false,
        edge: { inset: 0, smooth: 0, feather: 0 }, refine: [], params: {},
        components: [{ id: 1, enabled: true, blend: "add", inverted: false, geometry: { kind: "color_range", object_id: "", develop_prefix: "" } }],
      }],
    },
  };
  const panel = createManualMaskPanel({
    document: () => doc,
    segmentFromDocument: (d) => d?.manual_masks ?? null,
    setSegment: async (seg) => { doc = { manual_masks: structuredClone(seg) }; return true; },
    requestPreview: () => {},
    storage: storage(),
    readContext: () => ({ activationId: 7 }),
    invoke: async (name) => {
      if (name === "prod_request_range_candidate") {
        return { kind: "color", content_id: "c1", develop_prefix: "dev", width: 16, height: 16, rect: { x0: 0, y0: 0, x1: 16, y1: 16 }, near_gray_sample: false };
      }
      if (name === "prod_confirm_range_candidate") {
        return { object_id: "range-1", develop_prefix: "dev", content_id: "c1" };
      }
      return null;
    },
  });
  const cand = await panel.requestRange({ kind: "color", sample_rgb: [0.1, 0.2, 0.9], hue_width: 30, softness: 10, chroma_gate: true });
  assert.equal(cand.content_id, "c1");
  assert.equal(panel.candidate().content_id, "c1");
  const id = await panel.confirmRange(1);
  assert.equal(id, "range-1");
  const geometry = doc.manual_masks.masks[0].components[0].geometry;
  assert.equal(geometry.object_id, "range-1");
  assert.equal(geometry.develop_prefix, "dev");
  assert.equal(panel.candidate(), null, "确认后清空候选");
});

test("confirm range creates a component when none exists", async () => {
  let doc = {
    manual_masks: {
      version: 1,
      masks: [{
        id: 1, name: "天空", enabled: true, inverted: false,
        edge: { inset: 0, smooth: 0, feather: 0 }, refine: [], params: {}, components: [],
      }],
    },
  };
  const panel = createManualMaskPanel({
    document: () => doc,
    segmentFromDocument: (d) => d?.manual_masks ?? null,
    setSegment: async (seg) => { doc = { manual_masks: structuredClone(seg) }; return true; },
    storage: storage(),
    invoke: async (name) => {
      if (name === "prod_request_range_candidate") return { kind: "luminance", develop_prefix: "dev", content_id: "c3" };
      if (name === "prod_confirm_range_candidate") return { object_id: "range-2", develop_prefix: "dev", content_id: "c3" };
      return null;
    },
  });
  await panel.requestRange({ kind: "luminance", low: 0, high: 1, soft_low: 0.1, soft_high: 0.1 });
  const id = await panel.confirmRange(1);
  assert.equal(id, "range-2");
  const components = doc.manual_masks.masks[0].components;
  assert.equal(components.length, 1, "缺组件时应新建");
  assert.equal(components[0].geometry.kind, "luminance_range");
  assert.equal(components[0].geometry.object_id, "range-2");
});

test("cancel range clears candidate without writing", async () => {
  const h = harness();
  const panel = createManualMaskPanel({
    document: () => h.stats().doc,
    segmentFromDocument: (d) => d?.manual_masks ?? null,
    setSegment: async () => true,
    storage: storage(),
    invoke: async () => ({ kind: "luminance", content_id: "c2", develop_prefix: "dev" }),
  });
  await panel.requestRange({ kind: "luminance", low: 0, high: 1, soft_low: 0.1, soft_high: 0.1 });
  assert.ok(panel.candidate());
  panel.cancelRange();
  assert.equal(panel.candidate(), null);
  assert.equal(h.stats().applied, 0, "取消候选不写段");
});

test("component blend/invert and brush size nudge", async () => {
  const h = harness({
    version: 1,
    masks: [{
      id: 1, name: "天空", enabled: true, inverted: false,
      edge: { inset: 0, smooth: 0, feather: 0 }, refine: [], params: {},
      components: [{ id: 1, enabled: true, blend: "add", inverted: false, geometry: { kind: "linear" } }],
    }],
  });
  await h.panel.setComponentBlend(1, 1, "subtract");
  assert.equal(h.panel.masks()[0].components[0].blend, "subtract");
  await h.panel.invertComponent(1, 1);
  assert.equal(h.panel.masks()[0].components[0].inverted, true);
  const before = h.panel.state.brush.radius;
  assert.equal(h.panel.nudgeBrushSize(2), before + 2);
  assert.equal(h.panel.nudgeBrushSize(-999), 1, "笔刷半径下限为 1");
});

test("brush presets persist through storage", () => {
  const store = storage();
  const h = harness();
  const panel = createManualMaskPanel({
    document: () => ({ manual_masks: { version: 1, masks: [] } }),
    segmentFromDocument: (d) => d?.manual_masks,
    setSegment: async () => true,
    storage: store,
  });
  panel.setBrush({ radius: 24, pressureSize: true });
  panel.savePreset("细节");
  assert.equal(panel.presets().length, 1);
  assert.equal(panel.presets()[0].radius, 24);
  // 新控制器从同一存储读回。
  const panel2 = createManualMaskPanel({
    document: () => ({}),
    segmentFromDocument: () => null,
    setSegment: async () => true,
    storage: store,
  });
  assert.equal(panel2.presets().length, 1);
  panel2.loadPreset("细节");
  assert.equal(panel2.state.brush.radius, 24);
  assert.equal(panel2.state.brush.pressureSize, true);
  panel2.deletePreset("细节");
  assert.equal(panel2.presets().length, 0);
});
