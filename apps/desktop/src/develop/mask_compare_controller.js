// V3-14/3.3 · 双覆盖对照控制器：只读取两路 mask_overlay，序号守卫防串图。
// 覆盖像素来自服务，前端只把网格 RGBA 画到两个小 canvas，不自行计算权重。

import {
  compareOptions, maskIndexById, compareRequest, createCompareGuard, canCompare,
} from "./mask_compare_view.js";

export function createMaskCompareController({
  invoke, document, getMasks, onOverlay, onStatus, onOpen, onClose,
}) {
  const guard = createCompareGuard();
  const state = { open: false, left: null, right: null, options: [] };

  function refreshOptions() {
    state.options = compareOptions(getMasks());
    return state.options;
  }

  function open() {
    state.open = true;
    refreshOptions();
    // 默认选前两个不同蒙版。
    state.left = state.options[0]?.id ?? null;
    state.right = state.options.find((m) => m.id !== state.left)?.id ?? null;
    onOpen?.(state);
    if (canCompare(state.left, state.right)) {
      void Promise.all([load(0, state.left), load(1, state.right)]);
    } else {
      onStatus?.("需要至少两个蒙版才能对照。");
    }
  }

  function close() {
    state.open = false;
    guard.clear();
    onClose?.();
  }

  function setSlot(slot, id) {
    if (slot !== 0 && slot !== 1) return;
    if (slot === 0) state.left = id;
    else state.right = id;
    if (canCompare(state.left, state.right)) {
      void load(slot, id);
    } else {
      onStatus?.("请选择两个不同的蒙版。");
    }
  }

  async function load(slot, id) {
    const masks = getMasks();
    const idx = maskIndexById(masks, id);
    const req = compareRequest("color", idx);
    if (!req) { onStatus?.("所选蒙版不可用。"); return null; }
    const seq = guard.begin(slot, id);
    try {
      const out = await invoke("prod_mask_overlay", req);
      if (!guard.accepts(slot, seq, id)) return null; // 迟到/换目标，丢弃
      onOverlay?.(slot, out);
      return out;
    } catch (error) {
      if (guard.accepts(slot, seq, id)) onStatus?.(error?.message ?? String(error));
      return null;
    }
  }

  return { state, open, close, setSlot, refreshOptions, load };
}
