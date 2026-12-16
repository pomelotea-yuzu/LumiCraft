// V3-03/1.2：窄窗收纳与专注查看的布局状态（纯函数，可单测）。
//
// 只管"哪些栏展开/收起、是否专注查看、进出时保存与恢复"，不碰编辑、取景数值本身
// （pan/zoom 由调用方在进出前后保持不变）。只在本窗口保存布局状态，不跨窗口/不入库。

export const NARROW_WIDTH = 1060;
export const VERY_NARROW_WIDTH = 760;

/** 初始布局：全展开、非专注。 */
export function initialLayout() {
  return {
    focus: false,
    panelCollapsed: false,
    stripCollapsed: false,
    saved: null,
  };
}

/**
 * 进入专注查看：保存当前展开状态，收起右栏与照片带。
 * 已处于专注时幂等；保存的快照不覆盖前一次（避免二次进入丢失原始状态）。
 */
export function enterFocus(layout) {
  if (layout.focus) return layout;
  return {
    focus: true,
    panelCollapsed: true,
    stripCollapsed: true,
    saved: {
      panelCollapsed: layout.panelCollapsed,
      stripCollapsed: layout.stripCollapsed,
    },
  };
}

/**
 * 退出专注查看：按进入前的展开状态恢复。
 * narrow=true（退出时窗口已变窄）则对照片带再套收纳规则——design「窗口已变窄则应用收纳规则」。
 */
export function exitFocus(layout, narrow = false) {
  if (!layout.focus) return layout;
  const saved = layout.saved ?? initialLayout();
  const restored = {
    focus: false,
    panelCollapsed: saved.panelCollapsed,
    stripCollapsed: saved.stripCollapsed,
    saved: null,
  };
  return narrow ? applyNarrowRules(restored, narrow) : restored;
}

/** 切换右栏收起；专注查看下不允许展开（要先退出专注）。 */
export function togglePanel(layout) {
  if (layout.focus) return layout;
  return { ...layout, panelCollapsed: !layout.panelCollapsed };
}

/** 切换照片带收起；专注查看下不允许展开。 */
export function toggleStrip(layout) {
  if (layout.focus) return layout;
  return { ...layout, stripCollapsed: !layout.stripCollapsed };
}

/**
 * 窗口尺寸变化时的收纳规则：
 * - 窄窗（<1060）：先收照片带；
 * - 很窄（<760）：右栏也收起；
 * 两者都可从文字入口再展开。专注查看不受影响（它自己全收）。
 * narrow 传实际窗口宽度（px）。
 */
export function applyNarrowRules(layout, width) {
  if (layout.focus) return layout;
  const stripCollapsed = width < NARROW_WIDTH ? true : layout.stripCollapsed;
  const panelCollapsed = width < VERY_NARROW_WIDTH ? true : layout.panelCollapsed;
  return { ...layout, stripCollapsed, panelCollapsed };
}

/** 布局是否可直接使用：专注查看下右栏/照片带必须收起。 */
export function isConsistent(layout) {
  if (!layout.focus) return true;
  return layout.panelCollapsed && layout.stripCollapsed;
}
