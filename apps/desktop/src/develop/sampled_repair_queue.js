// V3-12 审阅 R1：连续落笔按落笔顺序暂存，逐笔取提交基线。
//
// 与普通 patch_queue 的"替换唯一待办"不同，取样修复的两笔必须各自保留完整手势：
// 甲松手后仍在找源、乙已画完时，不能把两笔当同一次预览的前后请求吞掉甲，
// 也不能让乙因修订改变而失效。只有队首取得账本令牌并确定提交基线；
// 甲失败可改源或放弃，乙保留。

/**
 * 创建按序处理队列。
 *
 * @param {object} deps
 * @param {function} deps.process 处理一笔：`(stroke, baseline) => Promise<result>`，
 *   队首独占，返回 `{ok, error}`；失败不阻塞后续笔。
 * @param {function} deps.baseline 为队首取当前提交基线（原片/版本/修订/手势令牌）。
 * @param {function} [deps.onSettled] 每笔结算回调（成功或失败/放弃）。
 */
export function createSampledRepairQueue({ process, baseline, onSettled }) {
  /** @type {Array<{id:number, stroke:any, state:string}>} */
  let strokes = [];
  let nextId = 1;
  let running = false;

  function settle(entry, outcome) {
    entry.state = outcome?.ok ? "done" : "failed";
    if (typeof onSettled === "function") onSettled(entry, outcome);
  }

  async function pump() {
    if (running) return;
    running = true;
    try {
      // 只处理 pending 且尚未结算的笔；failed/done/abandoned 保留在表里供重试/放弃，
      // 但不重复处理。按入队顺序取下一笔。
      for (;;) {
        const entry = strokes.find((e) => e.state === "pending");
        if (!entry) break;
        let outcome;
        try {
          // 只有队首取得账本手势令牌与提交基线。
          const base = baseline(entry);
          outcome = await process(entry.stroke, base);
        } catch (error) {
          outcome = { ok: false, error: error?.message ?? String(error) };
        }
        // 结算时这笔可能已被放弃（迟到结果不能补回已放弃的一笔）。
        if (entry.state !== "abandoned") {
          settle(entry, outcome);
        }
      }
    } finally {
      running = false;
      if (strokes.some((e) => e.state === "pending")) void pump();
    }
  }

  /** 按落笔顺序入队一笔，返回稳定 ID（用于单独放弃/改源）。 */
  function enqueue(stroke) {
    const entry = { id: nextId++, stroke, state: "pending" };
    strokes.push(entry);
    void pump();
    return entry.id;
  }

  /** 放弃一笔：若正在处理则使其结果失效；后续笔继续。 */
  function abandon(id) {
    const entry = strokes.find((e) => e.id === id);
    if (!entry) return false;
    entry.state = "abandoned";
    return true;
  }

  /** 改源重试：把已失败的一笔以新笔迹重新入队（原 ID 作废）。 */
  function retry(id, stroke) {
    const entry = strokes.find((e) => e.id === id);
    if (!entry) return null;
    entry.state = "abandoned";
    return enqueue(stroke ?? entry.stroke);
  }

  function pending() {
    return strokes.filter((e) => e.state === "pending").length;
  }

  function clear() {
    // 标记放弃使在途结果的迟到结算失效，再清空表。
    for (const entry of strokes) entry.state = "abandoned";
    strokes = [];
  }

  return { enqueue, abandon, retry, pending, clear };
}
