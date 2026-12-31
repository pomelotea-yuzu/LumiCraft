import test from "node:test";
import assert from "node:assert/strict";
import {
  clearHandoff,
  createHandoffState,
  createListenerRegistry,
  handoffForSet,
  hasHandoff,
  layoutKeyAction,
  setHandoff,
  takeHandoff,
  viewStatePayload,
} from "../../src/layout/layout_scope.js";

test("⌘Z 只在排版激活且无对话框时接走", () => {
  const ev = { metaKey: true, key: "z" };
  assert.equal(layoutKeyAction(false, false, ev), "none", "未激活交还壳层");
  assert.equal(layoutKeyAction(true, true, ev), "none", "对话框打开不接走");
  assert.equal(layoutKeyAction(true, false, { key: "z" }), "none", "无修饰键不接走");
  assert.equal(layoutKeyAction(true, false, { metaKey: true, key: "a" }), "none", "非 z 不接走");
  assert.equal(layoutKeyAction(true, false, ev), "layout-undo");
  assert.equal(layoutKeyAction(true, false, { metaKey: true, shiftKey: true, key: "z" }), "layout-redo");
  assert.equal(layoutKeyAction(true, false, { ctrlKey: true, key: "Z" }), "layout-undo", "Ctrl+Z 同语义");
});

test("交接登记：旧交接按取消归还，取走后不再持有", () => {
  const state = createHandoffState();
  const cancelled = [];
  setHandoff(state, { setId: "set-1", displayName: "春游", onCancel: () => cancelled.push("old") });
  assert.ok(hasHandoff(state));
  assert.ok(handoffForSet(state, "set-1"));
  assert.ok(!handoffForSet(state, "set-2"));
  setHandoff(state, { setId: "set-2", displayName: "秋游" });
  assert.deepEqual(cancelled, ["old"], "登记新交接前旧交接按取消归还");
  const taken = takeHandoff(state);
  assert.equal(taken.setId, "set-2");
  assert.ok(!hasHandoff(state), "取走后清空");
});

test("关闭工作区丢弃交接并触发取消归还", () => {
  const state = createHandoffState();
  const cancelled = [];
  setHandoff(state, { setId: "s", displayName: "", onCancel: () => cancelled.push("x") });
  clearHandoff(state);
  assert.deepEqual(cancelled, ["x"]);
  clearHandoff(state);
  assert.deepEqual(cancelled, ["x"], "空交接不再重复归还");
});

test("监听登记：dispose 移除全部监听并停止再登记", () => {
  const target = new EventTarget();
  let hits = 0;
  const handler = () => { hits += 1; };
  const registry = createListenerRegistry();
  registry.add(target, "ping", handler);
  registry.add(null, "noop", handler, undefined);
  assert.equal(registry.size, 1, "null 目标不登记");
  target.dispatchEvent(new Event("ping"));
  assert.equal(hits, 1);
  registry.dispose();
  target.dispatchEvent(new Event("ping"));
  assert.equal(hits, 1, "dispose 后监听已移除");
  registry.add(target, "ping", handler);
  assert.equal(registry.size, 0, "dispose 后不再登记");
});

test("监听登记：remove 只移除指定目标与类型", () => {
  const a = new EventTarget();
  const b = new EventTarget();
  const registry = createListenerRegistry();
  let hits = 0;
  const handler = () => { hits += 1; };
  registry.add(a, "go", handler);
  registry.add(b, "go", handler);
  registry.remove(a, "go");
  a.dispatchEvent(new Event("go"));
  b.dispatchEvent(new Event("go"));
  assert.equal(hits, 1, "仅 b 保留");
});

test("视图状态载荷复制选择序列", () => {
  const payload = viewStatePayload([3, 1], 1.5, 10, -4);
  assert.deepEqual(payload, { selection: [3, 1], zoom: 1.5, panX: 10, panY: -4 });
  payload.selection.push(9);
  assert.deepEqual(viewStatePayload([3, 1], 1.5, 10, -4).selection, [3, 1], "复制不影响原序");
});
