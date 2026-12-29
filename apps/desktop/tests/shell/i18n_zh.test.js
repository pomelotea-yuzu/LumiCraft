import test from "node:test";
import assert from "node:assert/strict";
import {
  ZH,
  errorContextZh,
  recentErrorZh,
  typeLabelZh,
} from "../../src/shell/i18n_zh.js";

test("V4-06/3.4 首屏、最近工作、设置与重连文案集中于中文词表", () => {
  assert.equal(ZH.brand.titleHasRecent, "今天修哪一张？");
  assert.equal(ZH.brand.titleEmpty, "今天修哪一张？");
  assert.match(ZH.recent.empty, /打开照片/);
  assert.equal(ZH.actions.openPhoto, "打开照片");
  assert.equal(ZH.actions.openFolder, "打开文件夹");
  assert.equal(ZH.actions.newLayout, "新建排版");
  assert.equal(ZH.actions.settings, "设置…");
  assert.equal(ZH.recent.folderImageMissing, "文件夹图片不存在");
  assert.equal(ZH.settings.system, "跟随系统");
  assert.equal(ZH.settings.autoAdvance, "打标后自动前进");
  assert.equal(typeLabelZh("folder"), "文件夹");
  assert.equal(typeLabelZh("set"), "命名组图");
  assert.equal(typeLabelZh("layout"), "排版作品");
  assert.equal(typeLabelZh("photo"), "照片");
});

test("V4-06/3.4 单侧读取失败与未识别错误给出上下文和可执行下一步", () => {
  assert.match(recentErrorZh("recent.read_failed"), /诊断/);
  assert.match(recentErrorZh("archive.blocked:archive.busy"), /档库/);
  assert.equal(recentErrorZh(null), "");
  assert.match(errorContextZh("service.external.recent.variant_updated", "继续"), /最新修订|最新版本/);
  assert.match(errorContextZh("relocate.occupied", "重连"), /占用/);
  const unknown = errorContextZh("service.external.unknown", "继续该照片");
  assert.match(unknown, /继续该照片/);
  assert.match(unknown, /重试|文件菜单/);
});
