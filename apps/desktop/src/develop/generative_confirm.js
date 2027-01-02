// V3-25 · 发送确认页的纯展示逻辑：把冻结包摘要转成逐项核对文案。
// 只处理服务返回的摘要，不含请求发送或网络逻辑。

import { operationLabel } from "./generative_prefs.js";

export function confirmTitle(view) {
  return `${operationLabel(view?.operation)} · 核对本次发送`;
}

export function confirmEnabled(view, preview) {
  if (!view?.confirmationToken || view?.confirmed) return false;
  const visible = previewVisibility(view);
  if (!visible.image && !visible.mask) return true;
  return Boolean(preview && preview.ready === true && !preview.failed);
}

/** 预览读取状态说明：图像与蒙版均成功呈现前不允许确认。 */
export function previewNote(view, preview) {
  const visible = previewVisibility(view);
  if (!visible.image && !visible.mask) return "";
  if (preview?.failed) {
    return `预览读取失败，确认不可用：${preview.error || "请重新核对预览或退出"}。`;
  }
  if (!preview?.ready) {
    return "正在读取实际发送的图像与蒙版；两者均成功显示后才能确认。";
  }
  return "";
}

function noteBody(note, fallback) {
  const text = String(note ?? "").trim();
  if (!text) return fallback;
  return text.replace(/^(外发上下文|可编辑范围)：/, "");
}

export function sendMetaLines(view) {
  if (!view?.send) return [];
  const send = view.send;
  const lines = [
    `服务方：${send.provider}（模型 ${send.model}，质量 ${send.quality}，输出规格 ${send.size}）`,
    `用途：${send.purpose}`,
    `发送范围：${send.scopeNote}`,
    `外发上下文：${noteBody(
      send.contextNote ?? send.context_note,
      send.hasImage ? send.scopeNote : "不发送照片像素或蒙版，仅发送文字与输出规格",
    )}`,
    `可编辑范围：${noteBody(
      send.editableNote ?? send.editable_note,
      send.hasMask ? "发送蒙版透明处为可编辑像素（已扣除保护）" : "不发送图像与蒙版，无外发图像可编辑区域",
    )}`,
  ];
  if (send.hasImage) {
    lines.push(`图像：${send.imageWidth}×${send.imageHeight} PNG（去元数据，无 EXIF／文件名／路径）`);
  } else {
    lines.push("图像：不发送任何照片像素");
  }
  if (send.hasMask) {
    lines.push(`蒙版：${send.maskWidth}×${send.maskHeight} PNG（透明处为生成区，服务按提示引导）`);
  } else {
    lines.push("蒙版：不发送蒙版");
  }
  if (send.scopeKind === "expanded_canvas") {
    lines.push(
      `位置：原画面 ${send.originalWidth}×${send.originalHeight} 保留在最终画幅 ${send.finalWidth}×${send.finalHeight} 的偏移 (${send.originalOffsetX}, ${send.originalOffsetY})`,
    );
  } else if (send.sentRectOnOriginal) {
    const rect = send.sentRectOnOriginal;
    lines.push(
      `位置：发送图像映射到原画幅 (${rect.x}, ${rect.y}) 处的 ${rect.width}×${rect.height}，占原画幅 ${(send.sentPixelFraction * 100).toFixed(1)}%`,
    );
  }
  const editableRect = send.editableRectOnOriginal ?? send.editable_rect_on_original;
  if (editableRect) {
    lines.push(
      `可编辑目标：原画幅 (${editableRect.x}, ${editableRect.y}) 处 ${editableRect.width}×${editableRect.height}`,
    );
  }
  lines.push(`描述：${view.prompt}`);
  lines.push(`费用：${send.cost.summary}`);
  lines.push(`计费主体：${send.billingSubject}`);
  lines.push(`数据用途：${send.dataUse}`);
  lines.push(`留存：${send.retention}`);
  lines.push(`来源标记：${send.provenance}`);
  lines.push(`提示：${send.cost.note}`);
  return lines;
}

export function previewVisibility(view) {
  return {
    image: Boolean(view?.send?.hasImage),
    mask: Boolean(view?.send?.hasMask),
  };
}

export function cancelNote(view) {
  if (!view) return "";
  return view.confirmed ? "本次确认已消费。" : "取消后旧确认失效，需重新准备并再次确认才能发送。";
}
