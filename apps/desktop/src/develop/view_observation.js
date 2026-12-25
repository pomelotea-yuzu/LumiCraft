// V4-12/7 · 修图观察点：目标锚点、实际限位区域与会话内有界记忆（纯函数，可单测）。
// 观察点使用当前视图网格坐标：成片 O（after）或改框 G（cropview）。
// 用户目标锚点与视口夹紧后的实际区域分开保存；临时缩窗/倍率/限区只改实际区域。
import { outputSize, sourceToVisible, visibleGrid, visibleToSource } from "../shared/geometry.js";
import { anchorFromPan, panFromAnchor } from "../shared/viewport_anchor.js";
import { regionForZoom } from "../shared/zoom_view.js";

export const OBSERVATION_MEMORY_LIMIT = 16;

const REASON_TEXT = {
  binding_changed: "原片绑定已变化，观察位置从画面中心重新开始",
  cropped_out: "原观察位置已被新构图裁掉，已回到画面中心",
  distortion_unverified: "镜头畸变校正后无法核实原内容位置，已回到画面中心",
  unverifiable: "无法核实原观察位置，已回到画面中心",
};

export function observationReasonText(reason) {
  return REASON_TEXT[reason] ?? "";
}

function photoIdentity(context) {
  return String(
    context?.photoId || context?.sourcePath || context?.sourceId || "",
  );
}

/** 会话记录键：照片逻辑身份 + 版本（未保存出新版本时按 current）。 */
export function observationSlot(context) {
  const photo = photoIdentity(context);
  const variant = String(context?.variantId || "current");
  return `${photo}|${variant}`;
}

/** 原片绑定摘要：用于发现同一位置的源文件内容被替换。 */
export function observationBinding(context) {
  return String(context?.sourceSha256 || "");
}

function modeName(mode) {
  return mode === "cropview" ? "cropview" : "after";
}

function gridOf(composition, mode) {
  return modeName(mode) === "cropview"
    ? visibleGrid(composition, "cropview")
    : outputSize(composition);
}

export function observationCenter(composition, mode = "output") {
  const grid = gridOf(composition, mode);
  return { x: grid.width / 2, y: grid.height / 2 };
}

function clampAnchor(anchor, grid) {
  const x = Number(anchor?.x);
  const y = Number(anchor?.y);
  if (!Number.isFinite(x) || !Number.isFinite(y)) return null;
  return {
    x: Math.max(0, Math.min(grid.width, x)),
    y: Math.max(0, Math.min(grid.height, y)),
  };
}

function mapAnchorBetween(anchor, oldComposition, newComposition, mode) {
  if (!anchor || !oldComposition || !newComposition) return { status: "unverifiable" };
  const kind = modeName(mode);
  const grid = gridOf(newComposition, kind);
  if (!grid.width || !grid.height) return { status: "unverifiable" };
  try {
    const source = visibleToSource(oldComposition, anchor, kind);
    if (!Number.isFinite(source?.x) || !Number.isFinite(source?.y)) {
      return { status: "unverifiable" };
    }
    const mapped = sourceToVisible(newComposition, source, kind);
    if (!Number.isFinite(mapped?.x) || !Number.isFinite(mapped?.y)) {
      return { status: "unverifiable" };
    }
    if (mapped.x < 0 || mapped.y < 0 || mapped.x > grid.width || mapped.y > grid.height) {
      return { status: "outside" };
    }
    return { status: "mapped", anchor: { x: mapped.x, y: mapped.y } };
  } catch {
    return { status: "unverifiable" };
  }
}

function centerResult(composition, mode, reason) {
  return { anchor: observationCenter(composition, mode), reason, source: "center" };
}

/**
 * 进入某个绑定/版本时解析观察点。
 * entry 来自会话记忆；无记忆首次居中，绑定变化/裁掉/畸变不可核实回到中心并说明原因。
 */
export function resolveObservation({
  entry = null,
  binding = "",
  composition,
  compositionId = "",
  distortion = false,
  mode = "output",
} = {}) {
  const grid = gridOf(composition, mode);
  if (!entry) return centerResult(composition, mode, null);
  if (entry.binding && binding && entry.binding !== binding) {
    return centerResult(composition, mode, "binding_changed");
  }
  if (!entry.composition || !grid.width || !grid.height) {
    return centerResult(composition, mode, "unverifiable");
  }
  const same = Boolean(entry.compositionId && compositionId && entry.compositionId === compositionId);
  if (same) {
    if (Boolean(entry.distortion) !== Boolean(distortion)) {
      return centerResult(composition, mode, "distortion_unverified");
    }
    const anchor = clampAnchor(entry.anchor, grid);
    if (!anchor) return centerResult(composition, mode, "unverifiable");
    return { anchor, reason: null, source: "memory" };
  }
  if (entry.distortion || distortion) {
    return centerResult(composition, mode, "distortion_unverified");
  }
  const mapped = mapAnchorBetween(entry.anchor, entry.composition, composition, mode);
  if (mapped.status === "mapped") {
    return { anchor: mapped.anchor, reason: null, source: "mapped" };
  }
  return centerResult(
    composition,
    mode,
    mapped.status === "outside" ? "cropped_out" : "unverifiable",
  );
}

