// V4-15 · 景深与动态模糊控制器（严格 TS）。
//
// 沿用「风格 → 景深与模糊」、工具查找与共用参数行；参数行提供名称、滑杆、
// 可编辑精确值、单位与单项复位。状态回执按激活身份与请求代次接纳，
// 迟到的另一张照片或另一个版本的响应不得改写当前面板。

import { createParamRow } from "../shared/param_row.js";
import type { ParamItem, ParamRow } from "../shared/param_row.js";
import type { GestureController } from "./gesture_controller.js";

export interface BlurCoverageState {
  mode: "whole" | "local";
  cover?: { object_id: string; develop_prefix: string } | null;
  invert: boolean;
  refine: {
    edge: { inset: number; smooth: number; feather: number };
    strokes: unknown[];
  };
}

export interface DofCorrectionState {
  kind: "foreground" | "background" | "clear" | "erase";
  stroke?: unknown;
  coverage?: BlurCoverageState | null;
}

export interface DepthOfFieldState {
  enabled: boolean;
  source: "auto" | "manual";
  focus_x: number;
  focus_y: number;
  focus_depth: number;
  far_width: number;
  near_width: number;
  transition: number;
  foreground_strength: number;
  background_strength: number;
  bokeh_shape: "circle" | "hexagon";
  corrections: DofCorrectionState[];
  depth_ref?: unknown | null;
  range: BlurCoverageState;
  protection: BlurCoverageState;
}

export interface MotionBlurState {
  enabled: boolean;
  mode: "directional" | "radial";
  angle_degrees: number;
  center_x: number;
  center_y: number;
  length: number;
  falloff: number;
  range: BlurCoverageState;
  protection: BlurCoverageState;
}

export interface PhotoBlurSegmentState {
  version: number;
  depth?: DepthOfFieldState | null;
  motion?: MotionBlurState | null;
}

export interface LensBlurState {
  enabled: boolean;
  strength_percent: number;
}

export interface PhotoBlurStatus {
  photoBlur: PhotoBlurSegmentState | null;
  providerAvailable: boolean;
  lensBlur?: LensBlurState | null;
  lensActive?: boolean;
}

export type BlurWhich = "dof" | "motion";

/** V4-15/4：最近一次已呈现正常效果帧的凭据（采用时随候选身份一并提交）。 */
export interface PresentedFrameCredential {
  planId: string;
  seq: number;
  revision: number;
  editGeneration: number;
  observe: string;
  activation: number;
}

export interface CandidateAck {
  requestId: number;
  generation: number;
  focusX: number;
  focusY: number;
  focusDepth: number;
  key: string;
}

export interface HoldCompareHooks {
  begin(which: BlurWhich): void;
  end(which: BlurWhich): void;
}

export interface PhotoBlurControllerDeps {
  document: any;
  invoke(cmd: string, args?: Record<string, unknown>): Promise<unknown>;
  activation(): number | undefined;
  fail(error: unknown): void;
  applyRevision(out: any): void;
  requestPreview(): unknown;
  isTrialActive(): boolean;
  status?(text: string): void;
  holdCompare?: HoldCompareHooks;
  readPresentedFrame?(): PresentedFrameCredential | null;
  setCandidatePreview?(active: boolean): void;
  /** V4-15/9：统一意图手势（与光色/创意同一账本路径）；缺省时退回本控制器的草稿链。 */
  sharedIntent?: GestureController;
  /** V4-15/5：清晰区间覆盖预览回执（只读，不写编辑）。 */
  setDepthOverlay?(overlay: { rgba: number[]; width: number; height: number } | null): void;
  /** V4-15/7：当前明确的画布操作（焦点/中心/涂画或 null）。 */
  setCanvasOp?(op: "focus" | "center" | "paint" | null): void;
  /** V4-15/6：同版本命名蒙版列表（供复制覆盖副本）。 */
  readMasks?(): Array<{ id: number; name: string; inverted?: boolean; edge?: unknown; refine?: unknown[] }>;
  refreshStatus?(): unknown;
  requestPanelSync?(): unknown;
}

export interface PhotoBlurController {
  bind(): void;
  clearCanvasOp(): void;
  commitCorrection(kind: "foreground" | "background" | "clear" | "erase", stroke: unknown): void;
  clearCorrections(): void;
  draftMotionCenter(nx: number, ny: number): void;
  finishCanvasDraft(): void;
  cancelCanvasDraft(): void;
  overlayState(): {
    dof: DepthOfFieldState;
    motion: MotionBlurState;
    auto: boolean;
    candidate: boolean;
  };
  get brushKind(): string | null;
  refresh(): Promise<void>;
  estimate(): Promise<void>;
  cancelEstimate(): Promise<void>;
  setFocusFromCanvas(nx: number, ny: number): boolean;
  setCenterFromCanvas(nx: number, ny: number): boolean;
  hold(which: BlurWhich, down: boolean): void;
  adoptCandidate(): Promise<void>;
  discardCandidate(): Promise<void>;
  readonly segment: PhotoBlurSegmentState | null;
  readonly providerAvailable: boolean;
  readonly lensActive: boolean;
}

function unitCoverage(): BlurCoverageState {
  return {
    mode: "whole",
    invert: false,
    refine: { edge: { inset: 0, smooth: 0, feather: 0 }, strokes: [] },
  };
}

export function defaultManualDof(): DepthOfFieldState {
  return {
    enabled: false,
    source: "manual",
    focus_x: 0.5,
    focus_y: 0.5,
    focus_depth: 0.5,
    far_width: 0.15,
    near_width: 0.15,
    transition: 0.1,
    foreground_strength: 50,
    background_strength: 50,
    bokeh_shape: "circle",
    corrections: [],
    range: unitCoverage(),
    protection: unitCoverage(),
  };
}

export function initialMotion(): MotionBlurState {
  return {
    enabled: false,
    mode: "directional",
    angle_degrees: 0,
    center_x: 0.5,
    center_y: 0.5,
    length: 0,
    falloff: 0,
    range: unitCoverage(),
    protection: unitCoverage(),
  };
}

const DEPTH_REASON_TEXT: Record<string, string> = {
  "depth.provider_unavailable": "深度模型不可用；仍可改用手工范围。",
  "depth.provider_failed": "深度模型执行失败；可重试或改用手工范围。",
  "depth.no_result": "画面相对远近变化不足；可重试或改用手工范围。",
  "depth.invalid_result": "深度结果无效；可重试或改用手工范围。",
  "depth.focus_invalid": "此处没有可用深度，请重新点选焦点。",
  "depth.analysis": "深度仍在估计，请稍候再试。",
  "depth.candidates": "深度候选已失效，请重新估计。",
};

export function depthReasonText(code: unknown): string {
  const raw = String(code ?? "").trim();
  // 服务可能回报稳定码全称（service.fault.depth.no_result）或裸码；统一取 depth.* 段。
  const match = /depth\.[a-z_]+/.exec(raw);
  const key = match ? match[0] : raw;
  if (!key) return "深度估计失败；可重试或改用手工范围。";
  return DEPTH_REASON_TEXT[key] ?? `深度估计失败（${key}）；可重试或改用手工范围。`;
}

function clamp(value: unknown, lo: number, hi: number, fallback: number): number {
  const n = Number(value);
  if (!Number.isFinite(n)) return fallback;
  return Math.max(lo, Math.min(hi, n));
}

const pct = (v: unknown, fb: number): number => clamp(v, 0, 100, fb);

function isEffectiveDof(dof: DepthOfFieldState | null | undefined): boolean {
  return Boolean(dof?.enabled && (dof.foreground_strength > 0 || dof.background_strength > 0));
}

