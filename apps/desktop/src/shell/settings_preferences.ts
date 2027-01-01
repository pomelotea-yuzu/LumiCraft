// V4-21/任务12 · 本机持久偏好快照：首次读取迁入、白名单提交、按组恢复默认值。
// 设置写入与实际消费者共用同一份持久快照；外部服务开关、授权与机器路径不迁入。

export interface PreferenceStorage {
  getItem: (key: string) => string | null;
  setItem: (key: string, value: string) => void;
  removeItem?: (key: string) => void;
}

export interface UserPreferencesSnapshot {
  format: number;
  values: Record<string, string>;
}

export interface PreferenceCandidate {
  archiveId: string;
  prefsDigest: string;
  values: Record<string, string>;
  state: string;
}

export interface UserPreferencesView {
  snapshot: UserPreferencesSnapshot;
  groups: string[];
  conflicts: string[];
  candidates: PreferenceCandidate[];
}

export interface SettingsPreferencesDeps {
  document: Document;
  invoke?: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
  storage?: PreferenceStorage | null;
  /** 应用偏好后通知消费者（主题、工作区、选片等刷新）。 */
  onApplied?: () => void;
}

export interface SettingsPreferences {
  refresh: () => void;
  commit: (values: Record<string, string>) => Promise<void>;
  dispose: () => void;
}

export const PORTABLE_KEYS: ReadonlyArray<readonly [string, string]> = [
  ["lumicraft.theme", "appearance"],
  ["lumicraft.toolPrefs.v1", "tools"],
  ["lumicraft.manualMask.brushPresets.v1", "tools"],
  ["lumicraft.culling.markKeys.v1", "culling"],
  ["lumicraft.culling.autoAdvance", "culling"],
  ["lumicraft.culling.thumbSize", "culling"],
  ["lumicraft.workspace.v1", "workspace"],
  ["lumicraft.export.defaults.v1", "export"],
];

export const PREF_GROUP_LABELS: Record<string, string> = {
  appearance: "外观",
  tools: "工具与快捷键",
  culling: "选片与打标键",
  workspace: "工作区布局",
  export: "导出默认值",
};

/** 首次读把本机现有白名单键迁入快照，并返回应写给消费者的键值。 */
export function migrateLegacy(
  storage: PreferenceStorage | null | undefined,
  snapshot: UserPreferencesSnapshot,
): Record<string, string> {
  const values: Record<string, string> = { ...snapshot.values };
  if (!storage) return values;
  for (const [key] of PORTABLE_KEYS) {
    if (Object.prototype.hasOwnProperty.call(values, key)) continue;
    try {
      const raw = storage.getItem(key);
      if (raw !== null) values[key] = raw;
    } catch {
      // 存储不可用按首次空偏好处理。
    }
  }
  return values;
}

/** 把快照应用到实际消费者（保留显式空集合；组重置时移除键让其走内建默认）。 */
export function applyPreferenceValues(
  storage: PreferenceStorage | null | undefined,
  values: Record<string, string>,
  removedKeys: Iterable<string> = [],
): void {
  if (!storage) return;
  for (const [key, value] of Object.entries(values)) {
    if (!PORTABLE_KEYS.some(([portable]) => portable === key)) continue;
    try {
      storage.setItem(key, value);
    } catch {
      // 本机存储不可用时消费者的内存态仍生效。
    }
  }
  for (const key of removedKeys) {
    try {
      storage.removeItem?.(key);
    } catch {
      // 同上。
    }
  }
}

export function normalizeExportDefaults(raw: unknown): { format: string; size: string } {
  const source = raw && typeof raw === "object" ? (raw as Record<string, unknown>) : {};
  const format = source.format === "jpeg" || source.format === "tiff" ? source.format : "png";
  const size = source.size === "fit2048" ? "fit2048" : "original";
  return { format, size };
}

