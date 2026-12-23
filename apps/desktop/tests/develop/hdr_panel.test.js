import test from "node:test";
import assert from "node:assert/strict";
import {
  HDR_EV_MAX, HDR_EV_MIN, clampCentiEv, formatEv, highlightCentiEv,
  highlightPatch, inputLabel, isBlocked, isHdrDocument, isHighlightEnabled,
  resetPatch,
} from "../../src/develop/hdr_panel.js";

const hdrDoc = (over = {}) => ({
  hdr: {
    version: 1,
    input: { branch: "apple_gain_map", input_rule: 1, sdr_base: "verified" },
    highlight_ev: 0.75,
    enabled: true,
    ...over,
  },
});

test("非 HDR 文档没有高光入口", () => {
  assert.equal(isHdrDocument(null), false);
  assert.equal(isHdrDocument({}), false);
  assert.equal(isHdrDocument(hdrDoc()), true);
  assert.equal(inputLabel(hdrDoc()), "Apple 增益图");
  assert.equal(inputLabel(hdrDoc({ input: { branch: "pq_master" } })), "PQ 主项");
});

test("读高光 EV：停用视为旁路零值", () => {
  assert.equal(highlightCentiEv(hdrDoc()), 75);
  assert.equal(highlightCentiEv(hdrDoc({ enabled: false })), 0);
  assert.equal(highlightCentiEv(hdrDoc({ highlight_ev: Number.NaN })), 0);
  assert.equal(isHighlightEnabled(hdrDoc()), true);
  assert.equal(isHighlightEnabled(hdrDoc({ enabled: false })), false);
});

test("失联解释被识别", () => {
  assert.equal(isBlocked(hdrDoc()), false);
  assert.equal(isBlocked(hdrDoc({ blocked: "dependency_missing" })), true);
});

test("EV 夹取到 [−2,2] 与显示格式", () => {
  assert.equal(clampCentiEv(350), HDR_EV_MAX);
  assert.equal(clampCentiEv(-999), HDR_EV_MIN);
  assert.equal(clampCentiEv(Number.NaN), 0);
  assert.equal(clampCentiEv("125"), 125);
  assert.equal(formatEv(150), "+1.5 EV");
  assert.equal(formatEv(-50), "-0.5 EV");
  assert.equal(formatEv(0), "0.0 EV");
});

test("补丁只带高光意图，不带冻结解释", () => {
  assert.deepEqual(highlightPatch(125), { kind: "hdr", highlightEv: 125, enabled: true });
  assert.deepEqual(highlightPatch(9999, false), { kind: "hdr", highlightEv: HDR_EV_MAX, enabled: false });
  assert.deepEqual(resetPatch(), { kind: "hdr", highlightEv: 0, enabled: true });
  const patch = highlightPatch(50);
  assert.equal(Object.hasOwn(patch, "input"), false);
  assert.equal(Object.hasOwn(patch, "version"), false);
  assert.equal(Object.hasOwn(patch, "blocked"), false);
});
