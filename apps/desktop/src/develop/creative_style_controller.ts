// V4-14 · 创意风格右栏控制器（严格 TS）。
// 13 项分项的启停、强度、换序、复位、色标、光效手柄与参考匹配采用，
// 统一经共享意图手势（creativeStyle 补丁）进入 Rust 接收与补丁校验；
// 强度连续拖动只保留最新值、松手确认一次，取消恢复确认值与画面。

import {
  adoptMatch,
  cloneSegment,
  COLOR_KEYS,
  CREATIVE_STYLE_SEGMENT_VERSION,
  createComponent,
  definitionOf,
  EFFECT_KEYS,
  isSegmentEmpty,
  isValidOrder,
  moveColorStep,
  resetComponent,
  segmentFromConfirmed,
  setComponent,
  type ComponentKey,
  type CreativeStyleSegment,
  type StyleGroup,
} from "./creative_style_model.js";
import {
  addStop,
  moveStop,
  normalizeStops,
  removeStop,
  setStopColor,
} from "../shared/gradient_stops.js";
import { normalizeShape } from "../shared/effect_handles.js";
import type { GestureController, GesturePatch, SettleResult } from "./gesture_controller.js";

function errorText(error: unknown): string {
  const obj = error && typeof error === "object" ? (error as { message?: unknown }) : null;
  return String(obj?.message ?? error ?? "");
}

function hexToRgb(hex: string): [number, number, number] | null {
  const match = /^#?([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(String(hex ?? ""));
  return match
    ? [parseInt(match[1], 16), parseInt(match[2], 16), parseInt(match[3], 16)]
    : null;
}

function rgbToHex(rgb: unknown): string {
  const arr = Array.isArray(rgb) ? rgb : [0, 0, 0];
  return `#${[0, 1, 2].map((i) => Math.max(0, Math.min(255, Math.round(Number(arr[i]) || 0)))
    .toString(16).padStart(2, "0")).join("")}`;
}

interface RowRefs {
  key: ComponentKey;
  group: StyleGroup;
  row: Element;
  toggle: HTMLInputElement | null;
  slider: HTMLInputElement | null;
  number: HTMLInputElement | null;
  output: HTMLOutputElement | null;
  reset: HTMLButtonElement | null;
  up: HTMLButtonElement | null;
  down: HTMLButtonElement | null;
}

interface DetailField {
  path: string[];
  label: string;
  min: number;
  max: number;
}

interface RangeOption {
  id: string;
  label: string;
  kind: string;
  usable: boolean;
  reason: string | null;
}

const SHAPE_FIELDS: DetailField[] = [
  { path: ["shape", "center_x"], label: "中心 X", min: 0, max: 1000 },
  { path: ["shape", "center_y"], label: "中心 Y", min: 0, max: 1000 },
  { path: ["shape", "radius_x"], label: "半轴 X", min: 10, max: 1000 },
  { path: ["shape", "radius_y"], label: "半轴 Y", min: 10, max: 1000 },
  { path: ["shape", "feather"], label: "羽化", min: 0, max: 1000 },
  { path: ["shape", "rotation"], label: "转向", min: 0, max: 360 },
];

// 调色与光效的展开参数：色标/暗亮部、尺寸/羽化、柔焦半径、辉光阈值/半径与颗粒粗细。
const DETAIL_FIELDS: Partial<Record<ComponentKey, DetailField[]>> = {
  gradient: [],
  duotone: [
    { path: ["balance"], label: "平衡点", min: 0, max: 1000 },
    { path: ["transition"], label: "过渡宽度", min: 1, max: 1000 },
  ],
  selective: [
    { path: ["hue_center"], label: "色相中心", min: 0, max: 360 },
    { path: ["width"], label: "宽度", min: 0, max: 1000 },
    { path: ["feather"], label: "羽化", min: 0, max: 1000 },
  ],
  split_tone: [
    { path: ["shadow_hue"], label: "暗部色相", min: 0, max: 360 },
    { path: ["shadow_sat"], label: "暗部饱和", min: 0, max: 100 },
    { path: ["highlight_hue"], label: "亮部色相", min: 0, max: 360 },
    { path: ["highlight_sat"], label: "亮部饱和", min: 0, max: 100 },
  ],
  film_tone: [
    { path: ["shadow_hue"], label: "暗部色相", min: 0, max: 360 },
    { path: ["shadow_sat"], label: "暗部饱和", min: 0, max: 100 },
    { path: ["highlight_hue"], label: "亮部色相", min: 0, max: 360 },
    { path: ["highlight_sat"], label: "亮部饱和", min: 0, max: 100 },
  ],
  vignette: [
    { path: ["inner"], label: "内边界", min: 0, max: 999 },
    { path: ["outer"], label: "外边界", min: 1, max: 1000 },
  ],
  spot: SHAPE_FIELDS,
  leak: SHAPE_FIELDS,
  local_light: [{ path: ["ev_tenths"], label: "曝光量", min: -100, max: 100 }, ...SHAPE_FIELDS],
  soft_focus: [{ path: ["radius"], label: "柔焦半径", min: 1, max: 32 }],
  glow_ext: [
    { path: ["threshold"], label: "辉光阈值", min: 0, max: 1000 },
    { path: ["radius"], label: "扩散半径", min: 1, max: 64 },
  ],
  grain_size: [{ path: ["coarseness"], label: "颗粒粗细", min: 2, max: 8 }],
};

