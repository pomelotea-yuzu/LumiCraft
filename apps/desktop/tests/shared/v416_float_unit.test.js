// V4-16/4 · 共享参数行新增 float 单位：范围阈值（亮度/色相/软过渡）可输入小数并校验。
import test from "node:test";
import assert from "node:assert/strict";
import {
  formatForInput,
  parseInput,
  unitLabel,
  validateInput,
} from "../../src/shared/numeric_input.js";
import { createParamRow } from "../../src/shared/param_row.js";

const softness = { key: "softness", label: "颜色软过渡", min: 0, max: 180, step: 1, default: 10, unit: "float" };
const lumaLow = { key: "low", label: "亮度下限", min: 0, max: 4, step: 0.01, default: 0.2, unit: "float" };

test("float 单位不经百分比换算，保留小数并校验有限范围", () => {
  assert.equal(unitLabel(softness), "");
  assert.equal(formatForInput(softness, 0), "0");
  assert.equal(formatForInput(softness, 10), "10");
  assert.equal(formatForInput(lumaLow, 0.25), "0.25");
  assert.equal(parseInput(lumaLow, "0.35"), 0.35);
  assert.equal(parseInput(softness, "180"), 180);
  const ok = validateInput(lumaLow, "0.2");
  assert.equal(ok.ok, true);
  assert.equal(ok.value, 0.2);
  const bad = validateInput(lumaLow, "-0.1");
  assert.equal(bad.ok, false);
  assert.match(bad.message, /超出范围/);
  const notNumber = validateInput(softness, "");
  assert.equal(notNumber.ok, false);
});

test("共用参数行支持 float 参数：滑杆输入与精确值提交", () => {
  const handlers = {
    input: [],
    commit: [],
  };
  const fakeDoc = {
    activeElement: null,
    createElement(tag) {
      return {
        tagName: tag.toUpperCase(),
        dataset: {},
        listeners: {},
        children: [],
        attributes: {},
        textContent: "",
        hidden: false,
        value: "",
        appendChild(child) { this.children.push(child); },
        addEventListener(type, fn) { this.listeners[type] = fn; },
        setAttribute(name, value) { this.attributes[name] = value; },
        removeAttribute(name) { delete this.attributes[name]; },
        focus() {},
      };
    },
  };
  const row = createParamRow(fakeDoc, lumaLow, {
    onInput: (key, value) => handlers.input.push([key, value]),
    onCommit: (key, value) => handlers.commit.push([key, value]),
  });
  assert.equal(row.input.min, "0");
  assert.equal(row.input.max, "4");
  assert.equal(row.input.step, "0.01");
  assert.equal(row.output.textContent, "0.2");
  row.input.value = "0.5";
  row.input.listeners.input();
  assert.deepEqual(handlers.input.at(-1), ["low", 0.5]);
  assert.equal(row.output.textContent, "0.5");
  row.input.value = "1.25";
  row.input.listeners.input();
  assert.deepEqual(handlers.input.at(-1), ["low", 1.25]);
  row.setValue(0.75);
  assert.equal(row.output.textContent, "0.75");
  row.setDisabled(true);
  assert.equal(row.input.disabled, true);
  row.dispose();
});
