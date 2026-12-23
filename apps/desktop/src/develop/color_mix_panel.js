// C06 T10：右栏颜色混合面板。八个具名色域各有三轴；控件值一律从**候选文档**回读。
// 这里只做两件事：纯模型运算（回读、钳制、单轴替换、中性判定），以及建 DOM 控件。
// 线上补丁由生产页发：kind="mix" + band + adjust（null 表示重置该色域）。
//
// 与 Rust 侧同一套约束（设计 §D2）：色相 ±30°、饱和度／明度 ±100，全部整数；
// 八色域固定顺序与 core::HueBand::ALL 一致，色相中心仅供界面辨认，不参与计算。

export const HUE_LIMIT = 30;
export const AXIS_LIMIT = 100;

export const BANDS = [
  { id: "red", label: "红", center: 0 },
  { id: "orange", label: "橙", center: 30 },
  { id: "yellow", label: "黄", center: 60 },
  { id: "green", label: "绿", center: 120 },
  { id: "cyan", label: "青", center: 180 },
  { id: "blue", label: "蓝", center: 240 },
  { id: "purple", label: "紫", center: 280 },
  { id: "magenta", label: "洋红", center: 320 },
];

export const AXES = [
  { id: "hueShift", label: "色相", min: -HUE_LIMIT, max: HUE_LIMIT, unit: "°" },
  { id: "saturation", label: "饱和度", min: -AXIS_LIMIT, max: AXIS_LIMIT, unit: "" },
  { id: "lightness", label: "明度", min: -AXIS_LIMIT, max: AXIS_LIMIT, unit: "" },
];

/** 存档是 snake_case，线上回显可能已经 camelCase；两边都认，但只在这里认一次。 */
const clampAxis = (axis, value) => {
  const spec = AXES.find((item) => item.id === axis) ?? AXES[1];
  const numeric = Number.isFinite(value) ? value : 0;
  return Math.max(spec.min, Math.min(spec.max, Math.round(numeric)));
};

function readAdjust(stored) {
  return {
    hueShift: clampAxis("hueShift", stored?.hueShift ?? stored?.hue_shift ?? 0),
    saturation: clampAxis("saturation", stored?.saturation ?? 0),
    lightness: clampAxis("lightness", stored?.lightness ?? 0),
  };
}

/** `document.color_mix.<band>` → 三轴整数；缺省、null、越界一律回中性／夹住。 */
export function adjustOf(document, band) {
  const mix = document?.colorMix ?? document?.color_mix ?? {};
  return readAdjust(mix[band]);
}

/** 三轴全零：该色域不参与，线上可发 null（与 Rust 的 NEUTRAL 同义）。 */
export function isNeutral(adjust) {
  return (
    adjust?.hueShift === 0 && adjust?.saturation === 0 && adjust?.lightness === 0
  );
}

/**
 * 从文档回读当前色域，只替换指定轴。另两轴与其余七个色域原样保留。
 * 返回的是可序列化的线上形态（camelCase），不带着文档的其它字段。
 */
export function adjustWithAxis(document, band, axis, value) {
  const base = adjustOf(document, band);
  return { ...base, [axis]: clampAxis(axis, value) };
}

/** 整组重置：八个色域全中性。 */
export function neutralAdjust() {
  return { hueShift: 0, saturation: 0, lightness: 0 };
}

/**
 * 建颜色混合面板。`handlers.onBind(input, axis, readout)` 由生产页接现有滑块手势；
 * 第三参数就是精调输入框——显示与手工填写只用这一个控件，不另设读数。
 * 数值精调走 `onAxisChange(band, axis, value)`（一次确认），复位同批提交交给生产页。
 */
