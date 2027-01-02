// V4-24/1.1 · 三处工具（修复 / 图层 / 构图）的生成式入口可用状态控制器。
// 打开工具与设置变化时只读取本机偏好（prod_generative_preferences），不发起任何外部传输；
// 不可用时把入口导向生成式设置或本机工具。

import { entryState, groupState, manualGuide } from "./generative_entry.js";

export interface GenerativeEntryStart {
  tool: string;
  operation: string;
}

export interface GenerativeEntryDeps {
  document: Document;
  invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
  onStart?: (detail: GenerativeEntryStart) => void;
  onManual?: (tool: string) => void;
  onOpenSettings?: (page: string) => void;
}

export interface GenerativeEntryController {
  applyView: (view: unknown) => void;
  refresh: () => Promise<void>;
  dispose: () => void;
}

export function createGenerativeEntryController(deps: GenerativeEntryDeps): GenerativeEntryController {
  const doc = deps.document;
  const groups = Array.from(doc.querySelectorAll<HTMLElement>("[data-generative-group]"));
  const cleanups: Array<() => void> = [];
  let view: unknown = null;
  let loadError = "";
  let disposed = false;
  let refreshing: Promise<void> | null = null;

  const on = (target: EventTarget | null | undefined, event: string, fn: (event: Event) => void): void => {
    if (!target) return;
    target.addEventListener(event, fn);
    cleanups.push(() => target.removeEventListener(event, fn));
  };

  const errorText = (error: unknown): string => (error instanceof Error ? error.message : String(error));

  function renderGroup(group: HTMLElement): void {
    const tool = group.dataset.generativeGroup ?? "";
    const buttons = Array.from(group.querySelectorAll<HTMLButtonElement>("[data-generative-operation]"));
    const operations = buttons.map((button) => button.dataset.generativeOperation ?? "");
    const state = groupState(view, operations);
    for (const button of buttons) {
      const entry = entryState(view, button.dataset.generativeOperation ?? "");
      button.disabled = entry.pending || !entry.available;
      button.title = entry.available ? "" : entry.reasonText;
    }
    const status = group.querySelector<HTMLElement>("[data-generative-status]");
    if (status) {
      status.textContent = view || !loadError ? state.status : `无法读取生成式处理状态：${loadError}`;
    }
    const hint = group.querySelector<HTMLElement>("[data-generative-hint]");
    if (hint) hint.textContent = [state.settingHint, state.manualHint].filter(Boolean).join(" ");
    const settingsBtn = group.querySelector<HTMLButtonElement>('[data-generative-guide="settings"]');
    if (settingsBtn) {
      settingsBtn.hidden = state.guide !== "settings";
      settingsBtn.textContent = state.guideText || "前往生成式设置…";
    }
    const manualBtn = group.querySelector<HTMLButtonElement>('[data-generative-guide="manual"]');
    if (manualBtn) {
      manualBtn.hidden = state.guide !== "manual";
      manualBtn.textContent = manualGuide(tool).label;
    }
  }

  function render(): void {
    for (const group of groups) renderGroup(group);
  }

  function applyView(next: unknown): void {
    if (disposed) return;
    view = next ?? null;
    loadError = "";
    render();
  }

  async function refresh(): Promise<void> {
    if (disposed) return;
    if (refreshing) return refreshing;
    refreshing = (async () => {
      try {
        const next = await deps.invoke("prod_generative_preferences");
        if (!disposed) applyView(next);
      } catch (error) {
        if (!disposed) {
          loadError = errorText(error);
          render();
        }
      } finally {
        refreshing = null;
      }
    })();
    return refreshing;
  }

  for (const group of groups) {
    const tool = group.dataset.generativeGroup ?? "";
    for (const button of Array.from(group.querySelectorAll<HTMLButtonElement>("[data-generative-operation]"))) {
      on(button, "click", () => {
        const operation = button.dataset.generativeOperation ?? "";
        const entry = entryState(view, operation);
        if (!entry.available) return;
        const detail: GenerativeEntryStart = { tool, operation };
        if (deps.onStart) deps.onStart(detail);
        else doc.dispatchEvent(new CustomEvent("lumicraft:generative-start", { detail }));
      });
    }
    on(group.querySelector<HTMLButtonElement>('[data-generative-guide="settings"]'), "click", () => {
      if (deps.onOpenSettings) deps.onOpenSettings("generative");
      else doc.dispatchEvent(new CustomEvent("lumicraft:open-settings", { detail: { page: "generative" } }));
    });
    on(group.querySelector<HTMLButtonElement>('[data-generative-guide="manual"]'), "click", () => {
      deps.onManual?.(tool);
    });
  }
  // 设置页读取、启停或改凭据后由偏好控制器派发最新投影，三处入口同步更新。
  on(doc, "lumicraft:generative-state", (event) => {
    applyView((event as CustomEvent).detail ?? null);
  });
  render();

  function dispose(): void {
    disposed = true;
    for (const cleanup of cleanups.splice(0).reverse()) cleanup();
    view = null;
  }

  return { applyView, refresh, dispose };
}
