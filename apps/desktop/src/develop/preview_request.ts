// V4-05/3.1 · 画布预览请求的有类型边界：请求形状与手势作用域判定（纯逻辑，可单测）。
// 取景模式（适窗 / 100% / 自定倍率 / 裁剪工具视图）与观察配方由调用方规划后传入；
// 本模块统一换算请求的目标像素、原点、取样区域与冻结的显示/手势身份。

export type PreviewMode = "fit" | "full100" | "scaled" | "cropview";

export interface ViewportWire {
  width: number;
  height: number;
  dprMilli: number;
  panX: number;
  panY: number;
}

export interface PreviewPlanLike {
  mode: PreviewMode;
  observe: string;
  composition: { compositionId: string };
  grid: { width: number; height: number };
  origin: { x: number; y: number };
  region?: { width: number; height: number };
  /** 自定倍率的实际输出像素尺寸（一轴放得下时小于画布，由绘制居中）。 */
  target?: { width: number; height: number };
}

export interface PreviewRequestInput {
  seq: number;
  viewGeneration: number;
  viewport: ViewportWire;
  plan: PreviewPlanLike;
  editGeneration: number;
  activation: number;
  displayTarget: string;
  displayGeneration: number;
  /** 仅全局曝光等活跃手势候选；确认帧与普通请求为 null。 */
  gestureIntent: number | null;
  edrHeadroom: number | null | undefined;
  /** V4-12/10：按需工作图曝光/色域诊断（默认关闭）。 */
  diagnostics?: { exposure: boolean; gamut: boolean } | null;
  /** V4-15/4：候选预览——服务端候选段 + 临时深度附件替换确认配方。 */
  blurCandidate?: boolean;
  /** FIX10：换底草稿候选预览开关与服务端候选代次。 */
  backgroundCandidate?: boolean;
  backgroundCandidateGeneration?: number;
  /** V4-24/3.1：生成候选呈现槽代次（0 表示无候选）。 */
  generativeCandidateGeneration?: number;
}

export interface PreviewRequestWire {
  seq: number;
  viewGeneration: number;
  viewport: ViewportWire;
  compositionId: string;
  editGeneration: number;
  activation: number;
  mode: PreviewMode;
  observe: string;
  x: number;
  y: number;
  width: number;
  height: number;
  regionWidth?: number;
  regionHeight?: number;
  displayTarget: string;
  displayGeneration: number;
  gestureIntent?: number;
  edrHeadroom: number | null | undefined;
  /** 仅诊断开关启用时携带；关闭时不改变请求形状。 */
  diagnoseExposure?: boolean;
  diagnoseGamut?: boolean;
  /** V4-15/4：候选预览开关；仅开启时携带。 */
  blurCandidate?: boolean;
  /** FIX10：换底候选预览开关与代次；仅开启时携带。 */
  backgroundCandidate?: boolean;
  backgroundCandidateGeneration?: number;
  /** V4-24/3.1：生成候选呈现槽代次；仅开启时携带。 */
  generativeCandidateGeneration?: number;
}

export function buildPreviewRequest(input: PreviewRequestInput): PreviewRequestWire {
  // fit／cropview 的目标尺寸是画布设备像素；100% 用取样网格本身；scaled 按倍率给出实际像素尺寸，
  // 使放得下的轴保持比例并居中。
  const scaled = input.plan.mode === "scaled" ? input.plan.target : null;
  const width = input.plan.mode === "full100"
    ? input.plan.grid.width
    : scaled?.width ?? input.viewport.width;
  const height = input.plan.mode === "full100"
    ? input.plan.grid.height
    : scaled?.height ?? input.viewport.height;
  const request: PreviewRequestWire = {
    seq: input.seq,
    viewGeneration: input.viewGeneration,
    viewport: input.viewport,
    compositionId: input.plan.composition.compositionId,
    editGeneration: input.editGeneration,
    activation: input.activation,
    mode: input.plan.mode,
    observe: input.plan.observe,
    x: input.plan.origin.x,
    y: input.plan.origin.y,
    width,
    height,
    ...(input.plan.region
      ? { regionWidth: input.plan.region.width, regionHeight: input.plan.region.height }
      : {}),
    displayTarget: input.displayTarget,
    displayGeneration: input.displayGeneration,
    ...(input.gestureIntent != null ? { gestureIntent: input.gestureIntent } : {}),
    edrHeadroom: input.edrHeadroom,
    ...(input.diagnostics?.exposure || input.diagnostics?.gamut
      ? {
          diagnoseExposure: Boolean(input.diagnostics?.exposure),
          diagnoseGamut: Boolean(input.diagnostics?.gamut),
        }
      : {}),
    ...(input.blurCandidate ? { blurCandidate: true } : {}),
    ...(input.backgroundCandidate && input.backgroundCandidateGeneration
      ? {
          backgroundCandidate: true,
          backgroundCandidateGeneration: input.backgroundCandidateGeneration,
        }
      : {}),
    ...(input.generativeCandidateGeneration
      ? { generativeCandidateGeneration: input.generativeCandidateGeneration }
      : {}),
  };
  return request;
}

export interface GestureScopeLike {
  intent?: number;
  globalOnly?: boolean;
}

/**
 * V4-17/14：任何活跃手势在「成片」观察下都复用同一手势候选接纳（光色全局滑杆、
 * 逐人肤质/形变滑杆与局部/修复/液化笔迹）；「前」/工具观察、对照与无手势时继续按
 * 编辑代次严格校验。服务仍按意图号、补丁序号与内容键核对冻结快照是否属于活跃手势。
 */
export function gestureScopeIntent(
  gesture: GestureScopeLike | null | undefined,
  context: { tool: string; observe: string; compare: boolean },
): number | null {
  if (!gesture || typeof gesture.intent !== "number" || gesture.intent <= 0) return null;
  if (context.compare || context.observe !== "after") return null;
  return gesture.intent;
}