export function createColorMixPanel(doc, handlers = {}) {
  const disposers = [];
  const win = typeof window !== "undefined" ? window : null;
  const root = doc.createElement("section");
  root.className = "mix-panel";
  root.dataset.testid = "color-mix-panel";

  const title = doc.createElement("h4");
  title.className = "mix-title";
  title.textContent = "颜色混合";
  root.appendChild(title);

  const tabs = doc.createElement("div");
  tabs.className = "mix-tabs";
  const tabButtons = new Map();
  for (const band of BANDS) {
    const button = doc.createElement("button");
    button.type = "button";
    button.textContent = band.label;
    button.dataset.band = band.id;
    button.title = `色相中心 ${band.center}°`;
    button.addEventListener("click", () => selectBand(band.id));
    tabs.appendChild(button);
    tabButtons.set(band.id, button);
  }
  root.appendChild(tabs);

  const rows = doc.createElement("div");
  rows.className = "mix-rows";
  const controls = new Map();
  for (const axis of AXES) {
    const row = doc.createElement("label");
    row.className = "mix-row";
    row.dataset.axis = axis.id;
    row.dataset.testid = `mix-axis-${axis.id}`;

    const name = doc.createElement("span");
    name.className = "mix-name";
    name.textContent = axis.label;

    const input = doc.createElement("input");
    input.type = "range";
    input.min = String(axis.min);
    input.max = String(axis.max);
    input.step = "1";
    input.value = "0";
    input.dataset.axis = axis.id;
    input.setAttribute("aria-label", `${axis.label}滑块`);

    const number = doc.createElement("input");
    number.type = "number";
    number.min = String(axis.min);
    number.max = String(axis.max);
    number.step = "1";
    number.value = "0";
    number.className = "mix-number";
    number.dataset.axis = axis.id;
    number.setAttribute("aria-label", `${axis.label}精调`);
    number.addEventListener("change", () => {
      if (disabled) return;
      editingNumber = false;
      // 越界输入先按文档口径夹住再显示，不能让控件停在文档里没有的值上。
      number.value = String(clampAxis(axis.id, Number(number.value)));
      handlers.onAxisChange?.(band, axis.id, Number(number.value));
    });
    number.addEventListener("focus", () => { editingNumber = true; });
    number.addEventListener("blur", () => {
      editingNumber = false;
      dragging = false;
    });

    const reset = doc.createElement("button");
    reset.type = "button";
    reset.className = "mix-axis-reset";
    reset.textContent = "↺";
    reset.setAttribute("aria-label", `${axis.label}复位`);
    reset.addEventListener("click", () => {
      if (disabled) return;
      handlers.onAxisChange?.(band, axis.id, 0);
    });

    // 拖动中不改写 value：浏览器正在按指针移动滑块，回读旧文档会抢走用户的手。
    input.addEventListener("pointerdown", () => { dragging = true; });
    input.addEventListener("keydown", () => { dragging = true; });
    input.addEventListener("keyup", () => { dragging = false; });
    input.addEventListener("blur", () => { dragging = false; });
    const endDrag = () => { dragging = false; };
    win?.addEventListener?.("pointerup", endDrag);
    win?.addEventListener?.("pointercancel", endDrag);
    disposers.push(() => {
      win?.removeEventListener?.("pointerup", endDrag);
      win?.removeEventListener?.("pointercancel", endDrag);
    });

    row.append(name, input, number, reset);
    rows.appendChild(row);
    controls.set(axis.id, { input, number, reset });
    const cleanup = handlers.onBind?.(input, axis.id, number);
    if (typeof cleanup === "function") disposers.push(cleanup);
  }
  root.appendChild(rows);

  const actions = doc.createElement("div");
  actions.className = "mix-actions";
  const resetBand = doc.createElement("button");
  resetBand.type = "button";
  resetBand.textContent = "重置此色域";
  resetBand.addEventListener("click", () => {
    if (disabled) return;
    handlers.onResetBand?.(band);
  });
  const resetAll = doc.createElement("button");
  resetAll.type = "button";
  resetAll.textContent = "重置整组";
  resetAll.addEventListener("click", () => {
    if (disabled) return;
    handlers.onResetAll?.();
  });
  actions.append(resetBand, resetAll);
  root.appendChild(actions);

  let band = BANDS[0].id;
  let disabled = false;
  let dragging = false;
  let editingNumber = false;
  // 唯一事实来源：候选文档。切换色域与补丁回读都重新取值，不沿用上一屏的控件值。
  let document_ = {};

  function selectBand(id) {
    band = id;
    render();
  }

  function render() {
    for (const [id, button] of tabButtons) {
      button.dataset.active = id === band ? "1" : "0";
      button.disabled = disabled;
    }
    const adjust = adjustOf(document_, band);
    for (const axis of AXES) {
      const { input, number, reset } = controls.get(axis.id);
      const value = adjust[axis.id];
      if (!dragging && doc.activeElement !== input) input.value = String(value);
      if (!editingNumber) number.value = String(value);
      input.disabled = disabled;
      number.disabled = disabled;
      reset.disabled = disabled;
    }
    resetBand.disabled = disabled;
    resetAll.disabled = disabled;
  }

  /** 从候选文档回读：拖动不打断指针，其余时刻（补丁、确认、撤销、切图）以文档为准。 */
  function setDocument(nextDocument) {
    document_ = nextDocument ?? {};
    render();
  }

  function setDisabled(flag) {
    disabled = Boolean(flag);
    render();
  }

  render();
  let disposed = false;
  function dispose() {
    if (disposed) return;
    disposed = true;
    for (const fn of disposers.reverse()) fn();
    disposers.length = 0;
  }

  return { root, setDocument, setDisabled, band: () => band, dispose };
}
