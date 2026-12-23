// C05 右栏规格接线：普通图与 RAW 都由同一份 Rust 规格生成 4/4/3/3。
import assert from "node:assert/strict";
import { test } from "node:test";
import { createPanel, formatValue, panelModel } from "../../src/shared/panel.js";

function fakeDocument() {
  const create = (tag) => ({
    tagName: tag,
    className: "",
    dataset: {},
    children: [],
    attributes: {},
    listeners: {},
    style: {},
    textContent: "",
    value: "",
    disabled: false,
    appendChild(child) {
      this.children.push(child);
      return child;
    },
    setAttribute(name, value) {
      this.attributes[name] = value;
    },
    addEventListener(name, handler) {
      this.listeners[name] = handler;
    },
  });
  return { createElement: create };
}

function specOf(sourceKind) {
  const defs = [
    ["1", "基础与光调", [["exposure.ev", "曝光", -5, 5, 0.05, "ev"], ["color.temperature", "色温", -1, 1, 0.01, "offset"], ["color.tint", "色调", -1, 1, 0.01, "offset"], ["tone.brightness", "亮度", -1, 1, 0.01, "offset"]]],
    ["2", "高光与暗部", [["tone.highlights", "高光", -1, 1, 0.01, "offset"], ["tone.shadows", "阴影", -1, 1, 0.01, "offset"], ["tone.whites", "白色色阶", -1, 1, 0.01, "offset"], ["tone.blacks", "黑色色阶", -1, 1, 0.01, "offset"]]],
    ["3", "反差与浓淡", [["tone.contrast", "对比度", -1, 1, 0.01, "offset"], ["color.vibrance", "自然饱和度", -1, 1, 0.01, "offset"], ["color.saturation", "饱和度", -1, 1, 0.01, "offset"]]],
    ["4", "质感", [["detail.texture", "纹理", -1, 1, 0.01, "offset"], ["detail.clarity", "清晰度", -1, 1, 0.01, "offset"], ["detail.dehaze", "去雾", -1, 1, 0.01, "offset"]]],
  ];
  return {
    sourceKind,
    groups: defs.map(([id, title, items]) => ({
      id,
      title,
      items: items.map(([key, label, min, max, step, unit]) => ({
        key,
        label,
        min,
        max,
        step,
        unit,
        applicable: true,
      })),
    })),
  };
}

test("普通图与 RAW 的规格都生成 4/4/3/3 个滑块", () => {
  for (const kind of ["ordinary", "raw"]) {
    const model = panelModel(specOf(kind));
    assert.equal(model.sourceKind, kind);
    assert.deepEqual(
      model.groups.map((group) => group.items.length),
      [4, 4, 3, 3],
    );
    assert.equal(model.groups.flatMap((group) => group.items).length, 14);
  }
});

test("范围、步长、单位都来自规格", () => {
  const model = panelModel(specOf("ordinary"));
  const exposure = model.groups[0].items[0];
  assert.equal(exposure.key, "exposure.ev");
  assert.equal(exposure.min, -5);
  assert.equal(exposure.max, 5);
  assert.equal(exposure.step, 0.05);
  assert.equal(exposure.unit, "ev");
});

test("显示格式：EV 两位小数，偏移为 -100…+100", () => {
  const ev = { unit: "ev" };
  const offset = { unit: "offset" };
  assert.equal(formatValue(ev, 0.5), "0.50");
  assert.equal(formatValue(offset, 0.5), "50");
  assert.equal(formatValue(offset, -0.18), "-18");
  assert.equal(formatValue(offset, 0.004), "0");
});

test("规格建出 14 个具名滑块，值/复位/禁用都生效", () => {
  const doc = fakeDocument();
  const model = panelModel(specOf("raw"));
  const bound = [];
  const resets = [];
  const panel = createPanel(doc, model, {
    onBind: (input, item, output) => bound.push([input, item, output]),
    onReset: (key) => resets.push(key),
  });
  assert.equal(panel.inputs.size, 14);
  assert.equal(panel.outputs.size, 14);
  assert.equal(bound.length, 14);

  const exposure = panel.inputs.get("exposure.ev");
  assert.equal(exposure.min, "-5");
  assert.equal(exposure.max, "5");
  assert.equal(exposure.step, "0.05");
  assert.equal(exposure.attributes["aria-label"], "曝光");

  panel.setValues({ "exposure.ev": 0.5, "tone.contrast": -0.25 });
  assert.equal(panel.outputs.get("exposure.ev").textContent, "0.50");
  assert.equal(panel.outputs.get("tone.contrast").textContent, "-25");
  assert.equal(exposure.value, "0.5");


  const reset = panel.root.children[0].children[1].children[3];
  reset.listeners.click();
  assert.deepEqual(resets, ["exposure.ev"]);

  const toneGroup = panel.root.children[0];
  assert.equal(toneGroup.tagName, "fieldset");
  assert.equal(toneGroup.children[1].dataset.param, "exposure.ev");
  const advanced = panel.root.children[3];
  assert.equal(advanced.tagName, "details");
  assert.equal(advanced.children[0].textContent, "质感与画质");
  const detailGroup = advanced.children[1];
  assert.equal(detailGroup.children[1].dataset.param, "detail.texture");

  panel.setDisabled(true);
  for (const input of panel.inputs.values()) {
    assert.equal(input.disabled, true);
  }
  panel.setDisabled(false);
  assert.equal(panel.inputs.get("detail.dehaze").disabled, false);
});

test("V3-14/3.1 蒙版六项与旧选区三项分开解析，值域/单位各自来自规格", () => {
  const spec = specOf("ordinary");
  spec.local = [
    { key: "exposure.ev", label: "曝光", min: -5, max: 5, step: 0.05, unit: "ev" },
    { key: "tone.highlights", label: "高光", min: -1, max: 1, step: 0.01, unit: "offset" },
    { key: "tone.shadows", label: "阴影", min: -1, max: 1, step: 0.01, unit: "offset" },
  ];
  spec.maskParams = [
    { key: "exposure.ev", label: "曝光", min: -5, max: 5, step: 0.05, unit: "ev" },
    { key: "tone.highlights", label: "高光", min: -1, max: 1, step: 0.01, unit: "offset" },
    { key: "tone.shadows", label: "阴影", min: -1, max: 1, step: 0.01, unit: "offset" },
    { key: "color.temperature", label: "色温", min: -1, max: 1, step: 0.01, unit: "offset" },
    { key: "color.tint", label: "色调", min: -1, max: 1, step: 0.01, unit: "offset" },
    { key: "color.saturation", label: "饱和度", min: -1, max: 1, step: 0.01, unit: "offset" },
  ];
  const model = panelModel(spec);
  assert.equal(model.local.length, 3);
  assert.equal(model.maskParams.length, 6);
  assert.deepEqual(
    model.maskParams.map((item) => item.key),
    ["exposure.ev", "tone.highlights", "tone.shadows", "color.temperature", "color.tint", "color.saturation"],
  );
  assert.equal(model.maskParams[0].unit, "ev");
  assert.equal(model.maskParams[3].unit, "offset");
  assert.equal(model.maskParams[3].min, -1);
  // 没有该字段时保持空数组，旧规格不炸。
  assert.deepEqual(panelModel(specOf("raw")).maskParams, []);
});
