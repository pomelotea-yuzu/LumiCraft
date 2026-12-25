import test from "node:test";
import assert from "node:assert/strict";
import {
  directFailureNote,
  directLeftLabel,
  directReasonText,
  directRightLabel,
} from "../../src/develop/direct_source.js";

test("v412 direct labels mark RAW revision and camera JPEG baseline", () => {
  assert.equal(
    directLeftLabel({ fileName: "_DSC3073.NEF", revision: 3, reason: null }),
    "_DSC3073.NEF（RAW 当前修订 · 第 3 版）",
  );
  assert.equal(
    directLeftLabel({ fileName: "_DSC3073.NEF", revision: 0, reason: null }),
    "_DSC3073.NEF（RAW 当前修订）",
  );
  assert.equal(
    directRightLabel({ fileName: "_DSC3073.JPG", reason: null }),
    "_DSC3073.JPG（相机直出 · 未修改）",
  );
});

test("v412 direct side reasons are readable and never fall back to a guess", () => {
  assert.equal(directRightLabel({ fileName: "_DSC3073.JPG", reason: "pair.member_missing" }),
    "_DSC3073.JPG（配对 JPEG 不在当前工作区）");
  assert.equal(directLeftLabel({ fileName: "x.NEF", reason: "compare.no_snapshot" }),
    "x.NEF（当前 RAW 尚无可用确认画面）");
  assert.equal(directReasonText("pair.stale"), "配对 JPEG 文件内容已变化，请重新核对配对");
  assert.equal(directReasonText("some.unknown"), "暂不可用（some.unknown）");
  assert.equal(directReasonText(null), "暂不可用（未知原因）");
  assert.match(
    directFailureNote({ reason: "source.unavailable" }, "right"),
    /相机直出：无法读取配对的 JPEG 原文件。可重试直出或返回修图；当前编辑保持不变。/,
  );
  assert.match(directFailureNote({ reason: "compare.pair_missing" }, "left"), /^RAW 画面：/);
});
