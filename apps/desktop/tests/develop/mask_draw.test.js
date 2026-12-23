import test from "node:test";
import assert from "node:assert/strict";
import {
  componentGeometryFromRegion,
  regionViewFromComponent,
  findComponent,
  applyRegionToSegment,
  maskPatch,
} from "../../src/develop/mask_draw.js";

const seg = () => ({
  version: 1,
  masks: [
    { id: 1, name: "A", enabled: true, components: [], edge: { inset: 0, smooth: 0, feather: 0 }, refine: [], inverted: false, params: {} },
    { id: 2, name: "B", enabled: true, components: [{ id: 1, enabled: true, blend: "add", inverted: false, geometry: { kind: "radial", center: { x: 5, y: 5 }, radius_x: 3, radius_y: 3, feather: 0.5 } }], edge: { inset: 0, smooth: 0, feather: 0 }, refine: [], inverted: false, params: {} },
  ],
});

test("linear/radial/lasso/brush geometry copied into component shape", () => {
  assert.deepEqual(componentGeometryFromRegion({ kind: "linear", start: { x: 0, y: 0 }, end: { x: 9, y: 9 } }),
    { kind: "linear", start: { x: 0, y: 0 }, end: { x: 9, y: 9 } });
  const radial = componentGeometryFromRegion({ kind: "radial", center: { x: 1, y: 2 }, radius_x: 3, radius_y: 4 });
  assert.equal(radial.feather, 0.5);
  assert.equal(componentGeometryFromRegion({ kind: "lasso", points: [{ x: 1, y: 1 }] }).points.length, 1);
  const brush = componentGeometryFromRegion({ kind: "brush", strokes: [{ erase: true, radius: 4, feather: 0.2, paths: [[{ x: 1, y: 1 }]] }] });
  assert.equal(brush.strokes[0].erase, true);
  assert.equal(brush.strokes[0].paths[0][0].x, 1);
  assert.equal(componentGeometryFromRegion({ kind: "magic" }), null);
});

test("region view from component keeps id/enabled/geometry", () => {
  const c = { id: 3, enabled: false, blend: "add", inverted: false, geometry: { kind: "linear", start: { x: 0, y: 0 }, end: { x: 1, y: 1 } } };
  assert.deepEqual(regionViewFromComponent(c), { id: 3, enabled: false, geometry: c.geometry, params: {} });
  assert.equal(regionViewFromComponent(null), null);
});

test("new component appended to target mask, other masks untouched", () => {
  const result = applyRegionToSegment(seg(), 1, { geometry: { kind: "linear", start: { x: 0, y: 0 }, end: { x: 8, y: 8 } } }, 0);
  assert.ok(result);
  assert.equal(result.componentId, 1);
  assert.equal(result.segment.masks[0].components.length, 1);
  assert.equal(result.segment.masks[0].components[0].geometry.kind, "linear");
  assert.equal(result.segment.masks[1].components.length, 1, "其他蒙版不变");
});

test("existing component updated by stable id", () => {
  const s = seg();
  const result = applyRegionToSegment(s, 2, { geometry: { kind: "radial", center: { x: 9, y: 9 }, radius_x: 6, radius_y: 6, feather: 0.3 } }, 1);
  assert.equal(result.componentId, 1);
  assert.equal(result.segment.masks[1].components.length, 1);
  assert.equal(result.segment.masks[1].components[0].geometry.center.x, 9);
  assert.equal(result.segment.masks[1].components[0].geometry.feather, 0.3);
  assert.equal(findComponent(result.segment, 2, 1).geometry.radius_x, 6);
});

test("missing mask / bad geometry -> null, no commit", () => {
  assert.equal(applyRegionToSegment(seg(), 99, { geometry: { kind: "linear" } }, 0), null);
  assert.equal(applyRegionToSegment(seg(), 1, { geometry: { kind: "bogus" } }, 0), null);
});

test("maskPatch serializes segment to wire", () => {
  const s = seg();
  const p = maskPatch(s);
  assert.equal(p.kind, "manualMasks");
  assert.deepEqual(JSON.parse(p.segmentJson), s);
});