// 作用范围可被绑定的分项：5 项创意调色与褪色；匹配三项另由参考匹配详情控制。
const RANGE_KEYS: readonly ComponentKey[] = [...COLOR_KEYS, "fade"];

interface Listener {
  (event: any): void;
}

interface FakeElement {
  addEventListener(name: string, fn: Listener): void;
  removeEventListener?(name: string, fn: Listener): void;
}

export interface CreativeStyleControllerDeps {
  document: Document;
  invoke: (cmd: string, args?: Record<string, unknown>) => Promise<any>;
  readContext: () => { creativeStyle?: unknown; creative_style?: unknown; activationId?: number };
  /** 唯一写入控制器：同一意图序列承载开始、草稿、确认与取消。 */
  sharedIntent: GestureController;
  /** 当前源已确认的范围对象；逐条核验，坏对象标不可用。 */
  readRangeOptions?: () => Promise<Array<{
    id: string; label: string; kind: string; usable: boolean; reason: string | null;
  }>>;
  isTrialActive?: () => boolean;
  status?: (text: string) => void;
  clearError?: () => void;
  fail?: (message: string) => void;
  applyRevision?: (out: any) => void;
  refreshStatus?: () => Promise<unknown>;
  refreshPanel?: () => Promise<unknown>;
  requestPreview?: () => Promise<unknown>;
}

