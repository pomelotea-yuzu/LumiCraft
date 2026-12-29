// FIX11 · 选片打标快捷键偏好（严格 TS，纯逻辑 + storage 适配）。
// 四个动作各对应一个字母或数字；未设置或无效时回退默认 1 / 2 / X / D，重复时保持唯一。

import type { FlagCode } from "./contracts.js";

export const MARK_KEYS_STORAGE_KEY = "lumicraft.culling.markKeys.v1";

export type MarkKeyMap = Record<string, string>;

export const DEFAULT_MARK_KEYS: MarkKeyMap = { "1": "1", "2": "2", "3": "x", "0": "d" };

const FLAG_CODES: FlagCode[] = [1, 2, 3, 0];
const KEY_PATTERN = /^[a-z0-9]$/;

export interface MarkKeyStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export function normalizeMarkKeys(raw: unknown): MarkKeyMap {
  const source = raw && typeof raw === "object" ? raw as Record<string, unknown> : {};
  const used = new Set<string>();
  const result: MarkKeyMap = {};
  for (const flag of FLAG_CODES) {
    const id = String(flag);
    const candidate = typeof source[id] === "string" ? String(source[id]).trim().toLowerCase() : "";
    let next = KEY_PATTERN.test(candidate) ? candidate : DEFAULT_MARK_KEYS[id];
    if (used.has(next)) next = DEFAULT_MARK_KEYS[id];
    if (used.has(next)) {
      next = Array.from("1234567890abcdefghijklmnopqrstuvwxyz").find((c) => !used.has(c)) ?? next;
    }
    used.add(next);
    result[id] = next;
  }
  return result;
}

export function loadMarkKeys(storage: MarkKeyStorage | null | undefined): MarkKeyMap {
  try {
    const raw = storage?.getItem(MARK_KEYS_STORAGE_KEY);
    return normalizeMarkKeys(raw ? JSON.parse(raw) : null);
  } catch {
    return { ...DEFAULT_MARK_KEYS };
  }
}

export function saveMarkKeys(storage: MarkKeyStorage | null | undefined, keys: MarkKeyMap): boolean {
  try {
    storage?.setItem(MARK_KEYS_STORAGE_KEY, JSON.stringify(normalizeMarkKeys(keys)));
    return true;
  } catch {
    return false;
  }
}

export function markKeyBindings(keys: MarkKeyMap): Record<string, FlagCode> {
  const normalized = normalizeMarkKeys(keys);
  const bindings: Record<string, FlagCode> = {};
  for (const flag of FLAG_CODES) {
    bindings[normalized[String(flag)]] = flag;
  }
  return bindings;
}
