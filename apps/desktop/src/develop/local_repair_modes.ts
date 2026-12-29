// V4-16 · 局部与修复的画布模式与面板动作（严格 TS）。
// 浏览、范围取色、几何编辑、蒙版补擦、修复取源、修复落笔和修复保护互斥；
// 模式和目标共同决定提示、指针、覆盖和事件归属。
// 只承载界面状态与提示推导，不写像素；段构造与成像规则仍归各控制器与 Rust 服务。

export type LocalRepairMode =
  | "browse"
  | "geometry"
  | "maskRefine"
  | "maskProtection"
  | "rangeColorPick"
  | "repairPaint"
  | "repairSourcePick"
  | "repairProtectPaint";

export type ModeStatus = "idle" | "picking" | "waiting" | "candidate" | "adopted" | "failed";

export type RepairSelection = number | null;
export type RepairSourceTarget = number | "next";

export interface ModeSnapshot {
  tool: string;
  localTool: string;
  mode: LocalRepairMode;
  status: ModeStatus;
  maskDrawTarget: number | null;
  refineMode: boolean;
  paintMaskProtection: boolean;
  rangeColorPick: boolean;
  repairTool: string;
  repairSelection: RepairSelection;
  repairSourcePick: RepairSourceTarget | null;
  repairProtection: boolean;
}

interface ModeState {
  tool: string;
  localTool: string;
  status: ModeStatus;
  maskDrawTarget: number | null;
  refineMode: boolean;
  paintMaskProtection: boolean;
  rangeColorPick: boolean;
  repairTool: string;
  repairSelection: RepairSelection;
  repairSourcePick: RepairSourceTarget | null;
  repairProtection: boolean;
}

const DRAWING_LOCAL_TOOLS = new Set(["linear", "radial", "brush"]);

export function createModeState(): ModeState {
  return {
    tool: "view",
    localTool: "linear",
    status: "idle",
    maskDrawTarget: null,
    refineMode: false,
    paintMaskProtection: false,
    rangeColorPick: false,
    repairTool: "point",
    repairSelection: null,
    repairSourcePick: null,
    repairProtection: false,
  };
}

/** 当前互斥的画布模式；同一时刻只有一项生效。 */
export function deriveMode(state: ModeSnapshot): LocalRepairMode {
  if (state.rangeColorPick) return "rangeColorPick";
  if (state.tool === "repair") {
    if (state.repairProtection) return "repairProtectPaint";
    if (state.repairSourcePick != null) return "repairSourcePick";
    return "repairPaint";
  }
  if (state.tool === "gradient") {
    if (state.paintMaskProtection && state.maskDrawTarget != null) return "maskProtection";
    if (state.refineMode && state.maskDrawTarget != null) return "maskRefine";
    return "geometry";
  }
  return "browse";
}

function modeCursor(mode: LocalRepairMode): string {
  switch (mode) {
    case "rangeColorPick":
    case "repairSourcePick":
    case "maskProtection":
    case "maskRefine":
    case "repairProtectPaint":
    case "geometry":
    case "repairPaint":
      return "crosshair";
    default:
      return "";
  }
}

export interface LocalDescribeInput {
  localTool: string;
  mask: { id: number; name: string } | null;
  component: { id: number; kind: string; inverted?: boolean } | null;
  /** 旧局部选区（无命名蒙版时直接在画面拖出的临时范围）。 */
  region?: { id: number; kind: string; enabled?: boolean } | null;
  overlayLabel: string;
  maskDrawTarget: number | null;
  refineMode: boolean;
  paintMaskProtection: boolean;
  rangeColorPick: boolean;
  rangeKind: "color" | "luminance" | null;
  candidate: boolean;
  status: ModeStatus;
  statusText?: string;
}

export interface LocalContextText {
  toolLine: string;
  targetLine: string;
  actionLine: string;
  exitLine: string;
  badge: string;
}