export function createCreativeStyleController(deps: CreativeStyleControllerDeps) {
  const doc = deps.document;
  const status = deps.status ?? ((_text: string) => undefined);
  const fail = deps.fail ?? ((message: string) => status(message));
  const sharedIntent = deps.sharedIntent;
  const rows = new Map<ComponentKey, RowRefs>();
  for (const key of [...COLOR_KEYS, ...EFFECT_KEYS]) {
    const row = doc.querySelector(`.creative-row[data-creative="${key}"]`);
    if (!row) continue;
    rows.set(key, {
      key,
      group: COLOR_KEYS.includes(key) ? "color" : "effects",
      row,
      toggle: row.querySelector(".creative-on") as HTMLInputElement | null,
      slider: row.querySelector(".creative-strength") as HTMLInputElement | null,
      number: row.querySelector(".creative-number") as HTMLInputElement | null,
      output: row.querySelector("output") as HTMLOutputElement | null,
      reset: row.querySelector(".creative-reset") as HTMLButtonElement | null,
      up: row.querySelector(".creative-up") as HTMLButtonElement | null,
      down: row.querySelector(".creative-down") as HTMLButtonElement | null,
    });
  }
  const hint = doc.getElementById("creative-trial-hint");
  const statusEl = doc.getElementById("creative-status");
  const orderList = doc.getElementById("creative-order-list");
  const orderActions = doc.getElementById("creative-order-actions");
  const orderConfirm = doc.getElementById("creative-order-confirm");
  const orderCancel = doc.getElementById("creative-order-cancel");
  const slotNodes = new Map<string, Element>();

  let committed: CreativeStyleSegment = segmentFromConfirmed(null);
  let draft: CreativeStyleSegment | null = null;
  let gestureStarting: Promise<void> | null = null;
  let pointerActive = false;
  let keyboardGesture = false;
  let orderCandidate: string[] | null = null;
  let renderedOrder = "";
  let bound = false;
  const cleanups: Array<() => void> = [];
  const detailInputs = new Map<ComponentKey, Array<{ field: DetailField; input: HTMLInputElement }>>();
  const colorInputs = new Map<string, Array<{ path: string[]; input: HTMLInputElement }>>();
  let gradientStopsBox: Element | null = null;
  let stopsSignature = "";
  let rangeOptions: RangeOption[] = [];
  let matchDetail: Element | null = null;
  const rangeSelects = new Map<ComponentKey, HTMLSelectElement>();
  const matchRanges: Record<string, HTMLSelectElement> = {};
  let matchNeutral: HTMLInputElement | null = null;
  let matchSkin: HTMLSelectElement | null = null;

  function listen(el: FakeElement | null, name: string, fn: Listener): void {
    if (!el) return;
    el.addEventListener(name, fn);
    cleanups.push(() => el.removeEventListener?.(name, fn));
  }

  function trialBlocking(): boolean {
    return typeof deps.isTrialActive === "function" && deps.isTrialActive();
  }

  function confirmedFromContext(): unknown {
    const ctx = deps.readContext();
    return ctx.creativeStyle ?? ctx.creative_style ?? null;
  }

  // 按实际 color_order 显示创意调色、参考匹配与 LUT 组的位置；光效仍按固定顺序。
  function slotElement(key: "style.color.lut" | "style.color.match"): Element | null {
    if (!orderList || typeof doc.createElement !== "function") return null;
    let node = slotNodes.get(key);
    if (!node) {
      node = doc.createElement("div");
      node.className = "creative-slot";
      node.setAttribute("data-color-slot", key);
      node.setAttribute("role", "listitem");
      const label = doc.createElement("span");
      label.textContent = key === "style.color.lut" ? "LUT 组" : "参考匹配";
      const state = doc.createElement("span");
      state.className = "creative-slot-state";
      node.append(label, state);
      slotNodes.set(key, node);
    }
    return node;
  }

  function syncOrder(order: readonly string[], segment: CreativeStyleSegment): void {
    if (!orderList || !isValidOrder(order)) return;
    const signature = order.join(",");
    if (signature !== renderedOrder) {
      renderedOrder = signature;
      const kids: Element[] = [];
      for (const key of order) {
        if (key === "style.color.lut" || key === "style.color.match") {
          const slot = slotElement(key);
          if (slot) kids.push(slot);
        } else {
          const row = rows.get(key.replace("style.color.", "") as ComponentKey);
          if (row) kids.push(row.row);
        }
      }
      (orderList as any).replaceChildren?.(...kids);
    }
    const match = segment.color?.reference_match as Record<string, any> | undefined;
    const matchActive = Boolean(match && ["luminance", "hue", "saturation"]
      .some((k) => match[k]?.spec?.component?.enabled && match[k].spec.component.strength_percent > 0));
    const lutSlot = slotNodes.get("style.color.lut");
    const matchSlot = slotNodes.get("style.color.match");
    const lutState = lutSlot?.querySelector?.(".creative-slot-state");
    const matchState = matchSlot?.querySelector?.(".creative-slot-state");
    if (lutState) lutState.textContent = "按整组位置执行";
    if (matchState) matchState.textContent = matchActive ? "已启用" : "未启用";
  }

  function takeoverHints(): { glow: boolean; grain: boolean } {
    const ctx = deps.readContext() as any;
    const film = ctx?.filmStyle ?? ctx?.film_style;
    const fx = current().effects as Record<string, any> | null;
    const active = (base: any, ext: any) => Boolean(
      base?.enabled && base.strength_percent > 0 && ext?.enabled && ext.strength_percent > 0,
    );
    return {
      glow: active(film?.glow, fx?.glow_ext?.component),
      grain: active(film?.grain, fx?.grain_size?.component),
    };
  }

  function paint(segment: CreativeStyleSegment): void {
    for (const row of rows.values()) {
      const bag = row.group === "color" ? segment.color : segment.effects;
      const comp = ((bag as Record<string, any> | null)?.[row.key]?.component ?? {
        enabled: false, strength_percent: 0,
      }) as { enabled: boolean; strength_percent: number };
      const def = definitionOf(row.group, row.key);
      if (row.slider && doc.activeElement !== row.slider) {
        row.slider.value = String(comp.strength_percent);
      }
      if (row.number && doc.activeElement !== row.number) {
        row.number.value = String(comp.strength_percent);
      }
      if (row.toggle) row.toggle.checked = Boolean(comp.enabled);
      if (row.output) row.output.textContent = String(comp.strength_percent);
      row.row.setAttribute("data-active", comp.enabled && comp.strength_percent > 0 ? "1" : "0");
      row.row.setAttribute("data-effective", def.suggestedStrength > 0 && comp.enabled && comp.strength_percent > 0 ? "1" : "0");
      const blocked = trialBlocking();
      for (const el of [row.toggle, row.slider, row.number, row.reset, row.up, row.down]) {
        if (el) el.disabled = blocked;
      }
      for (const { field, input } of detailInputs.get(row.key) ?? []) {
        let val: any = (bag as Record<string, any> | null)?.[row.key];
        for (const part of field.path) val = val?.[part];
        if (doc.activeElement !== input && val !== undefined) input.value = String(val);
        input.disabled = blocked;
      }
    }
    for (const [key, inputs] of colorInputs) {
      const item = (segment.color as Record<string, any> | null)?.[key];
      for (const { path, input } of inputs) {
        if (doc.activeElement !== input) input.value = rgbToHex(item?.[path[0]]);
        input.disabled = trialBlocking();
      }
    }
    syncGradientStops(segment);
    for (const [key, select] of rangeSelects) {
      const bag = (COLOR_KEYS.includes(key) ? segment.color : segment.effects) as Record<string, any> | null;
      syncRangeSelect(select, bag?.[key]?.range?.mask_id ?? "");
    }
    const match = segment.color?.reference_match as Record<string, any> | undefined;
    for (const part of ["luminance", "hue", "saturation"]) {
      if (matchRanges[part]) syncRangeSelect(matchRanges[part], match?.[part]?.spec?.range?.mask_id ?? "");
    }
    if (matchNeutral) {
      matchNeutral.checked = Boolean(match?.protect_neutral);
      matchNeutral.disabled = trialBlocking();
    }
    if (matchSkin) syncRangeSelect(matchSkin, match?.protect_skin_range_id ?? "");
    if (matchDetail) (matchDetail as HTMLElement).hidden = !segment.color?.reference_match;
    const takeover = takeoverHints();
    for (const [key, active] of [["glow_ext", takeover.glow], ["grain_size", takeover.grain]] as const) {
      const row = rows.get(key);
      if (!row) continue;
      row.row.setAttribute("data-takeover", active ? "1" : "0");
      let badge = row.row.querySelector?.(".creative-takeover") as HTMLElement | null;
      if (!badge && typeof doc.createElement === "function") {
        badge = doc.createElement("span") as HTMLElement;
        badge.className = "creative-takeover tool-hint";
        badge.textContent = "扩展接管基础强度，停用或归零恢复基础";
        row.row.append(badge);
      }
      if (badge) badge.hidden = !active;
    }
    if (hint) hint.hidden = !trialBlocking();
    syncOrder(segment.color_order, segment);
  }

  function syncFromContext(): void {
    committed = segmentFromConfirmed(confirmedFromContext());
    if (!sharedIntent.activeGesture) {
      draft = null;
      paint(committed);
    }
  }

  function current(): CreativeStyleSegment {
    return draft ?? committed;
  }

  function patchFor(segment: CreativeStyleSegment | null): GesturePatch[] {
    const empty = segment == null || isSegmentEmpty(segment);
    // V4-14/7：首次建立、实际修改创意参数或采用候选都写 v2；v1 旧段不主动升级。
    const out = empty ? null : { ...segment, version: CREATIVE_STYLE_SEGMENT_VERSION };
    return [{
      kind: "creativeStyle",
      clear: empty,
      segmentJson: empty ? undefined : JSON.stringify(out),
    }];
  }

  function commitOutcome(result: SettleResult | null): boolean {
    if (!result || (result.status !== "confirmed" && result.status !== "unchanged")) {
      draft = null;
      paint(committed);
      return false;
    }
    deps.applyRevision?.(result);
    const docOut = result.document as Record<string, any> | null;
    committed = segmentFromConfirmed(docOut?.creative_style ?? docOut?.creativeStyle ?? null);
    draft = null;
    paint(committed);
    return true;
  }

  async function afterCommit(message: string, result: SettleResult | null): Promise<void> {
    if (!commitOutcome(result)) {
      status("创意风格未确认，已恢复上次确认值");
      await deps.requestPreview?.();
      return;
    }
    status(message);
    await deps.refreshStatus?.();
    await deps.refreshPanel?.();
    await deps.requestPreview?.();
  }

  async function setOnce(segment: CreativeStyleSegment, message: string): Promise<void> {
    if (trialBlocking()) return;
    try {
      const result = await sharedIntent.apply(patchFor(segment), { commit: true });
      await afterCommit(message, result as SettleResult | null);
    } catch (error) {
      draft = null;
      paint(committed);
      fail(errorText(error));
    }
  }

  // 先登记一次开始，慢开始期间只保留最新输入；PatchQueue 合并中间草稿，松手冲刷末值再确认一次。
  function beginGesture(): Promise<void> {
    if (gestureStarting) return gestureStarting;
    gestureStarting = (async () => {
      await sharedIntent.ensure();
      draft = segmentFromConfirmed(draft ?? committed);
    })().finally(() => { gestureStarting = null; });
    return gestureStarting;
  }

  async function queueDraft(segment: CreativeStyleSegment): Promise<void> {
    await beginGesture();
    draft = segment;
    // 开始回执迟到后仍以最新本地值为准，避免旧输入覆盖末值。
    await sharedIntent.apply(patchFor(draft));
    await deps.requestPreview?.();
  }

  async function finishGesture(): Promise<void> {
    try {
      // 先等「开始」登记完成，确保排队中的草稿在封存前交给共享意图，
      // 否则会在 begin 迟到时提前空结算并误建第二次手势。
      await gestureStarting?.catch(() => undefined);
      const result = await sharedIntent.finish();
      await afterCommit("创意风格已确认", result);
    } catch (error) {
      draft = null;
      paint(committed);
      fail(errorText(error));
    }
  }

  async function cancelGesture(): Promise<void> {
    await gestureStarting?.catch(() => undefined);
    await sharedIntent.cancel();
    draft = null;
    paint(committed);
    await deps.requestPreview?.();
  }

  function strengthFromSlider(slider: HTMLInputElement, fallback: number): number {
    const value = Number(slider.value);
    return Number.isFinite(value) ? Math.max(0, Math.min(100, Math.round(value))) : fallback;
  }

  // V4-14/3：展开详情的参数控件与数值控件写同一段参数与撤销链；复位只改当前项。
  async function setField(
    key: ComponentKey,
    path: string[],
    value: number | [number, number, number],
  ): Promise<void> {
    if (trialBlocking()) return;
    const next = cloneSegment(current());
    const bag = (COLOR_KEYS.includes(key) ? next.color : next.effects) as Record<string, any> | null;
    const item = bag?.[key];
    if (!item) return;
    let target = item;
    for (const part of path.slice(0, -1)) target = target[part] ??= {};
    target[path[path.length - 1]] = value;
    await setOnce(next, `${definitionOf(COLOR_KEYS.includes(key) ? "color" : "effects", key).label}参数已更新`);
  }

  function syncRangeSelect(select: HTMLSelectElement, selectedId: string): void {
    const option = selectedId ? rangeOptions.find((o) => o.id === selectedId) : null;
    const broken = Boolean(selectedId && (!option || !option.usable));
    select.dataset.broken = broken ? "1" : "0";
    const items: string[] = ["<option value=\"\">全图</option>"];
    for (const opt of rangeOptions) {
      if (!opt.usable) continue;
      const escaped = opt.label.replace(/[<>&"]/g, "");
      items.push(`<option value="${opt.id.replace(/["<>]/g, "")}">${escaped}</option>`);
    }
    if (broken) {
      items.push(`<option value="${selectedId.replace(/["<>]/g, "")}" disabled>范围不可用（${option?.reason ?? "range.mask_missing"}）</option>`);
    }
    select.innerHTML = items.join("");
    select.value = selectedId;
    select.disabled = trialBlocking();
  }

  async function refreshRangeOptions(): Promise<void> {
    if (!deps.readRangeOptions) return;
    rangeOptions = await deps.readRangeOptions();
    paint(current());
  }

  async function setRange(key: ComponentKey, maskId: string): Promise<void> {
    if (trialBlocking()) return;
    const option = maskId ? rangeOptions.find((o) => o.id === maskId) : null;
    if (maskId && (!option || !option.usable)) { paint(current()); return; }
    const next = cloneSegment(current());
    const bag = (COLOR_KEYS.includes(key) ? next.color : next.effects) as Record<string, any> | null;
    const item = bag?.[key];
    if (!item) return;
    item.range = { mask_id: maskId };
    await setOnce(next, `${definitionOf(COLOR_KEYS.includes(key) ? "color" : "effects", key).label}范围已更新`);
  }

  function matchOf(segment: CreativeStyleSegment): Record<string, any> {
    const color = (segment.color ??= {}) as Record<string, any>;
    color.reference_match ??= {
      interpretation: 1, luminance: null, hue: null, saturation: null,
      protect_neutral: false, protect_skin_range_id: "",
    };
    return color.reference_match as Record<string, any>;
  }

  async function setMatchRange(part: string, maskId: string): Promise<void> {
    if (trialBlocking()) return;
    const option = maskId ? rangeOptions.find((o) => o.id === maskId) : null;
    if (maskId && (!option || !option.usable)) { paint(current()); return; }
    const next = cloneSegment(current());
    const match = matchOf(next);
    const item = match[part];
    if (!item?.spec) return;
    item.spec.range = { mask_id: maskId };
    await setOnce(next, "参考匹配范围已更新");
  }

  async function setMatchProtection(patch: {
    protect_neutral?: boolean;
    protect_skin_range_id?: string;
  }): Promise<void> {
    if (trialBlocking()) return;
    if (patch.protect_skin_range_id) {
      const option = rangeOptions.find((o) => o.id === patch.protect_skin_range_id);
      if (!option || !option.usable) { paint(current()); return; }
    }
    const next = cloneSegment(current());
    const match = matchOf(next);
    Object.assign(match, patch);
    await setOnce(next, "参考匹配保护已更新");
  }

  function buildDetails(): void {
    if (typeof doc.createElement !== "function") return;
    for (const [key, fields] of Object.entries(DETAIL_FIELDS) as Array<[ComponentKey, DetailField[]]>) {
      const row = rows.get(key);
      if (!row) continue;
      const details = doc.createElement("details");
      details.className = "creative-detail";
      details.setAttribute("data-creative-detail", key);
      const summary = doc.createElement("summary");
      summary.textContent = "参数";
      details.append(summary);
      if (RANGE_KEYS.includes(key)) {
        const label = doc.createElement("label");
        label.className = "creative-detail-field";
        label.textContent = "作用范围";
        const select = doc.createElement("select") as HTMLSelectElement;
        select.className = "creative-range-select";
        select.setAttribute("aria-label", `${definitionOf(row.group, key).label}作用范围`);
        listen(select, "change", () => void setRange(key, select.value));
        label.append(select);
        details.append(label);
        rangeSelects.set(key, select);
      }
      const inputs: Array<{ field: DetailField; input: HTMLInputElement }> = [];
      for (const field of fields) {
        const label = doc.createElement("label");
        label.className = "creative-detail-field";
        label.textContent = field.label;
        const input = doc.createElement("input") as HTMLInputElement;
        input.type = "number";
        input.min = String(field.min);
        input.max = String(field.max);
        input.step = "1";
        input.className = "creative-detail-input";
        input.setAttribute("aria-label", `${definitionOf(row.group, key).label}${field.label}`);
        label.append(input);
        details.append(label);
        listen(input, "change", () => {
          const raw = Number(input.value);
          if (!Number.isFinite(raw)) { paint(current()); return; }
          const value = Math.max(field.min, Math.min(field.max, Math.round(raw)));
          void setField(key, field.path, value);
        });
        inputs.push({ field, input });
      }
      if (key === "duotone") {
        const colors: Array<{ path: string[]; input: HTMLInputElement }> = [];
        for (const [field, labelText] of [["shadow", "暗部颜色"], ["highlight", "亮部颜色"]] as const) {
          const label = doc.createElement("label");
          label.className = "creative-detail-field";
          label.textContent = labelText;
          const input = doc.createElement("input") as HTMLInputElement;
          input.type = "color";
          input.setAttribute("aria-label", `双色调${labelText}`);
          label.append(input);
          details.append(label);
          listen(input, "change", () => {
            const rgb = hexToRgb(input.value);
            if (rgb) void setField(key, [field], rgb);
          });
          colors.push({ path: [field], input });
        }
        colorInputs.set(key, colors);
      }
      if (key === "gradient") {
        const box = doc.createElement("div");
        box.className = "creative-stops";
        box.setAttribute("data-creative-stops", "gradient");
        const add = doc.createElement("button") as HTMLButtonElement;
        add.type = "button";
        add.className = "creative-stop-add";
        add.textContent = "添加色标";
        add.setAttribute("aria-label", "渐变映射添加色标");
        listen(add, "click", () => {
          void setGradientStops("gradient", addStop(getGradientStops("gradient") as any[], 0));
        });
        details.append(box, add);
        gradientStopsBox = box;
      }
      (row.row as any).after?.(details);
      if (!(row.row as any).after) (row.row as any).append?.(details);
      detailInputs.set(key, inputs);
    }
    buildMatchDetail();
  }

  const MATCH_PART_LABELS: Record<string, string> = {
    luminance: "明暗", hue: "色调", saturation: "饱和度",
  };

  function buildMatchDetail(): void {
    const box = doc.getElementById("creative-box") ?? orderList;
    if (!box || typeof doc.createElement !== "function") return;
    const details = doc.createElement("details");
    details.className = "creative-detail";
    details.setAttribute("data-creative-detail", "reference_match");
    const summary = doc.createElement("summary");
    summary.textContent = "参考匹配范围与保护";
    details.append(summary);
    for (const part of ["luminance", "hue", "saturation"]) {
      const label = doc.createElement("label");
      label.className = "creative-detail-field";
      label.textContent = `${MATCH_PART_LABELS[part]}范围`;
      const select = doc.createElement("select") as HTMLSelectElement;
      select.setAttribute("aria-label", `参考匹配${MATCH_PART_LABELS[part]}作用范围`);
      listen(select, "change", () => void setMatchRange(part, select.value));
      label.append(select);
      details.append(label);
      matchRanges[part] = select;
    }
    const neutralLabel = doc.createElement("label");
    neutralLabel.className = "creative-detail-field";
    neutralLabel.textContent = "保护中性色";
    matchNeutral = doc.createElement("input") as HTMLInputElement;
    matchNeutral.type = "checkbox";
    matchNeutral.setAttribute("aria-label", "参考匹配保护中性色");
    listen(matchNeutral, "change", () => void setMatchProtection({ protect_neutral: Boolean(matchNeutral?.checked) }));
    neutralLabel.append(matchNeutral);
    details.append(neutralLabel);

    const skinLabel = doc.createElement("label");
    skinLabel.className = "creative-detail-field";
    skinLabel.textContent = "皮肤保护范围";
    matchSkin = doc.createElement("select") as HTMLSelectElement;
    matchSkin.setAttribute("aria-label", "参考匹配皮肤保护范围");
    listen(matchSkin, "change", () => void setMatchProtection({ protect_skin_range_id: matchSkin?.value ?? "" }));
    skinLabel.append(matchSkin);
    details.append(skinLabel);
    (box as any).append?.(details);
    matchDetail = details;
  }

  // 渐变色标行：颜色与位置共用同一段参数；端点锁定，内部可移动/删除。
  function syncGradientStops(segment: CreativeStyleSegment): void {
    if (!gradientStopsBox || typeof doc.createElement !== "function") return;
    const stops = (segment.color as Record<string, any> | null)?.gradient?.stops;
    if (!Array.isArray(stops)) return;
    const signature = JSON.stringify(stops);
    if (signature === stopsSignature) return;
    stopsSignature = signature;
    const items: Element[] = [];
    stops.forEach((stop: any, index: number) => {
      const row = doc.createElement("div");
      row.className = "creative-stop-row";
      const color = doc.createElement("input") as HTMLInputElement;
      color.type = "color";
      color.value = rgbToHex(stop.color);
      color.setAttribute("aria-label", `渐变色标 ${index + 1} 颜色`);
      listen(color, "change", () => {
        const rgb = hexToRgb(color.value);
        if (rgb) void setGradientStops("gradient", setStopColor(getGradientStops("gradient") as any[], index, rgb));
      });
      const pos = doc.createElement("input") as HTMLInputElement;
      pos.type = "number";
      pos.min = "0";
      pos.max = "1000";
      pos.value = String(stop.position);
      pos.setAttribute("aria-label", `渐变色标 ${index + 1} 位置`);
      listen(pos, "change", () => {
        const value = Number(pos.value);
        if (!Number.isFinite(value)) { paint(current()); return; }
        void setGradientStops("gradient", moveStop(getGradientStops("gradient") as any[], index, value));
      });
      row.append(color, pos);
      if (index > 0 && index < stops.length - 1) {
        const del = doc.createElement("button") as HTMLButtonElement;
        del.type = "button";
        del.textContent = "×";
        del.setAttribute("aria-label", `删除渐变色标 ${index + 1}`);
        listen(del, "click", () => {
          void setGradientStops("gradient", removeStop(getGradientStops("gradient") as any[], index));
        });
        row.append(del);
      }
      items.push(row);
    });
    (gradientStopsBox as any).replaceChildren?.(...items);
  }

  function shapeTargets(): Array<{ key: string; shape: unknown }> {
    const seg = current();
    const out: Array<{ key: string; shape: unknown }> = [];
    for (const key of ["spot", "leak", "local_light"] as ComponentKey[]) {
      const item = (seg.effects as Record<string, any> | null)?.[key];
      if (!item?.component?.enabled || item.component.strength_percent <= 0 || !item.shape) continue;
      out.push({ key, shape: normalizeShape(item.shape) });
    }
    return out;
  }

  // 每行可读可编辑的数值框，与滑杆共用同一段参数与撤销链（离散 change 只结算一次）。
  function buildStrengthNumbers(): void {
    if (typeof doc.createElement !== "function") return;
    for (const row of rows.values()) {
      const def = definitionOf(row.group, row.key);
      const input = doc.createElement("input") as HTMLInputElement;
      input.type = "number";
      input.min = "0";
      input.max = "100";
      input.step = "1";
      input.className = "creative-number";
      input.setAttribute("aria-label", `${def.label}数值`);
      row.row.append(input);
      row.number = input;
      listen(input, "change", () => {
        if (trialBlocking()) { paint(current()); return; }
        const raw = Number(input.value);
        if (!Number.isFinite(raw)) { paint(current()); return; }
        const value = Math.max(0, Math.min(100, Math.round(raw)));
        const next = createComponent(current(), row.group, row.key, true, value);
        void setOnce(next, `${def.label}强度已更新`);
      });
    }
  }

  function bind(): void {
    if (bound) return;
    bound = true;
    buildDetails();
    buildStrengthNumbers();
    for (const row of rows.values()) {
      const def = definitionOf(row.group, row.key);
      listen(row.toggle, "change", () => {
        if (trialBlocking()) { paint(current()); return; }
        const enabled = Boolean(row.toggle?.checked);
        const next = enabled
          ? createComponent(current(), row.group, row.key, true, def.suggestedStrength)
          : setComponent(current(), row.group, row.key, { enabled: false });
        void setOnce(next, enabled ? `${def.label}已开启` : `${def.label}已停用`);
      });
      listen(row.slider, "pointerdown", () => {
        if (trialBlocking()) return;
        pointerActive = true;
        void beginGesture().catch((error) => fail(errorText(error)));
      });
      listen(row.slider, "input", () => {
        if (trialBlocking()) { paint(current()); return; }
        const value = strengthFromSlider(row.slider!, def.suggestedStrength);
        if (row.output) row.output.textContent = String(value);
        // 指针手势已开始或正在等待开始：只保留最新值；离散键盘输入按一次提交。
        if (pointerActive || keyboardGesture || gestureStarting || sharedIntent.hasUnsealed) {
          const next = createComponent(draft ?? committed, row.group, row.key, true, value);
          void queueDraft(next).catch((error) => fail(errorText(error)));
        } else {
          const next = createComponent(current(), row.group, row.key, true, value);
          void setOnce(next, `${def.label}强度已更新`);
        }
      });
      listen(row.slider, "pointerup", () => {
        if (!pointerActive) return;
        pointerActive = false;
        void finishGesture();
      });
      listen(row.slider, "pointercancel", () => {
        if (!pointerActive) return;
        pointerActive = false;
        void cancelGesture();
      });
      listen(row.slider, "lostpointercapture", () => {
        if (!pointerActive) return;
        pointerActive = false;
        void cancelGesture();
      });
      listen(row.slider, "keydown", (event: KeyboardEvent) => {
        if (trialBlocking() || pointerActive) return;
        if (!["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End"]
          .includes(event.key)) return;
        keyboardGesture = true;
        void beginGesture().catch((error) => fail(errorText(error)));
      });
      listen(row.slider, "keyup", () => {
        if (!keyboardGesture) return;
        keyboardGesture = false;
        void finishGesture();
      });
      listen(row.slider, "change", () => {
        // 指针松手已由 pointerup 结算，忽略次生 change；键盘连续调整由 keyup/blur 结算。
        if (pointerActive || keyboardGesture || sharedIntent.hasUnsealed) return;
        const value = strengthFromSlider(row.slider!, def.suggestedStrength);
        const from = (current() as Record<string, any>)[row.group]?.[row.key]?.component ?? {};
        if (Number(from.strength_percent) === value && Boolean(from.enabled)) return;
        const next = createComponent(current(), row.group, row.key, true, value);
        void setOnce(next, `${def.label}强度已更新`);
      });
      listen(row.slider, "blur", () => {
        if (pointerActive) {
          pointerActive = false;
          void cancelGesture(); // 未结束的指针手势失焦按取消
          return;
        }
        if (keyboardGesture) {
          keyboardGesture = false;
          void finishGesture(); // 键盘连续调整失焦按正常结束
          return;
        }
        if (sharedIntent.hasUnsealed) void finishGesture();
      });
      listen(row.reset, "click", () => {
        void setOnce(resetComponent(current(), row.group, row.key), `已复位${def.label}`);
      });
      listen(row.up, "click", () => {
        const next = moveColorStep(current().color_order, `style.color.${row.key}`, -1);
        void beginOrderCandidate(next);
      });
      listen(row.down, "click", () => {
        const next = moveColorStep(current().color_order, `style.color.${row.key}`, 1);
        void beginOrderCandidate(next);
      });
    }
    listen(orderConfirm, "click", () => void confirmOrderCandidate());
    listen(orderCancel, "click", () => void cancelOrderCandidate());
    const esc = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      if (pointerActive || keyboardGesture || sharedIntent.hasUnsealed) {
        pointerActive = false;
        keyboardGesture = false;
        void cancelGesture();
      }
    };
    const win = doc.defaultView as unknown as FakeElement | null;
    listen(win, "keydown", esc as Listener);
    listen(win, "blur", () => {
      if (pointerActive || keyboardGesture || sharedIntent.hasUnsealed) {
        pointerActive = false;
        keyboardGesture = false;
        void cancelGesture();
      }
    });
  }

  function dispose(): void {
    for (const fn of cleanups) fn();
    cleanups.length = 0;
    bound = false;
  }

  // V4-14/4：调色换序是先预览、后一步确认的显式候选；撤回恢复确认顺序与画面。
  async function beginOrderCandidate(nextOrder: string[]): Promise<void> {
    if (trialBlocking() || !isValidOrder(nextOrder)) return;
    const seg = cloneSegment(current());
    seg.color_order = [...nextOrder];
    if (seg.color_order.join(",") === committed.color_order.join(",")) return;
    orderCandidate = [...nextOrder];
    if (orderActions) orderActions.hidden = false;
    try {
      await sharedIntent.apply(patchFor(seg));
      await deps.requestPreview?.();
      status("调色顺序预览中，确认或撤回");
    } catch (error) {
      orderCandidate = null;
      if (orderActions) orderActions.hidden = true;
      fail(errorText(error));
    }
  }

  async function confirmOrderCandidate(): Promise<void> {
    if (!orderCandidate) return;
    const result = await sharedIntent.finish();
    orderCandidate = null;
    if (orderActions) orderActions.hidden = true;
    await afterCommit("调色顺序已确认", result);
  }

  async function cancelOrderCandidate(): Promise<void> {
    if (!orderCandidate) return;
    orderCandidate = null;
    if (orderActions) orderActions.hidden = true;
    await cancelGesture();
    status("已撤回换序");
  }

  // LUT 整组锚点换序与创意调色换序共用同一写入控制器与撤销链。
  async function setColorOrder(order: readonly string[]): Promise<void> {
    if (!isValidOrder(order)) throw new Error("creativeStyle.invalid_order");
    const next = segmentFromConfirmed(current());
    next.color_order = [...order];
    await setOnce(next, "调色顺序已更新");
  }

  // 采用参考匹配：analysis 为后端 analyze_reference_match 的输出，selected 为勾选项。
  async function adoptReferenceMatch(
    analysis: Record<string, unknown>,
    selected: Record<string, boolean>,
  ): Promise<void> {
    const next = adoptMatch(current(), analysis, selected);
    await setOnce(next, "已采用参考匹配");
  }

  // 渐变色标编辑：增量修改某个调色项的 stops，走一次性确认。
  async function setGradientStops(key: string, stops: unknown[]): Promise<void> {
    const next = segmentFromConfirmed(current());
    const bag = next.color as Record<string, any> | null;
    const item = bag?.[key];
    if (!item || !Array.isArray(item.stops)) return;
    item.stops = normalizeStops(stops);
    await setOnce(next, "渐变色标已更新");
  }

  function getGradientStops(key: string): unknown {
    return (current().color as Record<string, any> | null)?.[key]?.stops ?? normalizeStops(null);
  }

  // 光效画布手柄：拖动中心/半径后归一坐标写回形状，走一次性确认。
  async function moveShape(key: string, shape: unknown): Promise<void> {
    const next = segmentFromConfirmed(current());
    const bag = next.effects as Record<string, any> | null;
    const item = bag?.[key];
    if (!item || !item.shape) return;
    item.shape = normalizeShape(shape);
    await setOnce(next, "光效位置已更新");
  }

  function getShape(key: string): unknown {
    return normalizeShape((current().effects as Record<string, any> | null)?.[key]?.shape);
  }

  return {
    bind,
    dispose,
    syncFromContext,
    refreshRangeOptions,
    setColorOrder,
    beginOrderCandidate,
    confirmOrderCandidate,
    cancelOrderCandidate,
    get hasOrderCandidate() { return Boolean(orderCandidate); },
    adoptReferenceMatch,
    setGradientStops,
    getGradientStops,
    moveShape,
    getShape,
    setField,
    shapeTargets,
    updateShapeFromCanvas: moveShape,
    locateRow: (key: string) => rows.has(key as ComponentKey),
    get hasPendingDraft() { return Boolean(sharedIntent.activeGesture || gestureStarting); },
    async discardDraft() { await cancelGesture(); },
    get segment() { return current(); },
    get confirmed() { return committed; },
  };
}
