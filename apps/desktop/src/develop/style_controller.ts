// V4-13 · 正式修图「风格」工作区控制器（严格 TS）。
//
// 覆盖：首屏（浏览风格／当前 LUT／保存预设）、统一目录卡片与分类搜索收藏分页、
// 批量导入（拖入/选择器/进度/重试）、当前有序 LUT 栈（启停/强度手势/解释/范围/换序/移除/换表）、
// 保存预设（已改与默认、禁用组与照片专属说明、空名重名就地反馈）以及当前照片小图。
// 候选试用（预设按项与 LUT 追加/换表）共用服务意图水位、取消与按原身份核对结算。

import { listen } from "@tauri-apps/api/event";
import {
  LUT_INTERPRETATIONS,
  appendStackEntry,
  importReasonText,
  importStatusLabel,
  keyLabel,
  moveStackEntry,
  removeStackEntry,
  replaceStackEntryTable,
  reportChoices,
  reportSelectedByDefault,
  setEntryEnabled,
  setEntryInterpretation,
  setEntryMask,
  setEntryStrength,
  stackSegmentPayload,
  stackViewEntries,
} from "./style_contracts.js";
import type {
  ImportStatus,
  ReportRow,
  StackEntryModel,
  StackView,
  StyleCatalogEntry,
  StyleCatalogPage,
} from "./style_contracts.js";

const KIND_LABELS: Record<string, string> = {
  preset: "显影预设",
  lut: "LUT",
  builtin: "自研风格",
};

const GROUP_COLOR_LABELS: Record<string, string> = {
  "style.color.match": "参考匹配",
  "style.color.gradient": "渐变映射",
  "style.color.duotone": "双色调",
  "style.color.selective": "选择性留色",
  "style.color.split_tone": "分区染色",
  "style.color.film_tone": "胶片色调",
};

interface CandidateTask {
  kind: "preset" | "lut";
  entry: StyleCatalogEntry;
  mode: "pin" | "hover";
  // preset
  presetId?: string;
  keys?: string[];
  reports?: ReportRow[];
  // lut
  action?: "append" | "replace";
  entryId?: number | null;
  interpretation?: string;
  strength?: number;
}

interface ActiveCandidate extends CandidateTask {
  token: number;
  intent: number;
  candidate: number;
  pending: boolean;
  busy: boolean;
  fromPin: boolean;
}

interface SaveItem {
  key: string;
  label: string;
  group: string;
  kind: string;
  value: number | null;
  modified: boolean;
  available: boolean;
  reason: string | null;
  defaultSelected: boolean;
  photoScoped: boolean;
}