const LOCAL_TOOL_NAMES: Record<string, string> = {
  linear: "线性渐变",
  radial: "径向渐变",
  brush: "画笔",
  person: "人物",
  subject: "选择主体",
  background: "选择背景",
  object: "点选物体",
  depth: "深度区间",
  sky: "选择天空",
  skin: "肤质",
  portrait: "逐人精修",
  makeup: "美妆",
  warp: "自动几何",
  liquify: "手动液化",
  refineLiquify: "自由液化",
  bodyShape: "脸形与身形",
};

export function localToolName(tool: string): string {
  return LOCAL_TOOL_NAMES[tool] ?? tool;
}

const STATUS_LABELS: Record<ModeStatus, string> = {
  idle: "已确认",
  picking: "取点中",
  waiting: "等待中",
  candidate: "候选待采用",
  adopted: "已确认",
  failed: "失败",
};

export function statusLabel(status: ModeStatus): string {
  return STATUS_LABELS[status] ?? "";
}

/** 「局部」上下文栏文案：工具名、当前对象、画布动作与退出方式。 */
export function describeLocal(input: LocalDescribeInput): LocalContextText {
  const toolName = localToolName(input.localTool);
  const drawing = input.maskDrawTarget != null;
  // 未开启蒙版绘制时，画面上刚拖出的临时选区才是当前操作对象；开启绘制则蒙版优先。
  const activeMask = input.mask && (drawing || !input.region) ? input.mask : null;
  const activeRegion = activeMask ? null : (input.region ?? null);
  const mode = input.rangeColorPick
    ? "rangeColorPick"
    : input.paintMaskProtection
      ? "maskProtection"
      : input.refineMode
        ? "maskRefine"
        : "geometry";
  let targetLine: string;
  if (activeMask) {
    const component = input.component
      ? ` · 组成区 #${input.component.id} ${input.component.kind}${input.component.inverted ? "（反选）" : ""}`
      : "";
    targetLine = `蒙版 #${activeMask.id} ${activeMask.name}${component}`;
  } else if (activeRegion) {
    targetLine = `选区 #${activeRegion.id} ${activeRegion.kind}${activeRegion.enabled === false ? " · 停用" : ""}`;
  } else {
    targetLine = "还没有调整范围";
  }
  let actionLine: string;
  let exitLine = "";
  if (mode === "rangeColorPick") {
    actionLine = "取点中：点击画面上的目标颜色；留白或无效像素不会替换当前样本。";
    exitLine = "Esc 或再次点击「颜色范围」取消取点。";
  } else if (mode === "maskProtection") {
    actionLine = drawing
      ? `正在为蒙版 #${input.maskDrawTarget} 涂画保护：全保护处保持原样。`
      : "绘制保护";
    exitLine = "Esc 或再次点击「绘制保护」退出保护画笔。";
  } else if (mode === "maskRefine") {
    actionLine = drawing
      ? `补擦模式：画笔在蒙版 #${input.maskDrawTarget} 上加画/擦除。`
      : "补擦模式";
    exitLine = "Esc 或再次点击「补擦模式」退出。";
  } else if (drawing) {
    actionLine = `正在蒙版 #${input.maskDrawTarget} 上绘制 ${toolName}；松手确认一笔。`;
    exitLine = "再次点击「退出蒙版绘制」或切换工具退出；空格临时平移。";
  } else if (activeMask && DRAWING_LOCAL_TOOLS.has(input.localTool)) {
    actionLine = `${toolName}：点「在选中蒙版上绘制」后，在画面上绘制范围。`;
  } else if (DRAWING_LOCAL_TOOLS.has(input.localTool)) {
    actionLine = activeRegion
      ? `${toolName}：拖动端点或重画范围；在下方调整局部参数。`
      : `在画面上拖出${toolName}范围开始；也可新建命名蒙版组合多个范围。`;
  } else if (input.rangeKind) {
    actionLine = `${input.rangeKind === "luminance" ? "亮度范围" : "颜色范围"}：${input.candidate ? "候选待采用或取消" : "调整阈值后生成候选"}`;
  } else {
    actionLine = `${toolName}：在下方工具面板操作，确认后加入命名蒙版。`;
  }
  const badge = input.statusText || statusLabel(input.status);
  return {
    toolLine: `局部 · ${toolName}`,
    targetLine,
    actionLine,
    exitLine,
    badge,
  };
}

