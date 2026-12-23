// C06 T10：颜色混合面板的纯模型回归（文档回读、整数钳制、单轴替换、中性判定）。
import test from "node:test";
import assert from "node:assert/strict";
import {
  AXES,
  BANDS,
  adjustOf,
  adjustWithAxis,
  createColorMixPanel,
  isNeutral,
  neutralAdjust,
} from "../../src/develop/color_mix_panel.js";

test("八色域与三轴的标识固定，色相中心按设计 §D2", () => {
  assert.deepEqual(BANDS.map((band) => band.id), [
    "red", "orange", "yellow", "green", "cyan", "blue", "purple", "magenta",
  ]);
  assert.deepEqual(BANDS.map((band) => band.center), [0, 30, 60, 120, 180, 240, 280, 320]);
  assert.deepEqual(AXES.map((axis) => axis.id), ["hueShift", "saturation", "lightness"]);
});

test("缺省、null 文档回中性；存档三轴能读出（snake 与 camel 都认）", () => {
  assert.deepEqual(adjustOf({}, "blue"), neutralAdjust());
  assert.deepEqual(adjustOf({ color_mix: { blue: null } }, "blue"), neutralAdjust());
  const stored = {
    color_mix: {
      blue: { hue_shift: -12, saturation: 20, lightness: -5 },
    },
  };
  assert.deepEqual(adjustOf(stored, "blue"), {
    hueShift: -12,
    saturation: 20,
    lightness: -5,
  });
  assert.deepEqual(
    adjustOf({ colorMix: { blue: { hueShift: 3, saturation: 4, lightness: 5 } } }, "blue"),
    { hueShift: 3, saturation: 4, lightness: 5 },
  );
});

test("色相 ±30、饱和／明度 ±100；越界夹住，小数取整，坏值回零", () => {
  assert.deepEqual(
    adjustWithAxis({}, "red", "hueShift", 999),
    { hueShift: 30, saturation: 0, lightness: 0 },
  );
  assert.deepEqual(
    adjustWithAxis({}, "red", "hueShift", -30.6),
    { hueShift: -30, saturation: 0, lightness: 0 },
  );
  assert.deepEqual(
    adjustWithAxis({}, "red", "saturation", 130),
    { hueShift: 0, saturation: 100, lightness: 0 },
  );
  assert.deepEqual(
    adjustWithAxis({}, "red", "lightness", -200),
    { hueShift: 0, saturation: 0, lightness: -100 },
  );
  assert.deepEqual(
    adjustWithAxis({}, "red", "saturation", Number.NaN),
    neutralAdjust(),
  );
  assert.equal(adjustWithAxis({}, "red", "hueShift", 12.4).hueShift, 12);
});

test("单轴替换只动目标轴；其它轴与邻色域从同一份文档原样保留", () => {
  const doc = {
    color_mix: {
      blue: { hue_shift: -10, saturation: 40, lightness: -20 },
      cyan: { hue_shift: 5, saturation: 0, lightness: 7 },
    },
  };
  assert.deepEqual(adjustWithAxis(doc, "blue", "saturation", 60), {
    hueShift: -10,
    saturation: 60,
    lightness: -20,
  });
  // 邻色域不受影响：构造补丁时只按当前域回读，写回也只写当前域
  assert.deepEqual(adjustOf(doc, "cyan"), { hueShift: 5, saturation: 0, lightness: 7 });
  // 切到另一个色域必须重新从文档取，不沿用蓝色的控件值
  assert.deepEqual(adjustOf(doc, "red"), neutralAdjust());
});

test("中性判定与整组重置：全零才走 null，单轴归零不误重置其它轴", () => {
  assert.ok(isNeutral(neutralAdjust()));
  assert.ok(isNeutral({ hueShift: 0, saturation: 0, lightness: 0 }));
  assert.equal(isNeutral({ hueShift: 1, saturation: 0, lightness: 0 }), false);
  const doc = {
    color_mix: { blue: { hue_shift: 0, saturation: 40, lightness: 0 } },
  };
  const afterAxisReset = adjustWithAxis(doc, "blue", "saturation", 0);
  assert.deepEqual(afterAxisReset, neutralAdjust(), "唯一非零轴归零后该域等价重置");
  const otherAxisKept = adjustWithAxis(doc, "blue", "hueShift", 5);
  assert.equal(isNeutral(otherAxisKept), false, "改色相不应丢掉饱和度");
});

