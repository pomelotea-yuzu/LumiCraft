// V4-12/9 · 紧凑色彩状态、显示环境代次与导出目标投影（严格 TS，纯函数）。

export interface DisplayEnvironmentSnapshot {
  valid?: boolean;
  displayId?: number;
  width?: number;
  height?: number;
  scaleMilli?: number;
  potentialHeadroom?: number;
  currentHeadroom?: number;
  colorSpace?: string;
  signature?: string;
  reason?: string | null;
}

export interface DisplayProbeView {
  p3ContextUsable?: boolean;
  p3RoundTripOk?: boolean;
}

export interface StatusRow {
  label: string;
  value: string;
}

export interface EditorColorStatusInput {
  sourceKind?: string | null;
  container?: string | null;
  fileName?: string | null;
  hdrDoc?: boolean;
  hdrSelected?: string | null;
  hdrView?: string | null;
  hdrHeadroom?: number | null;
  nativeEdrActive?: boolean;
  displayTarget?: string | null;
  displayGeneration?: number | null;
  fallbackReason?: string | null;
  hdrCapabilityReason?: string | null;
  /** V4-12/11：原生 EDR 无法叠加警示时的标注 SDR 检查视图。 */
  checkView?: boolean;
  displaySnapshot?: DisplayEnvironmentSnapshot | null;
  hasFrame?: boolean;
  frameColorSpace?: string | null;
  nativePhoto?: boolean;
  updating?: boolean;
}

export interface EditorColorStatusView {
  text: string;
  source: string;
  presentation: string;
  rows: StatusRow[];
}

export interface ExportColorStatusInput {
  hdrDoc?: boolean;
  format: string;
  color?: string | null;
  depth?: string | null;
  background?: string | null;
  dimensions?: [number, number] | null;
  previewReady?: boolean;
  previewActual?: boolean;
  region?: [number, number, number, number] | null;
  nativeEdrAccepted?: boolean;
  hdrHeadroom?: number | null;
  hdrAvailable?: boolean;
  capabilityReason?: string | null;
  /** V4-12/11：导出原生 EDR 无法叠加警示时切到标注的 SDR 检查视图。 */
  checkView?: boolean;
  displayTarget?: string | null;
  displayGeneration?: number | null;
  displayFallbackReason?: string | null;
  updating?: boolean;
}

export interface ExportColorStatusView {
  viewing: string;
  presentation: string;
  target: string;
  rows: StatusRow[];
}

function finite(value: unknown, fallback = 0): number {
  const n = Number(value);
  return Number.isFinite(n) ? n : fallback;
}

export function displayEnvironmentSignature(snapshot?: DisplayEnvironmentSnapshot | null): string {
  if (!snapshot || snapshot.valid !== true) return "unknown";
  if (typeof snapshot.signature === "string" && snapshot.signature.length) {
    return snapshot.signature;
  }
  return [
    finite(snapshot.displayId),
    Math.round(finite(snapshot.width)),
    Math.round(finite(snapshot.height)),
    Math.round(finite(snapshot.scaleMilli)),
    Math.round(finite(snapshot.potentialHeadroom) * 1000),
    Math.round(finite(snapshot.currentHeadroom) * 1000),
    String(snapshot.colorSpace ?? ""),
  ].join("|");
}

/** 能力未知或探测失败时退回 sRGB SDR，并给出可展示的原因。 */
export function chooseDisplayTargetSafe(
  probe?: DisplayProbeView | null,
  snapshot?: DisplayEnvironmentSnapshot | null,
): { target: "srgb" | "display-p3"; reason: string | null } {
  if (!snapshot || snapshot.valid !== true) {
    return {
      target: "srgb",
      reason: snapshot && snapshot.valid === false
        ? "屏幕显示配置未知，已回退 sRGB SDR"
        : "屏幕显示配置尚未就绪，已回退 sRGB SDR",
    };
  }
  if (probe?.p3ContextUsable !== true) {
    return { target: "srgb", reason: "当前画布不支持 Display P3，已回退 sRGB SDR" };
  }
  if (probe?.p3RoundTripOk !== true) {
    return { target: "srgb", reason: "Display P3 色域往返不可靠，已回退 sRGB SDR" };
  }
  return { target: "display-p3", reason: null };
}

