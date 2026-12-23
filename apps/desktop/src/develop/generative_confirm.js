// V3-25 · 发送确认页的纯展示逻辑：把冻结包摘要转成逐项核对文案。
// 只处理服务返回的摘要，不含请求发送或网络逻辑。

import { operationLabel } from "./generative_prefs.js";

export function confirmTitle(view) {
  return `${operationLabel(view?.operation)} · 核对本次发送`;
}

export function confirmEnabled(view) {
  return Boolean(view?.confirmationToken && !view?.confirmed);
}

export function sendMetaLines(view) {
  if (!view?.send) return [];
  const send = view.send;
  const lines = [
    `服务方：${send.provider}（模型 ${send.model}，质量 ${send.quality}，输出规格 ${send.size}）`,
    `用途：${send.purpose}`,
    `发送范围：${send.scopeNote}`,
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
