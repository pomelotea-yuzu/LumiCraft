// V3-04 · 显影面板控制器：把控件变更经 prod_set_raw_develop + prod_commit 落成一次修订。
// 纯 DOM 绑定与状态回填，可在 mock DOM 上单测；数据变换委托 raw_develop_panel.js。

import { developRequest, developValues } from "./raw_develop_panel.js";
import { developSummary } from "./develop_summary.js";
import { validateDevelopNumber } from "../shared/develop_number.js";

const KNOBS = ["highlightRecovery", "luminanceDenoise", "colorDenoise", "sharpen"];
const LENS = ["distortionCorrection", "lateralCa", "vignette", "defringe"];

export function createRawDevelopController({
  document: doc,
  invoke,
  readContext,
  status,
  fail,
  applyRevision,
  refreshStatus,
  requestPreview,
}) {
  const box = doc.getElementById("raw-develop-box");
  const rows = new Map();
  if (box) {
    for (const key of [...KNOBS, ...LENS]) {
      const row = box.querySelector(`[data-develop="${key}"]`);
      if (!row) continue;
      rows.set(key, {
        row,
        input: row.querySelector("input"),
        number: row.querySelector(".develop-num"),
        output: row.querySelector("output"),
        limit: row.querySelector(".develop-limit"),
        reset: row.querySelector(".develop-reset"),
      });
    }
  }
  const wbEl = doc.getElementById("raw-develop-wb");
  const styleEl = doc.getElementById("raw-develop-style");
  const basisEl = doc.getElementById("raw-develop-basis");
  const extraEl = doc.getElementById("raw-develop-extra");
  const limitsEl = doc.getElementById("raw-develop-limits");

  let spec = null;
  let values = {};
  let bound = false;
  // V4-5.5/3.2：RAW 显影滑杆连续输入走正式草稿手势，松手一次确认。
  let draftGesture = null;
  let draftPending = Promise.resolve();

  function isBool(key) {
    return key === "highlightRecovery" || key === "distortionCorrection" || key === "lateralCa";
  }

  function summaryItems() {
    return [...(spec?.base ?? []), ...(spec?.lens ?? [])];
  }

  function itemInitial(key) {
    const item = summaryItems().find((i) => i.key === key);
    return item?.initial ?? 0;
  }

  function currentValues() {
    // 覆盖 = 用户改过的项；未改的项发 null 继承初值。
    const out = {};
    for (const key of [...KNOBS, ...LENS]) out[key] = values[key] ?? null;
    return out;
  }

  function paint() {
    if (!spec) {
      if (box) box.hidden = true;
      return;
    }
    if (box) box.hidden = false;
    if (wbEl) wbEl.textContent = `${spec.wb.label} · ${spec.wb.temperatureK}K`;
    if (styleEl) styleEl.textContent = `风格 · ${spec.style}`;
    if (basisEl) {
      basisEl.textContent = `镜头校正依据：${spec.lensBasis.label} · ${spec.lensBasis.note}`;
    }
    if (extraEl) extraEl.textContent = `额外细节：${spec.extra.summary}`;
    if (limitsEl) {
      const text = spec.limits.length ? `已知限制：${spec.limits.join("；")}` : "";
      limitsEl.textContent = text;
      limitsEl.hidden = !text;
    }

    // 把旋钮/镜头项按投影渲染：当前值优先、否则本片初值；受限项禁用并说明已知限制。
    for (const item of summaryItems()) {
      const r = rows.get(item.key);
      if (!r) continue;
      const supported = item.supported === true;
      r.row.hidden = false;
      if (r.input) {
        r.input.disabled = !supported;
        if (isBool(item.key)) {
          r.input.checked = Boolean(values[item.key] ?? item.initial ?? false);
        } else {
          r.input.value = String(values[item.key] ?? item.initial ?? 0);
        }
        r.input.title = item.note ?? "";
      }
      if (r.output && !isBool(item.key)) {
        r.output.textContent = String(values[item.key] ?? item.initial ?? 0);
      }
      if (r.number) {
        r.number.disabled = !supported;
        r.number.value = String(values[item.key] ?? item.initial ?? 0);
      }
      if (r.limit) {
        const reason = supported ? null : item.limit;
        r.limit.textContent = reason ?? "";
        r.limit.hidden = !reason;
      }
      // 复位只在"有显式覆盖且可调"时可用（恢复继承本片初值）。
      if (r.reset) {
        r.reset.disabled = !supported || values[item.key] === undefined;
      }
    }
  }

  function syncFromContext() {
    const ctx = readContext() ?? {};
    const document = ctx.document ?? ctx.doc ?? {};
    spec = developSummary(ctx.developInfo, document);
    values = developValues(document);
    paint();
  }

  async function applyChange(key, value) {
    // null = 复位到继承本片初值：移除本地覆盖，下次发 null 让服务回退。
    if (value === null) delete values[key];
    else values[key] = value;
    try {
      // 命令内部写草稿并确认一步，返回修订与文档（同值不产生新修订）。
      const out = await invoke("prod_set_raw_develop", {
        req: developRequest(currentValues(), readContext()?.activationId),
      });
      if (out?.document) applyRevision(out);
      status?.("显影设置已更新");
      syncFromContext();
      await refreshStatus?.();
      await requestPreview?.();
    } catch (error) {
      fail?.(error?.message || String(error));
      syncFromContext();
    }
  }

  function ensureRawGesture() {
    if (!draftGesture) {
      draftGesture = invoke("prod_raw_develop_gesture_begin").then((token) => ({
        token: { session: token.session, gesture: token.gesture },
      }));
    }
    return draftGesture;
  }

  function sendRawDraft() {
    const activationId = readContext()?.activationId;
    const req = developRequest(currentValues(), activationId);
    const run = async () => {
      const gesture = await ensureRawGesture();
      if (readContext()?.activationId !== activationId) return;
      await invoke("prod_raw_develop_gesture_draft", { req: { token: gesture.token, req } });
      requestPreview?.();
    };
    draftPending = draftPending.then(run, run).catch((error) => {
      draftGesture = null;
      fail?.(error?.message || String(error));
      syncFromContext();
    });
  }

  function finishRawGesture() {
    if (!draftGesture) return;
    const pending = draftGesture;
    draftGesture = null;
    const run = async () => {
      try {
        const gesture = await pending;
        const out = await invoke("prod_raw_develop_gesture_commit", {
          req: { token: gesture.token },
        });
        if (out?.document) applyRevision(out);
        status?.("显影设置已更新");
        syncFromContext();
        await refreshStatus?.();
        await requestPreview?.();
      } catch (error) {
        fail?.(error?.message || String(error));
        syncFromContext();
      }
    };
    draftPending = draftPending.then(run, run);
    void draftPending;
  }

  function cancelRawGesture() {
    if (!draftGesture) return;
    const pending = draftGesture;
    draftGesture = null;
    draftPending = draftPending.then(async () => {
      try {
        const gesture = await pending;
        await invoke("prod_raw_develop_gesture_cancel", { req: { token: gesture.token } });
      } catch {
        // 令牌可能已因切图/提交失效
      }
      syncFromContext();
      requestPreview?.();
    });
    void draftPending;
  }

  function bind() {
    if (bound || !box) return;
    bound = true;
    for (const [key, r] of rows) {
      if (!r.input) continue;
      if (!isBool(key)) {
        r.input.addEventListener("input", () => {
          const value = Number(r.input.value);
          values[key] = value;
          if (r.output) r.output.textContent = String(value);
          if (r.number) r.number.value = String(value);
          sendRawDraft();
        });
        r.input.addEventListener("pointercancel", () => cancelRawGesture());
      }
      // 滑杆/数值用 change（松手/回车一次），复选框用 change；都记一步。
      r.input.addEventListener("change", () => {
        if (!isBool(key) && draftGesture) {
          values[key] = Number(r.input.value);
          finishRawGesture();
          return;
        }
        const value = isBool(key)
          ? Boolean(r.input.checked)
          : Number(r.input.value);
        void applyChange(key, value);
      });
      // 数值精确输入：回车或失焦提交；越界/非法就地提示，不夹取、不改滑杆。
      r.number?.addEventListener("change", () => {
        const check = validateDevelopNumber(r.number.value);
        if (!check.ok) {
          fail?.(check.message);
          r.number.value = String(values[key] ?? itemInitial(key));
          return;
        }
        if (r.input) r.input.value = String(check.value);
        void applyChange(key, check.value);
      });
      r.number?.addEventListener("keydown", (e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          r.number.blur?.(); // 触发 change 统一处理
        }
      });
      r.reset?.addEventListener("click", () => {
        void applyChange(key, null);
      });
    }
  }

  return { bind, syncFromContext, get spec() { return spec; } };
}
