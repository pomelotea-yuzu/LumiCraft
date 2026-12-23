// V3-03/3.1：「文件与色彩」详情与输入配置请求的纯函数判定。
import assert from "node:assert/strict";
import { test } from "node:test";
import { canChooseInputProfile, colorInfoRows, inputProfilePatch } from "../../src/develop/color_info_panel.js";

test("colorInfoRows 覆盖六项，缺字段标未知", () => {
  const rows = colorInfoRows({
    container: "JPEG",
    bitDepth: "未知",
    dynamicRange: "SDR",
    declared: "无声明（假定 sRGB）",
    effective: "假定 sRGB",
  });
  assert.equal(rows.length, 6);
  assert.deepEqual(rows[0], { label: "源格式", value: "JPEG" });
  assert.deepEqual(rows[5], { label: "工作空间", value: "未知" });
  assert.deepEqual(colorInfoRows(null), []);
});

test("仅无声明/EXIF 的普通图可选输入配置，RAW 与嵌入 ICC 不可", () => {
  assert.equal(canChooseInputProfile({ declared: "无声明（假定 sRGB）" }, "ordinary"), true);
  assert.equal(canChooseInputProfile({ declared: "EXIF 声明 sRGB" }, "ordinary"), true);
  assert.equal(canChooseInputProfile({ declared: "嵌入 RGB ICC" }, "ordinary"), false);
  assert.equal(canChooseInputProfile({ declared: "无声明（假定 sRGB）" }, "raw"), false);
  assert.equal(canChooseInputProfile(null, "ordinary"), false);
});

test("输入配置补丁请求与后端 wire 对齐", () => {
  assert.deepEqual(inputProfilePatch("srgb"), { kind: "inputProfile", profile: "srgb" });
  assert.deepEqual(inputProfilePatch("p3"), { kind: "inputProfile", profile: "p3" });
  assert.deepEqual(inputProfilePatch("auto"), { kind: "inputProfile", profile: "auto" });
  assert.deepEqual(inputProfilePatch(null), { kind: "inputProfile", profile: "auto" });
  assert.equal(inputProfilePatch("adobergb"), null);
});
