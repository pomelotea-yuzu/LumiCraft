// V4-17/2 · 人像选择与画布命中的纯逻辑（严格 TS）。
//
// 选择状态按当前版本作用域保存；多人多选只在用户主动进入后生效。
// 检测候选只以几何框作为临时身份：重识别顺序变化后按框找回原选择，
// 找不到就不猜。画布只命中明确人物，重叠处交给人物列表。

export interface PersonBox {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

export function sameBox(a: PersonBox | null | undefined, b: PersonBox | null | undefined): boolean {
  if (!a || !b) return false;
  return a.x0 === b.x0 && a.y0 === b.y0 && a.x1 === b.x1 && a.y1 === b.y1;
}

/** 检测错序后按原候选框找回序号；找不到返回 -1（不按旧序号误选）。 */
export function resolveCandidateIndex(
  candidates: ReadonlyArray<PersonBox>,
  previous: PersonBox | null | undefined,
): number {
  if (!previous) return -1;
  return candidates.findIndex((candidate) => sameBox(candidate, previous));
}

export interface CanvasHitInput {
  source: { x: number; y: number } | null;
  candidates: ReadonlyArray<PersonBox & { handle?: string }>;
  /** 已采用人物可提供的命中框（可选）；缺框时不在画布命中。 */
  people?: ReadonlyArray<{ key: string; box?: PersonBox | null }>;
}

export interface CanvasHit {
  kind: "candidate" | "person" | "ambiguous" | "none";
  index?: number;
  key?: string;
  /** 命中重叠时的候选数，供就近提示。 */
  overlap?: number;
}

function contains(box: PersonBox, point: { x: number; y: number }): boolean {
  return point.x >= box.x0 && point.x <= box.x1 && point.y >= box.y0 && point.y <= box.y1;
}

/** V4-17/2：画布点击只命中明确人物；重叠时返回 ambiguous 由列表选人。 */
export function hitPortraitAt(input: CanvasHitInput): CanvasHit {
  if (!input.source) return { kind: "none" };
  const hits: CanvasHit[] = [];
  for (const [index, candidate] of input.candidates.entries()) {
    if (contains(candidate, input.source)) hits.push({ kind: "candidate", index });
  }
  for (const person of input.people ?? []) {
    if (person.box && contains(person.box, input.source)) hits.push({ kind: "person", key: person.key });
  }
  if (hits.length === 0) return { kind: "none" };
  if (hits.length > 1) return { kind: "ambiguous", overlap: hits.length };
  return hits[0];
}

export interface SelectionState {
  /** 主选择：用于参数与范围操作。 */
  primary: string | null;
  /** 明确多选时勾选的人物键集合（含主选择）。 */
  selected: string[];
  /** 用户主动进入多选模式后为真。 */
  multi: boolean;
}

export function createSelectionState(): SelectionState {
  return { primary: null, selected: [], multi: false };
}

export function selectionCount(state: SelectionState): number {
  return state.multi ? state.selected.length : state.primary ? 1 : 0;
}

/** 普通点选：清空多选并只保留主选择。 */
export function selectSingle(state: SelectionState, key: string | null): SelectionState {
  if (!key) return { ...state, primary: null, selected: [], multi: false };
  return { primary: key, selected: [key], multi: false };
}

/** 多选模式下点按：主选择跟随最后点选，集合增删；至少保留一个。 */
export function toggleSelected(state: SelectionState, key: string): SelectionState {
  const has = state.selected.includes(key);
  if (has && state.selected.length === 1) return state;
  const selected = has ? state.selected.filter((item) => item !== key) : [...state.selected, key];
  const primary = has ? (state.primary === key ? selected[selected.length - 1] ?? null : state.primary) : key;
  return { ...state, primary, selected, multi: true };
}

export function enterMulti(state: SelectionState): SelectionState {
  const primary = state.primary;
  return { ...state, multi: true, selected: primary ? [primary] : state.selected };
}

export function exitMulti(state: SelectionState): SelectionState {
  return { ...state, multi: false, selected: state.primary ? [state.primary] : [] };
}

/** 文档或版本变化后只保留仍存在的人物；主选择丢失时回退到第一个。 */
export function pruneSelection(state: SelectionState, validKeys: ReadonlyArray<string>): SelectionState {
  const valid = new Set(validKeys);
  const selected = state.selected.filter((key) => valid.has(key));
  let primary = state.primary && valid.has(state.primary) ? state.primary : null;
  if (!primary) primary = selected[0] ?? validKeys[0] ?? null;
  if (primary && !selected.includes(primary)) selected.unshift(primary);
  return { primary, selected, multi: state.multi && selected.length > 0 };
}

export interface SelectionScope {
  activation: number | null;
  variantId: string;
}

/** 版本/会话身份是否变化：变化后检测候选与临时范围必须作废，不跨版本沿用。 */
export function scopeChanged(previous: SelectionScope | null, next: SelectionScope): boolean {
  if (!previous) return false;
  return previous.activation !== next.activation || previous.variantId !== next.variantId;
}