export function createStyleController(deps: any) {
  const doc: Document = deps.document;
  const invoke: (cmd: string, args?: any) => Promise<any> = deps.invoke;
  const readContext: () => any = deps.readContext;
  const status: (text: string) => void = deps.status ?? (() => {});
  const clearError: () => void = deps.clearError ?? (() => {});
  const fail: (message: string) => void = deps.fail ?? ((m: string) => status(m));
  const requestPreview: () => Promise<any> = deps.requestPreview ?? (async () => {});
  const publishViewport: () => Promise<any> = deps.publishViewport ?? (async () => {});
  const applyRevision: (out: any) => void = deps.applyRevision ?? (() => {});
  const refreshStatus: () => Promise<any> = deps.refreshStatus ?? (async () => {});
  const refreshPanel: () => Promise<any> = deps.refreshPanel ?? (async () => {});
  const onModeChange: (mode: string) => void = deps.onModeChange ?? (() => {});
  const sharedIntent = deps.sharedIntent ?? null;

  const get = (id: string): any => doc.getElementById(id);

  // ── 状态 ────────────────────────────────────────────────────────────────
  let panelMode: "adjust" | "style" | "layers" = "adjust";
  let subView: "home" | "current" | "save" = "home";
  let bound = false;
  let invalidationBound = false;
  let dragBound = false;

  let localIntent = 0;
  const intentSeq = sharedIntent ?? {
    next: () => (localIntent += 1),
    get current() {
      return localIntent;
    },
    isCurrent: (value: number) => value === localIntent,
  };

  let browse = {
    open: false,
    generation: 0,
    requestId: 0,
    query: "",
    category: "全部",
    favoritesOnly: false,
    entries: [] as StyleCatalogEntry[],
    categories: [] as string[],
    total: 0,
    offset: 0,
    limit: 32,
    favoriteCount: 0,
    loading: false,
    selectedId: null as string | null,
    restore: null as any,
  };
  let searchTimer: any = 0;

  let active: ActiveCandidate | null = null;
  let pinnedTask: CandidateTask | null = null;
  let pinnedToken = 0;
  let candidateSeq = 0;
  let requestSeq = 0;
  let compareHold: { task: CandidateTask; wasPinned: boolean } | null = null;
  let replaceTarget: { entryId: number; entry: StackEntryModel } | null = null;

  let stackView: StackView | null = null;
  let stackEntries: StackEntryModel[] = [];
  let stackGesture: {
    entryId: number;
    token: any;
    ready: Promise<any> | null;
    latest: any;
    active: boolean;
  } | null = null;
  let stackPendingCommit = false;

  let saveItems: SaveItem[] = [];
  let saveSelected = new Set<string>();
  let saveBusy = false;

  let importJob: { jobId: number; status: ImportStatus | null; timer: any } | null = null;

  // 小图加载：按请求签名缓存；关闭页面统一归还租约并清空引用。
  const thumbEntries = new Map<string, { token: number; sig: string }>();
  const thumbImages = new Map<string, { src: string; sig: string; token: number }>();
  const thumbPending = new Map<string, string>(); // sig -> card id
  let thumbQueue: Array<{ entry: StyleCatalogEntry; sig: string; request: any }> = [];
  let thumbInFlight = 0;
  let thumbObserver: IntersectionObserver | null = null;
  const THUMB_LIMIT = 4;

  // ── 基础工具 ────────────────────────────────────────────────────────────
  function context() {
    const ctx = readContext() ?? {};
    return {
      activationId: ctx.activationId,
      editContext: ctx.editContext,
      revision: ctx.revision,
      sourceId: ctx.sourceId,
      document: ctx.document ?? null,
    };
  }

  function ticket() {
    const ctx = context();
    return {
      intent: intentSeq.next(),
      requestId: ++requestSeq,
      activationId: ctx.activationId,
      editContext: ctx.editContext,
      baseRevision: ctx.revision,
    };
  }

  function owns(t: any) {
    const ctx = context();
    if (!t || !active) return false;
    return (
      active.intent === t.intent &&
      active.intent === intentSeq.current &&
      ctx.activationId === t.activationId &&
      ctx.editContext === t.editContext
    );
  }

  function status_message(text: string) {
    status(text);
  }

  function errorText(error: any): string {
    return error?.message ?? String(error);
  }

  // ── 面板模式与子视图 ────────────────────────────────────────────────────
  function showSubView(view: "home" | "current" | "save") {
    subView = view;
    get("style-home-view").hidden = view !== "home";
    get("style-current-view").hidden = view !== "current";
    get("style-save-view").hidden = view !== "save";
    if (view === "current") void refreshStack();
    if (view === "save") void openSaveView();
  }

  function setPanelMode(mode: "adjust" | "style" | "layers") {
    if (panelMode === mode) return;
    if (panelMode === "style") {
      void notifyTrialInvalidated();
      if (browse.open) void closeStyleBrowser({ silent: true });
    }
    panelMode = mode;
    get("panel-mode-adjust").dataset.active = mode === "adjust" ? "1" : "0";
    get("panel-mode-style").dataset.active = mode === "style" ? "1" : "0";
    const layersBtn = get("panel-mode-layers");
    if (layersBtn) layersBtn.dataset.active = mode === "layers" ? "1" : "0";
    get("panel-adjust").hidden = mode !== "adjust";
    get("panel-style").hidden = mode !== "style";
    const layersPane = get("panel-layers");
    if (layersPane) layersPane.hidden = mode !== "layers";
    if (mode === "style") {
      showSubView("home");
      void refreshStack();
      void refreshCatalogIfOpen();
    }
    onModeChange(mode);
  }

  // ── 候选试用（预设按项 / LUT 追加或换表） ───────────────────────────────
  function candidateElements() {
    return {
      pane: get("style-candidate"),
      name: get("style-candidate-name"),
      kind: get("style-candidate-kind"),
      action: get("style-candidate-action"),
      preset: get("style-candidate-preset"),
      items: get("style-candidate-items"),
      lut: get("style-candidate-lut"),
      interpretation: get("style-candidate-interpretation"),
      strength: get("style-candidate-strength"),
      strengthOut: get("style-candidate-strength-out"),
      note: get("style-candidate-note"),
      compare: get("style-candidate-compare"),
      cancel: get("style-candidate-cancel"),
      apply: get("style-candidate-apply"),
    };
  }

  function syncCandidateButtons() {
    const el = candidateElements();
    const has = Boolean(active && active.token && !active.pending && !active.busy);
    if (el.compare) el.compare.disabled = !has;
    if (el.cancel) el.cancel.disabled = !active || active.busy;
    if (el.apply) el.apply.disabled = !has || (active?.kind === "preset" && !(active.keys?.length));
    if (el.strength) el.strength.disabled = !active || active.kind !== "lut" || active.busy;
    if (el.interpretation) el.interpretation.disabled = !active || active.kind !== "lut" || active.busy;
  }

  function hideCandidatePane() {
    const el = candidateElements();
    if (el.pane) el.pane.hidden = true;
  }

  function renderCandidatePane(task: CandidateTask | null) {
    const el = candidateElements();
    if (!el.pane) return;
    if (!task) {
      el.pane.hidden = true;
      return;
    }
    el.pane.hidden = false;
    el.name.textContent = task.entry.name;
    el.kind.textContent = KIND_LABELS[task.entry.kind] ?? task.entry.kind;
    el.preset.hidden = task.kind !== "preset";
    el.lut.hidden = task.kind !== "lut";
    el.note.hidden = true;
    el.note.textContent = "";
    if (task.kind === "preset") {
      const reports = task.reports ?? [];
      const choices = reportChoices(reports);
      const selected = new Set(task.keys ?? []);
      if (!choices.length) {
        el.note.hidden = false;
        el.note.textContent = "这个预设没有可选用的调整项。";
      }
      const nodes = choices.map((choice) => {
        const row = doc.createElement("label");
        row.className = "style-choice";
        row.dataset.key = choice.key;
        const box = doc.createElement("input");
        box.type = "checkbox";
        box.checked = selected.has(choice.key);
        box.disabled = choice.disabled;
        box.dataset.key = choice.key;
        box.addEventListener("change", () => {
          if (!pinnedTask || pinnedTask.kind !== "preset") return;
          const next = new Set(pinnedTask.keys ?? []);
          if (box.checked) next.add(choice.key);
          else next.delete(choice.key);
          const keys = choices.filter((item) => next.has(item.key) && !item.disabled).map((item) => item.key);
          pinnedTask = { ...pinnedTask, keys };
          renderCandidatePane(pinnedTask);
          if (keys.length) {
            void beginCandidate({ ...pinnedTask, mode: "pin" });
          } else {
            void cancelActiveTrial({ preview: true });
            status_message("未勾选任何调整项；空选不会试全部");
          }
        });
        const text = doc.createElement("span");
        const valueText = choice.value != null
          ? `=${choice.value >= 0 && !Number.isInteger(choice.value) ? choice.value.toFixed(3).replace(/0+$/, "").replace(/\.$/, "") : choice.value}`
          : "";
        const tag = choice.compatibility === "approximate" ? "（近似）" : choice.compatibility === "direct" ? "（直接）" : "";
        text.textContent = `${choice.label}${tag}${valueText}`;
        row.append(box, text);
        if (choice.hint) {
          const hint = doc.createElement("small");
          hint.className = "tool-hint";
          hint.textContent = choice.hint;
          row.append(hint);
        }
        return row;
      });
      el.items.replaceChildren(...nodes);
      el.action.textContent = (task.keys?.length ?? 0)
        ? `正在试套 ${task.keys?.length} 项；未选项保留原值。`
        : "请勾选要试套的项目；近似项需主动选用。";
    } else {
      el.interpretation.value = task.interpretation ?? LUT_INTERPRETATIONS[0].value;
      el.strength.value = String(task.strength ?? 100);
      el.strengthOut.textContent = `${task.strength ?? 100}%`;
      const target = task.action === "replace" && task.entryId != null
        ? stackEntries.find((entry) => entry.id === task.entryId)
        : null;
      el.action.textContent = target
        ? `换表：替换「${target.displayName}」并保留位置与范围`
        : "加入末尾（可与当前版本已有 LUT 依序叠加）";
    }
    syncCandidateButtons();
  }

  function clearCandidateState() {
    active = null;
    const el = candidateElements();
    syncCandidateButtons();
    if (el.note) {
      el.note.hidden = true;
      el.note.textContent = "";
    }
  }

  async function cancelActiveTrial({ preview = false, keepIntent = false } = {}) {
    const had = active;
    const t = ticket();
    active = null;
    if (!keepIntent) {
      // intent 已推进；本地状态清理即可，取消仍发服务登记水位。
    }
    hideCandidatePane();
    syncCandidateButtons();
    if (!had) return;
    try {
      await invoke("prod_lut_trial_cancel", {
        req: {
          intent: t.intent,
          activation: t.activationId,
          editContext: t.editContext,
          baseRevision: t.baseRevision,
        },
      });
    } catch {
      // 无会话或迟到取消被拒：本地候选已清，水位由服务按更高意图挡住旧回执。
    }
    if (preview) await requestPreview();
  }

  async function notifyTrialInvalidated(force = false) {
    if (!force && !active && !pinnedTask) return;
    const keepPinned = pinnedTask;
    pinnedTask = null;
    pinnedToken = 0;
    await cancelActiveTrial({ preview: true });
    compareHold = null;
    void keepPinned;
  }

  function clearTrialUi(keepIntent = false) {
    active = null;
    pinnedTask = null;
    pinnedToken = 0;
    compareHold = null;
    if (!keepIntent) localIntent = intentSeq.current;
    hideCandidatePane();
    const el = candidateElements();
    syncCandidateButtons();
    void el;
  }

  function applyCandidateFailure(error: any, task: CandidateTask) {
    clearCandidateState();
    if (task.mode === "hover" && pinnedTask) {
      // 悬停失败回到仍然有效的固定候选。
      void beginCandidate({ ...pinnedTask, mode: "pin" }).catch((e: any) => fail(errorText(e)));
    } else {
      // 固定候选换选失败或悬停无固定候选：恢复确认画面并就地说明原因。
      if (task.mode !== "hover") {
        pinnedTask = null;
        pinnedToken = 0;
        const el = candidateElements();
        if (el.pane) {
          el.pane.hidden = false;
          el.name.textContent = task.entry.name;
          el.kind.textContent = KIND_LABELS[task.entry.kind] ?? task.entry.kind;
          el.action.textContent = "未能试用这个候选，已恢复确认画面。";
          el.note.hidden = false;
          el.note.textContent = errorText(error);
          el.preset.hidden = true;
          el.lut.hidden = true;
          if (el.apply) el.apply.disabled = true;
          if (el.compare) el.compare.disabled = true;
          if (el.cancel) el.cancel.disabled = false;
        }
      }
      void requestPreview();
    }
    fail(errorText(error));
  }

  // 所有候选开始都走这里（外层会在装配后包一层丢弃草稿）。
  async function startTrial(task: CandidateTask): Promise<void> {
    const ctx = context();
    if (!ctx.sourceId) {
      status_message("请先打开一张照片再试用风格");
      return;
    }
    if (task.kind === "preset") {
      const keys = task.keys ?? [];
      if (!keys.length) {
        renderCandidatePane(task);
        return;
      }
      const t = ticket();
      const pending: ActiveCandidate = {
        ...task,
        token: 0,
        intent: t.intent,
        candidate: 0,
        pending: true,
        busy: false,
        fromPin: task.mode === "pin",
      };
      active = pending;
      if (task.mode === "pin") {
        pinnedTask = { ...task };
      }
      renderCandidatePane(task);
      syncCandidateButtons();
      try {
        const ack = await invoke("prod_preset_trial", {
          req: {
            presetId: task.presetId,
            intent: t.intent,
            keys,
            all: false,
            activation: t.activationId,
            editContext: t.editContext,
            baseRevision: t.baseRevision,
          },
        });
        if (!active || active.intent !== t.intent) return;
        if (context().activationId !== t.activationId || context().editContext !== t.editContext) return;
        if (ack?.intent !== t.intent || ack?.activationId !== t.activationId || ack?.editContext !== t.editContext || ack?.baseRevision !== t.baseRevision || !ack?.token) {
          return;
        }
        active.pending = false;
        active.token = ack.token;
        active.candidate = 0;
        if (task.mode === "pin") pinnedToken = ack.token;
        syncCandidateButtons();
        await requestPreview();
        status_message(`正在试用「${task.entry.name}」`);
        clearError();
      } catch (error) {
        if (!active || active.intent !== t.intent) return;
        applyCandidateFailure(error, task);
      }
      return;
    }
    // LUT 候选（追加/换表）
    const action = task.action ?? "append";
    const interpretation = task.interpretation ?? LUT_INTERPRETATIONS[0].value;
    const strength = Math.max(0, Math.min(100, task.strength ?? 100));
    const t = ticket();
    const pending: ActiveCandidate = {
      ...task,
      action,
      interpretation,
      strength,
      token: 0,
      intent: t.intent,
      candidate: ++candidateSeq,
      pending: true,
      busy: false,
      fromPin: task.mode === "pin",
    };
    active = pending;
    if (task.mode === "pin") {
      pinnedTask = { ...pending };
    }
    renderCandidatePane(pending);
    syncCandidateButtons();
    try {
      const ack = await invoke("prod_lut_stack_trial", {
        req: {
          intent: t.intent,
          candidate: pending.candidate,
          token: 0,
          digest: task.entry.digest,
          interpretation,
          strength,
          action,
          entryId: action === "replace" ? task.entryId ?? null : null,
          activation: t.activationId,
          editContext: t.editContext,
          baseRevision: t.baseRevision,
          continueTrial: false,
        },
      });
      if (!active || active.intent !== t.intent) return;
      if (context().activationId !== t.activationId || context().editContext !== t.editContext) return;
      if (ack?.intent !== t.intent || ack?.activationId !== t.activationId || !ack?.token) return;
      active.pending = false;
      active.token = ack.token;
      active.candidate = ack.candidate ?? pending.candidate;
      if (task.mode === "pin") pinnedToken = ack.token;
      syncCandidateButtons();
      await requestPreview();
      status_message(`正在试用「${task.entry.name}」`);
      clearError();
    } catch (error) {
      if (!active || active.intent !== t.intent) return;
      applyCandidateFailure(error, task);
    }
  }

  async function updateLutCandidate(options: { interpretation?: string; strength?: number }) {
    if (!active || active.kind !== "lut" || !active.token || active.busy) return;
    const nextInterpretation = options.interpretation ?? active.interpretation ?? LUT_INTERPRETATIONS[0].value;
    const nextStrength = options.strength ?? active.strength ?? 100;
    active.interpretation = nextInterpretation;
    active.strength = nextStrength;
    if (pinnedTask && pinnedTask.kind === "lut" && !compareHold) {
      pinnedTask = { ...pinnedTask, interpretation: nextInterpretation, strength: nextStrength };
    }
    const t = ticket();
    const intent = t.intent;
    const myToken = active.token;
    const candidate = active.candidate + 1;
    active.candidate = candidate;
    active.pending = true;
    active.intent = intent;
    renderCandidatePane(active);
    syncCandidateButtons();
    try {
      const ack = await invoke("prod_lut_stack_trial", {
        req: {
          intent,
          candidate,
          token: myToken,
          digest: active.entry.digest,
          interpretation: nextInterpretation,
          strength: Math.round(nextStrength),
          action: active.action ?? "append",
          entryId: active.entryId ?? null,
          activation: t.activationId,
          editContext: t.editContext,
          baseRevision: t.baseRevision,
          continueTrial: true,
        },
      });
      if (!active || active.intent !== intent) return;
      active.pending = false;
      active.candidate = ack?.candidate ?? candidate;
      syncCandidateButtons();
      await requestPreview();
    } catch (error) {
      if (!active || active.intent !== intent) return;
      active.pending = false;
      syncCandidateButtons();
      fail(errorText(error));
    }
  }

  function beginCandidate(task: CandidateTask) {
    return (api.startTrial as (task: CandidateTask) => Promise<void>)(task);
  }

  async function applyCandidate() {
    if (!active || !active.token || active.busy) {
      status_message("当前没有可应用的试用");
      return;
    }
    const task: CandidateTask = { ...active };
    const t = ticket();
    const identity = {
      intent: active.intent,
      token: active.token,
      candidate: active.candidate,
      activationId: t.activationId,
    };
    active.busy = true;
    syncCandidateButtons();
    try {
      const out = task.kind === "preset"
        ? await invoke("prod_preset_apply", {
            req: {
              intent: identity.intent,
              token: identity.token,
              activation: identity.activationId,
              editContext: t.editContext,
              baseRevision: t.baseRevision,
            },
          })
        : await invoke("prod_lut_stack_trial_apply", {
            req: {
              intent: identity.intent,
              token: identity.token,
              candidate: identity.candidate,
              activation: identity.activationId,
              editContext: t.editContext,
              baseRevision: t.baseRevision,
            },
          });
      if (context().activationId !== identity.activationId) {
        // 等待时换片：服务侧已按原身份提交，这里不把回执写进新照片。
        pinnedTask = null;
        pinnedToken = 0;
        clearCandidateState();
        return;
      }
      const label = task.entry.name;
      pinnedTask = null;
      pinnedToken = 0;
      clearCandidateState();
      applyRevision(out);
      await refreshStatus();
      await refreshPanel();
      await requestPreview();
      clearError();
      status_message(
        out?.changed === false
          ? `与当前编辑相同，未新增修订（${label}）`
          : `已应用「${label}」，修订 ${out?.revision ?? ""}`.trim(),
      );
      if (subView === "current" || panelMode === "style") void refreshStack();
      void refreshCatalogIfOpen();
      if (browse.open) renderGrid();
    } catch (error) {
      // 回执丢失或服务已提交：按原确认身份核对结算。
      let settled: any = null;
      try {
        settled = await invoke("prod_style_candidate_settle", {
          req: {
            activation: identity.activationId,
            token: identity.token,
            intent: identity.intent,
            candidate: task.kind === "preset" ? 0 : identity.candidate,
          },
        });
      } catch {
        settled = null;
      }
      if (settled?.state === "applied") {
        pinnedTask = null;
        pinnedToken = 0;
        clearCandidateState();
        applyRevision({
          revision: settled.revision,
          changed: true,
          renderGeneration: settled.renderGeneration,
        });
        await refreshStatus();
        await requestPreview();
        status_message(`已应用「${task.entry.name}」，修订 ${settled.revision}`);
        if (subView === "current" || panelMode === "style") void refreshStack();
        return;
      }
      if (active) active.busy = false;
      if (settled?.state === "rejected") {
        pinnedTask = null;
        pinnedToken = 0;
        clearCandidateState();
        await requestPreview();
        fail("候选已失效，未应用；已恢复确认画面");
      } else {
        syncCandidateButtons();
        fail(errorText(error));
      }
    }
  }

  async function cancelCandidateFromUi() {
    pinnedTask = null;
    pinnedToken = 0;
    await cancelActiveTrial({ preview: true });
    status_message("已取消试用：回到确认效果");
  }

  async function holdCompare(down: boolean) {
    if (down) {
      if (!active || compareHold) return;
      const task: CandidateTask = { ...(pinnedTask ?? active) };
      const wasPinned = Boolean(pinnedTask);
      compareHold = { task, wasPinned };
      await cancelActiveTrial({ preview: true });
      status_message("正在显示确认画面；松开返回候选");
    } else {
      if (!compareHold) return;
      const held = compareHold;
      compareHold = null;
      if (held.wasPinned && held.task) {
        await beginCandidate({ ...held.task, mode: "pin" });
      }
    }
  }

  // ── 目录浏览 ────────────────────────────────────────────────────────────
  function catalogParams() {
    return {
      query: browse.query.trim(),
      category: browse.category,
      favoritesOnly: browse.favoritesOnly,
      offset: browse.offset,
      limit: browse.limit,
    };
  }

  async function refreshCatalog(reset: boolean) {
    if (!browse.open) return;
    const generation = browse.generation;
    const requestId = ++browse.requestId;
    if (reset) {
      browse.offset = 0;
      browse.entries = [];
      browse.selectedId = null;
    }
    browse.loading = true;
    const statusEl = get("style-browser-status");
    if (statusEl) {
      statusEl.hidden = false;
      statusEl.textContent = "正在读取风格目录…";
    }
    try {
      const page: StyleCatalogPage = await invoke("prod_style_catalog", { req: catalogParams() });
      if (requestId !== browse.requestId || generation !== browse.generation || !browse.open) return;
      if (reset) {
        browse.entries = page.entries ?? [];
      } else {
        const seen = new Set(browse.entries.map((entry) => entry.id));
        for (const entry of page.entries ?? []) {
          if (!seen.has(entry.id)) browse.entries.push(entry);
        }
      }
      browse.total = page.total ?? browse.entries.length;
      browse.categories = page.categories ?? [];
      browse.favoriteCount = page.favoriteCount ?? 0;
      browse.offset = browse.entries.length;
      browse.loading = false;
      if (statusEl) statusEl.hidden = true;
      renderCatalogChrome();
      renderGrid();
    } catch (error) {
      if (requestId !== browse.requestId || generation !== browse.generation) return;
      browse.loading = false;
      if (statusEl) {
        statusEl.hidden = false;
        statusEl.textContent = `目录读取失败：${errorText(error)}`;
      }
    }
  }

  async function refreshCatalogIfOpen() {
    if (browse.open) await refreshCatalog(true);
  }

  function renderCatalogChrome() {
    const catEl = get("style-categories");
    if (catEl) {
      const categories = ["全部", ...browse.categories.filter((item) => item !== "全部")];
      catEl.replaceChildren(
        ...categories.map((category) => {
          const button = doc.createElement("button");
          button.type = "button";
          button.dataset.category = category;
          button.textContent = category;
          button.dataset.active = category === browse.category ? "1" : "0";
          return button;
        }),
      );
    }
    const fav = get("style-favorites-toggle");
    if (fav) {
      fav.dataset.active = browse.favoritesOnly ? "1" : "0";
      fav.setAttribute("aria-pressed", String(browse.favoritesOnly));
      fav.textContent = browse.favoritesOnly ? `只看收藏（${browse.favoriteCount}）` : "只看收藏";
    }
    const count = get("style-page-count");
    if (count) count.textContent = `已显示 ${browse.entries.length} / ${browse.total}`;
    const more = get("style-load-more");
    if (more) more.hidden = browse.entries.length >= browse.total;
  }

  function cardOptionSignature(entry: StyleCatalogEntry): string {
    if (entry.kind === "lut") {
      const options = defaultLutOptions(entry);
      return `${entry.id}|${options.action}|${options.entryId ?? ""}|${options.interpretation ?? ""}`;
    }
    return `${entry.id}|${(entry.defaultKeys ?? []).join(",")}`;
  }

  function thumbSignature(entry: StyleCatalogEntry): string {
    const ctx = context();
    const docKey = (ctx.document?.curves ? "doc" : "") + String(ctx.revision ?? 0);
    return `${ctx.activationId}|${ctx.sourceId}|${docKey}|${cardOptionSignature(entry)}|192`;
  }

  function thumbRequestFor(entry: StyleCatalogEntry) {
    if (entry.kind === "lut") {
      const options = defaultLutOptions(entry);
      return {
        itemId: entry.id,
        lutAction: options.action,
        lutEntryId: options.entryId ?? null,
        lutInterpretation: options.interpretation ?? null,
        lutStrengthPercent: options.strength ?? null,
        size: 192,
      };
    }
    return { itemId: entry.id, size: 192 };
  }

  function queueThumb(entry: StyleCatalogEntry, force = false) {
    if (!browse.open) return;
    const sig = thumbSignature(entry);
    const cached = thumbImages.get(sig);
    if (cached) {
      applyThumbToCards(entry.id, cached.src);
      return;
    }
    if (thumbPending.has(sig) && !force) return;
    thumbPending.set(sig, entry.id);
    thumbQueue.push({ entry, sig, request: thumbRequestFor(entry) });
    flushThumbs();
  }

  function flushThumbs() {
    while (thumbInFlight < THUMB_LIMIT && thumbQueue.length) {
      const job = thumbQueue.shift()!;
      if (thumbImages.has(job.sig)) {
        thumbPending.delete(job.sig);
        applyThumbToCards(job.entry.id, thumbImages.get(job.sig)!.src);
        continue;
      }
      thumbInFlight += 1;
      const generation = browse.generation;
      invoke("prod_style_thumbnail", { req: job.request })
        .then((out: any) => {
          thumbInFlight -= 1;
          if (generation !== browse.generation) {
            // 关页或重新查询后到达的载荷：立刻归还租约并丢弃。
            if (out?.token) void invoke("prod_style_thumb_release", { req: { token: out.token } }).catch(() => {});
            flushThumbs();
            return;
          }
          thumbPending.delete(job.sig);
          const src = `data:image/png;base64,${out.pngBase64}`;
          const prev = thumbImages.get(job.sig);
          if (prev && prev.token !== out.token) {
            void invoke("prod_style_thumb_release", { req: { token: prev.token } }).catch(() => {});
          }
          thumbImages.set(job.sig, { src, sig: job.sig, token: out.token });
          applyThumbToCards(job.entry.id, src);
          flushThumbs();
        })
        .catch((error: any) => {
          thumbInFlight -= 1;
          thumbPending.delete(job.sig);
          if (generation === browse.generation) {
            const message = errorText(error);
            const reason = message.includes("style.thumb.empty")
              ? "没有默认项，点选后可选"
              : message.includes("missing") || message.includes("lut.")
                ? "小图暂不可用，点选重试"
                : "小图生成失败，点选重试";
            showThumbFallback(job.entry.id, reason);
          }
          flushThumbs();
        });
    }
  }

  function applyThumbToCards(entryId: string, src: string) {
    for (const card of doc.querySelectorAll(`.style-card[data-id="${CSS.escape(entryId)}"]`) as any) {
      const slot = card.querySelector(".style-thumb");
      if (!slot) continue;
      let image = slot.querySelector("img");
      if (!image) {
        image = doc.createElement("img");
        image.alt = "当前照片的候选预览";
        slot.replaceChildren(image);
      }
      image.src = src;
      card.dataset.thumb = "ready";
    }
  }

  function showThumbFallback(entryId: string, text: string) {
    for (const card of doc.querySelectorAll(`.style-card[data-id="${CSS.escape(entryId)}"]`) as any) {
      const fallback = card.querySelector(".style-fallback");
      if (fallback) {
        fallback.textContent = text;
        fallback.hidden = false;
      }
      const image = card.querySelector(".style-thumb img");
      if (image) image.remove();
      card.dataset.thumb = "error";
    }
  }

  function releaseAllThumbs() {
    thumbObserver?.disconnect();
    thumbObserver = null;
    thumbQueue = [];
    thumbPending.clear();
    thumbInFlight = 0;
    for (const item of thumbImages.values()) {
      if (item.token) void invoke("prod_style_thumb_release", { req: { token: item.token } }).catch(() => {});
    }
    thumbImages.clear();
    thumbEntries.clear();
    for (const card of doc.querySelectorAll("#style-grid .style-card")) {
      const img = card.querySelector(".style-thumb img");
      if (img) img.removeAttribute("src");
    }
    get("style-grid")?.replaceChildren();
  }

  function gridColumns(): number {
    return 2;
  }

  function renderGrid() {
    if (!browse.open) return;
    const grid = get("style-grid");
    if (!grid) return;
    thumbObserver?.disconnect();
    thumbObserver = null;
    thumbPending.clear();
    thumbQueue = [];
    const cards = browse.entries.map((entry) => {
      const card = doc.createElement("button");
      card.type = "button";
      card.className = "style-card";
      card.dataset.id = entry.id;
      card.dataset.kind = entry.kind;
      card.dataset.usable = entry.usable ? "1" : "0";
      card.setAttribute("role", "listitem");
      if (entry.id === browse.selectedId) card.dataset.active = "1";
      card.dataset.favorite = entry.favorite ? "1" : "0";

      const thumb = doc.createElement("div");
      thumb.className = "style-thumb";
      const fallback = doc.createElement("div");
      fallback.className = "style-fallback";
      fallback.textContent = entry.usable ? "加载当前照片小图…" : (entry.reason ? importReasonText(entry.reason) : "不可用");
      fallback.addEventListener("click", (event: any) => {
        event.stopPropagation();
        if (entry.usable) queueThumb(entry, true);
      });
      thumb.append(fallback);

      const nameRow = doc.createElement("div");
      nameRow.className = "style-card-name";
      const name = doc.createElement("span");
      name.textContent = entry.name;
      name.title = entry.name;
      nameRow.append(name);
      if (entry.kind === "lut" && entry.shortDigest) {
        const digest = doc.createElement("small");
        digest.textContent = entry.shortDigest;
        nameRow.append(digest);
      }

      const meta = doc.createElement("div");
      meta.className = "style-card-meta";
      const kind = doc.createElement("span");
      kind.textContent = KIND_LABELS[entry.kind] ?? entry.kind;
      meta.append(kind);
      if (entry.partial) {
        const badge = doc.createElement("span");
        badge.className = "style-badge";
        badge.textContent = "部分兼容";
        meta.append(badge);
      }
      if (entry.missingValues) {
        const badge = doc.createElement("span");
        badge.className = "style-badge warn";
        badge.textContent = "需重导原文件";
        meta.append(badge);
      }
      if (entry.favorite) {
        const star = doc.createElement("span");
        star.textContent = "★";
        star.title = "已收藏";
        meta.append(star);
      }

      const actionRow = doc.createElement("div");
      actionRow.className = "style-card-actions";
      const favBtn = doc.createElement("button");
      favBtn.type = "button";
      favBtn.className = "style-card-fav";
      favBtn.textContent = entry.favorite ? "取消收藏" : "收藏";
      favBtn.title = "只改目录收藏，不改当前编辑";
      favBtn.addEventListener("click", (event: any) => {
        event.stopPropagation();
        void toggleFavorite(entry);
      });
      const renameBtn = doc.createElement("button");
      renameBtn.type = "button";
      renameBtn.className = "style-card-rename";
      renameBtn.textContent = "改名";
      renameBtn.title = "只改目录显示名，不改当前编辑";
      renameBtn.addEventListener("click", (event: any) => {
        event.stopPropagation();
        void renameEntry(entry);
      });
      actionRow.append(favBtn, renameBtn);

      card.append(thumb, nameRow, meta, actionRow);
      card.disabled = !entry.usable;
      card.addEventListener("click", () => {
        void pinEntry(entry);
      });
      card.addEventListener("pointerenter", (event: any) => {
        if (event.pointerType !== "mouse") return;
        void hoverEntry(entry);
      });
      card.addEventListener("pointerleave", (event: any) => {
        if (event.pointerType !== "mouse") return;
        void leaveHover();
      });
      return { card, entry };
    });
    grid.replaceChildren(...cards.map((item) => item.card));
    const empty = get("style-grid-empty");
    if (empty) empty.hidden = cards.length > 0 || browse.loading;
    if (!cards.length) return;
    if (!("IntersectionObserver" in (doc.defaultView ?? {}))) {
      for (const { entry, card } of cards) {
        card.dataset.thumb = "queued";
        queueThumb(entry);
      }
      return;
    }
    thumbObserver = new (doc.defaultView as any).IntersectionObserver(
      (records: any[]) => {
        for (const record of records) {
          if (!record.isIntersecting) continue;
          const hit = cards.find((item) => item.card === record.target);
          if (hit) {
            hit.card.dataset.thumb = "queued";
            queueThumb(hit.entry);
            thumbObserver?.unobserve(record.target);
          }
        }
      },
      { root: grid, rootMargin: "120px" },
    );
    const observer = thumbObserver;
    for (const { card } of cards) observer?.observe(card);
  }

  async function toggleFavorite(entry: StyleCatalogEntry) {
    try {
      await invoke("prod_style_item_favorite", {
        req: { itemId: entry.id, favorite: !entry.favorite },
      });
      entry.favorite = !entry.favorite;
      if (browse.favoritesOnly) {
        await refreshCatalog(true);
      } else {
        renderCatalogChrome();
        renderGrid();
      }
    } catch (error) {
      fail(errorText(error));
    }
  }

  async function renameEntry(entry: StyleCatalogEntry) {
    const view = doc.defaultView as any;
    const input = view?.prompt ? view.prompt("新的显示名（留空恢复资源原名）", entry.name) : null;
    if (input == null) return;
    const name = String(input).trim();
    if (name.length > 64) {
      fail("名称不能超过 64 个字");
      return;
    }
    try {
      await invoke("prod_style_item_rename", {
        req: { itemId: entry.id, displayName: name },
      });
      await refreshCatalog(true);
      status_message(name ? `已改名为「${name}」` : "已恢复资源原名");
    } catch (error) {
      fail(errorText(error));
    }
  }

  function defaultLutOptions(entry: StyleCatalogEntry) {
    if (replaceTarget) {
      return {
        action: "replace" as const,
        entryId: replaceTarget.entryId,
        interpretation: replaceTarget.entry.interpretation,
        strength: replaceTarget.entry.strengthPercent,
      };
    }
    return {
      action: "append" as const,
      entryId: null,
      interpretation: LUT_INTERPRETATIONS[0].value,
      strength: 100,
    };
  }

  async function pinEntry(entry: StyleCatalogEntry) {
    if (!entry.usable) return;
    if (replaceTarget && entry.kind !== "lut") {
      status_message("换表只能选择 LUT");
      return;
    }
    browse.selectedId = entry.id;
    if (active) await cancelActiveTrial({ preview: false });
    pinnedTask = null;
    pinnedToken = 0;
    hideCandidatePane();
    if (entry.kind === "lut") {
      const options = defaultLutOptions(entry);
      const task: CandidateTask = {
        kind: "lut",
        entry,
        mode: "pin",
        action: options.action,
        entryId: options.entryId,
        interpretation: options.interpretation,
        strength: options.strength,
      };
      renderCandidatePane(task);
      await beginCandidate(task);
    } else {
      let reports: ReportRow[] = [];
      try {
        const detail = await invoke("prod_style_catalog_detail", { req: { itemId: entry.id } });
        reports = detail?.reports ?? [];
      } catch {
        reports = [];
      }
      const keys = reportSelectedByDefault(reports);
      const task: CandidateTask = {
        kind: "preset",
        entry,
        mode: "pin",
        presetId: entry.kind === "builtin" ? `builtin:${entry.resourceId}` : entry.resourceId,
        keys,
        reports,
      };
      renderCandidatePane(task);
      if (keys.length) await beginCandidate(task);
      else {
        pinnedTask = task;
        status_message("请勾选要试套的项目（近似项需主动选用）");
      }
    }
    renderGrid();
  }

  async function hoverEntry(entry: StyleCatalogEntry) {
    if (!browse.open || !entry.usable || replaceTarget) return;
    if (compareHold) return;
    if (entry.kind !== "lut") {
      // 悬停预设用默认选择；无默认项时不做临时试用。
      const keys = entry.defaultKeys ?? [];
      if (!keys.length) return;
      const task: CandidateTask = {
        kind: "preset",
        entry,
        mode: "hover",
        presetId: entry.kind === "builtin" ? `builtin:${entry.resourceId}` : entry.resourceId,
        keys,
        reports: [],
      };
      await beginCandidate(task);
      return;
    }
    const options = defaultLutOptions(entry);
    const task: CandidateTask = {
      kind: "lut",
      entry,
      mode: "hover",
      action: options.action,
      entryId: options.entryId,
      interpretation: options.interpretation,
      strength: options.strength,
    };
    await beginCandidate(task);
  }

  async function leaveHover() {
    if (!active || active.mode !== "hover") return;
    if (pinnedTask) {
      await beginCandidate({ ...pinnedTask, mode: "pin" });
    } else {
      await cancelActiveTrial({ preview: true });
    }
  }

  async function openStyleBrowser(entryFrom?: "catalog" | "replace") {
    if (!context().sourceId) {
      status_message("请先打开一张照片再浏览风格");
      return;
    }
    if (browse.open) return;
    void entryFrom;
    browse.open = true;
    browse.generation += 1;
    browse.restore = {
      activation: context().activationId,
      panelMode,
      panelScroll: get("panel")?.scrollTop ?? 0,
      focus: doc.activeElement,
    };
    doc.body.dataset.styleBrowse = "1";
    get("style-browser").hidden = false;
    await refreshCatalog(true);
    await publishViewport();
    await requestPreview();
    get("style-search")?.focus();
  }

  async function closeStyleBrowser({ silent = false } = {}) {
    if (!browse.open) return;
    await notifyTrialInvalidated(true);
    browse.open = false;
    browse.generation += 1;
    browse.requestId += 1;
    releaseAllThumbs();
    get("style-browser").hidden = true;
    doc.body.dataset.styleBrowse = "0";
    replaceTarget = null;
    const restore = browse.restore;
    browse.restore = null;
    if (restore && restore.activation === context().activationId) {
      setPanelMode(restore.panelMode);
      const panel = get("panel");
      if (panel) panel.scrollTop = restore.panelScroll;
      const trigger = get("style-browse-open");
      const fallback = get("panel-mode-style");
      (trigger && !trigger.hidden ? trigger : fallback)?.focus();
    } else {
      clearTrialUi(true);
    }
    if (!silent) {
      await publishViewport();
      await requestPreview();
    }
  }

  // ── 当前 LUT 栈 ─────────────────────────────────────────────────────────
  async function refreshStack() {
    try {
      const view: StackView = await invoke("prod_lut_stack_view");
      stackView = view;
      stackEntries = stackViewEntries(view);
      renderStack();
    } catch {
      // 未打开会话时忽略；面板在空白态整体禁用。
    }
  }

  function commitStack(entries: StackEntryModel[], message?: string) {
    const payload = stackSegmentPayload(entries);
    return invoke("prod_lut_stack_set", { req: { stack: payload } })
      .then(async (out: any) => {
        applyRevision(out);
        await refreshStatus();
        await refreshStack();
        await requestPreview();
        clearError();
        if (message) status_message(message);
      })
      .catch((error: any) => {
        fail(errorText(error));
        void refreshStack();
      });
  }

  function maskOptions(): Array<{ id: number; name: string; enabled: boolean }> {
    const document = context().document;
    const masks = document?.manual_masks?.masks ?? [];
    return masks.map((mask: any) => ({ id: mask.id, name: mask.name ?? `蒙版 ${mask.id}`, enabled: mask.enabled !== false }));
  }

  function renderStack() {
    const list = get("style-current-list");
    if (!list) return;
    const view = stackView;
    const recovery = get("style-current-recovery");
    if (recovery) recovery.hidden = !(view?.recovery);
    const empty = get("style-current-empty");
    if (empty) empty.hidden = stackEntries.length > 0;
    const reconnect = get("style-current-reconnect");
    if (reconnect) reconnect.hidden = !stackEntries.some((entry) => entry.available === false);
    const masks = maskOptions();
    const rows = stackEntries.map((entry, index) => {
      const row = doc.createElement("div");
      row.className = "lut-stack-row";
      row.dataset.entryId = String(entry.id);
      row.dataset.available = entry.available === false ? "0" : "1";
      const head = doc.createElement("div");
      head.className = "tool-row lut-stack-head";
      const toggleLabel = doc.createElement("label");
      const toggle = doc.createElement("input");
      toggle.type = "checkbox";
      toggle.className = "stack-enabled";
      toggle.checked = entry.enabled;
      toggle.addEventListener("change", () => {
        void commitStack(setEntryEnabled(stackEntries, entry.id, toggle.checked));
      });
      const name = doc.createElement("span");
      name.textContent = `${entry.displayName}${entry.shortDigest ? ` · ${entry.shortDigest}` : ""}`;
      name.title = entry.displayName;
      toggleLabel.append(toggle, name);
      const state = doc.createElement("span");
      state.className = "tool-hint";
      state.textContent = entry.available === false
        ? "缺失，需重连"
        : !entry.enabled
          ? "已停用"
          : entry.strengthPercent === 0
            ? "强度 0"
            : "生效";
      head.append(toggleLabel, state);

      const strengthRow = doc.createElement("div");
      strengthRow.className = "tool-row";
      const sliderLabel = doc.createElement("label");
      sliderLabel.textContent = "强度 ";
      const slider = doc.createElement("input");
      slider.type = "range";
      slider.min = "0";
      slider.max = "100";
      slider.step = "1";
      slider.value = String(entry.strengthPercent);
      slider.setAttribute("aria-label", `${entry.displayName} 强度`);
      const output = doc.createElement("output");
      output.textContent = `${entry.strengthPercent}%`;
      slider.addEventListener("pointerdown", () => {
        void beginStackGesture(entry.id);
      });
      slider.addEventListener("input", () => {
        const value = Number(slider.value);
        output.textContent = `${value}%`;
        stackEntries = setEntryStrength(stackEntries, entry.id, value);
        queueStackDraft(stackEntries);
      });
      slider.addEventListener("change", () => {
        void endStackGesture(false);
      });
      slider.addEventListener("pointercancel", () => {
        void endStackGesture(true);
      });
      sliderLabel.append(slider, output);
      strengthRow.append(sliderLabel);

      const interpretationLabel = doc.createElement("label");
      interpretationLabel.textContent = "解释 ";
      const select = doc.createElement("select");
      select.className = "stack-interpretation";
      select.setAttribute("aria-label", `${entry.displayName} 输入解释`);
      for (const option of LUT_INTERPRETATIONS) {
        const node = doc.createElement("option");
        node.value = option.value;
        node.textContent = option.label;
        node.selected = option.value === entry.interpretation;
        select.append(node);
      }
      select.addEventListener("change", () => {
        void commitStack(setEntryInterpretation(stackEntries, entry.id, select.value));
      });
      interpretationLabel.append(select);

      const maskLabel = doc.createElement("label");
      maskLabel.textContent = "范围 ";
      const maskSelect = doc.createElement("select");
      maskSelect.className = "stack-mask";
      maskSelect.setAttribute("aria-label", `${entry.displayName} 作用范围`);
      const allOption = doc.createElement("option");
      allOption.value = "";
      allOption.textContent = "全图";
      allOption.selected = entry.maskId == null;
      maskSelect.append(allOption);
      for (const mask of masks) {
        const node = doc.createElement("option");
        node.value = String(mask.id);
        node.textContent = mask.enabled ? mask.name : `${mask.name}（已停用）`;
        node.selected = entry.maskId === mask.id;
        maskSelect.append(node);
      }
      maskSelect.addEventListener("change", () => {
        const value = maskSelect.value === "" ? null : Number(maskSelect.value);
        void commitStack(setEntryMask(stackEntries, entry.id, value));
      });
      maskLabel.append(maskSelect);

      const actions = doc.createElement("div");
      actions.className = "tool-row";
      const up = doc.createElement("button");
      up.type = "button";
      up.textContent = "上移";
      up.disabled = index === 0;
      up.addEventListener("click", () => {
        void commitStack(moveStackEntry(stackEntries, entry.id, -1));
      });
      const down = doc.createElement("button");
      down.type = "button";
      down.textContent = "下移";
      down.disabled = index === stackEntries.length - 1;
      down.addEventListener("click", () => {
        void commitStack(moveStackEntry(stackEntries, entry.id, 1));
      });
      const replace = doc.createElement("button");
      replace.type = "button";
      replace.textContent = "换表…";
      replace.addEventListener("click", () => {
        replaceTarget = { entryId: entry.id, entry };
        void openStyleBrowser("replace");
      });
      const remove = doc.createElement("button");
      remove.type = "button";
      remove.textContent = "移除";
      remove.addEventListener("click", () => {
        void commitStack(removeStackEntry(stackEntries, entry.id), `已移除「${entry.displayName}」`);
      });
      actions.append(up, down, replace, remove);

      row.append(head, strengthRow, interpretationLabel, maskLabel, actions);
      return row;
    });
    list.replaceChildren(...rows);
    renderAnchorSelect();
  }

  function renderAnchorSelect() {
    const row = get("style-current-anchor-row");
    const select = get("style-current-anchor");
    if (!row || !select) return;
    const order: string[] = stackView?.colorOrder ?? [];
    const others = order.filter((key) => key !== "style.color.lut");
    if (!order.length || !others.length) {
      row.hidden = true;
      return;
    }
    row.hidden = false;
    const lutIndex = order.indexOf("style.color.lut");
    const beforeCount = others.filter((key) => order.indexOf(key) < lutIndex).length;
    const options: Array<{ value: string; label: string }> = others.map((key, index) => ({
      value: String(index),
      label: `在「${GROUP_COLOR_LABELS[key] ?? key}」之前`,
    }));
    options.push({ value: String(others.length), label: "在全部创意调色之后" });
    select.replaceChildren(
      ...options.map((option) => {
        const node = doc.createElement("option");
        node.value = option.value;
        node.textContent = option.label;
        node.selected = option.value === String(beforeCount);
        select.append(node);
      }),
    );
  }

  async function moveLutGroup(position: number) {
    const segment = context().document?.creative_style;
    if (!segment || !Array.isArray(segment.color_order)) return;
    const order: string[] = segment.color_order;
    const lutKey = "style.color.lut";
    const others = order.filter((key) => key !== lutKey);
    const nextOrder = others.slice();
    nextOrder.splice(position, 0, lutKey);
    if (nextOrder.join(",") === order.join(",")) return;
    try {
      const out = await invoke("prod_creative_style_set", {
        req: { segment: { ...segment, color_order: nextOrder }, activation: context().activationId },
      });
      applyRevision(out);
      await refreshStatus();
      await refreshStack();
      await requestPreview();
      clearError();
      status_message("已移动 LUT 整组位置");
    } catch (error) {
      fail(errorText(error));
      void refreshStack();
    }
  }

  async function beginStackGesture(entryId: number) {
    if (stackGesture) return;
    stackGesture = { entryId, token: null, ready: null, latest: null, active: true };
    const current = stackGesture;
    current.ready = invoke("prod_lut_stack_gesture_begin")
      .then((token: any) => {
        if (stackGesture !== current) return null;
        current.token = token;
        if (current.latest) sendStackDraft();
        return token;
      })
      .catch(async (error: any) => {
        if (stackGesture === current) {
          stackGesture = null;
          fail(errorText(error));
          await refreshStack();
        }
      });
  }

  function queueStackDraft(entries: StackEntryModel[]) {
    const payload = stackSegmentPayload(entries);
    if (!stackGesture) {
      // 键盘调整没有 pointerdown：直接一次整段确认。
      void commitStack(entries);
      return;
    }
    stackGesture.latest = payload;
    if (stackGesture.token) sendStackDraft();
  }

  function sendStackDraft() {
    if (!stackGesture || !stackGesture.token || !stackGesture.latest) return;
    const token = stackGesture.token;
    const stack = stackGesture.latest;
    stackGesture.latest = null;
    void invoke("prod_lut_stack_gesture_draft", { req: { token, stack } })
      .then(() => requestPreview())
      .catch((error: any) => fail(errorText(error)));
  }

  async function endStackGesture(cancelled: boolean) {
    const gesture = stackGesture;
    if (!gesture) return;
    stackGesture = null;
    try {
      if (gesture.ready) await gesture.ready;
      if (!gesture.token) {
        await refreshStack();
        return;
      }
      if (cancelled) {
        await invoke("prod_lut_stack_gesture_cancel", { req: { token: gesture.token } });
        await refreshStack();
        await requestPreview();
        status_message("已取消本次强度调整");
        return;
      }
      if (gesture.latest) {
        await invoke("prod_lut_stack_gesture_draft", { req: { token: gesture.token, stack: gesture.latest } });
      }
      const out = await invoke("prod_lut_stack_gesture_commit", { req: { token: gesture.token } });
      applyRevision(out);
      await refreshStatus();
      await refreshStack();
      await requestPreview();
      clearError();
    } catch (error) {
      fail(errorText(error));
      await refreshStack();
      await requestPreview();
    }
  }

  async function reconnectFromPicker() {
    const path = await invoke("plugin:dialog|open", {
      options: { multiple: false, filters: [{ name: "3D LUT", extensions: ["cube"] }] },
    });
    if (!path) return;
    try {
      await invoke("prod_lut_reconnect", { req: { path: String(path) } });
      clearError();
      await refreshStack();
      await requestPreview();
      status_message("已按内容核验重连 LUT");
    } catch (error) {
      fail(errorText(error));
    }
  }

  // ── 保存预设 ────────────────────────────────────────────────────────────
  async function openSaveView() {
    const errorEl = get("style-save-name-error");
    if (errorEl) {
      errorEl.hidden = true;
      errorEl.textContent = "";
    }
    const statusEl = get("style-save-status");
    if (statusEl) statusEl.hidden = true;
    try {
      const out = await invoke("prod_style_save_candidates");
      const items: SaveItem[] = Array.isArray(out?.items) ? out.items : [];
      saveItems = items.map((item: any) => ({
        key: String(item.key ?? ""),
        label: String(item.label ?? item.key ?? ""),
        group: String(item.group ?? ""),
        kind: String(item.kind ?? ""),
        value: typeof item.value === "number" ? item.value : null,
        modified: Boolean(item.modified),
        available: item.available !== false,
        reason: item.reason ?? null,
        defaultSelected: Boolean(item.defaultSelected),
        photoScoped: Boolean(item.photoScoped),
      }));
      saveSelected = new Set(
        saveItems.filter((item) => item.available && item.defaultSelected).map((item) => item.key),
      );
      renderSaveItems();
    } catch (error) {
      fail(errorText(error));
    }
  }

  function renderSaveItems() {
    const container = get("style-save-items");
    if (!container) return;
    const groups = new Map<string, SaveItem[]>();
    for (const item of saveItems) {
      if (!groups.has(item.group)) groups.set(item.group, []);
      groups.get(item.group)!.push(item);
    }
    const sections: any[] = [];
    for (const [group, items] of groups) {
      const section = doc.createElement("div");
      section.className = "style-save-group";
      const title = doc.createElement("strong");
      title.textContent = group;
      section.append(title);
      for (const item of items) {
        const row = doc.createElement("label");
        row.className = "style-save-item";
        row.dataset.available = item.available ? "1" : "0";
        const box = doc.createElement("input");
        box.type = "checkbox";
        box.dataset.key = item.key;
        box.disabled = !item.available;
        box.checked = item.available && saveSelected.has(item.key);
        box.addEventListener("change", () => {
          if (box.checked) saveSelected.add(item.key);
          else saveSelected.delete(item.key);
          const statusEl = get("style-save-status");
          if (statusEl) statusEl.hidden = true;
        });
        const name = doc.createElement("span");
        name.textContent = item.label;
        row.append(box, name);
        const note = doc.createElement("small");
        note.className = "tool-hint";
        if (!item.available) {
          note.textContent = item.photoScoped
            ? "本片专属，不可保存到个人预设"
            : item.reason === "light.group_paused"
              ? "所在组已停用；勾选对应组开关后可保存"
              : "当前不可保存";
        } else if (item.modified) {
          note.textContent = "已调整";
        } else {
          note.textContent = "默认值";
        }
        row.append(note);
        section.append(row);
      }
      sections.push(section);
    }
    container.replaceChildren(...sections);
  }

  function showSaveNameError(text: string) {
    const el = get("style-save-name-error");
    if (!el) return;
    el.hidden = !text;
    el.textContent = text;
  }

  async function confirmSave() {
    if (saveBusy) return;
    const nameEl = get("style-save-name");
    const name = String(nameEl?.value ?? "").trim();
    if (!name) {
      showSaveNameError("请填写预设名称（1–64 字）");
      nameEl?.focus();
      return;
    }
    if (name.length > 64) {
      showSaveNameError("名称不能超过 64 个字");
      nameEl?.focus();
      return;
    }
    if (saveSelected.size === 0) {
      const statusEl = get("style-save-status");
      if (statusEl) {
        statusEl.hidden = false;
        statusEl.textContent = "至少勾选一项要保存的调整";
      }
      return;
    }
    showSaveNameError("");
    saveBusy = true;
    const ctx = context();
    try {
      const selectedKeys = [...saveSelected];
      const filmKeys = selectedKeys.filter((key) => key.startsWith("style.film_"));
      const out = await invoke("prod_preset_save", {
        req: {
          name,
          keys: selectedKeys,
          lut: selectedKeys.includes("style.local_lut") ? "from_source" : "unselected",
          film: { keys: filmKeys },
          activation: ctx.activationId,
          editContext: ctx.editContext,
        },
      });
      if (nameEl) nameEl.value = "";
      const statusEl = get("style-save-status");
      if (statusEl) {
        statusEl.hidden = false;
        statusEl.textContent = `已保存「${out?.name ?? name}」，可在目录中试用`;
      }
      await refreshPresets();
      await refreshCatalogIfOpen();
      if (!browse.open) {
        browse.selectedId = `preset:${out?.id ?? ""}`;
        await openStyleBrowser("catalog");
      }
      if (out?.id != null) {
        browse.selectedId = `preset:${out.id}`;
        renderGrid();
      }
    } catch (error) {
      const code = errorText(error);
      if (code.includes("preset_duplicate") || code.includes("preset.name")) {
        showSaveNameError("名称已存在，请换一个名称；当前勾选与输入已保留");
      } else if (code.includes("archive.preset_name")) {
        showSaveNameError("名称需为 1–64 字且不含控制字符");
      } else {
        const statusEl = get("style-save-status");
        if (statusEl) {
          statusEl.hidden = false;
          statusEl.textContent = `保存失败：${code}`;
        }
      }
    } finally {
      saveBusy = false;
    }
  }

  // ── 批量导入 ────────────────────────────────────────────────────────────
  function renderImport() {
    const panel = get("style-import-progress");
    if (!panel) return;
    if (!importJob) {
      panel.hidden = true;
      return;
    }
    const status = importJob.status;
    panel.hidden = false;
    const summary = get("style-import-summary");
    const rowsEl = get("style-import-rows");
    if (!status) {
      if (summary) summary.textContent = "正在准备导入…";
      rowsEl?.replaceChildren();
      return;
    }
    const counts: Record<string, number> = { imported: 0, duplicate: 0, partial: 0, failed: 0, skipped: 0, pending: 0 };
    for (const row of status.rows) counts[row.status] = (counts[row.status] ?? 0) + 1;
    if (summary) {
      const phaseText =
        status.phase === "enumerating"
          ? "正在枚举文件…"
          : status.phase === "stopped"
            ? "已停止"
            : status.phase === "done"
              ? "导入完成"
              : "正在导入…";
      summary.textContent = `${phaseText} ${status.processed}/${status.total} · 可用 ${counts.imported} · 重复 ${counts.duplicate} · 部分兼容 ${counts.partial} · 失败 ${counts.failed}`;
    }
    const stopBtn = get("style-import-stop");
    if (stopBtn) stopBtn.disabled = status.phase === "done" || status.phase === "stopped";
    const retryFailed = get("style-import-retry-failed");
    if (retryFailed) retryFailed.hidden = counts.failed === 0;
    const retryWarnings = get("style-import-retry-warnings");
    if (retryWarnings) retryWarnings.hidden = !status.warnings?.length;
    const retryAll = get("style-import-retry-all");
    if (retryAll) retryAll.hidden = status.phase !== "stopped" && counts.pending === 0;
    if (rowsEl) {
      const nodes: any[] = [];
      if (status.archiveSwitched) {
        const note = doc.createElement("p");
        note.className = "tool-hint";
        note.textContent = "已切换档库，剩余文件停止接纳；可回到目录重新导入。";
        nodes.push(note);
      }
      for (const warning of status.warnings ?? []) {
        const row = doc.createElement("div");
        row.className = "style-import-row";
        row.dataset.status = "failed";
        row.textContent = `${warning.label} · ${importReasonText(warning.reason)}`;
        nodes.push(row);
      }
      for (const row of status.rows) {
        const node = doc.createElement("div");
        node.className = "style-import-row";
        node.dataset.status = row.status;
        const title = doc.createElement("span");
        const detail =
          row.status === "duplicate" && row.displayName
            ? ` · 已存在「${row.displayName}」${row.shortDigest ? `（${row.shortDigest}）` : ""}`
            : row.status === "imported" || row.status === "partial"
              ? ` · ${row.displayName}${row.shortDigest ? `（${row.shortDigest}）` : ""}`
              : row.status === "failed"
                ? ` · ${importReasonText(row.reason)}`
                : row.status === "skipped"
                  ? ` · ${importReasonText(row.reason)}`
                  : "";
        title.textContent = `${row.label} · ${importStatusLabel(row.status)}${detail}`;
        node.append(title);
        if (row.reports?.length && (row.status === "partial" || row.status === "failed")) {
          const details = doc.createElement("details");
          const summary = doc.createElement("summary");
          summary.textContent = "查看逐项兼容性";
          details.append(summary);
          const list = doc.createElement("ul");
          for (const report of row.reports) {
            const li = doc.createElement("li");
            const compatibility = report.compatibility === "direct" ? "直接" : report.compatibility === "approximate" ? "近似" : "不支持";
            li.textContent = `${report.sourceKey}：${compatibility}${report.reason ? `（${report.reason}）` : ""}`;
            list.append(li);
          }
          details.append(list);
          node.append(details);
        }
        nodes.push(node);
      }
      rowsEl.replaceChildren(...nodes);
    }
  }

  function pollImport() {
    if (!importJob) return;
    const job = importJob;
    job.timer = setTimeout(async () => {
      if (importJob !== job) return;
      try {
        const status: ImportStatus | null = await invoke("prod_style_import_status", {
          jobId: job.jobId,
        });
        if (importJob !== job) return;
        if (status) {
          job.status = status;
          renderImport();
          if (status.phase === "done" || status.phase === "stopped") {
            await refreshPresets();
            await refreshStack();
            await refreshCatalogIfOpen();
            return;
          }
        }
      } catch {
        // 忽略单次轮询失败，下一拍重试。
      }
      if (importJob === job) pollImport();
    }, 140);
  }

  async function startImport(paths: string[]) {
    if (!paths?.length) return;
    try {
      const status: ImportStatus = await invoke("prod_style_import_batch", { req: { paths } });
      if (importJob?.timer) clearTimeout(importJob.timer);
      importJob = { jobId: status.jobId, status, timer: 0 };
      renderImport();
      pollImport();
      status_message("已开始导入风格素材");
    } catch (error) {
      fail(errorText(error));
    }
  }

  async function stopImport() {
    if (!importJob) return;
    try {
      await invoke("prod_style_import_stop", { jobId: importJob.jobId });
      status_message("正在停止导入：当前文件完成后收尾");
    } catch (error) {
      fail(errorText(error));
    }
  }

  async function retryImport(scope: "failed" | "warnings" | "all") {
    if (!importJob) return;
    try {
      if (importJob.timer) clearTimeout(importJob.timer);
      const status: ImportStatus = await invoke("prod_style_import_retry", {
        jobId: importJob.jobId,
        scope,
      });
      importJob = { jobId: status.jobId, status, timer: 0 };
      renderImport();
      pollImport();
    } catch (error) {
      fail(errorText(error));
    }
  }

  async function pickFiles() {
    const picked = await invoke("plugin:dialog|open", {
      options: {
        multiple: true,
        filters: [{ name: "LUT 或显影预设", extensions: ["cube", "lrtemplate", "xmp"] }],
      },
    });
    const list = Array.isArray(picked) ? picked : picked ? [picked] : [];
    if (list.length) await startImport(list.map(String));
  }

  async function pickDirectory() {
    const picked = await invoke("plugin:dialog|open", { options: { directory: true, multiple: false } });
    const path = Array.isArray(picked) ? picked[0] : picked;
    if (path) await startImport([String(path)]);
  }

  async function pickPresets() {
    const picked = await invoke("plugin:dialog|open", {
      options: {
        multiple: true,
        filters: [{ name: "显影预设", extensions: ["lrtemplate", "xmp"] }],
      },
    });
    const list = Array.isArray(picked) ? picked : picked ? [picked] : [];
    if (list.length) await startImport(list.map(String));
  }

  // ── 事件绑定 ────────────────────────────────────────────────────────────
  function bindPanelButtons() {
    if (bound) return;
    bound = true;
    get("panel-mode-adjust").addEventListener("click", () => setPanelMode("adjust"));
    get("panel-mode-style").addEventListener("click", () => setPanelMode("style"));
    get("panel-mode-layers")?.addEventListener("click", () => setPanelMode("layers"));
    get("style-browse-open")?.addEventListener("click", () => void openStyleBrowser("catalog"));
    get("style-current-open")?.addEventListener("click", () => showSubView("current"));
    get("style-save-open")?.addEventListener("click", () => showSubView("save"));
    get("style-current-back")?.addEventListener("click", () => showSubView("home"));
    get("style-save-back")?.addEventListener("click", () => showSubView("home"));
    get("style-current-add")?.addEventListener("click", () => void openStyleBrowser("catalog"));
    get("style-current-reconnect")?.addEventListener("click", () => void reconnectFromPicker());
    get("style-current-anchor")?.addEventListener("change", (event: any) => {
      void moveLutGroup(Number(event.target.value));
    });
    get("style-import-files")?.addEventListener("click", () => void pickFiles());
    get("style-import-dir")?.addEventListener("click", () => void pickDirectory());
    get("style-import-preset")?.addEventListener("click", () => void pickPresets());
    const dropZone = get("style-drop-zone");
    if (dropZone) {
      dropZone.addEventListener("click", () => void pickFiles());
      dropZone.addEventListener("keydown", (event: any) => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          void pickFiles();
        }
      });
    }
    get("style-import-stop")?.addEventListener("click", () => void stopImport());
    get("style-import-retry-failed")?.addEventListener("click", () => void retryImport("failed"));
    get("style-import-retry-warnings")?.addEventListener("click", () => void retryImport("warnings"));
    get("style-import-retry-all")?.addEventListener("click", () => void retryImport("all"));
    get("style-jump-reference")?.addEventListener("click", () => {
      get("reference-open")?.scrollIntoView({ block: "nearest" });
      get("reference-open")?.focus();
    });
    get("style-jump-creative")?.addEventListener("click", () => {
      get("creative-box")?.scrollIntoView({ block: "nearest" });
      get("creative-box")?.querySelector("input,button")?.focus();
    });
    get("style-jump-blur")?.addEventListener("click", () => {
      get("lens-box")?.scrollIntoView({ block: "nearest" });
      get("lens-box")?.querySelector("input,button")?.focus();
    });

    // 目录浏览
    get("style-back")?.addEventListener("click", () => void closeStyleBrowser());
    get("style-search")?.addEventListener("input", (event: any) => {
      browse.query = event.target.value ?? "";
      clearTimeout(searchTimer);
      searchTimer = setTimeout(() => void refreshCatalog(true), 150);
    });
    const categories = get("style-categories");
    if (categories) {
      categories.addEventListener("click", (event: any) => {
        const button = event.target?.closest?.("button[data-category]");
        if (!button) return;
        browse.category = button.dataset.category;
        void refreshCatalog(true);
      });
    }
    get("style-favorites-toggle")?.addEventListener("click", () => {
      browse.favoritesOnly = !browse.favoritesOnly;
      void refreshCatalog(true);
    });
    get("style-load-more")?.addEventListener("click", () => {
      if (browse.loading) return;
      browse.offset = browse.entries.length;
      void refreshCatalog(false);
    });
    get("style-import-browse")?.addEventListener("click", () => void pickFiles());

    // 候选控制
    const el = candidateElements();
    el.interpretation?.addEventListener("change", () => {
      void updateLutCandidate({ interpretation: el.interpretation.value });
    });
    el.strength?.addEventListener("input", () => {
      const value = Number(el.strength.value);
      el.strengthOut.textContent = `${value}%`;
      void updateLutCandidate({ strength: value });
    });
    el.cancel?.addEventListener("click", () => {
      if (active?.busy) return;
      if (!active || !active.token) {
        // 候选尚未开始（无默认项预设）：只清选择状态。
        void cancelCandidateFromUi();
        return;
      }
      void cancelCandidateFromUi();
    });
    el.apply?.addEventListener("click", () => void applyCandidate());
    const compare = el.compare;
    if (compare) {
      compare.addEventListener("pointerdown", (event: any) => {
        event.preventDefault();
        void holdCompare(true);
      });
      compare.addEventListener("pointerup", () => void holdCompare(false));
      compare.addEventListener("pointerleave", () => void holdCompare(false));
      compare.addEventListener("pointercancel", () => void holdCompare(false));
      compare.addEventListener("keydown", (event: any) => {
        if (event.key === " " || event.key === "Enter") {
          event.preventDefault();
          void holdCompare(true);
        }
      });
      compare.addEventListener("keyup", (event: any) => {
        if (event.key === " " || event.key === "Enter") {
          event.preventDefault();
          void holdCompare(false);
        }
      });
    }

    // 保存预设
    get("style-save-open")?.addEventListener("click", () => showSubView("save"));
    get("style-save-confirm")?.addEventListener("click", () => void confirmSave());
    get("style-save-name")?.addEventListener("input", () => showSaveNameError(""));
    get("style-save-name")?.addEventListener("keydown", (event: any) => {
      if (event.key === "Enter") {
        event.preventDefault();
        void confirmSave();
      }
    });
  }

  function bindTrialButtons() {
    // 候选按钮在 bindPanelButtons 中绑定；保留旧装配入口以兼容调用。
  }

  function bindInvalidation() {
    if (invalidationBound) return;
    invalidationBound = true;
    for (const button of doc.querySelectorAll("[data-tool-tab]")) {
      button.addEventListener("click", () => void notifyTrialInvalidated());
    }
    get("tool-back")?.addEventListener("click", () => void notifyTrialInvalidated());
    get("compare")?.addEventListener("click", () => void notifyTrialInvalidated());
    get("leave")?.addEventListener("click", () => void notifyTrialInvalidated());
    doc.addEventListener("keydown", (event: any) => {
      if (event.key === "Escape" && browse.open && active) {
        event.preventDefault();
        void cancelCandidateFromUi();
      }
    });
  }

  function bindDragDrop() {
    if (dragBound) return;
    dragBound = true;
    const inZone = (position: any): boolean => {
      const zone = get("style-drop-zone");
      if (!zone) return false;
      if (!position || typeof position.x !== "number") {
        // 无坐标的旧载荷：只在风格面板可见时接纳。
        return panelMode === "style" && !get("panel-style").hidden;
      }
      const scale = (doc.defaultView as any)?.devicePixelRatio || 1;
      const x = position.x / scale;
      const y = position.y / scale;
      const rect = zone.getBoundingClientRect();
      return x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom;
    };
    const setHighlight = (on: boolean) => {
      const zone = get("style-drop-zone");
      if (zone) zone.dataset.drag = on ? "1" : "0";
    };
    const safe = (event: string, handler: (payload: any) => void) => {
      try {
        void listen(event, (ev: any) => handler(ev?.payload ?? {}));
      } catch {
        // 非 Tauri 测试宿主没有事件桥，忽略。
      }
    };
    safe("tauri://drag-enter", (payload) => {
      if (inZone(payload.position)) setHighlight(true);
    });
    safe("tauri://drag-over", (payload) => {
      setHighlight(inZone(payload.position));
    });
    safe("tauri://drag-leave", () => setHighlight(false));
    safe("tauri://drag-drop", (payload) => {
      setHighlight(false);
      if (!inZone(payload.position)) return;
      const paths = Array.isArray(payload.paths) ? payload.paths.map(String) : [];
      if (paths.length) void startImport(paths);
    });
  }

  async function refreshPresets() {
    await refreshCatalogIfOpen();
  }

  function triggerImportResult() {
    // 兼容旧调用名。
    renderImport();
  }

  const api: any = {
    bindTrialButtons,
    bindPanelButtons,
    bindInvalidation,
    bindDragDrop,
    refreshPresets,
    setPanelMode,
    openStyleBrowser,
    closeStyleBrowser,
    startTrial,
    notifyTrialInvalidated,
    clearTrialUi,
    resetTrial: () => clearTrialUi(true),
    syncTrialControls: syncCandidateButtons,
    refreshStack,
    refreshCatalog,
    triggerImportResult,
    get isOpen() {
      return browse.open;
    },
    get mode() {
      return panelMode;
    },
    get trialToken() {
      return active?.token ?? 0;
    },
    get trialActive() {
      return Boolean(active && active.token) || Boolean(active?.pending);
    },
    get trialPending() {
      return Boolean(active?.pending);
    },
    get entries() {
      return browse.entries;
    },
    get stack() {
      return stackEntries;
    },
  };
  return api;
}
