import test from "node:test";
import assert from "node:assert/strict";

import {
  cancelNote,
  confirmEnabled,
  confirmTitle,
  previewVisibility,
  sendMetaLines,
} from "../../src/develop/generative_confirm.js";

const view = {
  draftId: 7,
  operation: "erase",
  description: "remove sign",
  prompt: "Remove the content...",
  baselineRevision: 3,
  activation: 11,
  confirmationToken: 9,
  confirmed: false,
  send: {
    requestKind: "image_edit",
    scopeKind: "crop",
    purpose: "生成式消除：移除圈定干扰物并补全周围画面",
    scopeNote: "局部区域 400×300（位于原画幅 (100, 100)），缩放到 1024×1024 发送；占原画幅 12.0%",
    prompt: "Remove the content...",
    provider: "OpenAI GPT Image API",
    model: "gpt-image-2.5-sunburst",
    quality: "medium",
    size: "1024x1024",
    imageWidth: 1024,
    imageHeight: 1024,
    maskWidth: 1024,
    maskHeight: 1024,
    hasImage: true,
    hasMask: true,
    originalWidth: 3000,
    originalHeight: 2000,
    finalWidth: 3000,
    finalHeight: 2000,
    originalOffsetX: 0,
    originalOffsetY: 0,
    sentRectOnOriginal: { x: 100, y: 100, width: 400, height: 300 },
    sentPixelFraction: 0.12,
    imageDigest: "a".repeat(64),
    maskDigest: "b".repeat(64),
    packageDigest: "c".repeat(64),
    cost: { summary: "输出约 $0.01–$0.21", note: "失败请求也可能计费" },
    billingSubject: "用户自己的 OpenAI API 账户（按量计费）",
    dataUse: "默认不用于训练",
    retention: "不超过 30 天",
    provenance: "C2PA",
  },
};

test("confirm title uses operation label and token enables confirm", () => {
  assert.equal(confirmTitle(view), "生成式消除 · 核对本次发送");
  assert.equal(confirmEnabled(view), true);
  assert.equal(confirmEnabled({ ...view, confirmationToken: null }), false);
  assert.equal(confirmEnabled({ ...view, confirmed: true }), false);
  assert.equal(confirmEnabled(null), false);
});

test("send metadata lists every confirmation item", () => {
  const lines = sendMetaLines(view).join("\n");
  for (const expected of [
    "OpenAI GPT Image API",
    "gpt-image-2.5-sunburst",
    "生成式消除",
    "局部区域",
    "1024×1024",
    "去元数据",
    "透明处为生成区",
    "原画幅 (100, 100)",
    "12.0%",
    "Remove the content",
    "输出约 $0.01–$0.21",
    "用户自己的 OpenAI API 账户",
    "默认不用于训练",
    "不超过 30 天",
    "C2PA",
    "失败请求也可能计费",
  ]) {
    assert.ok(lines.includes(expected), `缺少确认项：${expected}`);
  }
});

test("expanded canvas and text-only summaries describe placement accurately", () => {
  const outpaint = {
    ...view,
    operation: "outpaint",
    send: {
      ...view.send,
      scopeKind: "expanded_canvas",
      scopeNote: "新画幅 3400×2050",
      sentRectOnOriginal: null,
      originalWidth: 3000,
      originalHeight: 2000,
      finalWidth: 3400,
      finalHeight: 2050,
      originalOffsetX: 400,
      originalOffsetY: 50,
    },
  };
  const lines = sendMetaLines(outpaint).join("\n");
  assert.ok(lines.includes("最终画幅 3400×2050"));
  assert.ok(lines.includes("偏移 (400, 50)"));

  const background = {
    ...outpaint,
    operation: "background",
    send: {
      ...outpaint.send,
      requestKind: "text_only",
      scopeKind: "text_only",
      hasImage: false,
      hasMask: false,
      imageWidth: 1536,
      imageHeight: 1024,
      maskWidth: 0,
      maskHeight: 0,
      sentRectOnOriginal: null,
    },
  };
  assert.deepEqual(previewVisibility(background), { image: false, mask: false });
  const bgLines = sendMetaLines(background).join("\n");
  assert.ok(bgLines.includes("不发送任何照片像素"));
  assert.ok(bgLines.includes("不发送蒙版"));
});

test("cancel note distinguishes consumed confirmation", () => {
  assert.match(cancelNote(view), /再次确认/);
  assert.match(cancelNote({ ...view, confirmed: true }), /已消费/);
});
