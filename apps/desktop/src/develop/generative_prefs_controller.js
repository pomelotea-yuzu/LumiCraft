// V3-25 · 偏好 → 生成式处理：启停外部服务、保存/移除密钥并展示逐操作可用性。
// 只在用户打开偏好或点击操作时调用服务，不参与启动与开图。

import {
  keyInputError,
  operationRows,
  pricingLines,
  statusSummary,
} from "./generative_prefs.js";

export function createGenerativePrefsController({ document, invoke, openTopLayer, closeTopLayer, fail }) {
  const root = document.getElementById("generative-dialog");
  const statusEl = document.getElementById("generative-status");
  const enabledBtn = document.getElementById("generative-enabled");
  const keyInput = document.getElementById("generative-key");
  const saveBtn = document.getElementById("generative-key-save");
  const removeBtn = document.getElementById("generative-key-remove");
  const opsEl = document.getElementById("generative-ops");
  const infoEl = document.getElementById("generative-info");
  const noteEl = document.getElementById("generative-note");

  let view = null;
  let busy = false;

  function render() {
    if (!root) return;
    if (statusEl) statusEl.textContent = statusSummary(view);
    if (enabledBtn) {
      enabledBtn.textContent = view?.enabled ? "停用外部服务" : "启用外部服务";
      enabledBtn.setAttribute("aria-pressed", view?.enabled ? "true" : "false");
      enabledBtn.disabled = busy || !view;
    }
    if (saveBtn) saveBtn.disabled = busy;
    if (removeBtn) removeBtn.disabled = busy || !view?.configured;
    if (keyInput) keyInput.disabled = busy;
    if (opsEl) {
      opsEl.replaceChildren();
      for (const row of operationRows(view)) {
        const item = document.createElement("div");
        item.className = "model-row";
        item.setAttribute("role", "listitem");
        const label = document.createElement("span");
        label.className = "model-purpose";
        label.textContent = row.label;
        const badge = document.createElement("span");
        badge.className = "model-badge";
        badge.dataset.state = row.available ? "ready" : "incompatible";
        badge.textContent = row.state;
        item.append(label, badge);
        opsEl.append(item);
      }
    }
    if (infoEl) {
      infoEl.replaceChildren();
      for (const line of pricingLines(view)) {
        const paragraph = document.createElement("p");
        paragraph.className = "dlg-note";
        paragraph.textContent = line;
        infoEl.append(paragraph);
      }
    }
  }

  async function refresh() {
    try {
      view = await invoke("prod_generative_preferences");
      render();
    } catch (error) {
      if (noteEl) noteEl.textContent = `读取生成式处理状态失败：${error?.message || error}`;
    }
  }

  async function toggleEnabled() {
    if (!view || busy) return;
    busy = true;
    render();
    try {
      view = await invoke("prod_generative_set_enabled", { enabled: !view.enabled });
      if (noteEl) noteEl.textContent = view.enabled ? "外部服务已启用；发送前仍需逐次确认。" : "外部服务已停用；未提交的发送确认已失效。";
    } catch (error) {
      if (noteEl) noteEl.textContent = "启停未完成，请重试。";
      fail?.(error?.message ?? String(error));
    } finally {
      busy = false;
      render();
    }
  }

  async function saveKey() {
    if (busy) return;
    const error = keyInputError(keyInput?.value ?? "");
    if (error) {
      if (noteEl) noteEl.textContent = error;
      return;
    }
    busy = true;
    render();
    try {
      view = await invoke("prod_generative_set_credential", { key: keyInput.value });
      if (keyInput) keyInput.value = "";
      if (noteEl) noteEl.textContent = "密钥已保存到系统钥匙串，旧的发送确认已失效。";
    } catch (err) {
      if (noteEl) noteEl.textContent = "密钥保存失败，请检查系统钥匙串是否可用。";
      fail?.(err?.message ?? String(err));
    } finally {
      busy = false;
      render();
    }
  }

  async function removeKey() {
    if (busy) return;
    busy = true;
    render();
    try {
      view = await invoke("prod_generative_remove_credential");
      if (noteEl) noteEl.textContent = "密钥已移除；已采用的本机结果仍可编辑和出片。";
    } catch (err) {
      if (noteEl) noteEl.textContent = "移除密钥失败，请重试。";
      fail?.(err?.message ?? String(err));
    } finally {
      busy = false;
      render();
    }
  }

  function open() {
    if (!root) return;
    root.hidden = false;
    openTopLayer(root, keyInput, close);
    if (noteEl) noteEl.textContent = "";
    void refresh();
  }

  function close() {
    if (root) root.hidden = true;
    closeTopLayer(root);
  }

  document.getElementById("generative-open")?.addEventListener("click", open);
  document.getElementById("generative-dialog-close")?.addEventListener("click", close);
  enabledBtn?.addEventListener("click", () => { void toggleEnabled(); });
  saveBtn?.addEventListener("click", () => { void saveKey(); });
  removeBtn?.addEventListener("click", () => { void removeKey(); });

  return { open, close };
}
