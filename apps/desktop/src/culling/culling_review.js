// V3-13/3.5 · 从选片建议进入复核的纯逻辑（可单测）。
// 只算"参考 + 候选清单 + 单张判定 + 返回锚点"，不读像素、不改筛选/勾选/标记，
// 也不创建编辑会话。真实比较格与缩略图交给 curation_compare / production.js。

/**
 * 由一条照片的相似建议构造复核候选。
 *
 * @param {string} referenceId 当前作为固定参考的照片（点提示的那一格）
 * @param {object} item 该照片的建议投影 { suggestions: [{kind,reason,counterpart}] }
 * @param {string[]} visibleIds 当前查询结果的有序 photoId（按浏览顺序）
 * @returns {{ referenceId, candidates: string[], hiddenCount: number, single: boolean }}
 *   candidates 仅含"与参考直接相似且在 visible 中"的对端，按 visible 顺序排列；
 *   hiddenCount 是被筛选隐藏的对端数；single=true 表示没有可比较对象（候选为 0）。
 */
export function buildReviewCandidates(referenceId, item, visibleIds) {
  const visible = Array.isArray(visibleIds) ? visibleIds : [];
  const order = new Map(visible.map((id, i) => [id, i]));
  const similar = (item?.suggestions ?? []).filter(
    (s) => s?.kind === "similar" && typeof s.counterpart === "string" && s.counterpart !== referenceId,
  );
  const seen = new Set();
  const candidates = [];
  let hiddenCount = 0;
  for (const s of similar) {
    const id = s.counterpart;
    if (seen.has(id)) continue;
    seen.add(id);
    if (order.has(id)) candidates.push({ id, index: order.get(id) });
    else hiddenCount += 1;
  }
  candidates.sort((a, b) => a.index - b.index);
  return {
    referenceId,
    candidates: candidates.map((c) => c.id),
    hiddenCount,
    single: candidates.length === 0,
  };
}

/**
 * V3-13/2.5：从一张照片的建议里取闭眼命中的脸部框，供复核叠加定位。
 * 返回 CSS 百分比样式 { left, top, width, height }；Vision 原点左下换算到显示原点左上。
 * 无命中返回 null。
 */
export function faceBoxOverlay(item) {
  const hit = (item?.suggestions ?? []).find((s) => {
    const box = s.faceBox ?? s.face_box;
    return s.kind === "maybe_eyes_closed" && Array.isArray(box) && box.length === 4;
  });
  if (!hit) return null;
  const [x, y, w, h] = hit.faceBox ?? hit.face_box;
  const pct = (v) => `${(v * 100).toFixed(2)}%`;
  return {
    left: pct(x),
    top: pct(1 - y - h), // Vision 原点左下 → 显示原点左上
    width: pct(w),
    height: pct(h),
  };
}

/**
 * 比较格槽位：参考固定在第 0 格，候选按序填入，最多 slots 格。
 * 候选不足时留空；不借用网格勾选。
 */
export function reviewSlots(plan, slots) {
  const size = Math.max(1, slots);
  const out = [plan.referenceId];
  for (const id of plan.candidates) {
    if (out.length >= size) break;
    if (!out.includes(id)) out.push(id);
  }
  while (out.length < size) out.push(null);
  return out;
}
