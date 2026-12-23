// V3-04 · 显影面板控制器：把控件变更经 prod_set_raw_develop + prod_commit 落成一次修订。
// 纯 DOM 绑定与状态回填，可在 mock DOM 上单测；数据变换委托 raw_develop_panel.js。

import { buildDevelopSpec, developRequest, developValues, limitationText } from "./raw_develop_panel.js";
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
  const decoderEl = doc.getElementById("raw-develop-decoder");
  const wbEl = doc.getElementById("raw-develop-wb");
  const styleEl = doc.getElementById("raw-develop-style");

  let spec = null;
  let values = {};
  let bound = false;

  function isBool(key) {
    return key === "highlightRecovery" || key === "distortionCorrection" || key === "lateralCa";
  }

  function itemInitial(key) {
    const item = [...(spec?.knobs ?? []), ...(spec?.lens ?? [])].find((i) => i.key === key);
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
    if (decoderEl) decoderEl.textContent = spec.decoder;
    if (wbEl) wbEl.textContent = `${spec.wbText} · ${spec.neutralTemperatureK}K`;
    if (styleEl) styleEl.textContent = `风格 · ${spec.style}`;

    // 把旋钮/镜头项按规格渲染：当前值优先、否则本片初值；受限项禁用并说明。
    const all = [...spec.knobs, ...spec.lens];
    for (const item of all) {
      const r = rows.get(item.key);
      if (!r) continue;
      const supported = item.supported !== false;
      r.row.hidden = false;
      if (r.input) {
        r.input.disabled = !supported;
        if (isBool(item.key)) {
          r.input.checked = Boolean(values[item.key] ?? item.initial ?? false);
        } else {
          r.input.value = String(values[item.key] ?? item.initial ?? 0);
        }
      }
      if (r.output && !isBool(item.key)) {
        r.output.textContent = String(values[item.key] ?? item.initial ?? 0);
      }
      if (r.number) {
        r.number.disabled = !supported;
        r.number.value = String(values[item.key] ?? item.initial ?? 0);
      }
      const reason = limitationText(item.key, readContext()?.developInfo);
      if (r.limit) {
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
    spec = buildDevelopSpec(ctx.developInfo, ctx.document ?? doc.__document);
    values = developValues(ctx.document ?? {});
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

  function bind() {
    if (bound || !box) return;
    bound = true;
    for (const [key, r] of rows) {
      if (!r.input) continue;
      // 滑杆/数值用 change（松手/回车一次），复选框用 change；都记一步。
      r.input.addEventListener("change", () => {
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
