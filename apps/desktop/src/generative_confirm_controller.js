// V3-25 · 发送确认对话框：展示实际编码输入与蒙版、位置、描述、费用和数据规则，
// 确认令牌一次消费；取消会清除未使用的确认。

import { cancelNote, confirmEnabled, confirmTitle, previewVisibility, sendMetaLines } from "./generative_confirm.js";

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
    if (confirmBtn) confirmBtn.disabled = busy || !confirmEnabled(current);
    if (noteEl) noteEl.textContent = busy ? "正在提交确认…" : cancelNote(current);
  }

  async function loadPreview(draftId, visible) {
    clearUrls();
    if (visible.image) {
      try {
        const bytes = new Uint8Array(await invoke("prod_generative_preview_image", { draftId }));
        const url = URL.createObjectURL(new Blob([bytes], { type: "image/png" }));
        urls.push(url);
        if (imageEl) imageEl.src = url;
      } catch (error) {
        if (noteEl) noteEl.textContent = `发送图像预览读取失败：${error?.message || error}`;
      }
    }
    if (visible.mask) {
      try {
        const bytes = new Uint8Array(await invoke("prod_generative_preview_mask", { draftId }));
        const url = URL.createObjectURL(new Blob([bytes], { type: "image/png" }));
        urls.push(url);
        if (maskEl) maskEl.src = url;
      } catch (error) {
        if (noteEl) noteEl.textContent = `蒙版预览读取失败：${error?.message || error}`;
      }
    }
  }

  async function confirm() {
    if (busy || !current || !confirmEnabled(current)) return;
    busy = true;
    render();
    try {
      const receipt = await invoke("prod_generative_send_confirm", {
        draftId: current.draftId,
        token: current.confirmationToken,
      });
      current = { ...current, confirmationToken: null, confirmed: true };
      busy = false;
      render();
      const callback = handlers.onConfirmed;
      handlers = {};
      hide();
      callback?.(receipt);
    } catch (error) {
      busy = false;
      render();
      if (noteEl) noteEl.textContent = "确认已过期或已使用，请重新准备并核对发送内容。";
      fail?.(error?.message ?? String(error));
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
    if (root) root.hidden = true;
    clearUrls();
    if (imageEl) imageEl.removeAttribute("src");
    if (maskEl) maskEl.removeAttribute("src");
    closeTopLayer(root);
  }

  function open(view, options = {}) {
    if (!root || !view?.send) return;
    current = view;
    handlers = options;
    busy = false;
    root.hidden = false;
    render();
    openTopLayer(root, confirmBtn, () => { void cancel(); });
    const visible = previewVisibility(view);
    if (visible.image || visible.mask) {
      void loadPreview(view.draftId, visible);
    }
  }

  confirmBtn?.addEventListener("click", () => { void confirm(); });
  cancelBtn?.addEventListener("click", () => { void cancel(); });
  closeBtn?.addEventListener("click", () => { void cancel(); });

  return { open, close: () => { void cancel(); } };
}