export interface RepairDescribeInput {
  repairTool: string;
  targetLabel: string | null;
  sourcePick: RepairSourceTarget | null;
  repairProtection: boolean;
  cloneNeedsSource: boolean;
  sourceText: string;
  status: ModeStatus;
  statusText?: string;
}

export interface RepairContextText {
  toolLine: string;
  targetLine: string;
  actionLine: string;
  exitLine: string;
  badge: string;
  needsSource: boolean;
}

const REPAIR_TOOL_NAMES: Record<string, string> = {
  point: "点修",
  brush: "修复画笔",
  clone: "仿制图章",
  area: "区域修补",
};

export function repairToolName(tool: string): string {
  return REPAIR_TOOL_NAMES[tool] ?? tool;
}

/** 「修复」上下文栏文案：当前工具、作用对象、来源条件与下一步。 */
export function describeRepair(input: RepairDescribeInput): RepairContextText {
  const toolName = repairToolName(input.repairTool);
  const target = input.targetLabel ? `已选 ${input.targetLabel}` : "下一处（新落笔）";
  const picking = input.sourcePick != null;
  const pickTarget = input.sourcePick === "next" || input.sourcePick == null
    ? "下一处"
    : `#${input.sourcePick}`;
  const needsSource = Boolean(input.cloneNeedsSource && !picking && input.repairTool === "clone");
  let actionLine: string;
  let exitLine: string;
  if (picking) {
    actionLine = `取源中：点击画面为${pickTarget}指定取样点；取源不写历史。`;
    exitLine = "Esc 或再次点击「指定取样」取消取源。";
  } else if (input.repairProtection) {
    actionLine = "绘制保护：在画面上补画或擦除保护范围；全保护处保留之前像素。";
    exitLine = "Esc 或再次点击「绘制保护」退出保护画笔。";
  } else if (input.cloneNeedsSource) {
    actionLine = "仿制图章需要先指定取样：点「指定取样」或在画面按住 Option 点取，再落笔。";
    exitLine = "未取源时不会生成默认偏移的仿制修复。";
  } else {
    actionLine = `${toolName}：在画面上落笔；来源 ${input.sourceText}。`;
    exitLine = "Esc 取消未完成一笔；切换工具会退出当前操作。";
  }
  return {
    toolLine: `修复 · ${toolName}`,
    targetLine: `${target} · ${picking ? "待选源" : input.sourceText}`,
    actionLine,
    exitLine,
    badge: input.statusText || statusLabel(input.status),
    needsSource,
  };
}

export interface EscapeResult {
  handled: boolean;
  action: "rangePick" | "repairSourcePick" | "repairProtection" | "maskProtection" | "refine" | "none";
  message: string;
}

export interface ResetOptions {
  /** 包括蒙版绘制目标在内全部清除（换片/切版/进对照等）。 */
  includeDrawTarget?: boolean;
}

export interface LocalRepairModes {
  snapshot(): ModeSnapshot;
  cursor(tempHand: boolean): string;
  setTool(tool: string): void;
  setLocalTool(tool: string): void;
  setRepairTool(kind: string): void;
  selectMask(maskId: number | null): void;
  enterMaskDraw(maskId: number): void;
  exitMaskDraw(): void;
  setRefine(on: boolean): { ok: boolean; reason?: string };
  setMaskProtection(on: boolean, maskId?: number | null): { ok: boolean; reason?: string };
  enterColorRangePick(): { ok: boolean; reason?: string };
  exitColorRangePick(): void;
  beginRepairSourcePick(target: RepairSourceTarget): { ok: boolean; reason?: string };
  endRepairSourcePick(): void;
  setRepairSelection(id: RepairSelection): void;
  setRepairProtection(on: boolean): { ok: boolean; reason?: string };
  setStatus(status: ModeStatus): void;
  resetTransient(): void;
  resetAll(): void;
  escape(): EscapeResult;
  releaseUnsettled(): boolean;
}

