// V4-14/12 · 参考取色 → 显式赋色目标（渐变指定色标 / 双色调暗亮部）的独立候选。
// 只取色不改变参数；试用时大图与目标色标同步变化，采用一步写入，取消恢复原值。
// 锁定条目、色标与目标照片修订；目标消失或基线变化时废弃过期赋色。

import { cloneSegment, segmentFromConfirmed } from "./creative_style_model.js";

export interface ColorSampleLike {
  r: number;
  g: number;
  b: number;
  space: string;
  converted: boolean;
}

export interface ColorTarget {
  kind: "gradient" | "duotone";
  /** gradient 色标索引（0…stops.length-1）。 */
  index?: number;
  /** 锁定目标色标的原位置与颜色，删除/换标后旧引用失效。 */
  signature?: string;
  /** duotone 暗部/亮部。 */
  part?: "shadow" | "highlight";
}

export interface ColorAssignmentDeps {
  readBaseline(): { revision: number; segment: unknown } | null;
  previewDraft(segment: unknown): Promise<void>;
  commitDraft(): Promise<void>;
  cancelDraft(): Promise<void>;
  status?(text: string): void;
}

export interface TargetOption {
  value: string;
  label: string;
}

export function targetOptions(segment: unknown): TargetOption[] {
  const seg = segmentFromConfirmed(segment);
  const out: TargetOption[] = [];
  const stops = (seg.color as Record<string, any> | null)?.gradient?.stops;
  if (Array.isArray(stops)) {
    stops.forEach((stop, index) => {
      out.push({
        value: `gradient:${index}`,
        label: `渐变映射 · 色标 ${index + 1}（${stop.position}‰）`,
      });
    });
  }
  out.push({ value: "duotone:shadow", label: "双色调 · 暗部" });
  out.push({ value: "duotone:highlight", label: "双色调 · 亮部" });
  return out;
}

function stopSignature(segment: unknown, index: number | undefined): string | null {
  const stops = (segmentFromConfirmed(segment).color as Record<string, any> | null)?.gradient?.stops;
  if (!Array.isArray(stops) || index == null || index < 0 || index >= stops.length) return null;
  return `${stops[index].position}:${(stops[index].color ?? []).join(",")}`;
}

export function parseTarget(value: string, segment: unknown): ColorTarget | null {
  const [kind, arg] = String(value ?? "").split(":");
  if (kind === "duotone" && (arg === "shadow" || arg === "highlight")) {
    return { kind, part: arg };
  }
  if (kind === "gradient") {
    const index = Number(arg);
    const signature = stopSignature(segment, index);
    if (Number.isInteger(index) && signature) {
      return { kind, index, signature };
    }
  }
  return null;
}

export function createColorAssignment(deps: ColorAssignmentDeps) {
  let sample: ColorSampleLike | null = null;
  let target: ColorTarget | null = null;
  let baselineRevision = 0;
  let baselineSegment: unknown = null;
  let active = false;
  let displayed = false;
  let seq = 0;

  function clearTrial(): void {
    active = false;
    displayed = false;
    seq += 1;
  }

  function invalidate(): void {
    if (active) void deps.cancelDraft().catch(() => undefined);
    sample = null;
    target = null;
    baselineSegment = null;
    clearTrial();
  }

  function setSample(next: ColorSampleLike | null, revision: number): void {
    // 只保留最新色样；换色样作废旧试用。
    if (active) void deps.cancelDraft().catch(() => undefined);
    clearTrial();
    sample = next;
    baselineRevision = revision;
    baselineSegment = deps.readBaseline()?.segment ?? null;
    if (!sample) target = null;
  }

  function chooseTarget(value: string): boolean {
    const base = deps.readBaseline()?.segment ?? baselineSegment;
    const parsed = parseTarget(value, base);
    if (active) void deps.cancelDraft().catch(() => undefined);
    clearTrial();
    target = parsed;
    return Boolean(parsed);
  }

  function buildTrial(): unknown | null {
    if (!sample || !target) return null;
    const base = deps.readBaseline();
    if (!base || base.revision !== baselineRevision) return null;
    const seg = cloneSegment(segmentFromConfirmed(base.segment));
    const rgb: [number, number, number] = [sample.r, sample.g, sample.b];
    if (target.kind === "gradient") {
      const stops = (seg.color as Record<string, any> | null)?.gradient?.stops;
      if (!Array.isArray(stops) || target.index == null || target.index >= stops.length) return null;
      stops[target.index] = { ...stops[target.index], color: [...rgb] as [number, number, number] };
    } else if (target.kind === "duotone") {
      const duo = (seg.color as Record<string, any> | null)?.duotone;
      if (!duo || !target.part) return null;
      duo[target.part] = [...rgb] as [number, number, number];
    } else {
      return null;
    }
    return seg;
  }

  async function trial(): Promise<boolean> {
    if (!sample || !target) return false;
    const seg = buildTrial();
    if (!seg) {
      deps.status?.("赋色目标已失效，请重新选择");
      return false;
    }
    const mine = ++seq;
    baselineRevision = deps.readBaseline()?.revision ?? baselineRevision;
    baselineSegment = deps.readBaseline()?.segment ?? null;
    await deps.previewDraft(seg);
    if (mine !== seq) return false;
    active = true;
    displayed = true;
    deps.status?.("已试用取色，确认后采用或取消");
    return true;
  }

  async function adopt(): Promise<boolean> {
    if (!active || !displayed) return false;
    const base = deps.readBaseline();
    if (!base || base.revision !== baselineRevision || !target
      || (target.kind === "gradient"
        ? stopSignature(base.segment, target.index) !== target.signature
        : !target.part)) {
      deps.status?.("赋色目标或版本已变化，请重新试用");
      await cancel();
      return false;
    }
    const mine = ++seq;
    await deps.commitDraft();
    if (mine !== seq) return false;
    clearTrial();
    deps.status?.("已采用赋色");
    return true;
  }

  async function cancel(): Promise<void> {
    const wasActive = active;
    clearTrial();
    if (wasActive) await deps.cancelDraft();
    deps.status?.("已取消赋色");
  }

  return {
    setSample,
    chooseTarget,
    trial,
    adopt,
    cancel,
    invalidate,
    get sample() { return sample; },
    get target() { return target; },
    get active() { return active; },
    get canAdopt() { return active && displayed; },
    get canTrial() { return Boolean(sample && target); },
    get revision() { return baselineRevision; },
  };
}
