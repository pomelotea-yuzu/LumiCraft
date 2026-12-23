// V4-04/2.4 · 开发样例：正式卡片组件、键盘与标记协调器 + 内存命令替身。
// 仅开发与测试使用；正式入口不导入本模块，发行资源不携带样例数据或演示入口。
// 接真实目录时只替换来源适配层（prod_* 命令），组件、键位、状态与事件保持同一套。

import { createPhotoCard, type PhotoCardHandle, type PhotoCardModel } from "./photo_card.js";
import { classifyCullingKey, gridFocusStep } from "./culling_keys.js";
import { MARK_LABEL } from "./mark_controller.js";

export interface SampleEntry {
  photoId: string;
  name: string;
  starred?: boolean;
}

export const SAMPLE_ENTRIES: SampleEntry[] = [
  { photoId: "s1", name: "1111199999.jpg", starred: true },
  { photoId: "s2", name: "很长的中文文件名示例.NEF" },
  { photoId: "s3", name: "IMG_0042.JPG" },
  { photoId: "s4", name: "IMG_0042.NEF", starred: true },
  { photoId: "s5", name: "no-extension-name" },
];

export interface SampleCommandSpy {
  calls: Array<{ cmd: string; args?: Record<string, unknown> }>;
  flags: Record<string, number>;
  revisions: Record<string, number>;
  invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
}

/** 开发样例的内存命令替身：与正式命令同名同形，用于在没有档库时跑通选片交互。 */
export function createSampleMarksServer(): SampleCommandSpy {
  const calls: SampleCommandSpy["calls"] = [];
  const flags: Record<string, number> = {};
  const revisions: Record<string, number> = {};
  let lastUndo: { photoId: string; oldFlag: number } | null = null;
  async function invoke(cmd: string, args?: Record<string, unknown>): Promise<unknown> {
    calls.push({ cmd, args });
    if (cmd === "prod_curation_marks") {
      return { flags: { ...flags }, revisions: { ...revisions }, pairs: [] };
    }
    if (cmd === "prod_curation_apply_marks") {
      const req = (args?.req ?? {}) as { items?: Array<Record<string, unknown>> };
      let applied = 0;
      for (const item of req.items ?? []) {
        if (item.kind !== "file") continue;
        const photoId = String(item.photoId ?? "");
        if ((revisions[photoId] ?? 0) !== Number(item.expectedRevision ?? 0)) {
          throw new Error("service.archive.stale_write");
        }
        const flag = Number(item.flag ?? 0);
        if ((flags[photoId] ?? 0) !== flag) {
          lastUndo = { photoId, oldFlag: flags[photoId] ?? 0 };
          flags[photoId] = flag;
          revisions[photoId] = (revisions[photoId] ?? 0) + 1;
          applied += 1;
        }
      }
      return { applied };
    }
    if (cmd === "prod_curation_undo_marks") {
      if (!lastUndo) return { undone: false, outcome: "none" };
      const { photoId, oldFlag } = lastUndo;
      flags[photoId] = oldFlag;
      revisions[photoId] = (revisions[photoId] ?? 0) + 1;
      lastUndo = null;
      return { undone: true, outcome: "undone" };
    }
    if (cmd === "prod_browse_pairs") return { pairs: [] };
    if (cmd === "prod_workspace_thumbnail") throw new Error("sample.no_thumbnail");
    throw new Error(`sample.unknown_command:${cmd}`);
  }
  return { calls, flags, revisions, invoke };
}

export function sampleCardModel(entry: SampleEntry, overrides: Partial<PhotoCardModel> = {}): PhotoCardModel {
  const flag = (overrides.flag ?? 0) as PhotoCardModel["flag"];
  return {
    photoId: entry.photoId,
    name: entry.name,
    failed: false,
    thumbUrl: null,
    thumbPlaceholder: entry.name,
    isCurrent: false,
    editingLabel: "",
    starred: Boolean(entry.starred),
    checked: false,
    flag,
    markLabel: MARK_LABEL[flag] ?? "未标记",
    selectPair: false,
    pairMembers: [],
    pair: null,
    jpegName: null,
    suggested: null,
    explicitSide: false,
    compareSide: null,
    ...overrides,
  };
}

export interface SampleCardBoard {
  cards: PhotoCardHandle[];
  focusedId: string | null;
  focus(photoId: string | null): void;
  /** 用正式键位解读与网格步进处理一次按键，返回改标/撤回/焦点结果。 */
  press(event: Parameters<typeof classifyCullingKey>[0], options?: { columns?: number }): {
    action: "mark" | "undo" | "focus" | null;
    flag?: number;
    focusedId: string | null;
  };
  onMark?: (photoId: string) => void;
}

/** 用正式卡片组件渲染开发样例，并复用正式键位解读与焦点步进。 */
export function createSampleCards(doc: Document, entries: SampleEntry[] = SAMPLE_ENTRIES): SampleCardBoard {
  const board: SampleCardBoard = {
    cards: [],
    focusedId: entries[0]?.photoId ?? null,
    focus(photoId) {
      board.focusedId = photoId;
    },
    press(event, options = {}) {
      const intent = classifyCullingKey(event);
      if (!intent) return { action: null, focusedId: board.focusedId };
      if (intent.kind === "mark") {
        return { action: "mark", flag: intent.flag, focusedId: board.focusedId };
      }
      if (intent.kind === "undo") {
        return { action: "undo", focusedId: board.focusedId };
      }
      const ids = entries.map((entry) => entry.photoId);
      const next = gridFocusStep(ids, board.focusedId, intent.direction, options.columns ?? 3);
      board.focusedId = next;
      return { action: "focus", focusedId: next };
    },
  };
  for (const entry of entries) {
    const handle = createPhotoCard(doc, sampleCardModel(entry), {
      onMark: (photoId) => board.onMark?.(photoId),
      measure: (text) => text.length * 7,
      readWidth: () => 72,
      readFont: () => "12px sans-serif",
    });
    board.cards.push(handle);
  }
  return board;
}