/**
 * 创建局部/修复共用的画布模式控制器。所有切换都先解除旧模式，
 * 保证同一时刻只有一个画布意图持有事件与指针。
 */
export function createLocalRepairModes(): LocalRepairModes {
  const state = createModeState();

  function view(): ModeSnapshot {
    return {
      tool: state.tool,
      localTool: state.localTool,
      mode: deriveMode(state as unknown as ModeSnapshot),
      status: state.status,
      maskDrawTarget: state.maskDrawTarget,
      refineMode: state.refineMode,
      paintMaskProtection: state.paintMaskProtection,
      rangeColorPick: state.rangeColorPick,
      repairTool: state.repairTool,
      repairSelection: state.repairSelection,
      repairSourcePick: state.repairSourcePick,
      repairProtection: state.repairProtection,
    };
  }

  function clearRange() {
    state.rangeColorPick = false;
  }

  function clearRepairPick() {
    state.repairSourcePick = null;
  }

  function clearTransient() {
    state.rangeColorPick = false;
    state.repairSourcePick = null;
    state.repairProtection = false;
    state.refineMode = false;
    state.paintMaskProtection = false;
    state.status = "idle";
  }

  return {
    snapshot: view,

    cursor(tempHand: boolean): string {
      if (tempHand) return "grab";
      return modeCursor(view().mode);
    },

    setTool(tool: string): void {
      state.tool = tool;
      clearTransient();
      if (tool !== "gradient") {
        state.maskDrawTarget = null;
        state.refineMode = false;
        state.paintMaskProtection = false;
      }
      if (tool !== "repair") {
        state.repairSourcePick = null;
        state.repairProtection = false;
      }
    },

    setLocalTool(tool: string): void {
      state.localTool = tool;
      clearRangeAndRepairPick();
      state.refineMode = false;
      state.paintMaskProtection = false;
      state.status = "idle";
      if (!DRAWING_LOCAL_TOOLS.has(tool)) state.maskDrawTarget = null;
    },

    setRepairTool(kind: string): void {
      state.repairTool = kind;
      clearRepairPick();
      state.repairProtection = false;
      state.rangeColorPick = false;
      state.status = "idle";
    },

    selectMask(maskId: number | null): void {
      if (state.maskDrawTarget != null) state.maskDrawTarget = maskId;
      if (maskId == null) {
        state.refineMode = false;
        state.paintMaskProtection = false;
      }
    },

    enterMaskDraw(maskId: number): void {
      state.maskDrawTarget = maskId;
      state.refineMode = false;
      state.paintMaskProtection = false;
      state.rangeColorPick = false;
      state.repairSourcePick = null;
      state.repairProtection = false;
      state.status = "idle";
    },

    exitMaskDraw(): void {
      state.maskDrawTarget = null;
      state.refineMode = false;
      state.paintMaskProtection = false;
      state.status = "idle";
    },

    setRefine(on: boolean): { ok: boolean; reason?: string } {
      if (on && state.maskDrawTarget == null) {
        return { ok: false, reason: "先开启蒙版绘制再使用补擦模式" };
      }
      state.refineMode = on;
      if (on) state.paintMaskProtection = false;
      state.status = on ? "idle" : "idle";
      return { ok: true };
    },

    setMaskProtection(on: boolean, maskId?: number | null): { ok: boolean; reason?: string } {
      if (on) {
        const id = maskId ?? state.maskDrawTarget;
        if (id == null) return { ok: false, reason: "先选中一张蒙版再绘制保护" };
        state.maskDrawTarget = id;
        state.paintMaskProtection = true;
        state.refineMode = false;
        state.rangeColorPick = false;
        state.repairSourcePick = null;
        state.repairProtection = false;
      } else {
        state.paintMaskProtection = false;
      }
      state.status = "idle";
      return { ok: true };
    },

    enterColorRangePick(): { ok: boolean; reason?: string } {
      if (state.tool !== "gradient") {
        return { ok: false, reason: "先进入「局部」再取色" };
      }
      state.rangeColorPick = true;
      state.maskDrawTarget = null;
      state.refineMode = false;
      state.paintMaskProtection = false;
      state.repairSourcePick = null;
      state.repairProtection = false;
      state.status = "picking";
      return { ok: true };
    },

    exitColorRangePick(): void {
      state.rangeColorPick = false;
      if (state.status === "picking") state.status = "idle";
    },

    beginRepairSourcePick(target: RepairSourceTarget): { ok: boolean; reason?: string } {
      if (state.tool !== "repair") {
        return { ok: false, reason: "先进入「修复」再取源" };
      }
      state.repairSourcePick = target;
      state.repairProtection = false;
      state.rangeColorPick = false;
      state.status = "picking";
      return { ok: true };
    },

    endRepairSourcePick(): void {
      state.repairSourcePick = null;
      if (state.status === "picking") state.status = "idle";
    },

    setRepairSelection(id: RepairSelection): void {
      const previous = state.repairSelection;
      state.repairSelection = id;
      if (state.repairSourcePick != null && previous !== id) {
        const pick = state.repairSourcePick;
        if (pick === "next" && id != null) {
          // 改选既有项后，原本为「下一处」的取源不再适用。
          state.repairSourcePick = null;
          if (state.status === "picking") state.status = "idle";
        } else if (typeof pick === "number" && pick !== id) {
          state.repairSourcePick = null;
          if (state.status === "picking") state.status = "idle";
        }
      }
    },

    setRepairProtection(on: boolean): { ok: boolean; reason?: string } {
      if (on) {
        if (state.repairSelection == null) {
          return { ok: false, reason: "先选中一处修复再绘制保护" };
        }
        state.repairProtection = true;
        state.repairSourcePick = null;
        state.rangeColorPick = false;
      } else {
        state.repairProtection = false;
      }
      state.status = "idle";
      return { ok: true };
    },

    setStatus(status: ModeStatus): void {
      state.status = status;
    },

    resetTransient(): void {
      state.rangeColorPick = false;
      state.repairSourcePick = null;
      state.repairProtection = false;
      state.refineMode = false;
      state.paintMaskProtection = false;
      state.status = "idle";
    },

    resetAll(): void {
      clearTransient();
      state.maskDrawTarget = null;
      state.repairSelection = null;
      state.repairProtection = false;
    },

    escape(): EscapeResult {
      if (state.rangeColorPick) {
        state.rangeColorPick = false;
        if (state.status === "picking") state.status = "idle";
        return { handled: true, action: "rangePick", message: "已取消颜色取点" };
      }
      if (state.repairSourcePick != null) {
        state.repairSourcePick = null;
        if (state.status === "picking") state.status = "idle";
        return { handled: true, action: "repairSourcePick", message: "已取消取源" };
      }
      if (state.repairProtection) {
        state.repairProtection = false;
        return { handled: true, action: "repairProtection", message: "已退出保护画笔" };
      }
      if (state.paintMaskProtection) {
        state.paintMaskProtection = false;
        return { handled: true, action: "maskProtection", message: "已退出蒙版保护画笔" };
      }
      if (state.refineMode) {
        state.refineMode = false;
        return { handled: true, action: "refine", message: "已退出补擦模式" };
      }
      return { handled: false, action: "none", message: "" };
    },

    releaseUnsettled(): boolean {
      let changed = false;
      if (state.rangeColorPick) {
        state.rangeColorPick = false;
        changed = true;
      }
      if (state.repairSourcePick != null) {
        state.repairSourcePick = null;
        changed = true;
      }
      if (changed && state.status === "picking") state.status = "idle";
      return changed;
    },
  };

  function clearRangeAndRepairPick() {
    clearRange();
    clearRepairPick();
  }
}
