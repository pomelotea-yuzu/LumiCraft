import test from "node:test";
import assert from "node:assert/strict";
import {
  READINESS_TEXT, SOURCE_TEXT, filterCapabilities, isSystemManaged,
  offlineSummary, sizeText, versionText,
} from "../../src/develop/local_models_view.js";

const caps = [
  { id: "culling.similarity", purpose: "相似与连拍提示", source: "builtin", readiness: "ready", version: "c28.rules.v1", bytes_on_disk: 0 },
  { id: "culling.eye", purpose: "闭眼提示（系统 Vision）", source: "system", readiness: "incompatible", version: null, bytes_on_disk: null },
  { id: "mask.sky", purpose: "选择天空", source: "bundled", readiness: "missing", version: "c28.input.v1", bytes_on_disk: null },
];

test("V3-13 用途查找与就绪筛选", () => {
  assert.equal(filterCapabilities(caps, "天空", null).length, 1);
  assert.equal(filterCapabilities(caps, "选片", null).length, 0);
  assert.equal(filterCapabilities(caps, "", "ready").length, 1);
  assert.deepEqual(filterCapabilities(caps, "", "missing").map((cap) => cap.id), ["culling.eye", "mask.sky"]);
});

test("V3-13 系统项未披露版本与体积，不臆造", () => {
  assert.equal(isSystemManaged(caps[1]), true);
  assert.equal(isSystemManaged(caps[0]), false);
  assert.equal(sizeText(caps[1]), "由系统管理，未披露");
  assert.equal(sizeText(caps[0]), "随程序提供");
  assert.equal(versionText(caps[1]), "未披露");
  assert.equal(READINESS_TEXT.incompatible, "当前设备不支持");
  assert.equal(SOURCE_TEXT.bundled, "应用随包");
});

test("V3-13 离线结论只有全就绪才算可用", () => {
  const s = offlineSummary(caps);
  assert.equal(s.ready, 1);
  assert.equal(s.missing, 1);
  assert.equal(s.limited, 1);
  assert.equal(s.allReady, false);
  assert.equal(offlineSummary([caps[0]]).allReady, true);
  assert.equal(offlineSummary([]).allReady, false);
});
