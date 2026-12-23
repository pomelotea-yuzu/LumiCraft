// V4-04/1.3 · 显式确认共享标记的纯逻辑（可单测）。
// 待确认候选各自独立显示与改标；只有用户核对后显式确认，才在档库事务中建立配对并共享标记。

import type { ConfirmPairRequestItem, CurationProjectionEntry, FlagCode, PairSuggestionWire } from "./contracts.js";
import { MARK, MARK_LABEL } from "./mark_controller.js";

export interface PairConfirmOption {
  key: "raw" | "jpeg" | "clear";
  flag: FlagCode;
  label: string;
}

/** 依据两侧当前标记生成确认选项：选一侧旧值共享、清除或取消（取消在对话框）。 */
export function confirmOptions(rawFlag: FlagCode, jpegFlag: FlagCode): PairConfirmOption[] {
  if (rawFlag === jpegFlag) {
    const options: PairConfirmOption[] = [{
      key: "raw",
      flag: rawFlag,
      label: rawFlag === MARK.none
        ? "确认共享为「未标记」"
        : `确认共享为「${MARK_LABEL[rawFlag]}」`,
    }];
    if (rawFlag !== MARK.none) {
      options.push({ key: "clear", flag: MARK.none, label: "清除共享标记" });
    }
    return options;
  }
  const options: PairConfirmOption[] = [
    { key: "raw", flag: rawFlag, label: `按 RAW 取「${MARK_LABEL[rawFlag]}」` },
    { key: "jpeg", flag: jpegFlag, label: `按 JPEG 取「${MARK_LABEL[jpegFlag]}」` },
  ];
  if (rawFlag !== MARK.none && jpegFlag !== MARK.none) {
    options.push({ key: "clear", flag: MARK.none, label: "清除共享标记" });
  }
  return options;
}

export interface PairConfirmTarget {
  rawId: string;
  jpegId: string;
  rawName: string;
  jpegName: string;
  rawFlag: FlagCode;
  jpegFlag: FlagCode;
  options: PairConfirmOption[];
}

export type PairConfirmResolution =
  | { ok: true; target: PairConfirmTarget }
  | { ok: false; reason: "missing" | "candidate-changed" | "already-paired" };

/**
 * 在完整投影（不受筛选影响）里核对待确认候选仍成立，并给出两侧当前标记与选项。
 * 只命中一侧（例如筛选后仅见 JPEG）时仍可确认，因为投影保留两侧条目与候选关系。
 */
export function resolvePairConfirm(
  entries: CurationProjectionEntry[],
  rawId: string,
  jpegId: string,
  suggestion: PairSuggestionWire | null,
): PairConfirmResolution {
  const raw = entries.find((entry) => entry.photoId === rawId);
  const jpeg = entries.find((entry) => entry.photoId === jpegId);
  // 先判已配对：确认后合并卡片可能只留锚点，另一侧条目不再单列。
  if (raw?.pair || jpeg?.pair) return { ok: false, reason: "already-paired" };
  if (!raw || !jpeg) return { ok: false, reason: "missing" };
  const current = raw.suggestedPair;
  const stillSuggestion = Boolean(
    current
    && current.rawId === rawId
    && current.jpegId === jpegId
    && suggestion
    && suggestion.rawId === rawId
    && suggestion.jpegId === jpegId
    && jpeg.suggestedPair
    && jpeg.suggestedPair.rawId === rawId
    && jpeg.suggestedPair.jpegId === jpegId,
  );
  if (!stillSuggestion) return { ok: false, reason: "candidate-changed" };
  return {
    ok: true,
    target: {
      rawId,
      jpegId,
      rawName: raw.name,
      jpegName: jpeg.name,
      rawFlag: raw.flag,
      jpegFlag: jpeg.flag,
      options: confirmOptions(raw.flag, jpeg.flag),
    },
  };
}

/** 提交前的确认条目：携带两侧独立标记的预期修订；候选已变化或已配对时返回 null。 */
export function confirmPairItem(
  target: Pick<PairConfirmTarget, "rawId" | "jpegId">,
  entries: CurationProjectionEntry[],
  flag: FlagCode,
): ConfirmPairRequestItem | null {
  const raw = entries.find((entry) => entry.photoId === target.rawId);
  const jpeg = entries.find((entry) => entry.photoId === target.jpegId);
  if (!raw || !jpeg || raw.pair || jpeg.pair) return null;
  return {
    kind: "confirmPair",
    rawId: target.rawId,
    jpegId: target.jpegId,
    expectedRawRevision: raw.revision,
    expectedJpegRevision: jpeg.revision,
    flag,
  };
}