export function sourceLabel(input: EditorColorStatusInput): string {
  if (input.sourceKind === "raw") return "RAW 显影";
  const container = String(input.container ?? "");
  const name = String(input.fileName ?? "");
  if (/jpe?g/i.test(container) || /\.jpe?g$/i.test(name)) return "JPEG";
  if (container) return container;
  return "图像";
}

function targetLabel(target?: string | null): string {
  return target === "display-p3" ? "Display P3" : "sRGB";
}

function displayConfigText(snapshot?: DisplayEnvironmentSnapshot | null): string {
  if (!snapshot || snapshot.valid !== true) return "未知（使用已核实的 sRGB SDR 回退）";
  const scale = (finite(snapshot.scaleMilli, 1000) / 1000).toFixed(2);
  const potential = finite(snapshot.potentialHeadroom, 1).toFixed(2);
  const current = finite(snapshot.currentHeadroom, 1).toFixed(2);
  return `${Math.round(finite(snapshot.width))}×${Math.round(finite(snapshot.height))} · ${scale}× · ${snapshot.colorSpace || "未知色域"} · EDR 上限 ${potential}× / 当前 ${current}×`;
}

/** 修图工作画面的一行紧凑状态 + 「文件与色彩」中的呈现回执明细。 */
export function editorColorStatus(input: EditorColorStatusInput): EditorColorStatusView {
  const source = sourceLabel(input);
  const target = targetLabel(input.displayTarget);
  const headroom = finite(input.hdrHeadroom, 1);
  const hdrMode = Boolean(input.hdrDoc);
  let presentation: string;
  let compact: string;
  if (hdrMode) {
    if (input.hdrSelected === "hdr") {
      if (input.checkView) {
        presentation = "SDR 检查";
        compact = "HDR 输入 · SDR 检查";
      } else if (input.hdrView === "hdr" && input.nativeEdrActive === true) {
        presentation = `原生 EDR${headroom > 1 ? ` · headroom ${headroom.toFixed(2)}×` : ""}`;
        compact = "HDR 输入 · 原生 EDR";
      } else {
        presentation = "SDR 模拟";
        compact = "HDR 输入 · SDR 模拟";
      }
    } else {
      presentation = `${target} SDR`;
      compact = `HDR 输入 · ${target} SDR`;
    }
  } else {
    presentation = `${target} SDR`;
    compact = `${source} · ${presentation}`;
  }
  let suffix = "";
  if (input.updating) suffix = " · 更新中";
  else if (input.hasFrame === false) suffix = " · 准备中";
  const text = `${compact}${suffix}`;
  const rows: StatusRow[] = [
    { label: "当前来源", value: source },
    { label: "输入解释", value: hdrMode ? "HDR 输入" : "SDR 输入" },
    { label: "实际呈现", value: presentation },
    { label: "显示配置", value: displayConfigText(input.displaySnapshot) },
    {
      label: "显示代次",
      value: `${finite(input.displayGeneration)} · ${target} SDR${input.fallbackReason ? ` · ${input.fallbackReason}` : ""}`,
    },
    {
      label: "呈现回执",
      value: input.hasFrame
        ? `帧 ${input.frameColorSpace || target} · 代次 ${finite(input.displayGeneration)} · ${input.nativePhoto ? "原生照片层" : "网页画布"}${input.nativeEdrActive ? " · 原生 EDR" : ""}`
        : "等待有效画面",
    },
  ];
  if (input.fallbackReason) rows.push({ label: "受限原因", value: input.fallbackReason });
  if (input.hdrCapabilityReason) rows.push({ label: "HDR 呈现说明", value: input.hdrCapabilityReason });
  return { text, source, presentation, rows };
}

function formatName(format: string): string {
  const f = String(format || "").toLowerCase();
  if (f === "heif10") return "HEIF";
  if (f === "jpeg") return "JPEG";
  return f ? f.toUpperCase() : "未知格式";
}

function colorName(color?: string | null): string {
  if (color === "displayP3" || color === "display-p3") return "Display P3";
  if (color === "bt2020" || color === "rec2020") return "BT.2020";
  return "sRGB";
}

function depthName(depth?: string | null, hdr = false): string {
  if (hdr || depth === "ten" || depth === "10") return "10 位";
  if (depth === "sixteen" || depth === "16") return "16 位";
  return "8 位";
}

