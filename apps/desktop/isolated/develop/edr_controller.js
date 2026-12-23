// V3-19/2.4-2.5：原生 EDR 呈现控制器（纯逻辑，可单测）。
//
// 把 hdr_view 的查看决策与原生命令接起来：进入 HDR 且 EDR 可用时附着并放置原生层，
// 上传浮点帧；切 SDR / 移出画布 / 原生失效时隐藏并接续 SDR 模拟。
// 注入 invoke 便于 Node 测试；不直接持有 DOM 或 Tauri。

import { VIEW_HDR, VIEW_SDR, VIEW_SIMULATED } from "../../src/develop/hdr_view.js";

/**
 * @param {object} deps
 * @param {Function} deps.invoke Tauri invoke(name, args)
 */
export function createEdrController({ invoke }) {
  let attached = false;
  let lastView = VIEW_SDR;

  async function capabilities() {
    try {
      return await invoke("prod_edr_capabilities");
    } catch {
      return { edrAvailable: false, potentialHeadroom: 1, currentHeadroom: 1 };
    }
  }

  async function ensureAttached() {
    if (attached) return true;
    try {
      const out = await invoke("prod_edr_attach");
      attached = out?.attached === true;
    } catch {
      attached = false;
    }
    return attached;
  }

  /**
   * 按当前呈现方式同步原生层。
   * @param {"sdr"|"hdr"|"hdr.simulated"} view hdr_view 的决策
   * @param {object} rect 视口矩形（CSS 像素）{x,y,width,height}
   * @returns {Promise<boolean>} 是否真正以原生 EDR 呈现
   */
  async function syncView(view, rect) {
    lastView = view;
    if (view !== VIEW_HDR) {
      // SDR / 模拟：撤下原生层，由 WebView 的 SDR 帧链路呈现。
      if (attached) {
        try { await invoke("prod_edr_hide"); } catch { /* 失效按降级处理 */ }
      }
      return false;
    }
    if (!(await ensureAttached())) return false;
    if (!rect || rect.width <= 0 || rect.height <= 0) {
      try { await invoke("prod_edr_hide"); } catch { /* noop */ }
      return false;
    }
    try {
      await invoke("prod_edr_place", {
        x: rect.x, y: rect.y, width: rect.width, height: rect.height,
      });
      return true;
    } catch {
      return false;
    }
  }

  /**
   * 上传一帧扩展线性浮点像素（samples 为 f32 RGBA，长度 width*height*4）。
   * 只在当前以原生 EDR 呈现时才上传，避免迟到帧盖住 SDR 画面。
   */
  async function uploadFrame(samples, width, height) {
    if (lastView !== VIEW_HDR || !attached) return false;
    if (!samples || samples.length !== width * height * 4) return false;
    try {
      await invoke("prod_edr_upload", { samples, width, height });
      return true;
    } catch {
      // 原生层失效：标记未附着，让调用方接续 SDR 模拟。
      attached = false;
      return false;
    }
  }

  async function hide() {
    lastView = VIEW_SDR;
    if (!attached) return;
    try { await invoke("prod_edr_hide"); } catch { /* noop */ }
  }

  return {
    capabilities,
    syncView,
    uploadFrame,
    hide,
    get isAttached() { return attached; },
    get currentView() { return lastView; },
  };
}