function isEffectiveMotion(motion: MotionBlurState | null | undefined): boolean {
  return Boolean(motion?.enabled && motion.length > 0);
}

/** 共用参数行规格：显示换算只在前端边界完成（百分点 / 角度），内部值沿用成像单位。 */
export const DOF_PARAM_ITEMS: ParamItem[] = [
  { key: "far", label: "远侧清晰", min: 0, max: 1000, step: 10, default: 150, unit: "percent", id: "dof-far" },
  { key: "near", label: "近侧清晰", min: 0, max: 1000, step: 10, default: 150, unit: "percent", id: "dof-near" },
  { key: "transition", label: "过渡", min: 0, max: 1000, step: 10, default: 100, unit: "percent", id: "dof-transition" },
  { key: "fg", label: "前景", min: 0, max: 1000, step: 10, default: 500, unit: "percent", id: "dof-fg" },
  { key: "bg", label: "背景", min: 0, max: 1000, step: 10, default: 500, unit: "percent", id: "dof-bg" },
];

export const MOTION_PARAM_ITEMS: ParamItem[] = [
  { key: "angle", label: "角度", min: -1800, max: 1800, step: 10, default: 0, unit: "degree", id: "motion-angle" },
  { key: "length", label: "长度", min: 0, max: 1000, step: 10, default: 0, unit: "percent", id: "motion-length" },
  { key: "falloff", label: "衰减", min: 0, max: 1000, step: 10, default: 0, unit: "percent", id: "motion-falloff" },
];

export const CENTER_PARAM_ITEMS: ParamItem[] = [
  { key: "center-x", label: "中心 X", min: 0, max: 1000, step: 5, default: 500, unit: "percent", id: "motion-center-x" },
  { key: "center-y", label: "中心 Y", min: 0, max: 1000, step: 5, default: 500, unit: "percent", id: "motion-center-y" },
];

export function dofParamValues(dof: DepthOfFieldState): Record<string, number> {
  return {
    far: Math.round(dof.far_width * 1000),
    near: Math.round(dof.near_width * 1000),
    transition: Math.round(dof.transition * 1000),
    fg: Math.round(dof.foreground_strength) * 10,
    bg: Math.round(dof.background_strength) * 10,
  };
}

export function motionParamValues(motion: MotionBlurState): Record<string, number> {
  return {
    angle: Math.round(motion.angle_degrees * 10),
    length: Math.round(motion.length),
    falloff: Math.round(motion.falloff),
  };
}

export function centerParamValues(motion: MotionBlurState): Record<string, number> {
  return {
    "center-x": Math.round(motion.center_x * 1000),
    "center-y": Math.round(motion.center_y * 1000),
  };
}

/** 参数行内部值 → 段字段补丁（一次只改一个参数）。 */
export function dofPatchFor(key: string, value: number): Partial<DepthOfFieldState> | null {
  switch (key) {
    case "far": return { far_width: clamp(value, 0, 1000, 150) / 1000 };
    case "near": return { near_width: clamp(value, 0, 1000, 150) / 1000 };
    case "transition": return { transition: clamp(value, 0, 1000, 100) / 1000 };
    case "fg": return { foreground_strength: Math.round(clamp(value, 0, 1000, 500) / 10) };
    case "bg": return { background_strength: Math.round(clamp(value, 0, 1000, 500) / 10) };
    default: return null;
  }
}

export function motionPatchFor(key: string, value: number): Partial<MotionBlurState> | null {
  switch (key) {
    case "angle": return { angle_degrees: clamp(value, -1800, 1800, 0) / 10 };
    case "length": return { length: Math.round(clamp(value, 0, 1000, 0)) };
    case "falloff": return { falloff: Math.round(clamp(value, 0, 1000, 0)) };
    case "center-x": return { center_x: clamp(value, 0, 1000, 500) / 1000 };
    case "center-y": return { center_y: clamp(value, 0, 1000, 500) / 1000 };
    default: return null;
  }
}

export function dofParamDefault(key: string): number {
  return DOF_PARAM_ITEMS.find((item) => item.key === key)?.default ?? 0;
}

export function motionParamDefault(key: string): number {
  return [...MOTION_PARAM_ITEMS, ...CENTER_PARAM_ITEMS].find((item) => item.key === key)?.default ?? 0;
}

