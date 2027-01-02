// V4-24/3.4 · 已采用生成项的本机入口与空间依据冲突门。
// 纯逻辑与命令边界集中在此；面板只消费投影，不自行拼命令参数。

export type AdoptedKind = "patch" | "expansion" | "background";
export type AdoptedAction = "disable" | "enable" | "remove";

export interface AdoptedItem {
  kind: AdoptedKind;
  id: string;
  label: string;
  enabled: boolean;
  detail: string;
  patch?: {
    operation: "erase" | "replace";
    rect: { x: number; y: number; width: number; height: number };
    blendRadius: number;
    edgeFeather: number;
  };
}

export interface GenerativeRectLike {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface SpatialChangePayload {
  crop?: GenerativeRectLike | null;
  framing?: { quarterTurns: number; angleTenths: number };
  frameExtras?: Record<string, unknown> | null;
  layerComposition?: Record<string, unknown> | null;
}

export interface PlacementConflict {
  kind: string;
  id: string;
  objectId: string;
}

export interface AdoptedUpdatePayload {
  kind: string;
  id: string;
  action: AdoptedAction;
}

export interface AdoptedUpdateViewLike {
  kind: string;
  id: string;
  action: string;
  revision: number;
  renderGeneration: number;
  document: Record<string, unknown>;
}

export interface SpatialCommitResult {
  status: "cancelled" | "committed";
  view?: AdoptedUpdateViewLike;
}

export interface AdoptedControllerOptions {
  invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
}

export interface GenerativeAdoptedController {
  conflictsForChange: (change: SpatialChangePayload) => Promise<PlacementConflict[]>;
  commitSpatialChange: (
    change: SpatialChangePayload,
    conflicts: PlacementConflict[],
    decision: "cancel" | "disable",
  ) => Promise<SpatialCommitResult>;
  update: (item: AdoptedUpdatePayload) => Promise<AdoptedUpdateViewLike>;
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function asRect(value: unknown): GenerativeRectLike | null {
  const rect = asRecord(value);
  if (!rect) return null;
  const x = Number(rect.x);
  const y = Number(rect.y);
  const width = Number(rect.width);
  const height = Number(rect.height);
  if (![x, y, width, height].every(Number.isFinite) || width <= 0 || height <= 0) return null;
  return { x, y, width, height };
}

function isContentKind(kind: unknown): boolean {
  const record = asRecord(kind);
  if (!record) return false;
  return Object.keys(record).some((key) =>
    key === "Group" || key === "Photo" || key === "Solid"
  );
}

function collectBackgroundNodes(
  node: Record<string, unknown> | null,
  out: Array<{ id: string; name: string; visible: boolean; subjectId: number }>,
): void {
  if (!node) return;
  const subjectId = Number(node.background_for);
  if (Number.isFinite(subjectId) && subjectId > 0 && isContentKind(node.kind)) {
    out.push({
      id: String(subjectId),
      name: typeof node.name === "string" ? node.name : `主体 ${subjectId}`,
      visible: node.visible !== false,
      subjectId,
    });
  }
  const children = Array.isArray(node.children) ? node.children : [];
  for (const child of children) {
    collectBackgroundNodes(asRecord(child), out);
  }
}

/** 从确认文档投影出已采用生成项；不改动文档，也不发命令。 */
export function adoptedItemsOf(doc: unknown): AdoptedItem[] {
  const root = asRecord(doc);
  const segment = asRecord(root?.generative);
  const items: AdoptedItem[] = [];
  const patches = Array.isArray(segment?.patches) ? segment.patches : [];
  for (const raw of patches) {
    const patch = asRecord(raw);
    if (!patch) continue;
    const rect = asRect(patch.rect);
    const operation = patch.kind === "replace" ? "replace" : "erase";
    const id = String(patch.id ?? "");
    if (!id) continue;
    items.push({
      kind: "patch",
      id,
      label: operation === "replace" ? "局部替换" : "生成式消除",
      enabled: patch.enabled !== false,
      detail: rect
        ? `${rect.width}×${rect.height} · 融合边 ${Number(patch.blend_radius) || 0}`
        : "补片",
      patch: rect
        ? {
            operation,
            rect,
            blendRadius: Number(patch.blend_radius) || 0,
            edgeFeather: Number(patch.edge_feather) || 0,
          }
        : undefined,
    });
  }
  const expansion = asRecord(segment?.expansion);
  if (expansion) {
    const left = Number(expansion.left) || 0;
    const top = Number(expansion.top) || 0;
    const right = Number(expansion.right) || 0;
    const bottom = Number(expansion.bottom) || 0;
    items.push({
      kind: "expansion",
      id: "expansion",
      label: "生成式扩图",
      enabled: expansion.enabled !== false,
      detail: `左 ${left} · 上 ${top} · 右 ${right} · 下 ${bottom}`,
    });
  }
  const composition = asRecord(root?.layer_composition);
  const backgrounds: Array<{ id: string; name: string; visible: boolean; subjectId: number }> = [];
  collectBackgroundNodes(asRecord(composition?.root), backgrounds);
  for (const background of backgrounds) {
    items.push({
      kind: "background",
      id: background.id,
      label: `生成背景 · ${background.name}`,
      enabled: background.visible,
      detail: `主体 ${background.subjectId} 的背景层`,
    });
  }
  return items;
}

/** 冲突提示文案；列出受影响项，供确认框与状态行复用。 */
export function conflictSummaryText(
  conflicts: PlacementConflict[],
  items: AdoptedItem[],
): string {
  if (!conflicts.length) return "";
  const names = conflicts.map((conflict) => {
    const found = items.find((item) => item.kind === conflict.kind && item.id === conflict.id);
    return found ? found.label : `${conflict.kind}:${conflict.id}`;
  });
  return `这次构图改动会改变已采用结果的空间依据：${names.join("、")}。可取消此次改动，或在同一步中停用这些结果并继续。`;
}

/** 把冲突条目映射为服务端要求的停用列表。 */
export function disableListOf(conflicts: PlacementConflict[]): AdoptedUpdatePayload[] {
  return conflicts.map((conflict) => ({
    kind: conflict.kind,
    id: conflict.id,
    action: "disable",
  }));
}

/** 从构图草稿候选提取空间依据；`crop`/`frameExtras` 为 null 表示显式清空。 */
export function spatialChangeOf(candidate: unknown): SpatialChangePayload {
  const c = asRecord(candidate);
  if (!c) return {};
  const framing = asRecord(c.framing);
  const change: SpatialChangePayload = {};
  if (framing) {
    change.framing = {
      quarterTurns: Number(framing.quarterTurns) || 0,
      angleTenths: Number(framing.angleTenths) || 0,
    };
  }
  if ("crop" in c) {
    change.crop = asRect(c.crop);
  }
  if ("frameExtras" in c) {
    change.frameExtras = asRecord(c.frameExtras);
  }
  return change;
}

export function createGenerativeAdoptedController(
  options: AdoptedControllerOptions,
): GenerativeAdoptedController {
  return {
    async conflictsForChange(change) {
      const result = await options.invoke("prod_generative_placement_conflicts_for_change", {
        change,
      });
      return Array.isArray(result) ? (result as PlacementConflict[]) : [];
    },
    async commitSpatialChange(change, conflicts, decision) {
      if (decision === "cancel") return { status: "cancelled" };
      const view = await options.invoke("prod_generative_commit_spatial_change", {
        ...change,
        disable: disableListOf(conflicts),
      });
      return { status: "committed", view: view as AdoptedUpdateViewLike };
    },
    async update(item) {
      return await options.invoke("prod_generative_adopted_update", {
        req: item,
      }) as AdoptedUpdateViewLike;
    },
  };
}
