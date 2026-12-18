// V3-11 · 手动蒙版右栏面板控制器的确定性测试。
import test from "node:test";
import assert from "node:assert/strict";
import {
  createManualMaskPanel,
  createPanelState,
  normalizeOverlay,
  locateTarget,
  OVERLAY_LABELS,
} from "./manual_mask_panel.js";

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
