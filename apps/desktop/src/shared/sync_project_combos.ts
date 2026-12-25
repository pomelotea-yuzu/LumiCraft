// V4-10/4 · 同步项目组合：本机偏好里的命名组合，只存跨片稳定的项目键与名称/版本。
// 每次套用都从本次确认来源取值；读取异常回到空列表，写入失败由调用方保留内存态并提示。

import { allProjectItems } from "./sync_projects.js";
import type { SyncProjectCatalog, SyncProjectItem } from "./sync_projects.js";

export const SYNC_PROJECT_COMBOS_KEY = "lumicraft.sync.projectCombos.v1";
export const SYNC_PROJECT_COMBO_FORMAT_VERSION = 1;
export const SYNC_PROJECT_COMBO_NAME_MAX = 64;

export interface SyncProjectCombo {
  name: string;
  formatVersion: number;
  keys: string[];
}

export interface ComboStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export interface SyncProjectComboScope {
  savedKeys: string[];
  excludedItems: SyncProjectItem[];
}

export type SyncComboUnmatchedReason = "unknown" | "unavailable" | "unmodified" | "photoScoped";

export interface SyncComboUnmatchedItem {
  key: string;
  label: string;
  reason: SyncComboUnmatchedReason;
}

export interface SyncProjectComboApply {
  selectedKeys: string[];
  unmatched: SyncComboUnmatchedItem[];
}

const UNMATCHED_REASONS: Record<SyncComboUnmatchedReason, string> = {
  unknown: "当前来源不再提供",
  unavailable: "当前来源不可用",
  unmodified: "来源未修改，可手动选择复位",
  photoScoped: "照片专属，需在本次操作重新核对",
};

export function syncComboUnmatchedReason(reason: SyncComboUnmatchedReason): string {
  return UNMATCHED_REASONS[reason] ?? reason;
}

/** 保存范围说明：保存前可见；照片专属候选单列为未收入。 */
export function comboScopeText(scope: SyncProjectComboScope): string {
  const parts = [scope.savedKeys.length
    ? `将保存 ${scope.savedKeys.length} 个通用项目`
    : "当前选择没有可保存的通用项目：请先勾选至少一个通用项目"];
  if (scope.excludedItems.length) {
    const names = scope.excludedItems.map((item) => item.label).join("、");
    parts.push(`未收入 ${scope.excludedItems.length} 项（照片专属，需本次重新核对）：${names}`);
  }
  return parts.join(" · ");
}

/** 套用组合后的说明：选中数量、取值来源与未选入键的原因。 */
export function comboApplyText(name: string, apply: SyncProjectComboApply): string {
  const notes = [`已套用组合「${name}」：${apply.selectedKeys.length} 项按本次来源取值`];
  if (apply.unmatched.length) {
    const reasons = apply.unmatched
      .map((entry) => `${entry.label}（${syncComboUnmatchedReason(entry.reason)}）`)
      .join("、");
    notes.push(`未选入 ${apply.unmatched.length} 项：${reasons}`);
  }
  return notes.join("；");
}

/** 保存/覆盖组合的结果说明；写入失败时说明仅当前窗口保留且不影响本次同步。 */
export function comboSaveText(
  combo: SyncProjectCombo,
  excludedItems: readonly SyncProjectItem[],
  options: { overwritten: boolean; persisted: boolean },
): string {
  if (!options.persisted) {
    return `本机偏好写入失败，已在当前窗口保留组合「${combo.name}」；本次同步不受影响。`;
  }
  const excluded = excludedItems.length
    ? `；未收入 ${excludedItems.length} 项：${excludedItems.map((item) => item.label).join("、")}（照片专属）`
    : "";
  const verb = options.overwritten ? "覆盖" : "保存";
  return `已${verb}组合「${combo.name}」：${combo.keys.length} 个通用项目${excluded}`;
}

export function comboDeleteText(name: string, persisted: boolean): string {
  return persisted
    ? `已删除组合「${name}」。`
    : `本机偏好写入失败，已在当前窗口移除组合「${name}」；本次同步不受影响。`;
}

function cleanKeys(rawKeys: unknown): string[] {
  if (!Array.isArray(rawKeys)) return [];
  const out: string[] = [];
  for (const key of rawKeys) {
    if (typeof key !== "string" || !key || out.includes(key)) continue;
    out.push(key);
  }
  return out;
}

