import test from "node:test";
import assert from "node:assert/strict";
import { parseDevelopNumber, validateDevelopNumber } from "../../src/shared/develop_number.js";

test("V3-04/3.1 显影数值输入：合法整数", () => {
  assert.equal(parseDevelopNumber("42"), 42);
  assert.equal(parseDevelopNumber(" 0 "), 0);
  assert.equal(parseDevelopNumber("+100"), 100);
  assert.deepEqual(validateDevelopNumber("75"), { ok: true, value: 75, message: "" });
});

test("V3-04/3.1 显影数值输入：越界/非法不夹取", () => {
  assert.deepEqual(validateDevelopNumber("101"), { ok: false, value: null, message: "超出范围 0…100" });
  assert.deepEqual(validateDevelopNumber("-1"), { ok: false, value: null, message: "超出范围 0…100" });
  assert.equal(validateDevelopNumber("3.5").ok, false, "小数不合法");
  assert.equal(validateDevelopNumber("abc").ok, false);
  assert.equal(validateDevelopNumber("").ok, false);
});
