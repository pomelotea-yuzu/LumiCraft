// V4-14/14 · 参考匹配独立候选：逐项勾选与强度、临时对照、取消、重试与明确采用。
// 试用阶段不进入普通手势的自动结束队列；只有看到最新候选画面且基线有效时才可一步采用。

import { adoptMatch, cloneSegment, segmentFromConfirmed } from "./creative_style_model.js";

export type MatchKey = "luminance" | "hue" | "saturation";

export interface MatchCandidateDeps {
  readBaseline(): { revision: number; segment: unknown; referenceId: number } | null;
  previewDraft(segment: unknown): Promise<void>;
  commitDraft(): Promise<void>;
  cancelDraft(): Promise<void>;
  status?(text: string): void;
}

export interface MatchAnalysisLike {
  interpretation?: number;
  luminance?: unknown;
  hue?: unknown;
  saturation?: unknown;
  luminance_available?: string;
  hue_available?: string;
  saturation_available?: string;
}

const KEYS: readonly MatchKey[] = ["luminance", "hue", "saturation"];

export function createMatchCandidate(deps: MatchCandidateDeps) {
  let analysis: MatchAnalysisLike | null = null;
  let selected: Record<MatchKey, boolean> = { luminance: false, hue: false, saturation: false };
  let strengths: Record<MatchKey, number> = { luminance: 100, hue: 100, saturation: 100 };
  let baselineRevision = 0;
  let baselineReference = 0;
  let baselineSegment: unknown = null;
  let active = false;
  let displayed = false;
  let comparing = false;
  let seq = 0;

  function clearTrial(): void {
    active = false;
    displayed = false;
    comparing = false;
    seq += 1;
  }

  function invalidate(): void {
    if (active) void deps.cancelDraft().catch(() => undefined);
    analysis = null;
    clearTrial();
  }

  function start(next: MatchAnalysisLike | null): void {
    if (active) void deps.cancelDraft().catch(() => undefined);
    clearTrial();
    analysis = next;
    const base = deps.readBaseline();
    baselineRevision = base?.revision ?? 0;
    baselineReference = base?.referenceId ?? 0;
    baselineSegment = base?.segment ?? null;
    selected = {
      luminance: Boolean(next?.luminance),
      hue: Boolean(next?.hue),
      saturation: Boolean(next?.saturation),
    };
    strengths = { luminance: 100, hue: 100, saturation: 100 };
  }

  function buildTrial(): unknown | null {
    if (!analysis) return null;
    const base = deps.readBaseline();
    if (!base || base.revision !== baselineRevision || base.referenceId !== baselineReference) {
      return null;
    }
    const seg = adoptMatch(segmentFromConfirmed(base.segment), analysis as Record<string, unknown>, selected);
    const match = (seg.color as Record<string, any> | null)?.reference_match;
    if (!match) return null;
    for (const key of KEYS) {
      const component = match[key]?.spec?.component;
      if (component) {
        component.strength_percent = Math.max(0, Math.min(100, Math.round(strengths[key])));
        component.enabled = true;
      }
    }
    return cloneSegment(seg);
  }

  async function preview(): Promise<boolean> {
    if (!analysis || !Object.values(selected).some(Boolean)) {
      clearTrial();
      return false;
    }
    const seg = buildTrial();
    if (!seg) {
      deps.status?.("基线已变化，请重新匹配");
      clearTrial();
      return false;
    }
    const mine = ++seq;
    comparing = false;
    await deps.previewDraft(seg);
    if (mine !== seq) return false;
    active = true;
    displayed = true;
    return true;
  }

  function setSelected(key: MatchKey, checked: boolean): void {
    if (!KEYS.includes(key)) return;
    selected[key] = checked;
    clearTrial();
  }

  function setStrength(key: MatchKey, value: number): void {
    if (!KEYS.includes(key)) return;
    strengths[key] = Math.max(0, Math.min(100, Math.round(value)));
    clearTrial(); // 最新帧必须重新绘制后才允许采用
  }

  async function compareBefore(): Promise<void> {
    if (!active) return;
    const mine = ++seq;
    comparing = true;
    await deps.previewDraft(segmentFromConfirmed(baselineSegment));
    if (mine === seq) comparing = true;
  }

  async function releaseCompare(): Promise<void> {
    if (!comparing) return;
    comparing = false;
    await preview();
  }

  async function adopt(): Promise<boolean> {
    if (!active || !displayed || comparing) return false;
    const base = deps.readBaseline();
    if (!base || base.revision !== baselineRevision || base.referenceId !== baselineReference) {
      deps.status?.("基线已变化，请重新匹配");
      await cancel();
      return false;
    }
    const mine = ++seq;
    await deps.commitDraft();
    if (mine !== seq) return false;
    clearTrial();
    deps.status?.("已采用参考匹配");
    return true;
  }

  async function cancel(): Promise<void> {
    const wasActive = active;
    clearTrial();
    if (wasActive) await deps.cancelDraft();
  }

  return {
    start,
    preview,
    setSelected,
    setStrength,
    compareBefore,
    releaseCompare,
    adopt,
    cancel,
    invalidate,
    get analysis() { return analysis; },
    get selected() { return selected; },
    get strengths() { return strengths; },
    get active() { return active; },
    get displayed() { return displayed; },
    get comparing() { return comparing; },
    get canAdopt() { return active && displayed && !comparing; },
  };
}