/** 规整读入的偏好：格式版本不符、坏项或空键组合一律丢弃，保留其余有效组合。 */
export function normalizeProjectCombos(raw: unknown): SyncProjectCombo[] {
  const envelope = raw && typeof raw === "object" ? (raw as Record<string, unknown>) : null;
  if (!envelope || Number(envelope.formatVersion) !== SYNC_PROJECT_COMBO_FORMAT_VERSION) return [];
  if (!Array.isArray(envelope.combos)) return [];
  const combos: SyncProjectCombo[] = [];
  const seen = new Set<string>();
  for (const entry of envelope.combos) {
    if (!entry || typeof entry !== "object") continue;
    const record = entry as Record<string, unknown>;
    const name = typeof record.name === "string" ? record.name.trim() : "";
    if (!name || name.length > SYNC_PROJECT_COMBO_NAME_MAX || seen.has(name)) continue;
    if (Number(record.formatVersion) !== SYNC_PROJECT_COMBO_FORMAT_VERSION) continue;
    const keys = cleanKeys(record.keys);
    if (!keys.length) continue;
    seen.add(name);
    combos.push({ name, formatVersion: SYNC_PROJECT_COMBO_FORMAT_VERSION, keys });
  }
  return combos;
}

/** 从本机存储读组合；不可用、损坏或版本不符时回到空列表。 */
export function loadProjectCombos(storage: ComboStorage | null | undefined): SyncProjectCombo[] {
  if (!storage) return [];
  try {
    const text = storage.getItem(SYNC_PROJECT_COMBOS_KEY);
    if (!text) return [];
    return normalizeProjectCombos(JSON.parse(text));
  } catch {
    return [];
  }
}

/** 写回组合；存储不可用或抛错时返回 false（调用方保留内存态并提示）。 */
export function saveProjectCombos(
  storage: ComboStorage | null | undefined,
  combos: readonly SyncProjectCombo[],
): boolean {
  if (!storage) return false;
  try {
    const payload = {
      formatVersion: SYNC_PROJECT_COMBO_FORMAT_VERSION,
      combos: normalizeProjectCombos({
        formatVersion: SYNC_PROJECT_COMBO_FORMAT_VERSION,
        combos,
      }),
    };
    storage.setItem(SYNC_PROJECT_COMBOS_KEY, JSON.stringify(payload));
    return true;
  } catch {
    return false;
  }
}

/** 保存范围：选中的通用项目进入组合；照片专属（蒙版、人像等）单列为未收入。 */
export function comboSelectionScope(
  catalog: SyncProjectCatalog | null | undefined,
  selectedKeys: Iterable<string>,
): SyncProjectComboScope {
  const selected = new Set(selectedKeys);
  const savedKeys: string[] = [];
  const excludedItems: SyncProjectItem[] = [];
  for (const item of allProjectItems(catalog)) {
    if (!selected.has(item.key) || !item.available) continue;
    if (item.combo && !item.photoScoped) savedKeys.push(item.key);
    else excludedItems.push(item);
  }
  return { savedKeys, excludedItems };
}

/** 命名保存或同名覆盖；无效名称或空键返回原列表与 null。 */
export function upsertProjectCombo(
  combos: readonly SyncProjectCombo[],
  name: string,
  keys: readonly string[],
): { combos: SyncProjectCombo[]; combo: SyncProjectCombo | null } {
  const trimmed = String(name ?? "").trim();
  const cleaned = cleanKeys(keys);
  if (!trimmed || trimmed.length > SYNC_PROJECT_COMBO_NAME_MAX || !cleaned.length) {
    return { combos: combos.slice(), combo: null };
  }
  const combo: SyncProjectCombo = {
    name: trimmed,
    formatVersion: SYNC_PROJECT_COMBO_FORMAT_VERSION,
    keys: cleaned,
  };
  const next = combos.slice();
  const index = next.findIndex((entry) => entry.name === trimmed);
  if (index >= 0) next[index] = combo;
  else next.push(combo);
  return { combos: next, combo };
}

export function deleteProjectCombo(
  combos: readonly SyncProjectCombo[],
  name: string,
): SyncProjectCombo[] {
  return combos.filter((entry) => entry.name !== name);
}

/**
 * 套用组合：按本次来源的候选目录匹配项目键，只选中可用且相对基线已调的通用项目并替换当前选择。
 * 来源未改过、不可用、未知或照片专属的键标为未选入；用户仍可手动勾选可用的复位项。
 */
export function applyProjectCombo(
  catalog: SyncProjectCatalog | null | undefined,
  combo: SyncProjectCombo | null | undefined,
): SyncProjectComboApply {
  const items = new Map(allProjectItems(catalog).map((item) => [item.key, item]));
  const selectedKeys: string[] = [];
  const unmatched: SyncComboUnmatchedItem[] = [];
  for (const key of combo?.keys ?? []) {
    const item = items.get(key);
    if (!item) {
      unmatched.push({ key, label: key, reason: "unknown" });
      continue;
    }
    if (!item.available) {
      unmatched.push({ key, label: item.label, reason: "unavailable" });
      continue;
    }
    if (item.photoScoped || !item.combo) {
      unmatched.push({ key, label: item.label, reason: "photoScoped" });
      continue;
    }
    if (!item.modified) {
      unmatched.push({ key, label: item.label, reason: "unmodified" });
      continue;
    }
    selectedKeys.push(key);
  }
  return { selectedKeys, unmatched };
}
