import test from "node:test";
import assert from "node:assert/strict";
import {
  typeLabel,
  formatActivity,
  primaryActionLabel,
  errorText,
} from "../../src/shell/recent_work.js";

const card = (overrides = {}) => ({
  key: "photo:s7",
  kind: "photo",
  name: "IMG_0001.JPG",
  displayPath: "/Volumes/A/IMG_0001.JPG",
  lastActivityAt: 1000,
  openedAt: 1000,
  savedAt: 900,
  primaryKind: "open",
  primaryPath: "/Volumes/A/IMG_0001.JPG",
  primaryVariantId: "v2",
  primaryRevisionToken: "tok-v2",
  verified: true,
  sourceSha256: "aaa",
  sourceId: 7,
  setId: "",
  assetId: "",
  savedVariants: [],
  ...overrides,
});

test("V4-06/1.4 最近工作类型、时间与主操作文案", () => {
  assert.equal(typeLabel("folder"), "文件夹");
  assert.equal(typeLabel("set"), "命名组图");
  assert.equal(typeLabel("layout"), "排版作品");
  assert.equal(typeLabel("photo"), "照片");
  assert.equal(formatActivity(null), "时间未知");
  assert.equal(formatActivity(Math.floor(Date.now() / 1000) - 10), "刚刚");
  assert.equal(primaryActionLabel(card()), "继续修图");
  assert.equal(primaryActionLabel(card({ primaryKind: "saved" })), "继续已保存版本");
  assert.equal(primaryActionLabel(card({ verified: false, savedVariants: [] })), "打开原片");
  assert.equal(primaryActionLabel(card({ kind: "folder" })), "回到文件夹");
  assert.equal(primaryActionLabel(card({ kind: "set" })), "继续组图");
  assert.equal(primaryActionLabel(card({ kind: "layout" })), "继续排版");
});

test("V4-06/1.4 单侧读取失败的中文原因可辨认", () => {
  assert.equal(errorText(null), "");
  assert.match(errorText("recent.read_failed"), /损坏|诊断/);
  assert.match(errorText("archive.unavailable"), /档库/);
  assert.match(errorText("archive.detached"), /档库/);
  assert.match(errorText("other.code"), /other\.code/);
});