// 最小 DOM 桩：只验证「控件值／色域页签从文档回读」这条核心路径，不依赖 jsdom。
function fakeDocument() {
  const make = (tag) => ({
    tagName: tag,
    dataset: {},
    style: {},
    children: [],
    listeners: {},
    textContent: "",
    value: "",
    type: "",
    disabled: false,
    title: "",
    appendChild(child) { this.children.push(child); return child; },
    append(...children) { this.children.push(...children); },
    replaceChildren(...children) { this.children = children; },
    addEventListener(type, fn) { this.listeners[type] = fn; },
    setAttribute(key, value) { (this.attrs ??= {})[key] = value; },
  });
  const doc = { createElement: make, activeElement: null };
  globalThis.window = { addEventListener() {} };
  return doc;
}

function descendants(node) {
  return [node, ...node.children.flatMap(descendants)];
}

function findNode(root, predicate) {
  const hit = descendants(root).find(predicate);
  assert.ok(hit, "找不到目标控件");
  return hit;
}

function fire(node, type) {
  node.listeners[type]?.({ target: node });
}

test("色域切换与三轴控件值都从候选文档回读，不沿用上一个色域", () => {
  const doc = fakeDocument();
  const events = [];
  const bound = [];
  const panel = createColorMixPanel(doc, {
    onBind: (input, axis, readout) => bound.push({ input, axis, readout }),
    onAxisChange: (band, axis, value) => events.push(["axis", band, axis, value]),
    onResetBand: (band) => events.push(["resetBand", band]),
    onResetAll: () => events.push(["resetAll"]),
  });
  const range = (axis) => findNode(panel.root, (n) => n.dataset.axis === axis && n.type === "range");
  const number = (axis) => findNode(panel.root, (n) => n.dataset.axis === axis && n.type === "number");
  const redTab = findNode(panel.root, (n) => n.dataset.band === "red");
  const blueTab = findNode(panel.root, (n) => n.dataset.band === "blue");

  assert.equal(range("hueShift").value, "0", "缺省回中性");
  assert.equal(redTab.dataset.active, "1");
  assert.equal(bound.length, 3, "每轴只绑一个滑块");
  assert.ok(
    bound.every((b) => b.readout.type === "number" && b.readout === number(b.axis)),
    "读数和精调只用一个数字框，不另设 output"
  );
  assert.equal(descendants(panel.root).filter((n) => n.tagName === "output").length, 0);

  panel.setDocument({
    color_mix: {
      red: { hue_shift: 6, saturation: -7, lightness: 8 },
      blue: { hue_shift: -12, saturation: 20, lightness: -5 },
    },
  });
  assert.equal(range("hueShift").value, "6");
  assert.equal(range("saturation").value, "-7");
  assert.equal(range("lightness").value, "8");
  assert.equal(number("hueShift").value, "6");

  fire(blueTab, "click");
  assert.equal(panel.band(), "blue");
  assert.equal(blueTab.dataset.active, "1");
  assert.equal(redTab.dataset.active, "0");
  assert.equal(range("hueShift").value, "-12", "切域后重新从文档取，不沿用红域的值");
  assert.equal(range("saturation").value, "20");
  assert.equal(range("lightness").value, "-5");
  assert.equal(number("saturation").value, "20");

  // 数值精调：越界输入按文档口径夹住再显示，回调拿到的是同一个夹住的值
  number("saturation").value = "999";
  fire(number("saturation"), "change");
  assert.equal(number("saturation").value, "100");
  assert.deepEqual(events.pop(), ["axis", "blue", "saturation", 100]);

  panel.setDisabled(true);
  assert.equal(range("hueShift").disabled, true);
  assert.equal(number("hueShift").disabled, true);
  assert.equal(redTab.disabled, true);
});
