// C06 T09：点曲线编辑器。图形与点值都从**候选文档**回读，本模块只做两件事：
// 1) 纯模型运算（增删点、拖动钳制），可被 node:test 直接跑；
// 2) 把模型画成一个 SVG 控件，交互回调交给生产页去发补丁。
//
// 与 Rust 侧同一套约束（设计 §D2）：每通道 2–16 点、x/y 是 0…4096 的整数刻度、
// 端点 x 固定在 0 与 4096（y 可调）、内部 x 严格递增、点间线性。

export const TICKS = 4096;
export const MIN_POINTS = 2;
export const MAX_POINTS = 16;

export const CHANNELS = [
  { id: "rgb", label: "总通道" },
  { id: "red", label: "R" },
  { id: "green", label: "G" },
  { id: "blue", label: "B" },
];

/** 单位线：端点固定，中间线性。 */
export function identityCurve() {
  return [
    { x: 0, y: 0 },
    { x: TICKS, y: TICKS },
  ];
}

const clampTick = (value, min, max) =>
  Math.max(min, Math.min(max, Math.round(Number.isFinite(value) ? value : min)));

/** 文档里的 `curves.<channel>` → 控制点数组。缺省／null 一律回单位线。 */
export function pointsOf(document, channel) {
  const curves = document?.curves ?? {};
  const stored = curves[channel];
  const points = stored?.points;
  if (!Array.isArray(points) || points.length < MIN_POINTS) return identityCurve();
  return points.map((point) => ({
    x: clampTick(point.x, 0, TICKS),
    y: clampTick(point.y, 0, TICKS),
  }));
}

/** 单位线判定：与 `[[0,0],[4096,4096]]` 逐点相同（重置时发 `null` 而不是两点线）。 */
export function isIdentity(points) {
  return (
    points.length === 2 &&
    points[0].x === 0 &&
    points[0].y === 0 &&
    points[1].x === TICKS &&
    points[1].y === TICKS
  );
}

/** 段内线性插值：点击画布新增点时用它取 y，画面不跳。 */
export function sampleY(points, x) {
  const tick = clampTick(x, 0, TICKS);
  for (let index = 0; index < points.length - 1; index += 1) {
    const a = points[index];
    const b = points[index + 1];
    if (tick >= a.x && tick <= b.x) {
      const span = b.x - a.x;
      if (span <= 0) return a.y;
      return Math.round(a.y + ((b.y - a.y) * (tick - a.x)) / span);
    }
  }
  return points[points.length - 1]?.y ?? 0;
}

/**
 * 在 `x` 处插入一个点（y 缺省取当前曲线值）。端点区间内不允许重复 x：
 * 已有同 x 时直接返回原数组，避免"点了一个看不见的点"。
 */
export function addPoint(points, x, y = null) {
  if (points.length >= MAX_POINTS) return points;
  // 端点位置不放点：x 必须严格落在 (0, 4096) 内
  if (!Number.isFinite(x) || x <= 0 || x >= TICKS) return points;
  const tick = clampTick(x, 1, TICKS - 1);
  if (points.some((point) => point.x === tick)) return points;
  const value = y === null ? sampleY(points, tick) : clampTick(y, 0, TICKS);
  const next = [...points, { x: tick, y: value }].sort((a, b) => a.x - b.x);
  return next;
}

/**
 * 移动第 `index` 个点。端点 x 不可动（y 可动），内部点 x 被前后邻点夹住（留 1 刻度），
 * y 夹在 0…4096。返回新数组，不改入参。
 */
export function movePoint(points, index, x, y) {
  if (index < 0 || index >= points.length) return points;
  const next = points.map((point) => ({ ...point }));
  const isFirst = index === 0;
  const isLast = index === points.length - 1;
  const lower = isFirst ? 0 : next[index - 1].x + 1;
  const upper = isLast ? TICKS : next[index + 1].x - 1;
  next[index].x = isFirst ? 0 : isLast ? TICKS : clampTick(x, lower, upper);
  next[index].y = clampTick(y, 0, TICKS);
  return next;
}

/** 删除内部点；端点与少于三个点时不删（至少留两个端点）。 */
export function removePoint(points, index) {
  if (index <= 0 || index >= points.length - 1) return points;
  if (points.length <= MIN_POINTS) return points;
  return points.filter((_, position) => position !== index);
}

/** 选择"离给定刻度最近的点"，用于数值输入或键盘精调。 */
export function nearestIndex(points, x) {
  let best = 0;
  let distance = Infinity;
  points.forEach((point, index) => {
    const gap = Math.abs(point.x - x);
    if (gap < distance) {
      distance = gap;
      best = index;
    }
  });
  return best;
}

const SVG_NS = "http://www.w3.org/2000/svg";

function el(doc, tag, attrs = {}) {
  const node = doc.createElementNS(SVG_NS, tag);
  for (const [key, value] of Object.entries(attrs)) node.setAttribute(key, String(value));
  return node;
}