export function createSettingsPreferences({
  document: doc,
  invoke,
  storage,
  onApplied,
}: SettingsPreferencesDeps): SettingsPreferences {
  const get = (id: string) => doc.getElementById(id);
  const groupsBox = get("settings-prefs-groups");
  const note = get("settings-prefs-note");
  const submit = get("settings-prefs-submit");
  const reset = get("settings-prefs-reset");
  const exportFormat = get("settings-prefs-export-format") as HTMLSelectElement | null;
  const exportSize = get("settings-prefs-export-size") as HTMLSelectElement | null;
  const controller = new AbortController();
  const { signal } = controller;
  let busy = false;
  let current: UserPreferencesView | null = null;

  const on = (el: HTMLElement | null, event: string, fn: () => void) => {
    el?.addEventListener(event, fn as EventListener, { signal });
  };

  function setStatus(text: string) {
    if (note) note.textContent = text;
  }

  function renderGroups() {
    if (!groupsBox || !current) return;
    groupsBox.replaceChildren();
    for (const group of current.groups) {
      const label = doc.createElement("label");
      label.className = "settings-check";
      const input = doc.createElement("input");
      input.type = "checkbox";
      input.dataset.prefGroup = group;
      label.append(input, doc.createTextNode(PREF_GROUP_LABELS[group] ?? group));
      groupsBox.append(label);
    }
    const defaults = normalizeExportDefaults(
      current.snapshot.values["lumicraft.export.defaults.v1"]
        ? safeJson(current.snapshot.values["lumicraft.export.defaults.v1"])
        : null,
    );
    if (exportFormat) exportFormat.value = defaults.format;
    if (exportSize) exportSize.value = defaults.size;
  }

  function apply(view: UserPreferencesView, removed: Iterable<string> = []) {
    current = view;
    applyPreferenceValues(storage, view.snapshot.values, removed);
    onApplied?.();
    renderGroups();
  }

  async function refresh() {
    if (!invoke) return;
    setStatus("");
    try {
      const view = await invoke("prod_prefs_view") as UserPreferencesView;
      const migrated = migrateLegacy(storage, view.snapshot);
      const missing = Object.keys(migrated).some(
        (key) => view.snapshot.values[key] !== migrated[key],
      );
      const committed = missing
        ? await invoke("prod_prefs_commit", { values: migrated }) as UserPreferencesView
        : view;
      apply(committed);
      if (committed.conflicts.length > 0) {
        setStatus(committed.conflicts.join("；"));
      }
    } catch (error: unknown) {
      setStatus(`偏好读取失败（${String(error)}），当前界面设置保持原值。`);
    }
  }

  async function commit(values: Record<string, string>) {
    if (busy || !invoke) return;
    busy = true;
    try {
      const view = await invoke("prod_prefs_commit", { values }) as UserPreferencesView;
      apply(view);
      setStatus(view.conflicts.length ? view.conflicts.join("；") : "已保存到本机偏好快照。");
    } catch {
      setStatus("偏好写入失败，保留原设置及待重试值。");
    } finally {
      busy = false;
    }
  }

  async function resetSelected() {
    if (busy || !invoke || !groupsBox) return;
    const selected = selectedGroups(groupsBox);
    if (!selected.length) {
      setStatus("请先勾选要恢复默认值的偏好组。");
      return;
    }
    busy = true;
    try {
      const view = await invoke("prod_prefs_reset_groups", { groups: selected }) as UserPreferencesView;
      const removed = PORTABLE_KEYS
        .filter(([key, group]) => selected.includes(group) && !Object.prototype.hasOwnProperty.call(view.snapshot.values, key))
        .map(([key]) => key);
      apply(view, removed);
      setStatus(`已恢复：${selected.map((g) => PREF_GROUP_LABELS[g] ?? g).join("、")}。`);
    } catch {
      setStatus("恢复默认值失败，当前偏好保持原值。");
    } finally {
      busy = false;
    }
  }

  on(submit, "click", () => {
    const values = current ? { ...current.snapshot.values } : {};
    if (exportFormat && exportSize) {
      values["lumicraft.export.defaults.v1"] = JSON.stringify({
        format: exportFormat.value,
        size: exportSize.value,
      });
    }
    void commit(values);
  });
  on(reset, "click", () => void resetSelected());

  return { refresh, commit, dispose: () => controller.abort() };
}

function selectedGroups(container: HTMLElement): string[] {
  const inputs = container.querySelectorAll<HTMLInputElement>("input[data-pref-group]:checked");
  return Array.from(inputs)
    .map((input) => input.dataset.prefGroup ?? "")
    .filter(Boolean);
}

function safeJson(text: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
}
