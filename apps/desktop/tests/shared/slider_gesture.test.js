// 滑块输入收尾：连发一段、合成 change 不二次确认、辅助功能独立、失焦取消优先。
import assert from "node:assert/strict";
import { test } from "node:test";
import { createSliderGesture } from "../../src/shared/slider_gesture.js";

test("键盘连发到抬键是一段，合成 change 不二次确认", () => {
  const g = createSliderGesture();
  assert.equal(g.keyPressed(), true);
  for (let i = 0; i < 5; i++) assert.equal(g.keyPressed(), true, "自动重复不重开手势");
  assert.equal(g.changed(), null, "连发中的合成 change 不收尾");
  assert.equal(g.active, true);
  assert.equal(g.keyReleased(), "finish");
  assert.equal(g.changed(), null, "抬键后的 change 不再确认");
  assert.equal(g.active, false);
});

test("指针拖动只在 pointerup 收尾，合成 change 忽略", () => {
  const g = createSliderGesture();
  assert.equal(g.pointerDown(), true);
  assert.equal(g.keyPressed(), false, "指针在途时键盘不接管");
  assert.equal(g.changed(), null);
  assert.equal(g.pointerUp(), "finish");
  assert.equal(g.changed(), null);
  assert.equal(g.active, false);
});

test("辅助功能单次 change 独立收尾", () => {
  const g = createSliderGesture();
  assert.equal(g.changed(), "finish");
  assert.equal(g.active, false);
  assert.equal(g.changed(), "finish", "下一次单步是新的一段");
});

test("同窗口失焦只允许键盘收尾，指针失焦不收尾", () => {
  const k = createSliderGesture();
  k.keyPressed();
  assert.equal(k.elementBlur(), "finish");
  assert.equal(k.active, false);

  const p = createSliderGesture();
  p.pointerDown();
  assert.equal(p.elementBlur(), null, "指针手势不因控件失焦提交");
  assert.equal(p.active, true);
});

test("窗口失焦取消优先，pointercancel 作废在途手势", () => {
  for (const source of ["pointer", "key"]) {
    const g = createSliderGesture();
    if (source === "pointer") g.pointerDown(); else g.keyPressed();
    assert.equal(g.windowBlur(), "cancel");
    assert.equal(g.active, false);
    assert.equal(g.keyReleased(), null, "取消后抬键不复活");
    assert.equal(g.pointerUp(), null);
  }
  const p = createSliderGesture();
  p.pointerDown();
  assert.equal(p.pointerCancel(), "cancel");
  assert.equal(p.active, false);
});
