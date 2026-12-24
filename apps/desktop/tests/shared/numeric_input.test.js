// V3-03/1.3：数值输入解析/越界/微调逐项可命中。
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  formatForInput, parseInput, validateInput, stepValue, displayText,
} from "../../src/shared/numeric_input.js";

const ev = { key: "exposure.ev", unit: "ev", min: -5, max: 5, step: 0.05, default: 0 };
const offset = { key: "tone.contrast", unit: "offset", min: -1, max: 1, step: 0.01, default: 0 };

test("EV 直接输入 EV，百分刻度还原为内部值", () => {
  assert.equal(parseInput(ev, "+0.50"), 0.5);
  assert.equal(parseInput(ev, "-1.25"), -1.25);
  assert.equal(parseInput(offset, "50"), 0.5); // 显示 50 → 内部 0.5
  assert.equal(parseInput(offset, "-30"), -0.3);
  assert.equal(parseInput(offset, "＋20"), 0.2); // 全角加号
});

test("显示文本与输入口径互逆", () => {
  assert.equal(formatForInput(ev, 0.5), "0.50");
  assert.equal(formatForInput(offset, 0.5), "50");
  assert.equal(parseInput(ev, formatForInput(ev, 1.25)), 1.25);
  assert.equal(parseInput(offset, formatForInput(offset, 0.4)), 0.4);
});

test("越界与非法就地标明范围，绝不返回夹住的值", () => {
  const over = validateInput(ev, "9");
  assert.equal(over.ok, false);
  assert.match(over.message, /-5\.00…5\.00/);
  assert.equal(over.value, null, "不能替用户夹成 5");
  const under = validateInput(offset, "-200");
  assert.equal(under.ok, false);
  assert.match(under.message, /-100…100/);
  assert.equal(validateInput(ev, "abc").ok, false);
  assert.equal(validateInput(ev, "").ok, false);
  const ok = validateInput(ev, "0.5");
  assert.equal(ok.ok, true);
  assert.equal(ok.value, 0.5);
});

test("方向键微调按 step 增减并钳在规格范围", () => {
  assert.equal(stepValue(ev, 0, 1), 0.05);
  assert.equal(stepValue(ev, 0, -1), -0.05);
  assert.equal(stepValue(ev, 4.98, 1), 5); // 钳在上界
  assert.equal(stepValue(offset, -0.99, -1), -1);
  assert.equal(stepValue(ev, undefined, 1), 0.05); // 默认 0 + step
});

test("聚焦保留原值精度，失焦按规格格式化", () => {
  assert.equal(displayText(ev, 0.500001, true), "0.500001");
  assert.equal(displayText(ev, 0.5, false), "0.50");
  assert.equal(displayText(offset, 0.456, true), "0.456");
  assert.equal(displayText(offset, 0.456, false), "46");
});

test("V4-08 构图单位：百分比与角度在前端边界换算，内部值保持不变", () => {
  const percent = { key: "geo-aspect", unit: "percent", min: 300, max: 3000, step: 50, default: 1000 };
  const degree = { key: "angle", unit: "degree", min: -450, max: 450, step: 1, default: 0 };
  const raw = { key: "persp-p", unit: "raw", min: -350, max: 350, step: 10, default: 0 };
  assert.equal(formatForInput(percent, 1000), "100");
  assert.equal(formatForInput(percent, 1050), "105");
  assert.equal(parseInput(percent, "125%"), 1250);
  assert.equal(parseInput(percent, "100"), 1000);
  assert.equal(formatForInput(degree, -15), "-1.5");
  assert.equal(parseInput(degree, "1.5°"), 15);
  assert.equal(formatForInput(raw, 120), "120");
  assert.equal(parseInput(raw, "120"), 120);

  const over = validateInput(percent, "999");
  assert.equal(over.ok, false);
  assert.match(over.message, /30…300/);
  const ok = validateInput(degree, "45.0");
  assert.equal(ok.ok, true);
  assert.equal(ok.value, 450);
  assert.equal(validateInput(raw, "-351").ok, false);
});