/**
 * 当前照片几何/畸变/绑定变化后核对同一内容位置。
 * previous/current: { composition, compositionId, distortion, binding }。
 */
export function reconcileObservation({
  anchor,
  previous = null,
  current = null,
  mode = "output",
} = {}) {
  if (!anchor) return { anchor: null, changed: false, reason: null };
  if (!current?.composition) return { anchor: null, changed: false, reason: null };
  const grid = gridOf(current.composition, mode);
  const center = observationCenter(current.composition, mode);
  if (
    previous?.binding && current.binding && previous.binding !== current.binding
  ) {
    return { anchor: center, changed: true, reason: "binding_changed" };
  }
  const same = Boolean(
    previous?.compositionId && current.compositionId
      && previous.compositionId === current.compositionId,
  );
  if (same) {
    if (Boolean(previous.distortion) !== Boolean(current.distortion)) {
      return { anchor: center, changed: true, reason: "distortion_unverified" };
    }
    const clamped = clampAnchor(anchor, grid);
    if (!clamped) return { anchor: center, changed: true, reason: "unverifiable" };
    const moved = clamped.x !== anchor.x || clamped.y !== anchor.y;
    return { anchor: clamped, changed: moved, reason: null };
  }
  if (!previous?.composition) {
    return { anchor: center, changed: true, reason: "unverifiable" };
  }
  if (previous.distortion || current.distortion) {
    return { anchor: center, changed: true, reason: "distortion_unverified" };
  }
  const mapped = mapAnchorBetween(anchor, previous.composition, current.composition, mode);
  if (mapped.status === "mapped") {
    return { anchor: mapped.anchor, changed: true, reason: null };
  }
  return {
    anchor: center,
    changed: true,
    reason: mapped.status === "outside" ? "cropped_out" : "unverifiable",
  };
}

/**
 * 把目标锚点落到当前视口：保留目标锚点，返回夹紧后的 pan、实际中心与实际区域。
 * 临时缩窗、倍率切换或画面可容纳轴只改变实际区域，不覆盖目标锚点。
 */
export function viewFromObservation({
  anchor = null,
  composition,
  canvas,
  zoom = 1,
  mode = "output",
} = {}) {
  const grid = gridOf(composition, mode);
  const center = { x: grid.width / 2, y: grid.height / 2 };
  const target = clampAnchor(anchor, grid) ?? center;
  const pan = panFromAnchor(target, grid, canvas, zoom);
  const actualAnchor = anchorFromPan(pan, canvas, zoom, grid);
  const region = regionForZoom(grid, canvas, pan, zoom);
  return { anchor: target, pan, actualAnchor, region };
}

function normalizeEntry(entry) {
  if (!entry || typeof entry !== "object") return null;
  const key = String(entry.key ?? "");
  const anchor = clampAnchor(entry.anchor, {
    width: Number.MAX_SAFE_INTEGER,
    height: Number.MAX_SAFE_INTEGER,
  });
  if (!key || !anchor || anchor.x < 0 || anchor.y < 0) return null;
  return {
    key,
    binding: String(entry.binding ?? ""),
    anchor,
    compositionId: String(entry.compositionId ?? ""),
    composition: entry.composition ?? null,
    distortion: Boolean(entry.distortion),
  };
}

/** 有界会话记忆：按槽位保存最近观察点，超过上限淘汰最久未用条目。 */
export function createObservationMemory(limit = OBSERVATION_MEMORY_LIMIT) {
  const max = Math.max(1, Math.floor(Number(limit)) || OBSERVATION_MEMORY_LIMIT);
  const entries = new Map();
  return {
    remember(entry) {
      const normalized = normalizeEntry(entry);
      if (!normalized) return null;
      if (entries.has(normalized.key)) entries.delete(normalized.key);
      entries.set(normalized.key, normalized);
      while (entries.size > max) {
        const oldest = entries.keys().next().value;
        entries.delete(oldest);
      }
      return normalized;
    },
    recall(key) {
      const entry = entries.get(key);
      if (!entry) return null;
      entries.delete(key);
      entries.set(key, entry);
      return entry;
    },
    forget(key) {
      entries.delete(key);
    },
    clear() {
      entries.clear();
    },
    keys() {
      return [...entries.keys()];
    },
    get size() {
      return entries.size;
    },
  };
}
