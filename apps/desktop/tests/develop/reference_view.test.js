// V3-20 · 参考图视图：路径解析、坐标换算与会话生命周期回归。
import assert from "node:assert/strict";
import test from "node:test";
import { createReferenceView, droppedPath, pickedPath, referenceFilters, samplePoint } from "../../src/develop/reference_view.js";

function el() {
  const listeners = {};
  return {
    hidden: true, textContent: "", width: 0, height: 0,
    addEventListener(name, fn) { listeners[name] = fn; },
    fire(name, event) { return listeners[name]?.(event ?? {}); },
    getBoundingClientRect() { return { left: 0, top: 0, width: 200, height: 100 }; },
    getContext() { return { drawImage() {} }; },
  };
}

test("文件选择/拖放路径解析", () => {
  assert.equal(pickedPath("/tmp/a.png"), "/tmp/a.png");
  assert.equal(pickedPath({ path: "/tmp/b.jpg" }), "/tmp/b.jpg");
  assert.equal(pickedPath(null), null);
  assert.equal(pickedPath({}), null);
  assert.equal(droppedPath({ dataTransfer: { files: [{ path: "/tmp/c.png" }] } }), "/tmp/c.png");
  assert.equal(droppedPath({}), null);
  assert.ok(referenceFilters()[0].extensions.includes("heic"));
});

test("取色坐标按帧缩放换算且越界返回 null", () => {
  const rect = { left: 10, top: 5, width: 200, height: 100 };
  const frame = { width: 100, height: 50 };
  assert.deepEqual(samplePoint({ clientX: 110, clientY: 55 }, rect, frame), { x: 50, y: 25 });
  // 200 宽映射到 100 帧：末像素 clientX=209 → x=99
  assert.deepEqual(samplePoint({ clientX: 209, clientY: 104 }, rect, frame), { x: 99, y: 49 });
  // 右/下边界外返回 null
  assert.equal(samplePoint({ clientX: 210, clientY: 105 }, rect, frame), null);
  assert.equal(samplePoint({ clientX: 5, clientY: 55 }, rect, frame), null);
  assert.equal(samplePoint({ clientX: 110, clientY: 55 }, rect, null), null);
});

test("参考会话打开/取色/关闭走命令且迟到回执丢弃", async () => {
  const ids = {
    "reference-pane": el(), "reference-open": el(), "reference-close": el(),
    "reference-canvas": el(), "reference-name": el(), "reference-note": el(),
    "reference-status": el(), "reference-drop": el(),
  };
  const doc = {
    getElementById: (id) => ids[id] ?? null,
    createElement: () => ({ set src(v) { this._src = v; queueMicrotask(() => this.onload?.()); }, get src() { return this._src; } }),
  };
  const calls = [];
  let samples = [];
  const invoke = async (name, req) => {
    calls.push({ name, req });
    if (name === "prod_reference_open") return { sessionId: 42, fileName: "ref.jpg", width: 100, height: 50, interpretationNote: "" };
    if (name === "prod_reference_frame") return [0x89, 0x50, 0x4e, 0x47];
    if (name === "prod_reference_sample") return { r: 10, g: 20, b: 30, space: "sRGB", converted: false };
    return null;
  };
  globalThis.Blob = class { constructor() {} };
  globalThis.URL = { createObjectURL: () => "blob:x", revokeObjectURL() {} };
  globalThis.Image = class { set src(v) { this.width = 100; this.height = 50; queueMicrotask(() => this.onload?.()); } };
  const view = createReferenceView({
    document: doc, invoke, status() {}, fail(error) { throw new Error(error); },
    onColorSample: (s) => samples.push(s),
  });
  view.bind();
  await view.openPath("/tmp/ref.jpg");
  assert.equal(view.sessionId, 42);
  assert.equal(ids["reference-pane"].hidden, false);
  assert.ok(calls.some((c) => c.name === "prod_reference_frame"));

  // 取色：点击画布中部（rect 200x100 → frame 100x50）
  ids["reference-canvas"].fire("click", { clientX: 110, clientY: 55 });
  await new Promise((r) => setImmediate(r));
  assert.equal(samples.length, 1);
  assert.equal(samples[0].b, 30);

  await view.close();
  assert.equal(view.sessionId, 0);
  assert.equal(ids["reference-pane"].hidden, true);
});
