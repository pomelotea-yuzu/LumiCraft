// V3-03/3.3：送显帧色彩空间解码门禁（srgb / display-p3 合法，未知拒绝）。
import assert from "node:assert/strict";
import { test } from "node:test";

// Node 无 ImageData：最小替身，只保留 decodeFrame 用到的字段形状。
globalThis.ImageData = class ImageData {
  constructor(data, width, height) {
    this.data = data;
    this.width = width;
    this.height = height;
  }
};
const { decodeFrame } = await import("../../src/shared/frame_delivery.js");

function frame(colorSpace, version = 4, w = 2, h = 2) {
  const meta = {
    version,
    colorSpace,
    width: w,
    height: h,
    seq: 1,
  };
  const metaBytes = new TextEncoder().encode(JSON.stringify(meta));
  const rgba = new Uint8Array(w * h * 4).fill(7);
  const buf = new Uint8Array(4 + metaBytes.length + rgba.length);
  new DataView(buf.buffer).setUint32(0, metaBytes.length, true);
  buf.set(metaBytes, 4);
  buf.set(rgba, 4 + metaBytes.length);
  return buf.buffer; // decodeFrame 收到的是 IPC 的 ArrayBuffer
}

const canvas = { width: 4, height: 4 };

test("sRGB 与 Display P3 帧都被解码，像素长度/值正确", () => {
  for (const space of ["srgb", "display-p3"]) {
    const out = decodeFrame(frame(space), canvas);
    assert.equal(out.meta.colorSpace, space);
    assert.equal(out.imageData.width, 2);
    assert.equal(out.imageData.height, 2);
    assert.equal(out.imageData.data[0], 7);
  }
});

test("未知色彩空间与其它协议错误一样被拒绝", () => {
  assert.throws(() => decodeFrame(frame("adobergb"), canvas), /frame_color_space/);
  assert.throws(() => decodeFrame(frame("srgb", 3), canvas), /frame_version/);
});
test("原生直出模式允许元数据-only 帧，普通模式仍拒绝缺像素", () => {
  const meta = { version: 4, colorSpace: "srgb", width: 2, height: 2, seq: 9 };
  const metaBytes = new TextEncoder().encode(JSON.stringify(meta));
  const buf = new Uint8Array(4 + metaBytes.length);
  new DataView(buf.buffer).setUint32(0, metaBytes.length, true);
  buf.set(metaBytes, 4);
  assert.throws(() => decodeFrame(buf.buffer, canvas), /frame_pixel_length/);
  const out = decodeFrame(buf.buffer, canvas, true);
  assert.equal(out.imageData, null);
  assert.equal(out.meta.seq, 9);
});
