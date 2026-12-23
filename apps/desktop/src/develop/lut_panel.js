// C13 · 本机 LUT 面板控制器。
// 只持有导入索引与试用归属；当前照片、确认修订与预览调度仍由页面/风格控制器持有。
import { parseStrength, ownsSharedTrial } from "../shared/style_intent.js";

const PAGE_SIZE = 64;
// V3-09：三种输入解释，默认保持旧 sRGB 语义。
export const LUT_INTERPRETATIONS = [
  { value: "style.lut.srgb.v1", label: "sRGB 色域 · sRGB 曲线 · 0–1" },
  { value: "style.lut.srgb_linear.v1", label: "sRGB 色域 · 线性" },
  { value: "style.lut.p3_srgb.v1", label: "Display P3 色域 · sRGB 曲线" },
];

export function createLutPanel({
  document: doc,
  invoke,
  readContext,
  status,
  clearError,
  fail,
  applyRevision,
  requestPreview,
  refreshStatus,
  beforeTrial,
  sharedIntent,
}) {
  const el = {
    import: doc.getElementById("lut-import"),
    refresh: doc.getElementById("lut-refresh"),
    search: doc.getElementById("lut-search"),
    list: doc.getElementById("lut-list"),
    empty: doc.getElementById("lut-empty"),
    strength: doc.getElementById("lut-strength"),
    strengthValue: doc.getElementById("lut-strength-value"),
    cancel: doc.getElementById("lut-cancel"),
    apply: doc.getElementById("lut-apply"),
    remove: doc.getElementById("lut-remove"),
    rebind: doc.getElementById("lut-rebind"),
    hint: doc.getElementById("lut-hint"),
    interpretation: doc.getElementById("lut-interpretation"),
    recovery: doc.getElementById("lut-recovery-banner"),
  };

  let entries = [];
  let selected = null;
  let strength = 100;
  let token = 0;
  let intent = 0;
  let interpretation = "style.lut.srgb.v1";
  let candidate = 0;
  let trialActive = false;
  let generation = 0;
  let searchTimer = 0;
  let bound = false;

  // 共享意图缺省时用局部序列，保持旧装配与单测可用。
  const intentSeq = sharedIntent || {
    next: () => (intent += 1),
    get current() { return intent; },
    isCurrent: (value) => value === intent,
  };

  function ticket() {
    const context = readContext();
    return {
      intent: intentSeq.next(),
      activation: context.activationId,
      editContext: context.editContext,
      baseRevision: context.revision,
    };
  }

  function owns(t) {
    return ownsSharedTrial(intentSeq, t, readContext);
  }

  function render() {
    el.list.replaceChildren();
    for (const entry of entries) {
      const button = doc.createElement("button");
      button.type = "button";
      button.setAttribute("role", "button");
      button.dataset.assetId = entry.assetId;
      button.textContent = entry.available
        ? `${entry.name} · ${entry.shortDigest}`
        : `${entry.name} · ${entry.shortDigest}（失联）`;
      button.setAttribute("aria-selected", String(selected?.assetId === entry.assetId));
      button.addEventListener("click", () => select(entry));
      el.list.append(button);
    }
    el.empty.hidden = entries.length > 0;
    el.rebind.hidden = !(selected && !selected.available);
    el.hint.hidden = !selected || selected.available;
    if (selected && !selected.available) {
      el.hint.textContent = `「${selected.name}」的原对象不可用；可重绑等价内容，或停用／移除。`;
    }
  }

  async function refresh() {
    const current = ++generation;
    const out = await invoke("prod_lut_list", {
      req: { query: el.search.value.trim(), offset: 0 },
    });
    if (current !== generation) return;
    entries = Array.isArray(out?.entries) ? out.entries.slice(0, PAGE_SIZE) : [];
    if (selected) selected = entries.find((e) => e.assetId === selected.assetId) || null;
    render();
  }

  function resetTrial() {
    token = 0;
    trialActive = false;
  }

  async function select(entry) {
    // C20 D1：反向开始试用前先丢弃未确认胶片草稿，回到确认态再派发。
    if (!trialActive && typeof beforeTrial === "function") await beforeTrial();
    selected = entry;
    render();
    strength = parseStrength(el.strength.value);
    const t = ticket();
    const nextCandidate = candidate + 1;
    const req = {
      intent: t.intent,
      candidate: nextCandidate,
      token,
      digest: entry.digest,
      interpretation,
      strength,
      activation: t.activation,
      editContext: t.editContext,
      baseRevision: t.baseRevision,
      // 同一试用内换选沿用令牌，只递增候选号；取消后重新选择才申请新令牌。
      continueTrial: trialActive,
    };
    try {
      const ack = await invoke("prod_lut_trial", { req });
      if (!owns(t)) return;
      intent = t.intent;
      token = ack.token;
      candidate = ack.candidate;
      trialActive = true;
      el.cancel.hidden = false;
      requestPreview();
      status(`正在试用「${entry.name}」${strength}%`);
    } catch (error) {
      // 审阅意见 2：换项失败时恢复确认画面，旧候选帧由共享意图水位挡掉，
      // 并登记更高的取消意图清掉服务端候选；用户仍可试套其它条目。
      if (!trialActive) candidate = nextCandidate - 1;
      resetTrial();
      const cancel = ticket();
      void invoke("prod_lut_trial_cancel", {
        req: {
          intent: cancel.intent,
          activation: cancel.activation,
          editContext: cancel.editContext,
          baseRevision: cancel.baseRevision,
        },
      }).catch(() => {});
      requestPreview();
      fail(error);
    }
  }

  async function onStrength() {
    strength = parseStrength(el.strength.value);
    el.strengthValue.textContent = `${strength}%`;
    if (!selected || !trialActive) return;
    const t = ticket();
    try {
      const ack = await invoke("prod_lut_trial", {
        req: {
          intent: t.intent,
          candidate: ++candidate,
          token,
          digest: selected.digest,
          interpretation,
          strength,
          activation: t.activation,
          editContext: t.editContext,
          baseRevision: t.baseRevision,
          continueTrial: true,
        },
      });
      if (!owns(t)) return;
      intent = t.intent;
      requestPreview();
    } catch (error) {
      fail(error);
    }
  }

  async function onCancel() {
    if (!trialActive) return;
    const t = ticket();
    try {
      await invoke("prod_lut_trial_cancel", {
        req: {
          intent: t.intent,
          activation: t.activation,
          editContext: t.editContext,
          baseRevision: t.baseRevision,
        },
      });
      if (!owns(t)) return;
      intent = t.intent;
      resetTrial();
      requestPreview();
      status("已取消 LUT 试用，回到确认效果");
    } catch (error) {
      fail(error);
    }
  }

  async function onApply() {
    if (!trialActive) return;
    const t = ticket();
    try {
      const out = await invoke("prod_lut_apply", {
        req: {
          // 应用认领的是当前已接纳试用，不是新生成的意图；ticket() 只取激活/上下文/修订。
          intent,
          token,
          candidate,
          activation: t.activation,
          editContext: t.editContext,
          baseRevision: t.baseRevision,
        },
      });
      if (!owns(t)) return;
      intent = t.intent;
      resetTrial();
      applyRevision(out);
      await refreshStatus();
      requestPreview();
      clearError();
      status(`已应用本地 LUT，修订 ${out.revision}`);
    } catch (error) {
      fail(error);
    }
  }

  async function onRemove() {
    const t = ticket();
    try {
      const out = await invoke("prod_lut_remove", {
        req: {
          intent: t.intent,
          activation: t.activation,
          editContext: t.editContext,
          baseRevision: t.baseRevision,
        },
      });
      if (!owns(t)) return;
      intent = t.intent;
      resetTrial();
      applyRevision(out);
      await refreshStatus();
      requestPreview();
      clearError();
      status(out.changed ? `已移除本地 LUT，修订 ${out.revision}` : "本方案没有本地 LUT");
    } catch (error) {
      fail(error);
    }
  }

  async function onImport() {
    const path = await invoke("plugin:dialog|open", {
      options: {
        multiple: false,
        filters: [{ name: "3D LUT", extensions: ["cube"] }],
      },
    });
    if (!path) return;
    const name = String(path).split(/[\\/]/).pop().replace(/\.cube$/i, "");
    try {
      await invoke("prod_lut_import", { req: { path, name } });
      await refresh();
      clearError();
      status(`已导入「${name}」`);
    } catch (error) {
      fail(error);
    }
  }

  async function onRebind() {
    if (!selected) return;
    const path = await invoke("plugin:dialog|open", {
      options: {
        multiple: false,
        filters: [{ name: "3D LUT", extensions: ["cube"] }],
      },
    });
    if (!path) return;
    try {
      const inRecovery = await refreshRecovery();
      if (inRecovery) {
        // V3-09：恢复态按文档摘要重连，索引缺失也可重建；误选其它表会被服务端拒绝。
        await invoke("prod_lut_reconnect", { req: { path } });
        await refreshRecovery();
      } else {
        await invoke("prod_lut_rebind", { req: { assetId: selected.assetId, path } });
      }
      await refresh();
      clearError();
      status(`已重连「${selected.name}」`);
    } catch (error) {
      fail(error);
    }
  }

  function bind() {
    if (bound) return;
    bound = true;
    el.import.addEventListener("click", onImport);
    el.refresh.addEventListener("click", refresh);
    el.search.addEventListener("input", () => {
      clearTimeout(searchTimer);
      searchTimer = setTimeout(refresh, 150);
    });
    el.strength.addEventListener("input", onStrength);
    el.cancel.addEventListener("click", onCancel);
    el.apply.addEventListener("click", onApply);
    el.remove.addEventListener("click", onRemove);
    el.rebind.addEventListener("click", onRebind);
    if (el.interpretation) {
      el.interpretation.addEventListener("change", () =>
        setInterpretation(el.interpretation.value),
      );
    }
  }

  /** V3-09：刷新失联恢复标注（打开/重连后由页面调用）。 */
  async function refreshRecovery() {
    if (!el.recovery) return false;
    try {
      const out = await invoke("prod_lut_recovery_status");
      el.recovery.hidden = !out?.recovery;
      return Boolean(out?.recovery);
    } catch {
      el.recovery.hidden = true;
      return false;
    }
  }

  /** 切换 LUT 输入解释：仅改预览解释，未确认时不写档；下次试套按新解释发请求。 */
  function setInterpretation(value) {
    if (!LUT_INTERPRETATIONS.some((item) => item.value === value)) return false;
    interpretation = value;
    return true;
  }

  return {
    bind,
    refresh,
    refreshRecovery,
    resetTrial,
    setInterpretation,
    get interpretation() {
      return interpretation;
    },
    get trialActive() {
      return trialActive;
    },
    get selected() {
      return selected;
    },
  };
}