function backgroundName(background?: string | null): string {
  return background === "keepAlpha" ? "保留透明" : background === "linearWhite" ? "白底" : "";
}

/** 导出目标文件规格摘要（计划文件，不因预览观看条件改变）。 */
export function exportTargetSummary(input: ExportColorStatusInput): string {
  const hdr = input.format === "heif10";
  const parts = [formatName(input.format)];
  if (hdr) {
    parts.push("BT.2020", "PQ", "10 位");
  } else {
    parts.push(colorName(input.color), "SDR", depthName(input.depth));
    const bg = backgroundName(input.background);
    if (bg) parts.push(bg);
  }
  if (input.dimensions && input.dimensions[0] > 0 && input.dimensions[1] > 0) {
    parts.push(`${input.dimensions[0]} × ${input.dimensions[1]}`);
  } else {
    parts.push("尺寸待核对");
  }
  return parts.join(" · ");
}

/** 导出面板分别说明正在看的画面、实际呈现方式与计划文件目标。 */
export function exportColorStatus(input: ExportColorStatusInput): ExportColorStatusView {
  const hdrOutput = input.format === "heif10";
  const screenTarget = targetLabel(input.displayTarget);
  const target = `计划文件目标：${exportTargetSummary(input)}`;
  let viewing: string;
  if (!input.previewReady) {
    viewing = input.updating ? "正在看的画面：更新中" : "正在看的画面：正在生成";
  } else {
    const viewLabel = input.previewActual ? "100% 局部" : "适窗预览";
    const regionText = input.previewActual && input.region
      ? ` ${input.region[2]}×${input.region[3]} @ (${input.region[0]}, ${input.region[1]})`
      : "";
    let shown: string;
    if (hdrOutput) {
      shown = input.checkView
        ? "HDR 成片 · SDR 检查"
        : input.nativeEdrAccepted === true ? "HDR 成片 · 原生 EDR" : "HDR 成片 · SDR 模拟";
    } else {
      const targetColor = colorName(input.color);
      shown = input.color === "displayP3" || input.color === "display-p3"
        ? `Display P3 成片 · 屏幕按 ${screenTarget} 观看`
        : "sRGB 成片 · SDR";
    }
    viewing = `正在看的画面：${viewLabel}${regionText} · ${shown}`;
  }
  let presentation: string;
  if (hdrOutput || input.hdrDoc) {
    if (input.checkView || (input.hdrAvailable === false || input.capabilityReason)) {
      presentation = input.checkView
        ? "实际呈现：SDR 检查（原生 EDR 不可叠加警示）"
        : `实际呈现：SDR 模拟（${input.capabilityReason ?? "原生 EDR 不可用"}）`;
    } else if (input.nativeEdrAccepted === true) {
      const hr = finite(input.hdrHeadroom, 1);
      presentation = `实际呈现：原生 EDR${hr > 1 ? `（headroom ${hr.toFixed(2)}×）` : ""}${input.updating ? " · 更新中" : ""}`;
    } else {
      presentation = `实际呈现：SDR 模拟${input.updating ? " · 更新中" : ""}`;
    }
  } else if (input.updating) {
    presentation = "实际呈现：更新中（正在重新探测屏幕）";
  } else {
    const extra = input.displayFallbackReason
      ? `（${input.displayFallbackReason}）`
      : (input.color === "displayP3" || input.color === "display-p3") && screenTarget === "sRGB"
        ? "（Display P3 成片按 sRGB 屏幕观看）"
        : "";
    presentation = `实际呈现：${screenTarget} SDR${extra}`;
  }
  const rows: StatusRow[] = [
    { label: "正在看的画面", value: viewing.replace(/^正在看的画面：/, "") },
    { label: "实际呈现", value: presentation.replace(/^实际呈现：/, "") },
    { label: "计划文件目标", value: target.replace(/^计划文件目标：/, "") },
    { label: "显示代次", value: `${finite(input.displayGeneration)} · ${screenTarget} SDR` },
    { label: "编码能力", value: input.capabilityReason ?? "可用" },
  ];
  if (input.displayFallbackReason) {
    rows.push({ label: "屏幕回退", value: input.displayFallbackReason });
  }
  return { viewing, presentation, target, rows };
}
