// UI02 风格浏览的纯逻辑：目录投影、有界参考小图调度和试用身份判定。
// DOM 装配留在 production.js；这里只做可用 Node 钉住的规则。

export const QUICK_LIMIT = 6;
export const THUMB_MAX_PENDING = 16;
export const THUMB_MAX_OBJECTS = 32;
export const THUMB_MAX_EDGE = 128;
export const THUMB_MAX_PAYLOAD = 128 * 1024;
export const ALL_CATEGORY = "全部";

/** 目录投影：名称和类别取交集，返回稳定 ID 的条目，不按结果下标记选中。 */
export function filterPresets(entries, query = "", category = ALL_CATEGORY) {
  const needle = String(query ?? "").trim().toLocaleLowerCase();
  return (entries || []).filter((entry) => {
    if (needle && !String(entry?.name ?? "").toLocaleLowerCase().includes(needle)) return false;
    if (category && category !== ALL_CATEGORY) {
      return (entry?.categories || []).includes(category);
    }
    return true;
  });
}

/** 快捷区只取前六个有效项；够用时没有「浏览全部」入口。 */
export function quickPresets(entries) {
  return (entries || []).filter((entry) => entry?.usable !== false).slice(0, QUICK_LIMIT);
}

export function usableCount(entries) {
  return (entries || []).filter((entry) => entry?.usable !== false).length;
}

export function needsBrowse(entries) {
  return usableCount(entries) > QUICK_LIMIT;
}

/** 类别清单来自真实补丁投影；无内容不摆类别按钮。 */
export function presetCategories(entries) {
  const seen = new Set();
  for (const entry of entries || []) {
    for (const category of entry?.categories || []) seen.add(category);
  }
  return seen.size ? [ALL_CATEGORY, ...[...seen].sort()] : [];
}

/** 换项只在预设实际保存的键里选；空选不隐式等于试全部。 */
export function selectionForTrial(allKeys, selectedKeys, mode = "selected") {
  const allowed = new Set(allKeys || []);
  if (mode === "all") return (allKeys || []).slice();
  return (selectedKeys || []).filter((key) => allowed.has(key));
}

/** 回执只在请求身份与上下文都一致时才可更新试用态。 */
export function ackMatches(ack, ticket, context) {
  if (!ack || !ticket || !context) return false;
  return ack.intent === ticket.intent
    && ack.activationId === context.activationId
    && ack.editContext === context.editContext
    && ack.baseRevision === context.baseRevision;
}

/**
 * 出站票只有仍归当前请求时才有权处理回执和收尾。
 * 请求号在发新请求与清理时都会前进，激活／上下文／修订任一变化也使旧票失效；
 * `trialPending` 只能由仍持有票的请求清理，不能被旧 finally 清掉。
 */
export function trialRequestOwned(current, ticket) {
  if (!current || !ticket) return false;
  return current.trialReqId === ticket.requestId
    && current.trialIntent === ticket.intent
    && current.activationId === ticket.activationId
    && current.editContext === ticket.editContext
    && current.revision === ticket.baseRevision;
}

/** 应用回执与保存态分开呈现：确认成功不等于已保存。 */
export function applyMessage(outcome) {
  if (!outcome?.changed) return "与当前编辑相同，未新增修订";
  if (outcome.saveState?.state === "failed") {
    return `已应用第 ${outcome.revision} 版；保存失败，可重试保存`;
  }
  if (["pending", "saving", "unsaved"].includes(outcome.saveState?.state)) {
    return `已应用第 ${outcome.revision} 版；正在保存`;
  }
  return `已应用第 ${outcome.revision} 版`;
}

/**
 * 有界参考小图调度：单工作位、最多 16 待办、32 个界面对象。
 * 载荷租约从响应收取起持有，到旧对象被替换、关闭或过滤失效时显式归还；
 * `Response` 的生命周期不作为租约终点。
 */
export function createThumbScheduler({ invoke, release, onImage, isCurrent }) {
  const pending = [];
  const objects = new Map();
  let active = null;
  let generation = 0;

  const giveBack = (token) => {
    if (token) release(token);
  };

  const accept = (request, payload) => {
    const stale = !isCurrent?.(request.generation, generation)
      || payload?.patchId !== request.patchId
      || !payload?.pngBase64
      || Number(payload?.bytes) > THUMB_MAX_PAYLOAD;
    if (stale) {
      giveBack(payload?.token);
      return false;
    }
    if (objects.has(request.id)) {
      giveBack(payload.token);
      return false;
    }
    if (objects.size >= THUMB_MAX_OBJECTS) {
      const oldest = objects.keys().next().value;
      giveBack(objects.get(oldest).token);
      objects.delete(oldest);
    }
    objects.set(request.id, { token: payload.token, bytes: payload.bytes, generation });
    onImage?.({
      id: request.id,
      src: `data:image/png;base64,${payload.pngBase64}`,
      bytes: payload.bytes,
    });
    return true;
  };

  const drain = async () => {
    if (active || !pending.length) return;
    active = pending.shift();
    const request = active;
    try {
      const payload = await invoke("prod_preset_thumbnail", {
        req: { presetId: request.id, patchId: request.patchId },
      });
      accept(request, payload);
    } catch {
      // 失效或生成失败都退为无图，不影响名称与试用。
    } finally {
      active = null;
      await drain();
    }
  };

  return {
    /** 新开一次浏览：旧代次的在途回包按身份丢弃，对象全部归还。 */
    open(nextGeneration) {
      generation = nextGeneration;
      pending.length = 0;
      for (const entry of objects.values()) giveBack(entry.token);
      objects.clear();
    },
    /** 卡片进入可见范围才排队；同一项不重复排队、不另起工作位。 */
    enqueue(entry) {
      if (!entry?.usable || !entry?.patchId) return false;
      if (objects.has(entry.id) || active?.id === entry.id) return false;
      if (pending.some((item) => item.id === entry.id)) return false;
      if (pending.length >= THUMB_MAX_PENDING) return false;
      pending.push({
        id: entry.id,
        patchId: entry.patchId,
        generation,
      });
      void drain();
      return true;
    },
    /** 过滤／关闭时回收已显示对象；在途请求保留到回包按代次拒绝。 */
    discard(id) {
      const entry = objects.get(id);
      if (!entry) return false;
      giveBack(entry.token);
      objects.delete(id);
      return true;
    },
    stats() {
      return {
        pending: pending.length,
        active: active ? 1 : 0,
        objects: objects.size,
        ids: [...objects.keys()],
        bytes: [...objects.values()].reduce((sum, item) => sum + item.bytes, 0),
        generation,
      };
    },
  };
}
