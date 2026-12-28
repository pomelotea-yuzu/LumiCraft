// V3-02 · 版本历史与命名保存点的纯状态控制器。
//
// 不持有 DOM、不直接调原生：只仲裁「读取历史 → 建/删保存点 → 回到某步」的状态与
// 代次。钉住两条判据：①切图/切版后迟到的历史回包不得覆盖新版本；②回到某步必须先
// 等目标仍在最新投影里，避免点到已被清理的步骤。纯逻辑，便于单测。

/** 名称合法性：去除首尾空白后 1–64 字且不含控制字符。 */
export function validPointName(name) {
  const trimmed = typeof name === "string" ? name.trim() : "";
  if (!trimmed || trimmed.length > 64) return false;
  return !/[\0\n\r]/.test(trimmed);
}

/**
 * 创建控制器。
 * @param {object} deps
 * @param {() => Promise<object>} deps.view 读取历史投影
 * @param {(name:string) => Promise<object>} deps.createPoint 建命名保存点
 * @param {(pointId:string) => Promise<void>} deps.deletePoint 删除保存点
 * @param {(stepId:string) => Promise<object>} deps.gotoStep 回到某步
 * @param {(error:string)=>void} [deps.fail] 错误回调
 * @param {() => boolean} [deps.matches] 回包归属核对（当前仍看这张图/版本）
 */
export function createHistoryController(deps) {
  let generation = 0;
  let sequence = 0;
  let projection = null;

  function invalidate() {
    generation += 1;
    sequence += 1;
    projection = null;
  }

  function current(ticket, mine) {
    return ticket === sequence && mine === generation;
  }

  async function refresh() {
    const ticket = ++sequence;
    const mine = generation;
    let view;
    try {
      view = await deps.view();
    } catch (error) {
      if (current(ticket, mine)) deps.fail?.(error?.message || String(error));
      return null;
    }
    if (!current(ticket, mine) || (deps.matches && !deps.matches(view))) return null;
    projection = normalize(view);
    return projection;
  }

  async function createPoint(name) {
    if (!validPointName(name)) return { ok: false, reason: "name" };
    const mine = generation;
    try {
      await deps.createPoint(name.trim());
      if (mine !== generation) return { ok: false, reason: "stale" };
      await refresh();
      return { ok: true };
    } catch (error) {
      if (mine === generation) deps.fail?.(error?.message || String(error));
      return { ok: false, reason: "error" };
    }
  }

  async function deletePoint(pointId) {
    if (!pointId) return { ok: false, reason: "id" };
    const mine = generation;
    try {
      await deps.deletePoint(pointId);
      if (mine !== generation) return { ok: false, reason: "stale" };
      await refresh();
      return { ok: true };
    } catch (error) {
      if (mine === generation) deps.fail?.(error?.message || String(error));
      return { ok: false, reason: "error" };
    }
  }

  /** 只回到投影里仍存在的步骤；目标消失（被清理/切版）时不发请求。 */
  async function gotoStep(stepId) {
    if (!stepId || !projection || !hasStep(projection, stepId)) {
      return { ok: false, reason: "unavailable" };
    }
    const mine = generation;
    try {
      await deps.gotoStep(stepId);
      if (mine !== generation) return { ok: false, reason: "stale" };
      await refresh();
      return { ok: true };
    } catch (error) {
      if (mine === generation) deps.fail?.(error?.message || String(error));
      return { ok: false, reason: "error" };
    }
  }

  function state() {
    return projection ? { ...projection } : null;
  }

  return {
    refresh,
    invalidate,
    createPoint,
    deletePoint,
    gotoStep,
    state,
    isValidName: validPointName,
  };
}

function normalize(view) {
  const empty = {
    current: null, undo: [], redo: [], savePoints: [], activationId: 0,
    variantId: "", savePointsState: "empty", savePointsReason: null,
  };
  if (!view || typeof view !== "object") return empty;
  return {
    current: view.current ?? null,
    undo: Array.isArray(view.undo) ? view.undo.slice() : [],
    redo: Array.isArray(view.redo) ? view.redo.slice() : [],
    savePoints: Array.isArray(view.savePoints) ? view.savePoints.slice() : [],
    activationId: view.activationId ?? 0,
    variantId: view.variantId ?? "",
    savePointsState: view.savePointsState ?? ((view.savePoints ?? []).length ? "ready" : "empty"),
    savePointsReason: view.savePointsReason ?? null,
  };
}

function hasStep(projection, stepId) {
  return (
    projection.current?.stepId === stepId ||
    projection.undo.some((step) => step.stepId === stepId) ||
    projection.redo.some((step) => step.stepId === stepId) ||
    projection.savePoints.some((point) => point.stepId === stepId)
  );
}
