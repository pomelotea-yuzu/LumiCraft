// V4-21/任务2 · 具名文字水印的表单换算回归：保存与取回共用同一换算。

import test from "node:test";
import assert from "node:assert/strict";
import { watermarkSaveRequest, watermarkToFormFields } from "../../src/export/named_watermarks.js";

test("具名水印回填：字号千分比转百分比，不透明度 0..255 转百分比", () => {
  const fields = watermarkToFormFields({
    watermarkId: "wm-1",
    name: "署名",
    watermarkText: "(C) STUDIO",
    corner: "bottomRight",
    relativeSizePermille: 70,
    opacity: 178,
  });
  assert.equal(fields.text, "(C) STUDIO");
  assert.equal(fields.corner, "bottomRight");
  assert.equal(fields.sizePercent, "7");
  assert.equal(fields.opacityPercent, "70");
});

test("表单另存请求与回填互逆：同一组值还原到存储形状", () => {
  const fields = watermarkToFormFields({
    watermarkId: "wm-1",
    name: "署名",
    watermarkText: "LUMICRAFT",
    corner: "topLeft",
    relativeSizePermille: 40,
    opacity: 255,
  });
  const req = watermarkSaveRequest("新署名", fields.text, fields.corner, fields.sizePercent, fields.opacityPercent);
  assert.equal(req.name, "新署名");
  assert.equal(req.watermarkText, "LUMICRAFT");
  assert.equal(req.corner, "topLeft");
  assert.equal(req.relativeSizePermille, 40);
  assert.equal(req.opacity, 255);
});

test("表单百分比值按导出面板既有口径换算（7% → 70‰，70% → 179/255）", () => {
  const req = watermarkSaveRequest("名", "TEXT", "bottomLeft", "7", "70");
  assert.equal(req.relativeSizePermille, 70);
  assert.equal(req.opacity, Math.round((70 * 255) / 100));
  assert.equal(req.opacity, 179);
});