export function createPhotoBlurController(deps: PhotoBlurControllerDeps): PhotoBlurController {
  const doc = deps.document;
  const el = (id: string): any => doc.getElementById?.(id) ?? null;
  const dofOn = el("dof-on");
  const dofSource = el("dof-source");
  const dofBokeh = el("dof-bokeh");
  const dofHint = el("dof-hint");
  const dofStateEl = el("dof-state");
  const dofStatus = el("dof-status");
  const dofEstimate = el("dof-estimate");
  const dofCancel = el("dof-cancel");
  const dofManualBtn = el("dof-manual");
  const dofAdoptBtn = el("dof-adopt");
  const dofDiscardBtn = el("dof-discard");
  const dofFocusPick = el("dof-focus-pick");
  const dofBrushClear = el("dof-brush-clear");
  const dofBrushButtons: any[] = Array.from(doc.querySelectorAll?.("[data-dof-brush]") ?? []);
  const dofMaskPick = el("dof-mask-pick");
  const dofMaskTarget = el("dof-mask-target");
  const dofMaskApply = el("dof-mask-apply");
  const dofCopyMotionProt = el("dof-copy-motion-protection");
  const motionCopyDofProt = el("motion-copy-dof-protection");
  const motionCenterPick = el("motion-center-pick");
  const dofHold = el("dof-hold");
  const dofFocusRow = el("dof-focus-row");
  const dofFocusText = el("dof-focus-text");
  const dofReset = doc.querySelector?.(".dof-reset") ?? null;
  const dofLayerTag = el("dof-layer-tag");
  const motionOn = el("motion-on");
  const motionMode = el("motion-mode");
  const motionHint = el("motion-hint");
  const motionStatus = el("motion-status");
  const motionHold = el("motion-hold");
  const motionCenterRow = el("motion-center-row");
  const motionCenterText = el("motion-center-text");
  const motionReset = doc.querySelector?.(".motion-reset") ?? null;
  const lensActiveNote = el("lens-active-note");
  const lensLayerTag = el("lens-layer-tag");

  let segment: PhotoBlurSegmentState | null = null;
  let providerAvailable = false;
  let lensActive = false;
  let busy = false;
  let estimating = false;
  let bound = false;
  let holding: BlurWhich | null = null;
  // 状态/提交回执代次：面板刷新与异步回执只有仍属于当前激活与最新读取才采纳。
  let statusEpoch = 0;
  // V4-15/3：本机估计的候选状态；取消/重试与失败原因都按激活与请求代次隔离。
  let depthCandidate: { requestId: number; key: string; activation: number | undefined } | null = null;
  let depthReason = "";
  let lastDepthActivation: number | undefined;
  let estimateGeneration = 0;
  // V4-15/2：来源选择的界面态。自动景深在明确采用前不写进文档（自动来源必须有确认深度对象）。
  let autoPref: boolean | null = null;
  // V4-15/4：候选的界面段（未写入文档的焦点/区间/参数）与服务端候选回执。
  let candidateDof: DepthOfFieldState | null = null;
  let candidateAck: CandidateAck | null = null;
  let candidatePending: Promise<unknown> = Promise.resolve();
  let candidatePatchQueued = false;
  let candidatePreviewActive = false;
  let brushKind: "foreground" | "background" | "clear" | "erase" | null = null;
  let focusArmed = false;
  let centerArmed = false;
  let overlayEpoch = 0;

  const dofRows = new Map<string, ParamRow>();
  const motionRows = new Map<string, ParamRow>();
  const centerRows = new Map<string, ParamRow>();

  // 草稿手势（V4-15/9 会切到共享意图手势；当前按服务草稿链保持末值一次确认）。
  let draftGesture: Promise<{ token: { session: number; gesture: number } }> | null = null;
  let draftPending: Promise<unknown> = Promise.resolve();
  let pointerActive = false;
  let draftTouched = false;
  let sharedDraftActive = false;

  function blurPatch(segment: PhotoBlurSegmentState): { kind: string; segmentJson: string } {
    return { kind: "photoBlur", segmentJson: JSON.stringify(segment) };
  }

  const blocked = (): boolean =>
    busy || (typeof deps.isTrialActive === "function" && Boolean(deps.isTrialActive()));

  function activationValue(): number | undefined {
    const value = typeof deps.activation === "function" ? deps.activation() : undefined;
    return typeof value === "number" && Number.isFinite(value) ? value : undefined;
  }

  function setHint(node: any, text: string): void {
    if (!node) return;
    node.textContent = text || "";
    node.hidden = !text;
  }

  function currentDof(): DepthOfFieldState {
    return candidateDof ?? segment?.depth ?? defaultManualDof();
  }

  function currentMotion(): MotionBlurState {
    return segment?.motion ?? initialMotion();
  }

  function autoSelected(): boolean {
    const dof = currentDof();
    return autoPref === null ? dof.source === "auto" : autoPref;
  }

  function dofSegment(patch: Partial<DepthOfFieldState>): PhotoBlurSegmentState {
    return {
      version: 2,
      depth: { ...currentDof(), ...patch },
      motion: segment?.motion ?? null,
    };
  }

  function motionSegment(patch: Partial<MotionBlurState>): PhotoBlurSegmentState {
    return {
      version: 2,
      depth: segment?.depth ?? null,
      motion: { ...currentMotion(), ...patch },
    };
  }

  // ── 共用参数行：名称、滑杆、可编辑精确值、单位与单项复位 ──────────────────
  function buildRows(): void {
    if (typeof doc.createElement !== "function") return;
    const mount = (containerId: string, items: ParamItem[], map: Map<string, ParamRow>,
      handlers: {
        onInput(key: string, value: number): void;
        onCommit(key: string, value: number): void;
        onReset(key: string): void;
      }): void => {
      const container = el(containerId);
      if (!container) return;
      for (const item of items) {
        const row = createParamRow(doc, item, {
          onBind: (input: unknown, _item: ParamItem) => bindRowInput(input as any, map),
          onInput: (key: string, value: number) => handlers.onInput(key, value),
          onCommit: (key: string, value: number) => handlers.onCommit(key, value),
          onReset: (key: string) => handlers.onReset(key),
          onInvalid: (key: string, message: string) => {
            setHint(dofHint, message);
          },
        });
        map.set(item.key, row);
        container.appendChild(row.row);
      }
    };
    mount("dof-params", DOF_PARAM_ITEMS, dofRows, {
      onInput: (key, value) => inputDofParam(key, value),
      onCommit: (key, value) => commitDofParam(key, value),
      onReset: (key) => commitDofParam(key, dofParamDefault(key)),
    });
    mount("motion-params", MOTION_PARAM_ITEMS, motionRows, {
      onInput: (key, value) => inputMotionParam(key, value),
      onCommit: (key, value) => commitMotionParam(key, value),
      onReset: (key) => commitMotionParam(key, motionParamDefault(key)),
    });
    mount("motion-center-params", CENTER_PARAM_ITEMS, centerRows, {
      onInput: (key, value) => inputMotionParam(key, value),
      onCommit: (key, value) => commitMotionParam(key, value),
      onReset: (key) => commitMotionParam(key, motionParamDefault(key)),
    });
  }

  function bindRowInput(input: any, _map: Map<string, ParamRow>): () => void {
    let pointerJustEnded = false;
    const down = (): void => {
      pointerActive = true;
      pointerJustEnded = false;
      draftTouched = false;
    };
    const up = (): void => {
      if (!pointerActive) return;
      pointerActive = false;
      pointerJustEnded = true;
      finishDraftGesture();
    };
    const cancel = (): void => {
      pointerActive = false;
      pointerJustEnded = true;
      cancelDraftGesture();
    };
    input?.addEventListener?.("pointerdown", down);
    input?.addEventListener?.("pointerup", up);
    input?.addEventListener?.("pointercancel", cancel);
    input?.addEventListener?.("change", () => {
      // 浏览器在松手后也会合成 change：指针手势已收尾时忽略，避免重复提交。
      if (pointerJustEnded) {
        pointerJustEnded = false;
        return;
      }
      if (pointerActive) return;
      // 键盘/辅助功能单步：按当前值提交一次（候选模式只更新候选）。
      const key = String(input?.dataset?.param ?? "");
      if (!key) return;
      const value = Number(input?.value);
      if (dofRows.has(key)) {
        commitDofParam(key, value);
      } else if (motionRows.has(key) || centerRows.has(key)) {
        commitMotionParam(key, value);
      }
    });
    input?.addEventListener?.("blur", () => {
      if (pointerActive) {
        pointerActive = false;
        finishDraftGesture();
      }
    });
    const win = doc.defaultView;
    const onBlur = (): void => {
      if (!pointerActive) return;
      pointerActive = false;
      finishDraftGesture();
    };
    win?.addEventListener?.("blur", onBlur);
    return () => {
      win?.removeEventListener?.("blur", onBlur);
    };
  }

  function paintRows(): void {
    const dof = currentDof();
    const motion = currentMotion();
    const dofValues = dofParamValues(dof);
    for (const [key, row] of dofRows) {
      if (doc.activeElement !== row.input && doc.activeElement !== row.number) {
        row.setValue(dofValues[key] ?? row.item.default ?? 0);
      }
      row.setDisabled(blocked());
    }
    const motionValues = motionParamValues(motion);
    for (const [key, row] of motionRows) {
      if (doc.activeElement !== row.input && doc.activeElement !== row.number) {
        row.setValue(motionValues[key] ?? row.item.default ?? 0);
      }
      row.setDisabled(blocked());
      if (key === "angle") (row.row as any).hidden = motion.mode !== "directional";
    }
    const centerValues = centerParamValues(motion);
    for (const [key, row] of centerRows) {
      if (doc.activeElement !== row.input && doc.activeElement !== row.number) {
        row.setValue(centerValues[key] ?? row.item.default ?? 0);
      }
      row.setDisabled(blocked());
      (row.row as any).hidden = motion.mode !== "radial";
    }
  }

  function paint(): void {
    const dof = currentDof();
    const motion = currentMotion();
    const dofEffective = isEffectiveDof(segment?.depth);
    const motionEffective = isEffectiveMotion(segment?.motion);
    if (dofOn && doc.activeElement !== dofOn) dofOn.checked = Boolean(dof?.enabled);
    if (dofSource && doc.activeElement !== dofSource) dofSource.value = autoSelected() ? "auto" : "manual";
    if (dofBokeh && doc.activeElement !== dofBokeh) dofBokeh.value = dof.bokeh_shape === "hexagon" ? "hexagon" : "circle";
    if (dofReset) dofReset.disabled = blocked() || !segment?.depth;
    if (dofEstimate) {
      dofEstimate.disabled = blocked() || estimating;
      dofEstimate.textContent = depthReason ? "重试估计" : depthCandidate ? "重新估计" : "估计深度";
    }
    if (dofCancel) {
      dofCancel.hidden = !(estimating || (depthCandidate && !candidateDof));
      dofCancel.disabled = blocked() && !estimating;
    }
    if (dofAdoptBtn) {
      dofAdoptBtn.hidden = !(candidateActive() && candidateAck);
      dofAdoptBtn.disabled = blocked();
    }
    if (dofDiscardBtn) {
      dofDiscardBtn.hidden = !candidateActive();
      dofDiscardBtn.disabled = blocked();
    }
    if (dofManualBtn) {
      dofManualBtn.hidden = !(autoSelected() && (depthReason || !providerAvailable));
      dofManualBtn.disabled = blocked();
    }
    if (dofHold) dofHold.disabled = blocked() || !dofEffective || !deps.holdCompare;
    const focusRow = dofFocusRow;
    if (focusRow) focusRow.hidden = !autoSelected();
    if (dofFocusText) {
      const adopted = Boolean(dof.source === "auto" && dof.depth_ref);
      const state = !autoSelected()
        ? "手工"
        : adopted ? "自动 · 已采用" : "自动 · 待采用";
      const focus = `焦点 (${dof.focus_x.toFixed(2)}, ${dof.focus_y.toFixed(2)})`;
      const near = Math.round(dof.near_width * 100);
      const far = Math.round(dof.far_width * 100);
      dofFocusText.textContent = `${state} · ${focus} · 近侧清晰 ${near}% · 远侧清晰 ${far}%`;
    }

    if (motionOn && doc.activeElement !== motionOn) motionOn.checked = Boolean(motion.enabled);
    if (motionMode && doc.activeElement !== motionMode) motionMode.value = motion.mode === "radial" ? "radial" : "directional";
    if (motionReset) motionReset.disabled = blocked() || !segment?.motion;
    if (motionHold) motionHold.disabled = blocked() || !motionEffective || !deps.holdCompare;
    const centerRow = motionCenterRow;
    if (centerRow) centerRow.hidden = motion.mode !== "radial";
    if (motionCenterText) {
      motionCenterText.textContent =
        `径向中心 (${motion.center_x.toFixed(2)}, ${motion.center_y.toFixed(2)}) · 拖动画布手柄或输入精确位置`;
    }
    // 零长度说明当前不会产生拖影，并指向长度控件。
    const zeroHint = motion.enabled && motion.length === 0;
    setHint(motionStatus, zeroHint ? "拖影长度为 0，当前不会产生拖影；请调高「长度」。" : "");
    if (dofStatus) {
      const text = dof.depth_ref
        ? "自动景深已采用；改焦或调整区间会写入新修订。"
        : autoSelected()
          ? "已选择自动景深；先在照片上点选焦点并确认。"
          : "";
      setHint(dofStatus, text);
    }
    if (dofStateEl) {
      const adopted = Boolean(dof.source === "auto" && dof.depth_ref);
      let stateText = "";
      if (estimating) {
        stateText = "正在估计深度…（可取消）";
      } else if (depthReason) {
        stateText = depthReason;
      } else if (adopted) {
        stateText = "自动景深已采用（可离线换焦）";
      } else if (candidateActive()) {
        stateText = candidateAck
          ? "候选待采用（未写入编辑）：点选焦点并调整区间，再点「采用景深」"
          : "深度候选已就绪：在照片上点选焦点后调整区间";
      } else if (autoSelected()) {
        stateText = providerAvailable ? "尚未估计深度" : "深度模型不可用；仍可改用手工范围";
      } else {
        stateText = "手工景深：指定前景、背景、清晰或擦除";
      }
      setHint(dofStateEl, stateText);
    }
    // 旧版镜头虚化明确标示；新版景深与旧版共存时说明由谁在生效。
    if (lensLayerTag) lensLayerTag.hidden = !lensActive;
    if (dofLayerTag) dofLayerTag.hidden = lensActive ? !isEffectiveDof(segment?.depth) : true;
    if (lensActiveNote) {
      const text = lensActive
        ? "旧版镜头虚化正在生效。新版景深需明确采用后替换旧版，保留已调的手工设置。"
        : "";
      setHint(lensActiveNote, text);
    }
    paintRows();
    paintCanvasOps();
    if (dofMaskPick && typeof doc.createElement === "function") {
      const masks = deps.readMasks?.() ?? [];
      const signature = masks.map((m) => `${m.id}:${m.name}`).join("|");
      if (dofMaskPick.dataset?.signature !== signature) {
        if (dofMaskPick.dataset) dofMaskPick.dataset.signature = signature;
        const options = masks.map((mask) => {
          const opt = doc.createElement("option");
          opt.value = String(mask.id);
          opt.textContent = mask.name;
          return opt;
        });
        dofMaskPick.replaceChildren?.(...options);
      }
      if (dofMaskApply) dofMaskApply.disabled = blocked() || masks.length === 0;
    }
    if (dofCopyMotionProt) dofCopyMotionProt.disabled = blocked();
    if (motionCopyDofProt) motionCopyDofProt.disabled = blocked();
  }

  async function refresh(): Promise<void> {
    const epoch = ++statusEpoch;
    const activation = activationValue();
    try {
      const raw = await deps.invoke("prod_photo_blur_status");
      if (epoch !== statusEpoch) return;
      if (activation !== activationValue()) return;
      const status = (raw ?? {}) as Partial<PhotoBlurStatus>;
      segment = status.photoBlur ?? null;
      providerAvailable = Boolean(status.providerAvailable);
      lensActive = Boolean(status.lensActive ?? (status.lensBlur?.enabled && (status.lensBlur?.strength_percent ?? 0) > 0));
      // 换片/改版后不让上一激活的候选、失败原因与来源偏好留在面板上。
      if (lastDepthActivation !== undefined && lastDepthActivation !== activation) {
        autoPref = null;
        depthCandidate = null;
        candidateDof = null;
        candidateAck = null;
        candidatePatchQueued = false;
        depthReason = "";
        estimating = false;
        estimateGeneration += 1;
        setCandidatePreviewActive(false);
        setHint(dofHint, "");
      }
      if (depthCandidate && depthCandidate.activation !== activation) depthCandidate = null;
      lastDepthActivation = activation;
      paint();
      void refreshDepthOverlay();
    } catch (error) {
      if (epoch !== statusEpoch) return;
      deps.fail(error);
    }
  }

  // ── V4-15/4：候选操作（只改服务端私有候选与预览，不写编辑）──────────────────
  function candidateActive(): boolean {
    return Boolean(depthCandidate && candidateDof);
  }

  function setCandidatePreviewActive(active: boolean): void {
    if (candidatePreviewActive === active) return;
    candidatePreviewActive = active;
    deps.setCandidatePreview?.(active);
  }

  function clearCandidateLocal(): void {
    estimateGeneration += 1;
    estimating = false;
    depthCandidate = null;
    candidateDof = null;
    candidateAck = null;
    depthReason = "";
    candidatePatchQueued = false;
    autoPref = null;
    setCandidatePreviewActive(false);
    void refreshDepthOverlay();
  }

  async function pushCandidateUpdate(focus?: { x: number; y: number }): Promise<CandidateAck | null> {
    const request = depthCandidate;
    const dof = candidateDof;
    if (!request || !dof) return null;
    const activation = activationValue();
    const nextSegment: PhotoBlurSegmentState = {
      version: 2,
      depth: { ...dof, source: "auto" },
      motion: segment?.motion ?? null,
    };
    try {
      const raw: any = await deps.invoke("prod_photo_blur_candidate_update", {
        req: {
          activation,
          requestId: request.requestId,
          segment: nextSegment,
          ...(focus ? { focusX: focus.x, focusY: focus.y } : {}),
        },
      });
      if (activation !== activationValue() || depthCandidate !== request) return null;
      candidateAck = {
        requestId: Number(raw?.requestId ?? request.requestId),
        generation: Number(raw?.generation ?? 0),
        focusX: Number(raw?.focusX ?? dof.focus_x),
        focusY: Number(raw?.focusY ?? dof.focus_y),
        focusDepth: Number(raw?.focusDepth ?? dof.focus_depth),
        key: String(raw?.key ?? request.key),
      };
      // 以回执焦点为准；无效落点在服务端已被拒（调用方保留上次焦点）。
      if (candidateDof) {
        candidateDof = {
          ...candidateDof,
          focus_x: candidateAck.focusX,
          focus_y: candidateAck.focusY,
          focus_depth: candidateAck.focusDepth,
        };
      }
      setCandidatePreviewActive(true);
      void refreshDepthOverlay();
      await Promise.resolve(deps.requestPreview?.());
      setHint(
        dofHint,
        `焦点 (${candidateAck.focusX.toFixed(2)}, ${candidateAck.focusY.toFixed(2)}) · 焦深 ${candidateAck.focusDepth.toFixed(2)}（未写入编辑）`,
      );
      paint();
      return candidateAck;
    } catch (error) {
      if (activation !== activationValue() || depthCandidate !== request) return null;
      const message = (error as any)?.message ?? String(error);
      setHint(dofHint, `候选更新失败：${depthReasonText(message)}`);
      paint();
      return null;
    }
  }

  function queueCandidateUpdate(): void {
    if (!candidateActive()) return;
    if (candidatePatchQueued) return;
    candidatePatchQueued = true;
    const run = async (): Promise<void> => {
      if (!candidatePatchQueued) return;
      candidatePatchQueued = false;
      await pushCandidateUpdate();
    };
    candidatePending = candidatePending.then(run, run).catch((error: unknown) => deps.fail(error));
  }

  async function discardCandidate(): Promise<void> {
    if (!depthCandidate && !candidateDof) return;
    const request = depthCandidate;
    const activation = activationValue();
    clearCandidateLocal();
    busy = false;
    setHint(dofHint, "已放弃深度候选，保留原效果");
    paint();
    try {
      await deps.invoke("prod_photo_blur_cancel", {
        req: { activation, requestId: request?.requestId ?? null },
      });
    } catch {
      // 候选已过期时忽略
    }
    try {
      await deps.invoke("prod_photo_blur_candidate_leave", { req: { activation } });
    } catch {
      // 同上
    }
    await Promise.resolve(deps.requestPreview?.());
  }

  async function adoptCandidate(): Promise<void> {
    const request = depthCandidate;
    const ack = candidateAck;
    if (!request || !ack || blocked()) return;
    const frame = deps.readPresentedFrame?.() ?? null;
    if (!frame || frame.observe !== "after" || !frame.planId) {
      setHint(dofHint, "等待最新正常效果画面后再采用（对照或旧画面只供查看）");
      await Promise.resolve(deps.requestPreview?.());
      return;
    }
    const activation = activationValue();
    const identity = {
      activation,
      requestId: request.requestId,
      generation: ack.generation,
      framePlanId: frame.planId,
      frameSeq: frame.seq,
      frameRevision: frame.revision,
      frameEditGeneration: frame.editGeneration,
    };
    busy = true;
    paint();
    try {
      let result: any = null;
      try {
        result = await deps.invoke("prod_photo_blur_adopt", { req: identity });
      } catch (error) {
        // 提交成功但回执丢失：按原事务身份查询结算（重复查询返回同一结算）。
        try {
          const settled: any = await deps.invoke("prod_photo_blur_adopt_query", {
            req: {
              activation,
              requestId: identity.requestId,
              generation: identity.generation,
              framePlanId: identity.framePlanId,
            },
          });
          if (settled?.status === "confirmed" || settled?.status === "unchanged") {
            result = settled;
          }
        } catch {
          result = null;
        }
        if (!result) {
          if (activation === activationValue()) {
            const message = (error as any)?.message ?? String(error);
            setHint(dofHint, `采用失败：${message}；已保留候选，可重试`);
            void Promise.resolve(deps.requestPreview?.());
          }
          return;
        }
      }
      if (activation !== activationValue()) return;
      if (!result || (result.status !== "confirmed" && result.status !== "unchanged")) {
        setHint(dofHint, "采用未生效：请等待最新画面后重试");
        void Promise.resolve(deps.requestPreview?.());
        return;
      }
      clearCandidateLocal();
      deps.applyRevision?.(result);
      await refresh();
      await Promise.resolve(deps.requestPreview?.());
      setHint(dofHint, "已采用景深（可撤销）");
    } finally {
      busy = false;
      paint();
    }
  }

  // ── V4-15/5-7：覆盖预览、画布操作与手工修正 ────────────────────────────────
  function updateCanvasOp(): void {
    const op = brushKind ? "paint" : focusArmed ? "focus" : centerArmed ? "center" : null;
    deps.setCanvasOp?.(op);
  }

  function clearCanvasOp(): void {
    brushKind = null;
    focusArmed = false;
    centerArmed = false;
    for (const button of dofBrushButtons) button.dataset.active = "0";
    if (dofFocusPick) dofFocusPick.dataset.active = "0";
    if (motionCenterPick) motionCenterPick.dataset.active = "0";
    deps.setCanvasOp?.(null);
  }

  function paintCanvasOps(): void {
    for (const button of dofBrushButtons) {
      button.dataset.active = brushKind === button.dataset.dofBrush ? "1" : "0";
    }
    if (dofFocusPick) dofFocusPick.dataset.active = focusArmed ? "1" : "0";
    if (motionCenterPick) motionCenterPick.dataset.active = centerArmed ? "1" : "0";
  }

  async function refreshDepthOverlay(): Promise<void> {
    if (!deps.setDepthOverlay) return;
    const epoch = ++overlayEpoch;
    const activation = activationValue();
    const dof = currentDof();
    const autoActive = dof.source === "auto" && (candidateActive() || Boolean(dof.depth_ref));
    if (!autoActive) {
      deps.setDepthOverlay(null);
      return;
    }
    try {
      const overlay: any = await deps.invoke("prod_photo_blur_depth_overlay", {});
      if (epoch !== overlayEpoch || activation !== activationValue()) return;
      deps.setDepthOverlay(overlay && overlay.width ? overlay : null);
    } catch {
      if (epoch === overlayEpoch) deps.setDepthOverlay(null);
    }
  }

  function applyDofCorrections(corrections: DofCorrectionState[]): void {
    if (candidateActive()) {
      candidateDof = { ...candidateDof!, corrections };
      queueCandidateUpdate();
      return;
    }
    void commit(dofSegment({ corrections }));
  }

  function commitCorrection(kind: "foreground" | "background" | "clear" | "erase", stroke: unknown): void {
    if (blocked()) return;
    const dof = currentDof();
    const next: DofCorrectionState[] = [
      ...(dof.corrections ?? []),
      { kind, stroke, coverage: null },
    ].slice(-256);
    // 手工来源：开始画修正时自动启用景深（仍走候选/普通事务）。
    if (candidateActive() && !candidateDof!.enabled) {
      candidateDof = { ...candidateDof!, enabled: true };
    }
    applyDofCorrections(next);
  }

  function clearCorrections(): void {
    if (blocked()) return;
    applyDofCorrections([]);
  }

  async function copyMaskCoverage(): Promise<void> {
    if (blocked()) return;
    const maskId = Number(dofMaskPick?.value);
    const target = String(dofMaskTarget?.value ?? "range");
    if (!Number.isFinite(maskId)) return;
    const masks = deps.readMasks?.() ?? [];
    const mask = masks.find((m) => Number(m.id) === maskId);
    if (!mask) {
      setHint(dofHint, "蒙版已不存在");
      return;
    }
    const activation = activationValue();
    try {
      const reference: any = await deps.invoke("prod_freeze_mask_for_repair", { maskId, activation });
      if (activation !== activationValue()) return;
      const edge = (mask.edge as any) ?? { inset: 0, smooth: 0, feather: 0 };
      const coverage: BlurCoverageState = {
        mode: "local",
        cover: { object_id: String(reference.object_id), develop_prefix: String(reference.develop_prefix ?? "") },
        invert: Boolean(mask.inverted),
        refine: { edge: { inset: Number(edge.inset ?? 0), smooth: Number(edge.smooth ?? 0), feather: Number(edge.feather ?? 0) }, strokes: Array.isArray(mask.refine) ? mask.refine : [] },
      };
      if (target === "foreground" || target === "background") {
        const dof = currentDof();
        const next: DofCorrectionState[] = [
          ...(dof.corrections ?? []),
          { kind: target as DofCorrectionState["kind"], stroke: null, coverage },
        ].slice(-256);
        applyDofCorrections(next);
        setHint(dofHint, `已把蒙版「${mask.name}」指定为${target === "foreground" ? "前景" : "背景"}修正`);
        return;
      }
      if (target === "range" || target === "protection") {
        const patch = target === "range" ? { range: coverage } : { protection: coverage };
        if (candidateActive()) {
          candidateDof = { ...candidateDof!, ...patch };
          queueCandidateUpdate();
        } else {
          void commit(dofSegment(patch));
        }
        setHint(dofHint, `已复制蒙版「${mask.name}」到景深${target === "range" ? "作用范围" : "清晰保护"}`);
        return;
      }
      // 动态模糊范围/保护。
      const mpatch = target === "motion-range" ? { range: coverage } : { protection: coverage };
      void commit(motionSegment(mpatch));
      setHint(dofHint, `已复制蒙版「${mask.name}」到动态模糊`);
    } catch (error) {
      setHint(dofHint, `复制蒙版失败：${(error as any)?.message ?? error}`);
    }
  }

  function copyProtection(from: "dof" | "motion"): void {
    if (blocked()) return;
    if (from === "dof") {
      const protection = structuredCloneSafe(currentDof().protection);
      void commit(motionSegment({ protection }));
      setHint(dofHint, "已把景深清晰保护复制到动态模糊");
    } else {
      const protection = structuredCloneSafe(currentMotion().protection);
      if (candidateActive()) {
        candidateDof = { ...candidateDof!, protection };
        queueCandidateUpdate();
      } else {
        void commit(dofSegment({ protection }));
      }
      setHint(dofHint, "已把动态模糊清晰保护复制到景深");
    }
  }

  function structuredCloneSafe<T>(value: T): T {
    try {
      return typeof structuredClone === "function" ? structuredClone(value) : JSON.parse(JSON.stringify(value));
    } catch {
      return JSON.parse(JSON.stringify(value));
    }
  }

  // ── 段提交：只改景深或只改动态，保留另一子项 ───────────────────────────────
  async function commit(nextSegment: PhotoBlurSegmentState): Promise<void> {
    if (blocked()) return;
    const sentActivation = activationValue();
    const epoch = statusEpoch;
    busy = true;
    paint();
    try {
      if (deps.sharedIntent) {
        // V4-15/9：走统一意图手势（可判别结算、回执丢失按原意图查询）。
        const result = await deps.sharedIntent.apply([blurPatch(nextSegment)], { commit: true });
        if (sentActivation !== activationValue()) return;
        if (epoch !== statusEpoch) return;
        // sharedIntent 的 onConfirmed 已回填文档与修订；这里只重读段与预览。
        void result;
      } else {
        const result = await deps.invoke("prod_photo_blur_set", {
          req: { segment: nextSegment, activation: sentActivation },
        });
        if (sentActivation !== activationValue()) return;
        if (epoch !== statusEpoch) return;
        deps.applyRevision?.(result);
      }
      await refresh();
      await Promise.resolve(deps.requestPreview?.());
    } catch (error) {
      if (sentActivation !== activationValue()) return;
      deps.fail(error);
      await refresh();
    } finally {
      busy = false;
      paint();
    }
  }

  function ensureDraftGesture(): Promise<{ token: { session: number; gesture: number } }> {
    if (!draftGesture) {
      draftGesture = deps.invoke("prod_photo_blur_gesture_begin").then((raw: any) => ({
        token: { session: Number(raw?.session ?? 0), gesture: Number(raw?.gesture ?? 0) },
      }));
      draftGesture.catch(() => {
        draftGesture = null;
      });
    }
    return draftGesture;
  }

  function sendDraft(nextSegment: PhotoBlurSegmentState): void {
    if (!segment || blocked()) return;
    draftTouched = true;
    if (deps.sharedIntent) {
      sharedDraftActive = true;
      void Promise.resolve(deps.sharedIntent.apply([blurPatch(nextSegment)])).catch((error: unknown) => {
        sharedDraftActive = false;
        deps.fail(error);
      });
      return;
    }
    const sentActivation = activationValue();
    const run = async (): Promise<void> => {
      const gesture = await ensureDraftGesture();
      if (sentActivation !== activationValue()) return;
      await deps.invoke("prod_photo_blur_gesture_draft", {
        req: { token: gesture.token, segment: nextSegment, activation: sentActivation },
      });
      await Promise.resolve(deps.requestPreview?.());
    };
    draftPending = draftPending.then(run, run).catch((error: unknown) => {
      draftGesture = null;
      deps.fail(error);
    });
  }

  function finishDraftGesture(): void {
    if (deps.sharedIntent && sharedDraftActive) {
      sharedDraftActive = false;
      draftTouched = false;
      const sentActivation = activationValue();
      const runShared = async (): Promise<void> => {
        busy = true;
        paint();
        try {
          const result = await deps.sharedIntent!.finish();
          if (sentActivation !== activationValue()) return;
          if (result && (result.status === "rejected" || result.status === "unknown" || result.status === "unsettled")) {
            deps.fail(new Error(result.reason || `gesture.${result.status}`));
          }
          await refresh();
          await Promise.resolve(deps.requestPreview?.());
        } catch (error) {
          if (sentActivation === activationValue()) deps.fail(error);
          await refresh();
        } finally {
          busy = false;
          paint();
        }
      };
      draftPending = draftPending.then(runShared, runShared);
      void draftPending;
      return;
    }
    if (!draftTouched || !draftGesture) {
      if (pointerActive) return;
      return;
    }
    const gesturePromise = draftGesture;
    draftGesture = null;
    draftTouched = false;
    const sentActivation = activationValue();
    const run = async (): Promise<void> => {
      const gesture = await gesturePromise;
      if (sentActivation !== activationValue()) return;
      busy = true;
      paint();
      try {
        const result: any = await deps.invoke("prod_photo_blur_gesture_commit", {
          req: { token: gesture.token },
        });
        if (sentActivation !== activationValue()) return;
        deps.applyRevision?.(result);
        await refresh();
        await Promise.resolve(deps.requestPreview?.());
      } catch (error) {
        if (sentActivation !== activationValue()) return;
        deps.fail(error);
        await refresh();
      } finally {
        busy = false;
        paint();
      }
    };
    draftPending = draftPending.then(run, run);
    void draftPending;
  }

  function cancelDraftGesture(): void {
    if (deps.sharedIntent && sharedDraftActive) {
      sharedDraftActive = false;
      draftTouched = false;
      draftPending = draftPending.then(async () => {
        try {
          await deps.sharedIntent!.cancel();
        } catch {
          // 手势可能已因切图失效
        }
        await refresh();
        await Promise.resolve(deps.requestPreview?.());
      });
      void draftPending;
      return;
    }
    if (!draftGesture) return;
    const gesturePromise = draftGesture;
    draftGesture = null;
    draftTouched = false;
    draftPending = draftPending.then(async () => {
      try {
        const gesture = await gesturePromise;
        await deps.invoke("prod_photo_blur_gesture_cancel", { req: { token: gesture.token } });
      } catch {
        // 令牌可能已因切图/提交失效
      }
      await refresh();
      await Promise.resolve(deps.requestPreview?.());
    });
    void draftPending;
  }

  function inputDofParam(key: string, value: number): void {
    const patch = dofPatchFor(key, value);
    if (!patch) return;
    if (candidateActive()) {
      // 候选待采用：改区间只更新服务端候选与预览，不写进编辑文档。
      candidateDof = { ...candidateDof!, ...patch };
      if (pointerActive || draftGesture) queueCandidateUpdate();
      return;
    }
    if (segment && (pointerActive || draftGesture)) sendDraft(dofSegment(patch));
  }

  function commitDofParam(key: string, value: number): void {
    const patch = dofPatchFor(key, value);
    if (!patch) return;
    if (candidateActive()) {
      candidateDof = { ...candidateDof!, ...patch };
      queueCandidateUpdate();
      return;
    }
    if (draftGesture || draftTouched) {
      sendDraft(dofSegment(patch));
      draftTouched = true;
      finishDraftGesture();
      return;
    }
    void commit(dofSegment(patch));
  }

  function inputMotionParam(key: string, value: number): void {
    const patch = motionPatchFor(key, value);
    if (!patch) return;
    if (segment && (pointerActive || draftGesture)) sendDraft(motionSegment(patch));
  }

  function commitMotionParam(key: string, value: number): void {
    const patch = motionPatchFor(key, value);
    if (!patch) return;
    if (draftGesture || draftTouched) {
      sendDraft(motionSegment(patch));
      draftTouched = true;
      finishDraftGesture();
      return;
    }
    void commit(motionSegment(patch));
  }

  function mutateDof(patch: Partial<DepthOfFieldState>): void {
    void commit(dofSegment(patch));
  }

  function mutateMotion(patch: Partial<MotionBlurState>): void {
    void commit(motionSegment(patch));
  }

  // ── 点焦与径向中心（画布拾取）────────────────────────────────────────────
  function setFocusFromCanvas(nx: number, ny: number): boolean {
    if (!autoSelected() || blocked()) return false;
    const fx = clamp(nx, 0, 1, 0.5);
    const fy = clamp(ny, 0, 1, 0.5);
    if (candidateActive()) {
      // 候选焦点：更新服务端候选并推进候选代次；无效落点由服务端拒绝并保留上次焦点。
      setHint(dofHint, `焦点 (${fx.toFixed(2)}, ${fy.toFixed(2)})，正在更新候选…`);
      candidatePending = candidatePending
        .then(async () => {
          const ack = await pushCandidateUpdate({ x: fx, y: fy });
          if (ack) await Promise.resolve(deps.requestPreview?.());
        })
        .catch((error: unknown) => deps.fail(error));
      return true;
    }
    if (depthCandidate) return true;
    // 已采用自动景深：只读 v2 栅格取样 + 普通编辑事务换焦（模型不可用/离线亦可）。
    void refocusAdopted(fx, fy);
    return true;
  }

  async function refocusAdopted(fx: number, fy: number): Promise<void> {
    if (blocked()) return;
    const sentActivation = activationValue();
    busy = true;
    paint();
    try {
      const result: any = await deps.invoke("prod_photo_blur_refocus", {
        req: { focusX: fx, focusY: fy, activation: sentActivation },
      });
      if (sentActivation !== activationValue()) return;
      deps.applyRevision?.(result);
      await refresh();
      await Promise.resolve(deps.requestPreview?.());
      setHint(dofHint, `焦点 (${fx.toFixed(2)}, ${fy.toFixed(2)}) 已更新（可撤销）`);
    } catch (error) {
      if (sentActivation !== activationValue()) return;
      setHint(dofHint, `换焦失败：${depthReasonText((error as any)?.message ?? error)}`);
    } finally {
      busy = false;
      paint();
    }
  }

  function setCenterFromCanvas(nx: number, ny: number): boolean {
    if (currentMotion().mode !== "radial") return false;
    if (blocked()) return false;
    mutateMotion({
      center_x: clamp(nx, 0, 1, 0.5),
      center_y: clamp(ny, 0, 1, 0.5),
    });
    return true;
  }

  // ── 深度估计：状态机、取消与重试 ─────────────────────────────────────────
  async function estimate(): Promise<void> {
    if (blocked() || estimating) return;
    autoPref = true;
    const sentActivation = activationValue();
    const generation = ++estimateGeneration;
    estimating = true;
    depthCandidate = null;
    candidateDof = null;
    candidateAck = null;
    candidatePatchQueued = false;
    depthReason = "";
    lastDepthActivation = sentActivation;
    setCandidatePreviewActive(false);
    busy = true;
    paint();
    setHint(dofHint, "正在估计深度…");
    try {
      const result: any = await deps.invoke("prod_photo_blur_estimate", {
        req: { activation: sentActivation },
      });
      if (generation !== estimateGeneration) return;
      if (sentActivation !== activationValue()) return;
      // 已取消或被更新请求/版本取代：旧结果与旧错误都不呈现，也不写编辑。
      if (result?.status === "cancelled" || result?.status === "stale") {
        estimating = false;
        candidateDof = null;
        candidateAck = null;
        setHint(dofHint, result?.status === "stale" ? "画面已变更，请重新估计" : "已取消深度估计");
        return;
      }
      if (result?.reason || result?.status === "failed" || !result?.key) {
        estimating = false;
        candidateDof = null;
        candidateAck = null;
        depthReason = depthReasonText(result?.reason || "depth.provider_failed");
        setHint(dofHint, depthReason);
        return;
      }
      estimating = false;
      depthCandidate = {
        requestId: Number(result.request_id ?? 0),
        key: String(result.key),
        activation: sentActivation,
      };
      // 候选界面段：沿用当前设置、人工修正、范围与保护，来源切到自动（未写入文档）。
      candidateDof = { ...currentDof(), source: "auto", enabled: true };
      candidateAck = null;
      depthReason = "";
      void refreshDepthOverlay();
      setHint(dofHint, "深度候选已就绪：在照片上点选焦点后调整区间（确认前不改动编辑）");
    } catch (error) {
      if (generation !== estimateGeneration || sentActivation !== activationValue()) return;
      estimating = false;
      depthReason = depthReasonText((error as any)?.message ?? error);
      setHint(dofHint, depthReason);
      deps.fail(error);
    } finally {
      if (generation === estimateGeneration && sentActivation === activationValue()) {
        estimating = false;
        busy = false;
        paint();
      }
    }
  }

  async function cancelEstimate(): Promise<void> {
    const sentActivation = activationValue();
    const candidate = depthCandidate;
    const wasEstimating = estimating;
    // 本地先作废旧回执：在途请求即使稍后返回也不会恢复候选或错误。
    estimateGeneration += 1;
    estimating = false;
    depthCandidate = null;
    candidateDof = null;
    candidateAck = null;
    candidatePatchQueued = false;
    depthReason = "";
    busy = false;
    setCandidatePreviewActive(false);
    paint();
    try {
      // 只结算该请求发起的代次；不知道代次（在途取消）时按当前代次取消。
      await deps.invoke("prod_photo_blur_cancel", {
        req: { activation: sentActivation, requestId: candidate ? candidate.requestId : null },
      });
    } catch (error) {
      if (sentActivation === activationValue()) deps.fail(error);
    }
    if (sentActivation === activationValue() && (wasEstimating || candidate)) {
      setHint(dofHint, "已取消深度估计");
      paint();
    }
  }

  // V4-15/7：画布中心拖动走同一手势草稿（松手一次确认）。
  function draftMotionCenter(nx: number, ny: number): void {
    if (blocked()) return;
    sendDraft(motionSegment({
      center_x: clamp(nx, 0, 1, 0.5),
      center_y: clamp(ny, 0, 1, 0.5),
    }));
  }

  function finishCanvasDraft(): void {
    finishDraftGesture();
  }

  function cancelCanvasDraft(): void {
    cancelDraftGesture();
  }

  function overlayState(): {
    dof: DepthOfFieldState;
    motion: MotionBlurState;
    auto: boolean;
    candidate: boolean;
  } {
    return {
      dof: currentDof(),
      motion: currentMotion(),
      auto: autoSelected(),
      candidate: candidateActive(),
    };
  }

  function hold(which: BlurWhich, down: boolean): void {
    if (!deps.holdCompare) return;
    if (down) {
      if (holding || blocked()) return;
      holding = which;
      deps.holdCompare.begin(which);
    } else if (holding === which) {
      holding = null;
      deps.holdCompare.end(which);
    }
  }

  function bindHoldButton(button: any, which: BlurWhich): void {
    if (!button) return;
    const down = (event: any): void => {
      event?.preventDefault?.();
      hold(which, true);
    };
    const up = (): void => hold(which, false);
    button.addEventListener("pointerdown", down);
    button.addEventListener("pointerup", up);
    button.addEventListener("pointerleave", up);
    button.addEventListener("pointercancel", up);
    button.addEventListener("keydown", (event: any) => {
      if (event.key !== " " && event.key !== "Enter") return;
      event.preventDefault();
      hold(which, true);
    });
    button.addEventListener("keyup", (event: any) => {
      if (event.key !== " " && event.key !== "Enter") return;
      event.preventDefault();
      hold(which, false);
    });
    button.addEventListener("blur", up);
  }

  function bind(): void {
    if (bound) return;
    bound = true;
    buildRows();
    dofOn?.addEventListener("change", () => {
      const enabled = Boolean(dofOn.checked);
      if (candidateActive()) {
        candidateDof = { ...candidateDof!, enabled };
        queueCandidateUpdate();
        return;
      }
      mutateDof({ enabled });
    });
    dofSource?.addEventListener("change", () => {
      const auto = dofSource.value === "auto";
      if (auto) {
        // 自动景深在明确采用前只改界面态，不写文档（避免无深度对象的非法自动来源）。
        autoPref = true;
        setHint(dofHint, candidateActive() || depthCandidate
          ? "深度候选已就绪：在照片上点选焦点并调整区间"
          : "点「估计深度」在本机估计；已采用的深度可直接点选换焦");
        paint();
        return;
      }
      autoPref = false;
      if (estimating || depthCandidate || candidateDof) {
        void discardCandidate();
      }
      const docDof = segment?.depth;
      if (docDof?.source === "auto") {
        // 从已采用的自动景深切到手工：去掉深度引用，保留其余设置，可一步撤销。
        void commit(dofSegment({ source: "manual", depth_ref: null }));
      } else {
        setHint(dofHint, "");
        paint();
      }
    });
    dofBokeh?.addEventListener("change", () => {
      const bokeh_shape = dofBokeh.value === "hexagon" ? "hexagon" : "circle";
      if (candidateActive()) {
        candidateDof = { ...candidateDof!, bokeh_shape };
        queueCandidateUpdate();
        return;
      }
      mutateDof({ bokeh_shape });
    });
    dofReset?.addEventListener("click", () =>
      void commit({ version: 2, depth: null, motion: segment?.motion ?? null }));
    motionOn?.addEventListener("change", () => mutateMotion({ enabled: Boolean(motionOn.checked) }));
    motionMode?.addEventListener("change", () =>
      mutateMotion({ mode: motionMode.value === "radial" ? "radial" : "directional" }));
    motionReset?.addEventListener("click", () =>
      void commit({ version: 2, depth: segment?.depth ?? null, motion: null }));
    dofEstimate?.addEventListener("click", () => void estimate());
    dofCancel?.addEventListener("click", () => void cancelEstimate());
    dofAdoptBtn?.addEventListener("click", () => void adoptCandidate());
    dofDiscardBtn?.addEventListener("click", () => void discardCandidate());
    dofManualBtn?.addEventListener("click", () => {
      // 改用手工范围：作废待采用候选与旧失败原因，保留原方案后写入手工来源。
      void (async () => {
        await discardCandidate();
        autoPref = false;
        await commit(dofSegment({ source: "manual", enabled: true, depth_ref: null }));
        setHint(dofHint, "已改用手工范围：可用前景、背景、清晰与擦除笔刷指定");
      })();
    });
    bindHoldButton(dofHold, "dof");
    bindHoldButton(motionHold, "motion");
    dofFocusPick?.addEventListener("click", () => {
      focusArmed = !focusArmed;
      if (focusArmed) {
        brushKind = null;
        centerArmed = false;
        autoPref = true;
        setHint(dofHint, "在照片上点选焦点（留白或无效处会保留上次焦点）");
      } else {
        setHint(dofHint, "");
      }
      updateCanvasOp();
      paintCanvasOps();
      paint();
    });
    for (const button of dofBrushButtons) {
      button.addEventListener("click", () => {
        const kind = String(button.dataset.dofBrush ?? "") as typeof brushKind;
        if (!kind) return;
        brushKind = brushKind === kind ? null : kind;
        if (brushKind) {
          focusArmed = false;
          centerArmed = false;
          const label = { foreground: "前景", background: "背景", clear: "清晰", erase: "擦除" }[brushKind];
          setHint(dofHint, `在照片上涂画${label}修正（松手记一笔，可撤销）`);
        } else {
          setHint(dofHint, "");
        }
        updateCanvasOp();
        paintCanvasOps();
      });
    }
    dofBrushClear?.addEventListener("click", () => clearCorrections());
    motionCenterPick?.addEventListener("click", () => {
      if (currentMotion().mode !== "radial") {
        setHint(motionHint, "先切到径向模式再设置中心");
        return;
      }
      centerArmed = !centerArmed;
      if (centerArmed) {
        brushKind = null;
        focusArmed = false;
        setHint(motionHint, "在照片上拖动或点击设置径向中心");
      } else {
        setHint(motionHint, "");
      }
      updateCanvasOp();
      paintCanvasOps();
    });
    dofMaskApply?.addEventListener("click", () => void copyMaskCoverage());
    dofCopyMotionProt?.addEventListener("click", () => copyProtection("motion"));
    motionCopyDofProt?.addEventListener("click", () => copyProtection("dof"));
    void refresh();
  }

  return {
    bind,
    refresh,
    estimate,
    cancelEstimate,
    setFocusFromCanvas,
    setCenterFromCanvas,
    hold,
    adoptCandidate,
    discardCandidate,
    clearCanvasOp,
    commitCorrection,
    clearCorrections,
    draftMotionCenter,
    finishCanvasDraft,
    cancelCanvasDraft,
    overlayState,
    get brushKind() { return brushKind; },
    get segment() { return segment; },
    get providerAvailable() { return providerAvailable; },
    get lensActive() { return lensActive; },
  };
}
