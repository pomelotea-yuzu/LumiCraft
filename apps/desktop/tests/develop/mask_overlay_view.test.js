import test from "node:test";
import assert from "node:assert/strict";
import { affineFromPoints, imageDataFromOverlay } from "../../src/develop/mask_overlay_view.js";

test("affine identity / scale / translate from three points", () => {
  const p0 = { x: 0, y: 0 }, p1 = { x: 10, y: 0 }, p2 = { x: 0, y: 10 };
  // 恒等
  let m = affineFromPoints(p0, p1, p2, p0, p1, p2);
  assert.deepEqual(m, { a: 1, b: 0, c: 0, d: 1, e: 0, f: 0 });
  // 缩放 2 + 平移 (5,7)
  m = affineFromPoints(p0, p1, p2, { x: 5, y: 7 }, { x: 25, y: 7 }, { x: 5, y: 27 });
  assert.deepEqual(m, { a: 2, b: 0, c: 0, d: 2, e: 5, f: 7 });
  // 应用：x'=2x+5, y'=2y+7
  const x = 3, y = 4;
  assert.equal(m.a * x + m.c * y + m.e, 11);
  assert.equal(m.b * x + m.d * y + m.f, 15);
});

test("affine rejects degenerate source triangle", () => {
  const r = affineFromPoints(
    { x: 0, y: 0 }, { x: 5, y: 5 }, { x: 10, y: 10 },
    { x: 0, y: 0 }, { x: 1, y: 0 }, { x: 0, y: 1 },
  );
  assert.equal(r, null);
});

test("imageDataFromOverlay validates length", () => {
  // 无 document/ImageData 的 node 环境：只走长度校验分支。
  assert.equal(imageDataFromOverlay({}, { rgba: [], width: 0, height: 0 }), null);
  assert.equal(imageDataFromOverlay({}, { rgba: [0, 0, 0, 255], width: 2, height: 2 }), null);
});