/** 刻度 → SVG 坐标（y 轴翻转：高输出在上方）。 */
export const toSvg = (x, y) => ({ x, y: TICKS - y });

/** SVG 坐标 → 刻度。 */
export function fromSvg(point) {
  return {
    x: clampTick(point.x, 0, TICKS),
    y: clampTick(TICKS - point.y, 0, TICKS),
  };
}

/**
 * 建曲线控件。`handlers.onChange(points, {commit})` 由生产页发补丁；
 * `handlers.onReset(channel)` 重置单通道；`handlers.onResetAll()` 重置四通道。
 */
export function createCurveEditor(doc, handlers = {}) {
  const root = doc.createElement("section");
  root.className = "curve-editor";
  root.dataset.testid = "curve-editor";

  const title = doc.createElement("h4");
  title.className = "curve-title";
  title.textContent = "点曲线";
  root.appendChild(title);

  const tabs = doc.createElement("div");
  tabs.className = "curve-tabs";
  const tabButtons = new Map();
  for (const channel of CHANNELS) {
    const button = doc.createElement("button");
    button.type = "button";
    button.textContent = channel.label;
    button.dataset.channel = channel.id;
    button.addEventListener("click", () => selectChannel(channel.id));
    tabs.appendChild(button);
    tabButtons.set(channel.id, button);
  }
  root.appendChild(tabs);

  const svg = el(doc, "svg", {
    viewBox: `0 0 ${TICKS} ${TICKS}`,
    class: "curve-graph",
    role: "img",
    "aria-label": "点曲线：点击空白加点，拖动点调整，双击删除",
  });
  // 网格与参考线
  for (const tick of [1024, 2048, 3072]) {
    svg.appendChild(el(doc, "line", { x1: tick, y1: 0, x2: tick, y2: TICKS, class: "curve-grid" }));
    svg.appendChild(el(doc, "line", { x1: 0, y1: tick, x2: TICKS, y2: tick, class: "curve-grid" }));
  }
  svg.appendChild(el(doc, "line", { x1: 0, y1: TICKS, x2: TICKS, y2: 0, class: "curve-diagonal" }));
  // V3-08：取样定位竖线，只标输入编码值，不参与曲线点、不写历史。
  const sampleLine = el(doc, "line", { class: "curve-sample-line", x1: 0, y1: 0, x2: 0, y2: TICKS, hidden: "hidden" });
  svg.appendChild(sampleLine);
  const polyline = el(doc, "polyline", { class: "curve-line", fill: "none" });
  svg.appendChild(polyline);
  const dots = el(doc, "g", { class: "curve-points" });
  svg.appendChild(dots);
  root.appendChild(svg);

  const readout = doc.createElement("div");
  readout.className = "curve-readout";
  const xLabel = doc.createElement("label");
  xLabel.textContent = "输入 ";
  const xInput = doc.createElement("input");
  xInput.type = "number";
  xInput.min = "0";
  xInput.max = String(TICKS);
  xInput.step = "1";
  xInput.className = "curve-x";
  const yLabel = doc.createElement("label");
  yLabel.textContent = "输出 ";
  const yInput = doc.createElement("input");
  yInput.type = "number";
  yInput.min = "0";
  yInput.max = String(TICKS);
  yInput.step = "1";
  yInput.className = "curve-y";
  xLabel.appendChild(xInput);
  yLabel.appendChild(yInput);
  readout.appendChild(xLabel);
  readout.appendChild(yLabel);
  root.appendChild(readout);

  const actions = doc.createElement("div");
  actions.className = "curve-actions";
  const removeBtn = doc.createElement("button");
  removeBtn.type = "button";
  removeBtn.textContent = "删除点";
  const resetBtn = doc.createElement("button");
  resetBtn.type = "button";
  resetBtn.textContent = "重置通道";
  const resetAllBtn = doc.createElement("button");
  resetAllBtn.type = "button";
  resetAllBtn.textContent = "全部重置";
  actions.append(removeBtn, resetBtn, resetAllBtn);
  root.appendChild(actions);

  let channel = "rgb";
  let selected = 0;
  let dragging = false;
  let disabled = false;
  let sampleTick = null; // V3-08：画面取样在横轴的标记刻度，null 表示无标记
  // 唯一事实来源：候选文档。切换通道必须**从同一份文档重新取**，不能沿用上一个通道的点。
  let document_ = {};
  let points = identityCurve();

  function commitPoints(next, { commit }) {
    points = next;
    selected = Math.min(selected, points.length - 1);
    render();
    handlers.onChange?.(next, { commit });
  }

  function selectChannel(id) {
    channel = id;
    selected = 0;
    points = pointsOf(document_, channel);
    render();
  }

  function render() {
    for (const [id, button] of tabButtons) {
      button.dataset.active = id === channel ? "1" : "0";
      button.disabled = disabled;
    }
    // V3-08：取样竖线只标输入编码值，不与曲线点混在一起、不写历史。
    if (sampleTick === null) {
      sampleLine.setAttribute("visibility", "hidden");
    } else {
      sampleLine.setAttribute("visibility", "visible");
      sampleLine.setAttribute("x1", String(sampleTick));
      sampleLine.setAttribute("x2", String(sampleTick));
    }
    const svgPoints = points.map((point) => `${point.x},${TICKS - point.y}`).join(" ");
    polyline.setAttribute("points", svgPoints);
    dots.replaceChildren();
    points.forEach((point, index) => {
      const dot = el(doc, "circle", {
        cx: point.x,
        cy: TICKS - point.y,
        r: index === selected ? 96 : 72,
        class: "curve-point",
        "data-index": index,
        tabindex: disabled ? -1 : 0,
        role: "button",
        "aria-label": `第 ${index + 1} 点，输入 ${point.x}，输出 ${point.y}`,
      });
      if (index === selected) dot.dataset.selected = "1";
      dots.appendChild(dot);
    });
    const point = points[Math.min(selected, points.length - 1)];
    xInput.value = String(point.x);
    xInput.disabled = disabled || selected === 0 || selected === points.length - 1;
    yInput.value = String(point.y);
    yInput.disabled = disabled;
    removeBtn.disabled = disabled || selected === 0 || selected === points.length - 1 || points.length <= MIN_POINTS;
    resetBtn.disabled = disabled;
    resetAllBtn.disabled = disabled;
  }

  function tickFromEvent(event) {
    const rect = svg.getBoundingClientRect();
    const scaleX = TICKS / Math.max(rect.width, 1);
    const scaleY = TICKS / Math.max(rect.height, 1);
    return fromSvg({
      x: (event.clientX - rect.left) * scaleX,
      y: (event.clientY - rect.top) * scaleY,
    });
  }

  svg.addEventListener("pointerdown", (event) => {
    if (disabled) return;
    const target = event.target.closest?.("circle[data-index]");
    if (target) {
      selected = Number(target.dataset.index);
      dragging = true;
      svg.setPointerCapture?.(event.pointerId);
      render();
      return;
    }
    const tick = tickFromEvent(event);
    const next = addPoint(points, tick.x, tick.y);
    if (next === points) {
      // 已满 16 点或点在最靠近端点的位置上：选中最近的，不制造半个点
      selected = nearestIndex(points, tick.x);
      render();
      return;
    }
    selected = next.findIndex((point) => point.x === tick.x);
    dragging = true;
    svg.setPointerCapture?.(event.pointerId);
    commitPoints(next, { commit: false });
  });

  svg.addEventListener("pointermove", (event) => {
    if (!dragging || disabled) return;
    const tick = tickFromEvent(event);
    const next = movePoint(points, selected, tick.x, tick.y);
    commitPoints(next, { commit: false });
  });

  const endDrag = () => {
    if (!dragging) return;
    dragging = false;
    handlers.onCommit?.();
  };
  svg.addEventListener("pointerup", endDrag);
  // 取消与松手分开（UI01 D3 / review P2）：pointercancel 不确认草稿，整笔作废回确认文档
  svg.addEventListener("pointercancel", () => {
    if (!dragging) return;
    dragging = false;
    handlers.onCancel?.();
  });

  svg.addEventListener("dblclick", (event) => {
    if (disabled) return;
    const target = event.target.closest?.("circle[data-index]");
    if (!target) return;
    const index = Number(target.dataset.index);
    const next = removePoint(points, index);
    if (next === points) return;
    selected = Math.min(index, next.length - 1);
    commitPoints(next, { commit: true });
  });

  xInput.addEventListener("change", () => {
    if (disabled) return;
    const next = movePoint(points, selected, Number(xInput.value), points[selected].y);
    commitPoints(next, { commit: true });
  });
  yInput.addEventListener("change", () => {
    if (disabled) return;
    const next = movePoint(points, selected, points[selected].x, Number(yInput.value));
    commitPoints(next, { commit: true });
  });

  removeBtn.addEventListener("click", () => {
    if (disabled) return;
    const next = removePoint(points, selected);
    if (next === points) return;
    selected = Math.min(selected, next.length - 1);
    commitPoints(next, { commit: true });
  });
  resetBtn.addEventListener("click", () => {
    if (disabled) return;
    handlers.onReset?.(channel);
  });
  resetAllBtn.addEventListener("click", () => {
    if (disabled) return;
    handlers.onResetAll?.();
  });

  /** 从候选文档回读：拖动中不打断用户的手，其余时刻一律以文档为准。 */
  function setDocument(nextDocument) {
    document_ = nextDocument ?? {};
    if (dragging) return;
    points = pointsOf(document_, channel);
    if (selected >= points.length) selected = points.length - 1;
    render();
  }

  function setDisabled(flag) {
    disabled = Boolean(flag);
    render();
  }

  /** V3-08：设置/清除画面取样标记（仅查看状态）。 */
  function setSampleTick(tick) {
    sampleTick = Number.isFinite(tick) ? Math.max(0, Math.min(TICKS, Math.round(tick))) : null;
    render();
  }

  render();
  return { root, setDocument, setDisabled, setSampleTick, channel: () => channel };
}
