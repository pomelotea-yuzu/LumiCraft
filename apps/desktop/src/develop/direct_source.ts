// V4-12/2 · 「看直出」回执的来源与原因标签（严格 TS，纯函数）。
// 服务返回直出会话两侧的来源、修订与不可用原因；这里只负责把它们投影为可读标签，
// 不在前端按文件名或扩展名猜测来源。

export interface DirectSideInfo {
  fileName?: string | null;
  reason?: string | null;
  revision?: number | null;
  origin?: string | null;
}

const DIRECT_REASON_TEXT: Record<string, string> = {
  "compare.pair_missing": "配对未确认或已解除；请先在选片确认配对",
  "compare.not_raw": "当前编辑的不是 RAW 原片",
  "compare.photo": "当前照片已切换，请回修图重试",
  "pair.member_missing": "配对 JPEG 不在当前工作区",
  "pair.stale": "配对 JPEG 文件内容已变化，请重新核对配对",
  "pair.invalid": "配对文件不是可读取的 JPEG",
  "source.unavailable": "无法读取配对的 JPEG 原文件",
  "compare.attach": "该侧画面资源暂不可用",
  "compare.no_snapshot": "当前 RAW 尚无可用确认画面",
  "archive.detached": "档库未连接，无法核对配对",
};

export function directReasonText(code?: string | null): string {
  if (!code) return "暂不可用（未知原因）";
  return DIRECT_REASON_TEXT[code] ?? `暂不可用（${code}）`;
}

/** RAW 侧标出当前确认修订或该侧不可用原因。 */
export function directLeftLabel(info?: DirectSideInfo | null): string {
  const name = info?.fileName || "RAW";
  if (info?.reason) return `${name}（${directReasonText(info.reason)}）`;
  const revision = Number(info?.revision) || 0;
  return `${name}（RAW 当前修订${revision > 0 ? ` · 第 ${revision} 版` : ""}）`;
}

/** JPEG 侧固定标为相机直出（未修改）或该侧不可用原因。 */
export function directRightLabel(info?: DirectSideInfo | null): string {
  const name = info?.fileName || "相机直出";
  if (info?.reason) return `${name}（${directReasonText(info.reason)}）`;
  return `${name}（相机直出 · 未修改）`;
}

/** 单侧失败提示：把不可用一侧的原因转成可读句，供对照层的重试/返回条使用。 */
export function directFailureNote(info?: DirectSideInfo | null, side: "left" | "right" = "right"): string {
  const whose = side === "left" ? "RAW 画面" : "相机直出";
  return `${whose}：${directReasonText(info?.reason)}。可重试直出或返回修图；当前编辑保持不变。`;
}
