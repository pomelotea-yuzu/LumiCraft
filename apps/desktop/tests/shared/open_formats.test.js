// V3-04/1.2：一份"打开照片"候选格式，单张/组图/重定位/重连共用。
import assert from "node:assert/strict";
import { test } from "node:test";
import { PHOTO_OPEN_EXTENSIONS, photoDialogFilter } from "../../src/shared/open_formats.js";

test("打开照片候选含全部已支持的相机 RAW 与普通格式", () => {
  for (const ext of [
    "png", "jpg", "jpeg", "heic", "tif", "tiff",
    "webp", "avif",
    "nef", "cr3", "arw", "raf", "dng",
  ]) {
    assert.ok(PHOTO_OPEN_EXTENSIONS.includes(ext), `缺少候选格式 ${ext}`);
  }
  // 单张入口曾只列 nef；这里钉住不能再漏掉常用相机 RAW
  for (const raw of ["cr3", "arw", "raf", "dng"]) {
    assert.ok(PHOTO_OPEN_EXTENSIONS.includes(raw), `单张入口漏了 ${raw}`);
  }
});

test("候选无重复且冻结，避免各入口各自漂移", () => {
  assert.equal(new Set(PHOTO_OPEN_EXTENSIONS).size, PHOTO_OPEN_EXTENSIONS.length);
  assert.ok(Object.isFrozen(PHOTO_OPEN_EXTENSIONS));
});

test("dialog filter 每次返回新数组，调用方改动不污染共享常量", () => {
  const a = photoDialogFilter();
  const b = photoDialogFilter();
  assert.equal(a.length, 1);
  assert.equal(a[0].name, "照片");
  assert.notStrictEqual(a[0].extensions, b[0].extensions);
  a[0].extensions.push("bogus");
  assert.ok(!PHOTO_OPEN_EXTENSIONS.includes("bogus"));
  assert.ok(!b[0].extensions.includes("bogus"));
});
