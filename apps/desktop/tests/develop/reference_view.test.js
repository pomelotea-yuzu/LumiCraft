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
    if (name === "prod_reference_prepare") return { preparedId: 41, fileName: "ref.jpg", width: 100, height: 50, interpretationNote: "" };
    if (name === "prod_reference_accept") return { sessionId: 42, fileName: "ref.jpg", width: 100, height: 50, interpretationNote: "" };
    if (name === "prod_reference_frame") return [0x89, 0x50, 0x4e, 0x47];
    if (name === "prod_reference_sample") return { r: 10, g: 20, b: 30, space: "sRGB", converted: false };
    return null;
  };
  globalThis.Blob = class { constructor() {} };
  globalThis.URL = { createObjectURL: () => "blob:x", revokeObjectURL() {} };
  // 呈现帧尺寸 60×30，与源尺寸 100×50 不同：取色必须绑定实际呈现帧。
  globalThis.Image = class { set src(v) { this.width = 60; this.height = 30; queueMicrotask(() => this.onload?.()); } };
  const view = createReferenceView({
    document: doc, invoke, status() {}, fail(error) { throw new Error(error); },
    onColorSample: (s) => samples.push(s),
  });
  view.bind();
  await view.openPath("/tmp/ref.jpg");
  assert.equal(view.sessionId, 42);
  assert.equal(ids["reference-pane"].hidden, false);
  assert.ok(calls.some((c) => c.name === "prod_reference_frame"));

  assert.deepEqual(view.frameSize, { width: 60, height: 30 }, "取色坐标绑定实际呈现帧");
  // 取色：点击画布中部（rect 200x100 → 呈现帧 60x30 → x=30,y=15）
  ids["reference-canvas"].fire("click", { clientX: 110, clientY: 55 });
  await new Promise((r) => setImmediate(r));
  assert.equal(samples.length, 1);
  assert.equal(samples[0].b, 30);
  const sampleReq = calls.find((c) => c.name === "prod_reference_sample").req.req;
  assert.deepEqual([sampleReq.x, sampleReq.y], [33, 16], "点击换算到实际呈现帧 60x30");

  assert.ok(calls.some((c) => c.name === "prod_reference_prepare"));
  assert.ok(calls.some((c) => c.name === "prod_reference_accept"));
  assert.equal(view.pendingId, 0, "接纳后临时租约已清空");

  await view.close();
  assert.equal(view.sessionId, 0);
  assert.equal(ids["reference-pane"].hidden, true);
});

test("坏图替换与取消保留旧参考，临时租约释放", async () => {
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
  const errors = [];
  let nextId = 100;
  const invoke = async (name, req) => {
    calls.push({ name, req });
    if (name === "prod_reference_prepare") {
      if (req.req.path.includes("bad")) throw new Error("decode failed");
      nextId += 1;
      return { preparedId: nextId, fileName: req.req.path, width: 80, height: 40 };
    }
    if (name === "prod_reference_frame") return [0x89, 0x50, 0x4e, 0x47];
    if (name === "prod_reference_accept") return { sessionId: nextId, fileName: req.req.path, width: 80, height: 40 };
    return null;
  };
  globalThis.Blob = class { constructor() {} };
  globalThis.URL = { createObjectURL: () => "blob:x", revokeObjectURL() {} };
  globalThis.Image = class { set src(v) { this.width = 80; this.height = 40; queueMicrotask(() => this.onload?.()); } };
  const view = createReferenceView({
    document: doc, invoke, status() {}, fail(e) { errors.push(e); },
  });
  await view.openPath("/tmp/good.png");
  const good = view.sessionId;
  assert.ok(good > 0);
  await view.openPath("/tmp/bad.png");
  assert.equal(view.sessionId, good, "坏图替换后旧参考仍在");
  assert.equal(ids["reference-pane"].hidden, false);
  assert.equal(errors.length, 1);
  assert.equal(view.pendingId, 0);
});

test("快速替换按代次接纳，只有最新请求成为当前参考", async () => {
  const ids = {
    "reference-pane": el(), "reference-open": el(), "reference-close": el(),
    "reference-canvas": el(), "reference-name": el(), "reference-note": el(),
    "reference-status": el(), "reference-drop": el(),
  };
  const doc = { getElementById: (id) => ids[id] ?? null };
  const calls = [];
  const invoke = async (name, req) => {
    calls.push({ name, req });
    if (name === "prod_reference_prepare") {
      const id = req.req.path.endsWith("a.png") ? 10 : 20;
      await new Promise((r) => setTimeout(r, id === 10 ? 20 : 5));
      return { preparedId: id, fileName: req.req.path, width: 80, height: 40 };
    }
    if (name === "prod_reference_frame") return [0x89, 0x50, 0x4e, 0x47];
    if (name === "prod_reference_accept") return { sessionId: req.req.preparedId + 100, fileName: req.req.path, width: 80, height: 40 };
    return null;
  };
  globalThis.Blob = class { constructor() {} };
  globalThis.URL = { createObjectURL: () => "blob:x", revokeObjectURL() {} };
  globalThis.Image = class { set src(v) { this.width = 80; this.height = 40; queueMicrotask(() => this.onload?.()); } };
  const view = createReferenceView({ document: doc, invoke, status() {}, fail() {} });
  await Promise.all([view.openPath("/tmp/a.png"), view.openPath("/tmp/b.png")]);
  assert.equal(view.sessionId, 120, "只接纳最新的参考");
  assert.ok(calls.some((c) => c.name === "prod_reference_discard" && c.req.req.preparedId === 10));
});

test("反序取色回执只保留最新色样", async () => {
  const ids = {
    "reference-pane": el(), "reference-open": el(), "reference-close": el(),
    "reference-canvas": el(), "reference-name": el(), "reference-note": el(),
    "reference-status": el(), "reference-drop": el(),
  };
  const doc = { getElementById: (id) => ids[id] ?? null };
  const samples = [];
  const invoke = async (name, req) => {
    if (name === "prod_reference_prepare") return { preparedId: 1, fileName: "x.png", width: 100, height: 50 };
    if (name === "prod_reference_frame") return [0x89, 0x50, 0x4e, 0x47];
    if (name === "prod_reference_accept") return { sessionId: 2, fileName: "x.png", width: 100, height: 50 };
    if (name === "prod_reference_sample") {
      if (req.req.x < 30) {
        await new Promise((r) => setTimeout(r, 25));
        return { r: 10, g: 10, b: 10, space: "sRGB", converted: false };
      }
      return { r: 99, g: 88, b: 77, space: "sRGB", converted: false };
    }
    return null;
  };
  globalThis.Blob = class { constructor() {} };
  globalThis.URL = { createObjectURL: () => "blob:x", revokeObjectURL() {} };
  globalThis.Image = class { set src(v) { this.width = 60; this.height = 30; queueMicrotask(() => this.onload?.()); } };
  const view = createReferenceView({
    document: doc, invoke, status() {}, fail() {}, onColorSample: (s) => samples.push(s),
  });
  view.bind();
  await view.openPath("/tmp/x.png");
  ids["reference-canvas"].fire("click", { clientX: 30, clientY: 50 }); // x=9 旧请求
  ids["reference-canvas"].fire("click", { clientX: 170, clientY: 50 }); // x=51 新请求
  await new Promise((r) => setTimeout(r, 60));
  assert.equal(samples.length, 1, "旧回执不得覆盖最新色样");
  assert.equal(samples[0].r, 99);
});
