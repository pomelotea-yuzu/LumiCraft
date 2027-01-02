// V4-24/2.1 · 发送确认对话框：展示实际编码图像与蒙版、外发上下文与可编辑范围、文字、规格、
// 费用、计费方与已知数据规则；图像和蒙版都成功呈现后才可确认。令牌一次消费，
// 返回、取消、切图或服务配置变化都会使确认不可用且不发送。

import {
  cancelNote,
  confirmEnabled,
  confirmTitle,
  previewNote,
  previewVisibility,
  sendMetaLines,
} from "./generative_confirm.js";

export function createGenerativeConfirmController({ document, invoke, openTopLayer, closeTopLayer, fail }) {
  const root = document.getElementById("generative-confirm-dialog");
  const titleEl = document.getElementById("gc-title");
  const metaEl = document.getElementById("gc-meta");
  const imageEl = document.getElementById("gc-image");
  const maskEl = document.getElementById("gc-mask");
  const imageWrap = document.getElementById("gc-image-wrap");
  const maskWrap = document.getElementById("gc-mask-wrap");
  const noteEl = document.getElementById("gc-note");
  const confirmBtn = document.getElementById("gc-confirm");
  const cancelBtn = document.getElementById("gc-cancel");
  const closeBtn = document.getElementById("gc-close");

  let current = null;
  let handlers = {};
  let busy = false;
  let urls = [];
  // 对话框代次：预览响应只在当前代次生效，旧代次迟到结果直接释放。
  let generation = 0;
  let preview = { ready: false, failed: false, error: "" };
  let invalidReason = "";

  function clearUrls() {
    for (const url of urls) URL.revokeObjectURL(url);
    urls = [];
  }

  function render() {
    if (!root) return;
    if (titleEl) titleEl.textContent = confirmTitle(current);
    if (metaEl) {
      metaEl.replaceChildren();
      for (const line of sendMetaLines(current)) {
        const paragraph = document.createElement("p");
        paragraph.className = "dlg-note";
        paragraph.textContent = line;
        metaEl.append(paragraph);
      }
    }
    const visible = previewVisibility(current);
    if (imageWrap) imageWrap.hidden = !visible.image;
    if (maskWrap) maskWrap.hidden = !visible.mask;
    if (confirmBtn) {
      confirmBtn.disabled = busy || Boolean(invalidReason) || !confirmEnabled(current, preview);
    }
    if (noteEl) {
      noteEl.textContent = busy
        ? "正在提交确认…"
        : invalidReason
          ? invalidReason
          : previewNote(current, preview) || cancelNote(current);
    }
  }

  function registerUrl(bytes) {
    const url = URL.createObjectURL(new Blob([bytes], { type: "image/png" }));
    urls.push(url);
    return url;
  }

  async function loadPreview(view, visible, myGeneration) {
    const live = () => myGeneration === generation && root && !root.hidden;
    preview = { ready: !visible.image && !visible.mask, failed: false, error: "" };
    render();
    if (!visible.image && !visible.mask) return;
    try {
      if (visible.image) {
        const bytes = new Uint8Array(
          await invoke("prod_generative_preview_image", { draftId: view.draftId }),
        );
        if (!live()) return;
        if (bytes.length === 0) throw new Error("发送图像预览为空");
        if (imageEl) imageEl.src = registerUrl(bytes);
      }
      if (visible.mask) {
        const bytes = new Uint8Array(
          await invoke("prod_generative_preview_mask", { draftId: view.draftId }),
        );
        if (!live()) return;
        if (bytes.length === 0) throw new Error("蒙版预览为空");
        if (maskEl) maskEl.src = registerUrl(bytes);
      }
      if (!live()) return;
      preview = { ready: true, failed: false, error: "" };
      render();
    } catch (error) {
      if (!live()) return;
      // 任一项预览失败：已读取的另一项也不再显示，确认保持不可用。
      clearUrls();
      if (imageEl) imageEl.removeAttribute("src");
      if (maskEl) maskEl.removeAttribute("src");
      preview = { ready: false, failed: true, error: error?.message || String(error) };
      render();
    }
  }

  async function confirm() {
    if (busy || !current || invalidReason || !confirmEnabled(current, preview)) return;
    busy = true;
    render();
    const submitted = current;
    const myGeneration = generation;
    try {
      const receipt = await invoke("prod_generative_send_confirm", {
        draftId: submitted.draftId,
        token: submitted.confirmationToken,
      });
      if (myGeneration !== generation) return;
      current = { ...submitted, confirmationToken: null, confirmed: true };
      busy = false;
      render();
      const callback = handlers.onConfirmed;
      handlers = {};
      hide();
      callback?.(receipt);
    } catch (error) {
      if (myGeneration !== generation) return;
      busy = false;
      render();
      // V4-24/2.4：已有未完成任务时确认被拒——先采用或放弃该任务（其请求可能已计费）。
      const code = error?.message ?? String(error);
      noteEl && (noteEl.textContent = code.includes("task_active")
        ? "已有一个进行中的生成任务；请先采用或放弃该任务（其请求可能已计费）后再确认。"
        : "确认已过期或已使用，请重新准备并核对发送内容。");
      fail?.(code);
    }
  }

  async function cancel() {
    if (busy) return;
    const draft = current;
    const callback = handlers.onCancelled;
    handlers = {};
    hide();
    if (draft?.confirmationToken) {
      try {
        await invoke("prod_generative_draft_cancel_confirmation", { draftId: draft.draftId });
      } catch (error) {
        fail?.(error?.message ?? String(error));
      }
    }
    callback?.(draft);
  }

  function hide() {
    generation += 1;
    clearUrls();
    preview = { ready: false, failed: false, error: "" };
    invalidReason = "";
    busy = false;
    current = null;
    if (root) root.hidden = true;
    if (imageEl) imageEl.removeAttribute("src");
    if (maskEl) maskEl.removeAttribute("src");
    closeTopLayer(root);
  }

  function open(view, options = {}) {
    if (!root || !view?.send) return;
    clearUrls();
    generation += 1;
    current = view;
    handlers = options;
    busy = false;
    invalidReason = "";
    preview = { ready: false, failed: false, error: "" };
    if (imageEl) imageEl.removeAttribute("src");
    if (maskEl) maskEl.removeAttribute("src");
    root.hidden = false;
    render();
    openTopLayer(root, confirmBtn, () => { void cancel(); });
    void loadPreview(view, previewVisibility(view), generation);
  }

  function invalidate(reason) {
    if (!current || root?.hidden || current.confirmed) return;
    invalidReason = reason;
    render();
  }

  confirmBtn?.addEventListener("click", () => { void confirm(); });
  cancelBtn?.addEventListener("click", () => { void cancel(); });
  closeBtn?.addEventListener("click", () => { void cancel(); });
  document.addEventListener("lumicraft:generative-state", () => {
    invalidate("服务配置已变化，本次发送确认已失效：请关闭后重新准备并逐次确认。");
  });
  document.addEventListener("lumicraft:generative-context-changed", () => {
    invalidate("画面或版本已变化，本次发送确认已失效：请关闭后重新准备并核对发送内容。");
  });

  return { open, close: () => { void cancel(); } };
}
