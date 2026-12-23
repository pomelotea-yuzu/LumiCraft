// V3-19/2.5：HDR/SDR 查看状态机（纯逻辑，可单测）。
//
// 只回答三件事：当前该按哪种方式呈现、显示能力是否变化、迟到帧是否该拒收。
// 查看模式与屏幕/亮度都不属于编辑身份——这里只产生呈现决策，不改任何编辑值。
//
// 三种呈现：
//   sdr        用户选 SDR：同一 HDR 版本经公共 SDR 映射出帧。
//   hdr        HDR + EDR 可用：按当前 headroom 压缩超白，原生层呈现。
//   simulated  HDR + EDR 不可用/暂失：用 SDR 映射查看并标注「SDR 模拟」。

export const VIEW_SDR = "sdr";
export const VIEW_HDR = "hdr";
export const VIEW_SIMULATED = "hdr.simulated";

/**
 * 依据「用户所选模式」与「当前显示能力」决定呈现方式。
 * headroom > 1 且 EDR 可用才真正走 HDR；否则 SDR 模拟。
 * 用户选 SDR 时无论 EDR 能力如何都按 SDR 查看。
 *
 * @param {"sdr"|"hdr"} selected 用户所选查看模式
 * @param {boolean} edrAvailable 当前显示链是否可用 EDR
 * @param {number} headroom 当前可用 headroom（>1 才有超白空间）
 * @returns {"sdr"|"hdr"|"hdr.simulated"}
 */
export function chooseHdrView(selected, edrAvailable, headroom) {
  if (selected !== "hdr") return VIEW_SDR;
  if (edrAvailable === true && Number.isFinite(headroom) && headroom > 1) return VIEW_HDR;
  return VIEW_SIMULATED;
}

/**
 * 创建 HDR 查看状态：用户模式 + 显示代次 + 在途帧栅栏。
 * 换屏/能力变化推进代次；迟于最新请求的帧按原 key 回执但不绘制。
 */
export function createHdrView(initialSelected = "sdr") {
  let selected = initialSelected === "hdr" ? "hdr" : "sdr";
  let edrAvailable = false;
  let headroom = 1;
  let generation = 0;
  let lastAcceptedSeq = 0;

  return {
    get selected() { return selected; },
    get edrAvailable() { return edrAvailable; },
    get headroom() { return headroom; },
    get generation() { return generation; },
    get view() { return chooseHdrView(selected, edrAvailable, headroom); },

    /** 用户切换 HDR/SDR 查看模式；返回是否真的变化。模式变化不推进显示代次。 */
    select(next) {
      const v = next === "hdr" ? "hdr" : "sdr";
      if (v === selected) return false;
      selected = v;
      return true;
    },

    /**
     * 显示能力/屏幕变化：更新 EDR 可用性与 headroom，并推进显示代次。
     * 允许在 SDR 模拟状态下继续探测能力（headroom 延迟刷新）。
     * @returns {boolean} 呈现方式或代次是否变化
     */
    onDisplayChange(nextEdrAvailable, nextHeadroom) {
      const av = nextEdrAvailable === true;
      const hr = Number.isFinite(nextHeadroom) && nextHeadroom >= 1 ? nextHeadroom : 1;
      const prevView = chooseHdrView(selected, edrAvailable, headroom);
      const nextView = chooseHdrView(selected, av, hr);
      edrAvailable = av;
      headroom = hr;
      generation += 1;
      return prevView !== nextView;
    },

    /** 新请求入队：推进序号，返回序号供 in-flight 帧核对。 */
    begin() {
      lastAcceptedSeq += 1;
      return lastAcceptedSeq;
    },

    /**
     * 帧到达时核对：请求序号、显示代次、呈现模式是否仍是当前值。
     * 迟到/过期帧返回 false（按原 key 回执但不绘制）。
     */
    acceptsFrame(frame, expectedGeneration) {
      if (!frame || typeof frame !== "object") return false;
      if (!Number.isInteger(frame.seq) || frame.seq < lastAcceptedSeq) return false;
      if (frame.seq !== lastAcceptedSeq) return false;
      if (Number.isInteger(expectedGeneration) && frame.generation !== expectedGeneration) return false;
      const frameView = frame.view === VIEW_SDR || frame.view === VIEW_HDR || frame.view === VIEW_SIMULATED
        ? frame.view
        : null;
      return frameView === chooseHdrView(selected, edrAvailable, headroom);
    },

    snapshot() {
      return {
        selected,
        edrAvailable,
        headroom,
        generation,
        view: chooseHdrView(selected, edrAvailable, headroom),
      };
    },
  };
}
